//! iOS's own window (IosActivity): its surface, touches and keys. Androi's window has the boot screen and hands over at iOS's
//! first picture; from then on each is a task of its own in Android's Recents.
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

#[repr(C)]
struct Pixels { w: i32, h: i32, stride: i32, format: i32, bits: *mut c_void, _reserved: [u32; 6] }
#[link(name = "android")]
extern "C" {
    fn ANativeWindow_fromSurface(env: *mut c_void, surface: *mut c_void) -> *mut c_void;
    fn ANativeWindow_release(w: *mut c_void);
    fn ANativeWindow_setBuffersGeometry(w: *mut c_void, width: i32, height: i32, format: i32) -> i32;
    fn ANativeWindow_lock(w: *mut c_void, out: *mut Pixels, dirty: *mut c_void) -> i32;
    fn ANativeWindow_unlockAndPost(w: *mut c_void) -> i32;
}

/// iOS has (or is getting) its own window: the app's own is not iOS's then.
static OWN: AtomicBool = AtomicBool::new(false);
pub fn own() -> bool { OWN.load(Relaxed) }
/// iOS's window came to the front since it was opened: Androi's own can leave the boot screen.
static SHOWN: AtomicBool = AtomicBool::new(false);
pub fn shown() -> bool { own() && SHOWN.load(Relaxed) }
/// iOS ended by itself while it had its window: the boot screen says why.
static ENDED: AtomicBool = AtomicBool::new(false);
pub fn take_ended() -> bool { ENDED.swap(false, Relaxed) }

/// The window's height over the picture's (ios::home_gap), as an f32's bits.
static STRETCH: AtomicU32 = AtomicU32::new(0x3F80_0000);
static WINDOW_SIZE: std::sync::Mutex<(i32, i32, i32)> = std::sync::Mutex::new((0, 0, 0));

/// iOS's window opens or comes to the front.
pub fn open(keep_nav: bool) {
    if !OWN.swap(true, Relaxed) { SHOWN.store(false, Relaxed); }
    crate::android::open_ios(keep_nav);
}
/// iOS ended: by itself (`show`: Androi says why) or because the user stopped it.
pub fn close(show: bool) {
    if !OWN.swap(false, Relaxed) { return; }
    crate::ios::IN_FRONT.store(false, Relaxed);
    ENDED.store(show, Relaxed);
    crate::android::front(Some(false));
    crate::android::close_ios(show);
    crate::display::own_window(std::ptr::null_mut(), 0, 0);
}

#[no_mangle]
extern "system" fn Java_com_androi_IosActivity_window(env: *mut c_void, _: *mut c_void, surface: *mut c_void, w: i32, h: i32) {
    if surface.is_null() { return crate::display::own_window(std::ptr::null_mut(), 0, 0); }
    unsafe {
        let win = ANativeWindow_fromSurface(env, surface);
        if win.is_null() { return; }
        // A window without a picture of its own shows none of its layers: black, under iOS's.
        ANativeWindow_setBuffersGeometry(win, 0, 0, 1); // RGBA_8888: four bytes each, as cleared here
        let mut p: Pixels = std::mem::zeroed();
        if ANativeWindow_lock(win, &mut p, std::ptr::null_mut()) == 0 {
            std::ptr::write_bytes(p.bits as *mut u8, 0, p.stride as usize * p.h as usize * 4);
            ANativeWindow_unlockAndPost(win);
        }
        let (h, gap) = (h.max(1), crate::ios::home_gap(h.max(0) as u32) as i32);
        *WINDOW_SIZE.lock().unwrap() = (w, h, gap);
        STRETCH.store((h as f32 / (h - gap) as f32).to_bits(), Relaxed);
        crate::display::own_window(win, w, h - gap);
        ANativeWindow_release(win); // the layer keeps what it needs
    }
}
#[no_mangle]
extern "system" fn Java_com_androi_IosActivity_touch(_: *mut c_void, _: *mut c_void, finger: i32, phase: i32, x: f32, y: f32) {
    if crate::firmware::current().ipad() || crate::firmware::current().duo() {
        let (w, h, gap) = *WINDOW_SIZE.lock().unwrap();
        crate::ios::ipad_touch(finger as u64, phase as u8, x, y, w, h, gap);
        return;
    }
    // Under a raised picture it is iOS's bottom edge.
    crate::ios::touch(finger as u64, phase as u8, x, (y * f32::from_bits(STRETCH.load(Relaxed))).min(1.0));
}
#[no_mangle]
extern "system" fn Java_com_androi_IosActivity_rotates(_: *mut c_void, _: *mut c_void) -> u8 {
    crate::firmware::current().duo() as u8
}
#[no_mangle]
extern "system" fn Java_com_androi_IosActivity_front(_: *mut c_void, _: *mut c_void, on: u8) {
    if !own() { return; }
    if on != 0 { crate::ios::IN_FRONT.store(true, Relaxed); }
    crate::ios::follow_screen();
    // Behind the phone's dark screen it is still in front: iOS wakes with the phone.
    if on == 0 && !crate::android::screen_off() { crate::ios::IN_FRONT.store(false, Relaxed); }
    if on != 0 { SHOWN.store(true, Relaxed); crate::android::front_anew(); crate::ios::show_brightness(); }
}
#[no_mangle]
extern "system" fn Java_com_androi_IosActivity_volume(_: *mut c_void, _: *mut c_void, up: u8, down: u8) -> u8 { crate::ios::volume_key(up != 0, down != 0) as u8 }
#[no_mangle]
extern "system" fn Java_com_androi_IosActivity_home(_: *mut c_void, _: *mut c_void) { if crate::ios::setting("back_home", true) { crate::ios::home(); } }
#[no_mangle]
extern "system" fn Java_com_androi_IosActivity_closed(_: *mut c_void, _: *mut c_void) {
    log::info!("iOS's window was closed");
    std::thread::spawn(crate::ios::stop);
}
