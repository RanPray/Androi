//! Frame generation (Settings, off at first): between two of iOS's pictures the phone shows one that Adreno's driver guesses from
//! the last two (`GL_QCOM_frame_extrapolation`). One made ahead, not in between, which would hold every picture back by one. iOS's
//! own pictures never wait for a guess: it goes on the layer only if none of them came first. Needs a driver with that extension.

use std::ffi::{c_char, c_void, CStr};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;

type P = *mut c_void;
const NONE: i32 = 0x3038;
const FENCE: u32 = 0x3144; // EGL_SYNC_NATIVE_FENCE_ANDROID
const FENCE_FD: i32 = 0x3145;
const TEXTURE: u32 = 0x0DE1;
const RGBA8: u32 = 0x8058;
const READ: u32 = 0x8CA8;
const DRAW: u32 = 0x8CA9;

/// One of iOS's pictures: its buffer (a reference of its own), the fence of the GPU's work on it (owned, -1: done), and when it shows.
struct Picture { buffer: P, size: (i32, i32), fence: i32, seq: u32, at: i64 }
unsafe impl Send for Picture {}
impl Drop for Picture {
    fn drop(&mut self) {
        if self.fence >= 0 { unsafe { libc::close(self.fence) }; }
        if let Some(g) = unsafe { buffers() } { (g.release)(self.buffer); }
    }
}

struct Buffers { acquire: extern "C" fn(P), release: extern "C" fn(P), allocate: extern "C" fn(*const [u64; 5], *mut P) -> i32 }
unsafe fn buffers() -> Option<&'static Buffers> {
    static ALL: std::sync::OnceLock<Option<Buffers>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let h = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
        if h.is_null() { return None; }
        let f = |n: &CStr| { let p = libc::dlsym(h, n.as_ptr()); (!p.is_null()).then_some(p) };
        Some(Buffers {
            acquire: std::mem::transmute(f(c"AHardwareBuffer_acquire")?),
            release: std::mem::transmute(f(c"AHardwareBuffer_release")?),
            allocate: std::mem::transmute(f(c"AHardwareBuffer_allocate")?),
        })
    }).as_ref()
}

macro_rules! api { ($name:ident { $($f:ident = $sym:literal: fn($($a:ty),*) $(-> $r:ty)?;)* }) => {
    struct $name { $($f: extern "C" fn($($a),*) $(-> $r)?),* }
    impl $name { unsafe fn load(get: impl Fn(&CStr) -> P) -> Option<Self> {
        Some(Self { $($f: { let p = get($sym); if p.is_null() { return None; } std::mem::transmute(p) }),* })
    } }
} }
api!(Gl {
    get_display = c"eglGetDisplay": fn(P) -> P;
    initialize = c"eglInitialize": fn(P, *mut i32, *mut i32) -> u32;
    choose = c"eglChooseConfig": fn(P, *const i32, *mut P, i32, *mut i32) -> u32;
    context = c"eglCreateContext": fn(P, P, P, *const i32) -> P;
    pbuffer = c"eglCreatePbufferSurface": fn(P, P, *const i32) -> P;
    current = c"eglMakeCurrent": fn(P, P, P, P) -> u32;
    client_buffer = c"eglGetNativeClientBufferANDROID": fn(P) -> P;
    image = c"eglCreateImageKHR": fn(P, P, u32, P, *const i32) -> P;
    drop_image = c"eglDestroyImageKHR": fn(P, P) -> u32;
    sync = c"eglCreateSyncKHR": fn(P, u32, *const i32) -> P;
    drop_sync = c"eglDestroySyncKHR": fn(P, P) -> u32;
    wait_sync = c"eglWaitSyncKHR": fn(P, P, i32) -> i32;
    fence_of = c"eglDupNativeFenceFDANDROID": fn(P, P) -> i32;
    string = c"glGetString": fn(u32) -> *const c_char;
    error = c"glGetError": fn() -> u32;
    flush = c"glFlush": fn();
    textures = c"glGenTextures": fn(i32, *mut u32);
    drop_textures = c"glDeleteTextures": fn(i32, *const u32);
    bind = c"glBindTexture": fn(u32, u32);
    storage = c"glTexStorage2D": fn(u32, i32, u32, i32, i32);
    from_image = c"glEGLImageTargetTexture2DOES": fn(u32, P);
    framebuffers = c"glGenFramebuffers": fn(i32, *mut u32);
    bind_framebuffer = c"glBindFramebuffer": fn(u32, u32);
    attach = c"glFramebufferTexture2D": fn(u32, u32, u32, u32, i32);
    blit = c"glBlitFramebuffer": fn(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32);
    extrapolate = c"glExtrapolateTex2DQCOM": fn(u32, u32, u32, f32);
});

/// The guesses' buffers: None while SurfaceFlinger has one, else the fence it is free from (-1: now).
static FREE: Mutex<[Option<i32>; 3]> = Mutex::new([Some(-1); 3]);
fn free(i: usize, fence: i32) {
    if let Some(old) = FREE.lock().unwrap()[i].replace(fence).filter(|f| *f >= 0) { unsafe { libc::close(old) }; }
}
/// SurfaceFlinger says nothing of a picture whose layer is gone.
pub fn layer_gone() { for f in FREE.lock().unwrap().iter_mut() { f.get_or_insert(-1); } }
pub extern "C" fn back(ctx: P, fence: i32) { free(ctx as usize - 1, fence); }

/// The size of the pictures and what is made for it: iOS's last two, the guess, and the buffers that show it.
struct Sized { size: (i32, i32), textures: [u32; 3], out: [(P, u32); 3] }
struct Maker { gl: Gl, display: P, framebuffers: [u32; 2], sized: Option<Sized> }

impl Maker {
    unsafe fn new() -> Result<Maker, String> {
        let (egl, gles) = (libc::dlopen(c"libEGL.so".as_ptr(), libc::RTLD_NOW), libc::dlopen(c"libGLESv3.so".as_ptr(), libc::RTLD_NOW));
        if egl.is_null() || gles.is_null() { return Err("no OpenGL ES 3".into()); }
        let proc = libc::dlsym(egl, c"eglGetProcAddress".as_ptr());
        if proc.is_null() { return Err("no eglGetProcAddress".into()); }
        let proc: extern "C" fn(*const c_char) -> P = std::mem::transmute(proc);
        let gl = Gl::load(|n| {
            let p = libc::dlsym(egl, n.as_ptr());
            let p = if p.is_null() { libc::dlsym(gles, n.as_ptr()) } else { p };
            if p.is_null() { proc(n.as_ptr()) } else { p }
        }).ok_or("the driver lacks a function")?;
        let null = std::ptr::null_mut();
        let d = (gl.get_display)(null);
        let (mut v, mut config, mut n) = ([0; 2], null, 0);
        let (a, b) = v.split_at_mut(1);
        if (gl.initialize)(d, a.as_mut_ptr(), b.as_mut_ptr()) == 0
            || (gl.choose)(d, [0x3040, 0x40, 0x3033, 1, NONE].as_ptr(), &mut config, 1, &mut n) == 0 || n == 0 { return Err("no EGL".into()); }
        // OpenGL ES 3 of low priority: iOS's own drawing goes first.
        let context = (gl.context)(d, config, null, [0x3098, 3, 0x3100, 0x3103, NONE].as_ptr());
        let surface = (gl.pbuffer)(d, config, [0x3057, 1, 0x3056, 1, NONE].as_ptr());
        if context.is_null() || surface.is_null() || (gl.current)(d, surface, surface, context) == 0 { return Err("no context".into()); }
        let all = (gl.string)(0x1F03);
        // eglGetProcAddress may answer for a function the driver does not have.
        if all.is_null() || !CStr::from_ptr(all).to_string_lossy().contains("GL_QCOM_frame_extrapolation") { return Err("this GPU's driver cannot".into()); }
        let mut framebuffers = [0; 2];
        (gl.framebuffers)(2, framebuffers.as_mut_ptr());
        (gl.bind_framebuffer)(READ, framebuffers[0]);
        (gl.bind_framebuffer)(DRAW, framebuffers[1]);
        Ok(Maker { gl, display: d, framebuffers, sized: None })
    }

    /// A texture over a buffer; the texture keeps it.
    unsafe fn over(&self, buffer: P) -> Option<u32> {
        let image = (self.gl.image)(self.display, std::ptr::null_mut(), 0x3140, (self.gl.client_buffer)(buffer), [NONE].as_ptr());
        if image.is_null() { return None; }
        let mut t = 0;
        (self.gl.textures)(1, &mut t);
        (self.gl.bind)(TEXTURE, t);
        (self.gl.from_image)(TEXTURE, image);
        (self.gl.drop_image)(self.display, image);
        Some(t)
    }

    unsafe fn copy(&self, from: u32, to: u32, (w, h): (i32, i32)) {
        (self.gl.attach)(READ, 0x8CE0, TEXTURE, from, 0);
        (self.gl.attach)(DRAW, 0x8CE0, TEXTURE, to, 0);
        (self.gl.blit)(0, 0, w, h, 0, 0, w, h, 0x4000, 0x2600);
    }

    /// The GPU's next work waits for a fence, which this takes.
    unsafe fn wait(&self, fence: i32) {
        if fence < 0 { return; }
        let s = (self.gl.sync)(self.display, FENCE, [FENCE_FD, fence, NONE].as_ptr());
        if s.is_null() { libc::close(fence); return; }
        (self.gl.wait_sync)(self.display, s, 0);
        (self.gl.drop_sync)(self.display, s);
    }

    unsafe fn make(&mut self, size: (i32, i32)) -> Option<()> {
        if self.sized.as_ref().is_some_and(|s| s.size == size) { return Some(()); }
        let b = buffers()?;
        if let Some(old) = self.sized.take() {
            (self.gl.drop_textures)(3, old.textures.as_ptr());
            for (hb, t) in old.out { (self.gl.drop_textures)(1, &t); (b.release)(hb); }
        }
        layer_gone();
        let mut textures = [0; 3];
        (self.gl.textures)(3, textures.as_mut_ptr());
        for t in textures { (self.gl.bind)(TEXTURE, t); (self.gl.storage)(TEXTURE, 1, RGBA8, size.0, size.1); }
        let mut out = [(std::ptr::null_mut(), 0); 3];
        for o in &mut out {
            // AHardwareBuffer_Desc: one layer of R8G8B8A8 that the GPU reads and draws and the display's hardware shows.
            let desc = [(size.1 as u64) << 32 | size.0 as u64, 1 << 32 | 1, 0x100 | 0x200 | 0x800, 0, 0];
            if (b.allocate)(&desc, &mut o.0) != 0 { return None; }
            o.1 = self.over(o.0)?;
        }
        self.sized = Some(Sized { size, textures, out });
        Some(())
    }

    /// Keeps iOS's picture as the last one.
    unsafe fn keep(&mut self, p: &mut Picture) -> Option<()> {
        self.make(p.size)?;
        // shortcut: iOS may draw into this buffer again before the copy ran; it has eight, so that only spoils a guess, if ever.
        self.wait(std::mem::replace(&mut p.fence, -1));
        let from = self.over(p.buffer)?;
        let s = self.sized.as_mut()?;
        s.textures.swap(0, 1);
        let (to, size) = (s.textures[1], s.size);
        self.copy(from, to, size);
        (self.gl.drop_textures)(1, &from);
        Some(())
    }

    /// The picture half a step after the last: the place of its buffer, and the fence of the GPU's work on it.
    unsafe fn guess(&mut self) -> Option<(usize, i32)> {
        let s = self.sized.as_ref()?;
        let (i, fence) = FREE.lock().unwrap().iter_mut().enumerate().find_map(|(i, f)| Some((i, f.take()?)))?;
        self.wait(fence);
        (self.gl.extrapolate)(s.textures[0], s.textures[1], s.textures[2], 0.5);
        self.copy(s.textures[2], s.out[i].1, s.size);
        let done = (self.gl.sync)(self.display, FENCE, [NONE].as_ptr());
        (self.gl.flush)();
        let fence = if done.is_null() { -1 } else { (self.gl.fence_of)(self.display, done) };
        if !done.is_null() { (self.gl.drop_sync)(self.display, done); }
        let error = (self.gl.error)();
        if error != 0 || fence < 0 { free(i, fence); log::warn!("frame generation: error {error:#x}"); return None; }
        Some((i, fence))
    }
}

/// iOS's next picture, on its way to the layer. `at`: the time it is meant for, 0 for now.
pub fn picture(buffer: P, size: (i32, i32), fence: i32, seq: u32, at: i64) {
    static TX: Mutex<Option<Sender<Picture>>> = Mutex::new(None);
    let mut tx = TX.lock().unwrap();
    let Some(b) = (unsafe { buffers() }) else { return };
    let own = if fence >= 0 { unsafe { libc::fcntl(fence, libc::F_DUPFD_CLOEXEC, 0) } } else { -1 };
    if fence >= 0 && own < 0 { return; }
    (b.acquire)(buffer);
    let p = Picture { buffer, size, fence: own, seq, at: at.max(crate::display::mono_ns()) };
    let _ = tx.get_or_insert_with(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || run(rx));
        tx
    }).send(p); // the thread ended: this driver cannot
}

fn run(rx: Receiver<Picture>) {
    let mut m = match unsafe { Maker::new() } { Ok(m) => m, Err(e) => return log::warn!("frame generation: off: {e}") };
    log::info!("frame generation: on, framebuffers {:?}", m.framebuffers);
    let refresh = 1_000_000_000 / (crate::ios::rate() as i64 * 2).clamp(1, 120);
    let (mut last, mut waiting): (Option<(i64, (i32, i32))>, Option<Picture>) = (None, None);
    let (mut came, mut shown, mut since) = (0, 0, crate::display::mono_ns());
    loop {
        let Some(mut p) = waiting.take().or_else(|| rx.recv().ok()) else { return };
        came += 1;
        if unsafe { m.keep(&mut p) }.is_none() { return log::warn!("frame generation: off: a picture could not be read"); }
        let step = last.filter(|l| l.1 == p.size).and_then(|l| crate::ios::guess_after(p.at - l.0, refresh));
        last = Some((p.at, p.size));
        if let Some((i, fence)) = step.and_then(|_| unsafe { m.guess() }) {
            let wait = (p.at + step.unwrap() - crate::display::mono_ns()).max(0) as u64;
            match rx.recv_timeout(std::time::Duration::from_nanos(wait)) {
                Err(RecvTimeoutError::Timeout) if crate::display::show_guess(m.sized.as_ref().unwrap().out[i].0, p.size, fence, p.seq, i) => shown += 1,
                next => { free(i, fence); waiting = next.ok(); }
            }
        }
        let now = crate::display::mono_ns();
        if now - since >= 10_000_000_000 {
            log::info!("frame generation: {shown} guessed and {came} of iOS in {} s", (now - since) / 1_000_000_000);
            (came, shown, since) = (0, 0, now);
        }
    }
}
