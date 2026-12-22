//! The display link's app end (androgpu/reims/kernel/display_link.h): the GPU host draws each
//! iOS frame into an AHardwareBuffer and sends its handle here; the buffer goes straight onto a
//! SurfaceControl layer over the window, with no copy through the CPU. Port of iDroid's
//! app/jni/display.c, without its pacing, glass times and cursor.

use std::ffi::{c_void, CString};
use std::sync::Mutex;

const NAME: &[u8] = b"idroid-display";
const BUFFER: u32 = 0x4642_4449; // 'IDBF'
const FRAME: u32 = 0x5246_4449; // 'IDFR'
const RELEASED: u32 = 0x4c52_4449; // 'IDRL'
const SHOWING: u32 = 0x4853_4449; // 'IDSH'
const FRAME_TIME: u32 = 0x4d54_4449; // 'IDTM'
const ACQUIRE_FENCE: u32 = 1;
const VERSION: u32 = 1;
const SHOWING_HIDDEN: u32 = 1;

#[repr(C)]
struct ARect { l: i32, t: i32, r: i32, b: i32 }

type Release = extern "C" fn(*mut c_void, i32);

struct Api {
    from_window: extern "C" fn(*mut c_void, *const std::ffi::c_char) -> *mut c_void,
    create: extern "C" fn(*mut c_void, *const std::ffi::c_char) -> *mut c_void,
    release: extern "C" fn(*mut c_void),
    tx_create: extern "C" fn() -> *mut c_void,
    tx_delete: extern "C" fn(*mut c_void),
    tx_apply: extern "C" fn(*mut c_void),
    visibility: extern "C" fn(*mut c_void, *mut c_void, i8),
    geometry: extern "C" fn(*mut c_void, *mut c_void, *const ARect, *const ARect, i32),
    buffer: extern "C" fn(*mut c_void, *mut c_void, *mut c_void, i32, *mut c_void, Release),
    recv: extern "C" fn(i32, *mut *mut c_void) -> i32,
    hb_release: extern "C" fn(*mut c_void),
}

fn api() -> Option<&'static Api> {
    static API: std::sync::OnceLock<Option<Api>> = std::sync::OnceLock::new();
    API.get_or_init(|| unsafe {
        let h = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
        if h.is_null() { return None; }
        let f = |n: &str| { let n = CString::new(n).unwrap(); let p = libc::dlsym(h, n.as_ptr()); (!p.is_null()).then_some(p) };
        // setBufferWithRelease is Android 16's: without it no release can be told, so no link.
        Some(Api {
            from_window: std::mem::transmute(f("ASurfaceControl_createFromWindow")?),
            create: std::mem::transmute(f("ASurfaceControl_create")?),
            release: std::mem::transmute(f("ASurfaceControl_release")?),
            tx_create: std::mem::transmute(f("ASurfaceTransaction_create")?),
            tx_delete: std::mem::transmute(f("ASurfaceTransaction_delete")?),
            tx_apply: std::mem::transmute(f("ASurfaceTransaction_apply")?),
            visibility: std::mem::transmute(f("ASurfaceTransaction_setVisibility")?),
            geometry: std::mem::transmute(f("ASurfaceTransaction_setGeometry")?),
            buffer: std::mem::transmute(f("ASurfaceTransaction_setBufferWithRelease")?),
            recv: std::mem::transmute(f("AHardwareBuffer_recvHandleFromUnixSocket")?),
            hb_release: std::mem::transmute(f("AHardwareBuffer_release")?),
        })
    }).as_ref()
}

struct Layer { parent: *mut c_void, control: *mut c_void, w: i32, h: i32 }
struct State {
    layer: Option<Layer>,
    visible: bool,
    client: i32,
    generation: u32,
    buffers: Vec<(u64, *mut c_void, i32, i32)>,
    on_screen: Option<(i32, i32)>, // the size of the buffer on the layer
}
unsafe impl Send for State {}

static ST: Mutex<State> = Mutex::new(State { layer: None, visible: false, client: -1, generation: 0, buffers: Vec::new(), on_screen: None });

fn log(s: &str) { log::info!("display link: {s}"); }

fn packet(fd: i32, w: [u32; 5], fence: i32) -> bool {
    let mut iov = libc::iovec { iov_base: w.as_ptr() as *mut c_void, iov_len: 20 };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    let mut control = [0u64; 4];
    if fence >= 0 {
        msg.msg_control = control.as_mut_ptr() as *mut c_void;
        msg.msg_controllen = unsafe { libc::CMSG_SPACE(4) } as _;
        unsafe {
            let c = libc::CMSG_FIRSTHDR(&msg);
            (*c).cmsg_level = libc::SOL_SOCKET;
            (*c).cmsg_type = libc::SCM_RIGHTS;
            (*c).cmsg_len = libc::CMSG_LEN(4) as _;
            std::ptr::copy_nonoverlapping(&fence as *const i32 as *const u8, libc::CMSG_DATA(c), 4);
        }
    }
    unsafe { libc::sendmsg(fd, &msg, libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT) == 20 }
}

fn send_showing(s: &State) {
    if s.client < 0 { return; }
    let shows = s.layer.is_some() && s.visible;
    packet(s.client, [SHOWING, shows as u32, 1, VERSION, if shows { 0 } else { SHOWING_HIDDEN }], -1);
}

/// The frame of `seq` is off the screen: the host may draw into its buffer again.
fn released(generation: u32, seq: u32, fence: i32) {
    let s = ST.lock().unwrap();
    if s.generation == generation && s.client >= 0 {
        packet(s.client, [RELEASED, seq, (fence >= 0) as u32, 0, 0], fence);
    }
    if fence >= 0 { unsafe { libc::close(fence) }; }
}

extern "C" fn on_release(ctx: *mut c_void, fence: i32) {
    let (generation, seq) = *unsafe { Box::from_raw(ctx as *mut (u32, u32)) };
    released(generation, seq, fence);
}

fn apply(s: &mut State, buffer: Option<(*mut c_void, i32, i32, i32, u32)>) {
    let (Some(a), Some(l)) = (api(), &s.layer) else { return };
    let t = (a.tx_create)();
    if let Some((hb, w, h, fence, seq)) = buffer {
        let ctx = Box::into_raw(Box::new((s.generation, seq))) as *mut c_void;
        (a.buffer)(t, l.control, hb, fence, ctx, on_release);
        s.on_screen = Some((w, h));
    }
    if let Some((w, h)) = s.on_screen {
        (a.geometry)(t, l.control, &ARect { l: 0, t: 0, r: w, b: h }, &ARect { l: 0, t: 0, r: l.w, b: l.h }, 0);
    }
    (a.visibility)(t, l.control, (s.visible && s.on_screen.is_some()) as i8);
    (a.tx_apply)(t);
    (a.tx_delete)(t);
}

/// The window the layer lies over (null: it is gone), and its size in pixels.
pub fn set_window(window: *mut c_void, w: i32, h: i32) {
    let Some(a) = api() else { return };
    let mut s = ST.lock().unwrap();
    if let Some(l) = s.layer.take() { (a.release)(l.control); (a.release)(l.parent); }
    s.on_screen = None;
    if !window.is_null() {
        let parent = (a.from_window)(window, c"Androi iOS host".as_ptr());
        let control = if parent.is_null() { std::ptr::null_mut() } else { (a.create)(parent, c"Androi iOS".as_ptr()) };
        if !control.is_null() { s.layer = Some(Layer { parent, control, w, h }); } else if !parent.is_null() { (a.release)(parent); }
    }
    send_showing(&s);
    static LISTEN: std::sync::Once = std::sync::Once::new();
    LISTEN.call_once(|| { std::thread::spawn(listen); });
}

/// Whether iOS's screen is in front: the layer hides under the app's own pages.
pub fn set_visible(v: bool) {
    let mut s = ST.lock().unwrap();
    if s.visible == v { return; }
    s.visible = v;
    apply(&mut s, None);
    send_showing(&s);
}

/// Whether the host's frames reach the screen this way now.
pub fn linked() -> bool { let s = ST.lock().unwrap(); s.client >= 0 && s.on_screen.is_some() }

fn listen() {
    unsafe {
        let ls = libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0);
        let mut sa: libc::sockaddr_un = std::mem::zeroed();
        sa.sun_family = libc::AF_UNIX as _;
        for (i, b) in NAME.iter().enumerate() { sa.sun_path[i + 1] = *b as _; }
        let len = (std::mem::size_of::<libc::sa_family_t>() + 1 + NAME.len()) as libc::socklen_t;
        if ls < 0 || libc::bind(ls, &sa as *const _ as *const libc::sockaddr, len) != 0 || libc::listen(ls, 1) != 0 {
            log(&format!("cannot listen: {}", std::io::Error::last_os_error()));
            return;
        }
        loop {
            let fd = libc::accept4(ls, std::ptr::null_mut(), std::ptr::null_mut(), libc::SOCK_CLOEXEC);
            if fd >= 0 { serve(fd); }
        }
    }
}

fn serve(fd: i32) {
    let Some(a) = api() else { return };
    {
        let mut s = ST.lock().unwrap();
        s.client = fd;
        s.generation += 1;
        send_showing(&s);
    }
    log("the host is here");
    loop {
        let mut p = [0u32; 5];
        let mut iov = libc::iovec { iov_base: p.as_mut_ptr() as *mut c_void, iov_len: 20 };
        let mut control = [0u64; 8];
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr() as *mut c_void;
        msg.msg_controllen = std::mem::size_of_val(&control) as _;
        let n = unsafe { libc::recvmsg(fd, &mut msg, libc::MSG_CMSG_CLOEXEC) };
        if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted { continue; }
        if n <= 0 { break; }
        let (mut fence, mut fds) = (-1, 0);
        unsafe {
            let mut c = libc::CMSG_FIRSTHDR(&msg);
            while !c.is_null() {
                if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                    let count = ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / 4;
                    for i in 0..count {
                        let got = std::ptr::read_unaligned((libc::CMSG_DATA(c) as *const i32).add(i));
                        fds += 1;
                        if fence < 0 { fence = got } else { libc::close(got); }
                    }
                }
                c = libc::CMSG_NXTHDR(&msg, c);
            }
        }
        let close_fence = |f: i32| if f >= 0 { unsafe { libc::close(f) }; };
        if n != 20 || msg.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0 { close_fence(fence); break; }
        let id = (p[2] as u64) << 32 | p[1] as u64;
        match p[0] {
            BUFFER => {
                close_fence(fence);
                let mut hb = std::ptr::null_mut();
                if (a.recv)(fd, &mut hb) != 0 || hb.is_null() { break; }
                let mut s = ST.lock().unwrap();
                if let Some(b) = s.buffers.iter_mut().find(|b| b.0 == id) {
                    // The same buffer again: keep the held handle, SurfaceFlinger caches it by id.
                    (a.hb_release)(hb);
                    (b.2, b.3) = (p[3] as i32, p[4] as i32);
                } else {
                    s.buffers.push((id, hb, p[3] as i32, p[4] as i32));
                }
            }
            FRAME => {
                if fds != (p[4] & ACQUIRE_FENCE != 0) as usize { close_fence(fence); break; }
                let mut s = ST.lock().unwrap();
                let b = s.buffers.iter().find(|b| b.0 == id).map(|b| (b.1, b.2, b.3));
                match b {
                    Some((hb, w, h)) if id != 0 && s.layer.is_some() => apply(&mut s, Some((hb, w, h, fence, p[3]))),
                    _ => {
                        // No layer (the app is in the background), or the host hides the layer.
                        let generation = s.generation;
                        if id == 0 { s.on_screen = None; apply(&mut s, None); }
                        drop(s);
                        released(generation, p[3], fence);
                    }
                }
            }
            FRAME_TIME => close_fence(fence),
            _ => { close_fence(fence); break; }
        }
    }
    let mut s = ST.lock().unwrap();
    s.client = -1;
    s.generation += 1;
    s.on_screen = None;
    apply(&mut s, None);
    for b in s.buffers.drain(..) { (a.hb_release)(b.1); }
    drop(s);
    unsafe { libc::close(fd) };
    log("the host is gone");
}
