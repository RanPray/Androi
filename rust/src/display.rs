//! The display link's app end (androgpu/reims/kernel/display_link.h): the GPU host draws each
//! iOS frame into an AHardwareBuffer and sends its handle here; the buffer goes straight onto a
//! SurfaceControl layer over the window, with no copy through the CPU. A frame that comes with a
//! time is not shown before it, and the host hears when each was on the glass: iOS keeps its beat
//! by that. Port of iDroid's app/jni/display.c, without its touch pacing, performance hint and
//! cursor.

use std::ffi::{c_void, CString};
use std::sync::Mutex;

const NAME: &[u8] = b"idroid-display";
const BUFFER: u32 = 0x4642_4449; // 'IDBF'
const FRAME: u32 = 0x5246_4449; // 'IDFR'
const RELEASED: u32 = 0x4c52_4449; // 'IDRL'
const SHOWING: u32 = 0x4853_4449; // 'IDSH'
const FRAME_TIME: u32 = 0x4d54_4449; // 'IDTM'
const ON_GLASS: u32 = 0x5450_4449; // 'IDPT'
const SLACK: u32 = 0x4c53_4449; // 'IDSL'
// A frame's flags.
const ACQUIRE_FENCE: u32 = 1;
const GLASS_TIME: u32 = 1 << 2;
const MEASURE: u32 = 1 << 4;
const VERSION: u32 = 1;
// 'IDSH's last word: no surface on purpose; tells glass times; keeps frames to their times.
const SHOWING_HIDDEN: u32 = 1;
const TELLS: u32 = 1 << 1 | 1 << 2;

#[derive(Clone, Copy)]
#[repr(C)]
struct ARect { l: i32, t: i32, r: i32, b: i32 }

type Release = extern "C" fn(*mut c_void, i32);
type Complete = extern "C" fn(*mut c_void, *mut c_void);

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
    transparency: extern "C" fn(*mut c_void, *mut c_void, i8),
    data_space: extern "C" fn(*mut c_void, *mut c_void, i32),
    present_at: extern "C" fn(*mut c_void, i64),
    on_complete: extern "C" fn(*mut c_void, *mut c_void, Complete),
    latch_time: extern "C" fn(*mut c_void) -> i64,
    present_fence: extern "C" fn(*mut c_void) -> i32,
    rate: extern "C" fn(*mut c_void, *mut c_void, f32, i8, i8),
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
            transparency: std::mem::transmute(f("ASurfaceTransaction_setBufferTransparency")?),
            data_space: std::mem::transmute(f("ASurfaceTransaction_setBufferDataSpace")?),
            present_at: std::mem::transmute(f("ASurfaceTransaction_setDesiredPresentTime")?),
            on_complete: std::mem::transmute(f("ASurfaceTransaction_setOnComplete")?),
            latch_time: std::mem::transmute(f("ASurfaceTransactionStats_getLatchTime")?),
            present_fence: std::mem::transmute(f("ASurfaceTransactionStats_getPresentFenceFd")?),
            rate: std::mem::transmute(f("ASurfaceTransaction_setFrameRateWithChangeStrategy")?),
            recv: std::mem::transmute(f("AHardwareBuffer_recvHandleFromUnixSocket")?),
            hb_release: std::mem::transmute(f("AHardwareBuffer_release")?),
        })
    }).as_ref()
}

/// `told`: what SurfaceFlinger was last told of it apart from its buffers: whether it shows, and
/// the size of its buffers.
struct Layer { parent: *mut c_void, control: *mut c_void, w: i32, h: i32, told: Option<(bool, Option<(i32, i32)>)> }
struct State {
    layer: Option<Layer>,
    visible: bool,
    buffers: Vec<(u64, *mut c_void, i32, i32)>,
    on_screen: Option<(i32, i32)>, // the size of the buffer on the layer
}
unsafe impl Send for State {}

static ST: Mutex<State> = Mutex::new(State { layer: None, visible: false, buffers: Vec::new(), on_screen: None });

/// The host's connection (-1: none) and its number. Its own lock, taken after ST: SurfaceFlinger's
/// callbacks take this one alone, and one may come while a transaction is made.
struct Client { fd: i32, generation: u32 }
static CLIENT: Mutex<Client> = Mutex::new(Client { fd: -1, generation: 0 });

fn log(s: &str) { log::info!("display link: {s}"); }

pub fn mono_ns() -> i64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as i64 * 1_000_000_000 + t.tv_nsec as i64
}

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
    // A frame's release must not be lost, or the host is a buffer short for good: that one can wait.
    let wait = if w[0] == RELEASED { 0 } else { libc::MSG_DONTWAIT };
    unsafe { libc::sendmsg(fd, &msg, libc::MSG_NOSIGNAL | wait) == 20 }
}

fn send_showing(s: &State) {
    let c = CLIENT.lock().unwrap();
    if c.fd < 0 { return; }
    let shows = s.layer.is_some() && s.visible;
    packet(c.fd, [SHOWING, shows as u32, 1, VERSION, TELLS | if shows { 0 } else { SHOWING_HIDDEN }], -1);
}

/// The frame of `seq` is off the screen: the host may draw into its buffer again.
fn released(generation: u32, seq: u32, fence: i32) {
    let c = CLIENT.lock().unwrap();
    if c.generation == generation && c.fd >= 0 { packet(c.fd, [RELEASED, seq, (fence >= 0) as u32, 0, 0], fence); }
    if fence >= 0 { unsafe { libc::close(fence) }; }
}

/// The frames on the layer (the host's number and theirs), until SurfaceFlinger gives them back or the layer goes: it says
/// nothing of the picture that was on a layer that is gone with its window. The host was a buffer short after each screen
/// lock, and out of all eight after five: iOS's picture froze.
static ON_LAYER: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

/// Whether the frame was still on the layer: each is given back once.
fn off_layer(all: &mut Vec<(u32, u32)>, frame: (u32, u32)) -> bool { all.iter().position(|f| *f == frame).map(|i| all.swap_remove(i)).is_some() }

extern "C" fn on_release(ctx: *mut c_void, fence: i32) {
    let (generation, seq) = *unsafe { Box::from_raw(ctx as *mut (u32, u32)) };
    let was = off_layer(&mut ON_LAYER.lock().unwrap(), (generation, seq));
    if was { released(generation, seq, fence); } else if fence >= 0 { unsafe { libc::close(fence) }; }
}

/// A frame the host asks the glass time of. Where it also asks how long the picture took to be
/// ready: when its transaction was made (`sent`, 0: not asked) and the fence of the GPU's work on
/// it (`drawn`, owned; -1: it was done).
struct Timed { generation: u32, seq: u32, sent: i64, drawn: i32 }

/// SurfaceFlinger took the frame (its latch), and the panel shows it once the present fence
/// signals: a thread waits for that, as other frames' callbacks stand behind this one.
extern "C" fn on_complete(ctx: *mut c_void, stats: *mut c_void) {
    static TX: std::sync::OnceLock<std::sync::mpsc::Sender<(Timed, i64, i32)>> = std::sync::OnceLock::new();
    let t = *unsafe { Box::from_raw(ctx as *mut Timed) };
    let Some(a) = api() else { return };
    let (latch, fence) = ((a.latch_time)(stats), (a.present_fence)(stats));
    if latch <= 0 { // a later frame replaced it first: it was never on the glass
        for f in [t.drawn, fence] { if f >= 0 { unsafe { libc::close(f) }; } }
        return;
    }
    let tx = TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || for (t, latch, fence) in rx { tell_glass(t, latch, fence); });
        tx
    });
    let _ = tx.send((t, latch, fence));
}

fn tell_glass(t: Timed, latch: i64, fence: i32) {
    let mut glass = 0;
    if fence >= 0 {
        let mut p = libc::pollfd { fd: fence, events: libc::POLLIN, revents: 0 };
        if unsafe { libc::poll(&mut p, 1, 100) } > 0 { glass = fence_time(fence); }
        unsafe { libc::close(fence) };
    }
    let mut ready = t.sent;
    if t.drawn >= 0 {
        let at = fence_time(t.drawn);
        ready = if at == 0 { 0 } else { ready.max(at) };
        unsafe { libc::close(t.drawn) };
    }
    let lead = if glass > latch && glass - latch <= 100_000_000 { glass - latch } else { 0 };
    let c = CLIENT.lock().unwrap();
    if c.generation != t.generation || c.fd < 0 { return; }
    if ready != 0 && glass > ready && glass - ready <= u32::MAX as i64 { packet(c.fd, [SLACK, t.seq, 0, 0, (glass - ready) as u32], -1); }
    packet(c.fd, [ON_GLASS, t.seq, glass as u32, (glass >> 32) as u32, lead as u32], -1);
}

/// When a fence signalled (CLOCK_MONOTONIC ns): 0 where it has not, or does not say.
fn fence_time(fd: i32) -> i64 {
    #[repr(C)]
    struct FileInfo { name: [u8; 32], status: i32, flags: u32, num: u32, pad: u32, fences: u64 }
    #[derive(Clone, Copy)]
    #[repr(C)]
    struct FenceInfo { names: [u8; 64], status: i32, flags: u32, time: u64 }
    const FILE_INFO: u32 = 0xC038_3E04; // SYNC_IOC_FILE_INFO
    let mut i: FileInfo = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(fd, FILE_INFO as _, &mut i) } != 0 || i.status != 1 || !(1..=8).contains(&i.num) { return 0; }
    let mut f: [FenceInfo; 8] = unsafe { std::mem::zeroed() };
    i.fences = f.as_mut_ptr() as u64;
    if unsafe { libc::ioctl(fd, FILE_INFO as _, &mut i) } != 0 { return 0; }
    f[..i.num.min(8) as usize].iter().map(|f| f.time as i64).max().unwrap_or(0)
}

/// A frame for the layer: its buffer and size, the fence of the GPU's work on it, its sequence and
/// flags, and the time (ns, 0: none) the screen is not to show it before.
struct Frame { buffer: *mut c_void, size: (i32, i32), fence: i32, seq: u32, flags: u32, not_before: i64 }

fn apply(s: &mut State, frame: Option<Frame>) {
    let Some(a) = api() else { return };
    if frame.as_ref().is_some_and(|f| s.on_screen != Some(f.size)) { s.on_screen = frame.as_ref().map(|f| f.size); }
    let look = (s.visible && s.on_screen.is_some() && crate::ios::has_picture(), s.on_screen);
    let Some(l) = s.layer.as_mut() else { return };
    let t = (a.tx_create)();
    if let Some(f) = frame {
        let generation = CLIENT.lock().unwrap().generation;
        if f.not_before != 0 { (a.present_at)(t, f.not_before); }
        if f.flags & GLASS_TIME != 0 {
            // setBuffer takes the fence: a descriptor of our own is read once the frame was shown.
            let drawn = if f.flags & MEASURE != 0 && f.fence >= 0 { unsafe { libc::fcntl(f.fence, libc::F_DUPFD_CLOEXEC, 0) } } else { -1 };
            let sent = if f.flags & MEASURE != 0 && (f.fence < 0 || drawn >= 0) { mono_ns() } else { 0 };
            (a.on_complete)(t, Box::into_raw(Box::new(Timed { generation, seq: f.seq, sent, drawn })) as *mut c_void, on_complete);
        }
        ON_LAYER.lock().unwrap().push((generation, f.seq));
        (a.buffer)(t, l.control, f.buffer, f.fence, Box::into_raw(Box::new((generation, f.seq))) as *mut c_void, on_release);
    }
    // The layer's look goes only where it changed. A transaction of nothing but one layer's buffer
    // is the kind SurfaceFlinger takes while the GPU still works on the picture; any other waits
    // for that, and so for a refresh more.
    if l.told != Some(look) {
        // Twice iOS's rate where phones have it: a late picture waits half as long.
        if l.told.is_none() { (a.rate)(t, l.control, (crate::ios::rate() * 2).min(120) as f32, 0, 1); }
        if let Some((w, h)) = look.1 {
            const OPAQUE: i8 = 2;
            const SRGB: i32 = 142_671_872;
            (a.transparency)(t, l.control, OPAQUE);
            (a.data_space)(t, l.control, SRGB);
            let (x, y, width, height) = crate::ios::ipad_viewport(l.w, l.h);
            (a.geometry)(t, l.control, &ARect { l: 0, t: 0, r: w, b: h }, &ARect { l: x, t: y, r: x + width, b: y + height }, 0);
        }
        (a.visibility)(t, l.control, look.0 as i8);
        l.told = Some(look);
    }
    (a.tx_apply)(t);
    (a.tx_delete)(t);
}

/// iOS's last picture that came (its sequence): a guess after an older one is not shown.
static NEWEST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Puts a picture of ahead.rs on the layer, unless one of iOS's came after `seq`; false: the fence and the buffer stay the caller's.
pub fn show_guess(buffer: *mut c_void, size: (i32, i32), fence: i32, seq: u32, place: usize) -> bool {
    let Some(a) = api() else { return false };
    let s = ST.lock().unwrap();
    let Some(l) = s.layer.as_ref().filter(|_| s.visible && s.on_screen == Some(size) && NEWEST.load(std::sync::atomic::Ordering::Relaxed) == seq) else { return false };
    let t = (a.tx_create)();
    (a.buffer)(t, l.control, buffer, fence, (place + 1) as *mut c_void, crate::ahead::back);
    (a.tx_apply)(t);
    (a.tx_delete)(t);
    true
}

/// Androi's own window, where iOS's picture is until iOS has one (null: it is gone).
pub fn set_window(window: *mut c_void, w: i32, h: i32) { put_on(0, window, w, h); }
/// iOS's own window (ios_window.rs).
pub fn own_window(window: *mut c_void, w: i32, h: i32) { put_on(1, window, w, h); }

/// The layer lies over iOS's window while iOS has one, else over Androi's.
fn put_on(which: usize, window: *mut c_void, w: i32, h: i32) {
    static WINDOWS: Mutex<([(usize, i32, i32); 2], (usize, i32, i32))> = Mutex::new(([(0, 0, 0); 2], (0, 0, 0)));
    let mut all = WINDOWS.lock().unwrap();
    all.0[which] = (window as usize, w, h);
    let of = all.0[crate::ios_window::own() as usize];
    // The same address again can be another window.
    if of != all.1 || of.0 == window as usize && of.0 != 0 { all.1 = of; attach(of.0 as *mut c_void, of.1, of.2); }
}

/// The window the layer lies over (null: it is gone), and its size in pixels.
fn attach(window: *mut c_void, w: i32, h: i32) {
    let Some(a) = api() else { return };
    let mut s = ST.lock().unwrap();
    if let Some(l) = s.layer.take() {
        (a.release)(l.control);
        (a.release)(l.parent);
        let left = std::mem::take(&mut *ON_LAYER.lock().unwrap());
        for (generation, seq) in left { released(generation, seq, -1); }
        crate::ahead::layer_gone();
    }
    s.on_screen = None;
    if !window.is_null() {
        let parent = (a.from_window)(window, c"Androi iOS host".as_ptr());
        let control = if parent.is_null() { std::ptr::null_mut() } else { (a.create)(parent, c"Androi iOS".as_ptr()) };
        if !control.is_null() { s.layer = Some(Layer { parent, control, w, h, told: None }); } else if !parent.is_null() { (a.release)(parent); }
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
pub fn linked() -> bool { let shown = ST.lock().unwrap().on_screen.is_some(); shown && CLIENT.lock().unwrap().fd >= 0 && crate::ios::has_picture() }

fn listen() {
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, -8); // this thread: a frame waits for it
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
        let s = ST.lock().unwrap();
        { let mut c = CLIENT.lock().unwrap(); c.fd = fd; c.generation += 1; }
        send_showing(&s);
    }
    log("the host is here");
    let ahead = crate::ios::setting("ahead", false);
    let mut timed = (0, 0i64); // the time sent ahead of the frame of a sequence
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
                crate::ios::FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if fds != (p[4] & ACQUIRE_FENCE != 0) as usize { close_fence(fence); break; }
                let mut s = ST.lock().unwrap();
                let b = s.buffers.iter().find(|b| b.0 == id).map(|b| (b.1, b.2, b.3));
                // A time long past or far off is no refresh's.
                let at = std::mem::take(&mut timed);
                let not_before = if at.0 == p[3] && (-1_000_000_000..=250_000_000).contains(&(at.1 - mono_ns())) { at.1 } else { 0 };
                match b {
                    Some((buffer, w, h)) if id != 0 && s.layer.is_some() => {
                        NEWEST.store(p[3], std::sync::atomic::Ordering::Relaxed);
                        if ahead && s.visible { crate::ahead::picture(buffer, (w, h), fence, p[3], not_before); }
                        apply(&mut s, Some(Frame { buffer, size: (w, h), fence, seq: p[3], flags: p[4], not_before }));
                    }
                    _ => {
                        // No layer (the app is in the background), or the host hides the layer.
                        let generation = CLIENT.lock().unwrap().generation;
                        if id == 0 { s.on_screen = None; apply(&mut s, None); }
                        drop(s);
                        released(generation, p[3], fence);
                    }
                }
            }
            FRAME_TIME => { close_fence(fence); timed = (p[1], ((p[3] as u64) << 32 | p[2] as u64) as i64); }
            _ => { close_fence(fence); break; }
        }
    }
    let mut s = ST.lock().unwrap();
    { let mut c = CLIENT.lock().unwrap(); c.fd = -1; c.generation += 1; }
    s.on_screen = None;
    apply(&mut s, None);
    for b in s.buffers.drain(..) { (a.hb_release)(b.1); }
    drop(s);
    unsafe { libc::close(fd) };
    log("the host is gone");
}
