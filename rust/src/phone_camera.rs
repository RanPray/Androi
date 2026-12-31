//! The phone's lenses (the NDK's camera2 and image reader) for iOS's capture plug-in. The plug-in's
//! side of the socket is in androcam/AndroiCamera.m: a byte for the lens comes first (0 back, 1
//! front, 5 ultra wide); then go out four u32, the sizes of a preview and of a still picture, and pictures (a byte:
//! 0 preview, 1 still; the i64 time in ns; NV12). Every later byte that comes is the shutter.
//! First byte 2: the LED, on while the connection lasts; every later byte is its level.
//! After iDroid's CameraLink.java (GPL-3.0).

use super::{best_size, four_by_three, nv12, Lens, Plane};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering::Relaxed};
use std::time::Duration;

type P = *mut c_void;

#[repr(C)]
struct IdList { count: c_int, ids: *const *const c_char }
#[repr(C)]
struct Entry { tag: u32, kind: u8, count: u32, data: *const c_void }
/// ACameraDevice_StateCallbacks and ACameraCaptureSession_stateCallbacks.
#[repr(C)]
struct DeviceCalls { context: P, disconnected: extern "C" fn(P, P), error: extern "C" fn(P, P, c_int) }
#[repr(C)]
struct SessionCalls { context: P, closed: Option<extern "C" fn(P, P)>, ready: Option<extern "C" fn(P, P)>, active: Option<extern "C" fn(P, P)> }

#[link(name = "camera2ndk")]
unsafe extern "C" {
    fn ACameraManager_create() -> P;
    fn ACameraManager_delete(m: P);
    fn ACameraManager_getCameraIdList(m: P, out: *mut *mut IdList) -> c_int;
    fn ACameraManager_deleteCameraIdList(l: *mut IdList);
    fn ACameraManager_getCameraCharacteristics(m: P, id: *const c_char, out: *mut P) -> c_int;
    fn ACameraManager_openCamera(m: P, id: *const c_char, calls: *mut DeviceCalls, out: *mut P) -> c_int;
    fn ACameraMetadata_getConstEntry(m: P, tag: u32, out: *mut Entry) -> c_int;
    fn ACameraMetadata_free(m: P);
    fn ACameraDevice_close(d: P) -> c_int;
    fn ACameraDevice_createCaptureRequest(d: P, template: c_int, out: *mut P) -> c_int;
    fn ACameraDevice_createCaptureSession(d: P, outputs: P, calls: *const SessionCalls, out: *mut P) -> c_int;
    fn ACaptureSessionOutputContainer_create(out: *mut P) -> c_int;
    fn ACaptureSessionOutputContainer_free(c: P);
    fn ACaptureSessionOutputContainer_add(c: P, o: P) -> c_int;
    fn ACaptureSessionOutput_create(window: P, out: *mut P) -> c_int;
    fn ACaptureSessionOutput_free(o: P);
    fn ACameraOutputTarget_create(window: P, out: *mut P) -> c_int;
    fn ACameraOutputTarget_free(t: P);
    fn ACaptureRequest_addTarget(r: P, t: P) -> c_int;
    fn ACaptureRequest_setEntry_u8(r: P, tag: u32, count: u32, data: *const u8) -> c_int;
    fn ACaptureRequest_setEntry_float(r: P, tag: u32, count: u32, data: *const f32) -> c_int;
    fn ACaptureRequest_free(r: P);
    fn ACameraCaptureSession_setRepeatingRequest(s: P, calls: P, n: c_int, requests: *mut P, sequence: *mut c_int) -> c_int;
    fn ACameraCaptureSession_capture(s: P, calls: P, n: c_int, requests: *mut P, sequence: *mut c_int) -> c_int;
    fn ACameraCaptureSession_close(s: P);
}
#[link(name = "mediandk")]
unsafe extern "C" {
    fn AImageReader_new(w: i32, h: i32, format: i32, images: i32, out: *mut P) -> c_int;
    fn AImageReader_delete(r: P);
    fn AImageReader_getWindow(r: P, out: *mut P) -> c_int;
    fn AImageReader_acquireLatestImage(r: P, out: *mut P) -> c_int;
    fn AImage_delete(i: P);
    fn AImage_getTimestamp(i: P, out: *mut i64) -> c_int;
    fn AImage_getPlanePixelStride(i: P, plane: c_int, out: *mut i32) -> c_int;
    fn AImage_getPlaneRowStride(i: P, plane: c_int, out: *mut i32) -> c_int;
    fn AImage_getPlaneData(i: P, plane: c_int, out: *mut *mut u8, len: *mut c_int) -> c_int;
}

// NdkCameraMetadataTags.h: a section's number << 16, and the place in it.
const FLASH_MODE: u32 = 4 << 16 | 2;
const HAS_FLASH: u32 = 5 << 16;
const FACING: u32 = 8 << 16 | 5;
const APERTURES: u32 = 9 << 16;
const FOCAL_LENGTHS: u32 = 9 << 16 | 2;
const AF_MODES: u32 = 1 << 16 | 23;
const ZOOM_RANGE: u32 = 1 << 16 | 46;
const ZOOM: u32 = 1 << 16 | 47;
const CAPABILITIES: u32 = 12 << 16 | 12;
const STREAMS: u32 = 13 << 16 | 10;
const ORIENTATION: u32 = 14 << 16 | 14;
const PHYSICAL_SIZE: u32 = 15 << 16 | 5;
const PIXELS: u32 = 15 << 16 | 6;
const YUV: i32 = 0x23;

fn log(s: &str) { log::info!("camera: {s}"); }

/// A lens as Android describes it. `view`: its focal length for each millimetre of its sensor's width, less for a wider picture.
/// `zoom`: how far out the camera goes, and in the ultra wide lens's own Source what is asked of it.
#[derive(Clone)]
struct Source { id: CString, front: bool, view: Option<f32>, zoom: Option<f32>, turns: u32, preview: (u32, u32), still: (u32, u32), lens: Lens }

struct Manager(P);
impl Drop for Manager { fn drop(&mut self) { unsafe { ACameraManager_delete(self.0) } } }

impl Manager {
    /// The first lens on each side, the one the phone's own camera app starts with, and the ultra wide one.
    fn sources(&self) -> Vec<Source> {
        let mut list = null_mut();
        if unsafe { ACameraManager_getCameraIdList(self.0, &mut list) } != 0 || list.is_null() { return vec![]; }
        let ids: Vec<CString> = unsafe { (0..(*list).count.max(0) as usize).map(|i| CStr::from_ptr(*(*list).ids.add(i)).to_owned()).collect() };
        unsafe { ACameraManager_deleteCameraIdList(list) };
        let all: Vec<Source> = ids.into_iter().filter_map(|id| self.source(id)).collect();
        let first = |front| all.iter().find(|s| s.front == front).cloned();
        let back = first(false);
        let wide = back.as_ref().and_then(|b| ultra_wide(b, &all));
        // Only the ultra wide lens's own Source keeps a zoom.
        [back, first(true)].into_iter().flatten().map(|s| Source { zoom: None, ..s }).chain(wide).collect()
    }

    fn source(&self, id: CString) -> Option<Source> {
        let mut m = null_mut();
        if unsafe { ACameraManager_getCameraCharacteristics(self.0, id.as_ptr(), &mut m) } != 0 { return None; }
        let made = (|| {
            let front = match entry::<u8>(m, FACING).first()? { 0 => true, 1 => false, _ => return None };
            let sizes: Vec<(u32, u32)> = entry::<i32>(m, STREAMS).chunks_exact(4).filter(|c| c[0] == YUV && c[3] == 0).map(|c| (c[1] as u32, c[2] as u32)).collect();
            let preview = best_size(&sizes, 1920, 1080)?;
            // A second stream of whole pictures costs hundreds of megabytes: only with more than 8 GB,
            // and only where the lens keeps its rate with it (BURST_CAPTURE).
            let large = crate::device::ram_gib() > 9.0 && entry::<u8>(m, CAPABILITIES).contains(&6);
            let still = if large { best_size(&sizes, 4096, 3072).unwrap_or(preview) } else { preview };
            let orientation = entry::<i32>(m, ORIENTATION).first().copied().unwrap_or(90);
            // An iPhone's sensors stand as those of a phone whose back lens says 90.
            let turns = (orientation as u32 + 270) % 360 / 90;
            let (physical, pixels) = (entry::<f32>(m, PHYSICAL_SIZE), entry::<i32>(m, PIXELS));
            let (width, height) = four_by_three(still.0, still.1);
            let focal = entry::<f32>(m, FOCAL_LENGTHS).first().copied();
            let view = focal.map(|f| f / physical[0]).filter(|v| v.is_finite() && *v > 0.0);
            let zoom = entry::<f32>(m, ZOOM_RANGE).first().copied();
            let lens = Lens {
                front, wide: false, width, height,
                pixel: Some(1000.0 * physical.first()? / *pixels.first()? as f32).filter(|p| p.is_finite() && *p > 0.0),
                focal,
                aperture: entry::<f32>(m, APERTURES).first().copied(),
                autofocus: entry::<u8>(m, AF_MODES).iter().any(|&a| a != 0),
                flash: !front && entry::<u8>(m, HAS_FLASH).first() == Some(&1),
            };
            Some(Source { id, front, view, zoom, turns, preview, still, lens })
        })();
        unsafe { ACameraMetadata_free(m) };
        made
    }
}

/// iOS's 0.5x: the back camera itself where Android lets it zoom out (to 0.5, 0.6 or what the phone has), else another back lens that
/// sees much more. A macro lens sees about as much as the first one.
/// shortcut: a lens that Android neither zooms out to nor lists is not found; physical streams of the first camera if a phone needs them.
fn ultra_wide(back: &Source, all: &[Source]) -> Option<Source> {
    let mut s = match back.zoom.filter(|&z| z > 0.0 && z < 0.95) {
        Some(z) => { let mut s = back.clone(); s.lens.focal = s.lens.focal.map(|f| f * z); s.lens.aperture = None; s }
        None => {
            let most = back.view? * 0.75;
            let s = all.iter().filter(|s| !s.front && s.view.is_some_and(|v| v < most)).min_by(|a, b| a.view.partial_cmp(&b.view).unwrap())?;
            Source { zoom: None, ..s.clone() }
        }
    };
    s.lens.wide = true;
    Some(s)
}

/// A characteristic's values, copied out; empty when the lens has none.
fn entry<T: Copy>(m: P, tag: u32) -> Vec<T> {
    let mut e = Entry { tag: 0, kind: 0, count: 0, data: std::ptr::null() };
    if unsafe { ACameraMetadata_getConstEntry(m, tag, &mut e) } != 0 || e.data.is_null() { return vec![]; }
    unsafe { std::slice::from_raw_parts(e.data as *const T, e.count as usize) }.to_vec()
}

fn manager() -> Option<Manager> { let m = unsafe { ACameraManager_create() }; (!m.is_null()).then_some(Manager(m)) }

pub fn lenses() -> Vec<Lens> {
    let s = manager().map(|m| m.sources()).unwrap_or_default();
    for s in &s { log(&format!("{:?}: preview {:?}, still {:?}, {} quarter turns, zoom {:?}, {:?}", s.id, s.preview, s.still, s.turns, s.zoom, s.lens)); }
    s.into_iter().map(|s| s.lens).collect()
}

/// Answers androk at `path` for as long as the app runs.
pub fn serve(path: &std::path::Path) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = std::fs::remove_file(path);
        match UnixListener::bind(path) {
            Ok(l) => { std::thread::spawn(move || for s in l.incoming().flatten() { std::thread::spawn(move || { run(s); log("closed by iOS"); }); }); }
            Err(e) => log(&format!("no socket: {e}")),
        }
    });
}

/// What iOS wants of a running lens.
enum Asked { Nothing, Shutter, Close }

fn asked(s: &UnixStream) -> Asked {
    let mut b = [0u8; 16];
    match unsafe { libc::recv(s.as_raw_fd(), b.as_mut_ptr() as _, b.len(), libc::MSG_DONTWAIT) } {
        0 => Asked::Close,
        n if n > 0 => Asked::Shutter,
        _ if std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock => Asked::Nothing,
        _ => Asked::Close,
    }
}

/// The LED's level as iOS wants it, 0 to 255, and whether the lens beside it is open: the LED then listens to that
/// lens's requests alone (Open::light), at any other time to CameraManager's torch.
static LED: AtomicU8 = AtomicU8::new(0);
/// How many of them: iOS may open one lens before it closed the other.
static IN_SESSION: AtomicU32 = AtomicU32::new(0);

fn torch(mut s: UnixStream, src: &Source) {
    let light = |level| {
        LED.store(level, Relaxed);
        if IN_SESSION.load(Relaxed) == 0 { crate::android::torch(&src.id.to_string_lossy(), level); }
        log(&format!("torch at {level} of 255"));
    };
    let mut level = [0u8];
    while s.read_exact(&mut level).is_ok() { light(level[0]); }
    light(0);
}

/// One lens for one connection: None once iOS closed it. Android may take the camera away (another
/// app, the background); it is opened again when it can be.
fn run(mut s: UnixStream) -> Option<()> {
    let mut device = [0u8];
    s.read_exact(&mut device).ok()?;
    if device[0] == 3 { crate::encoder::run(s); return None; }
    if device[0] == 4 { crate::decoder::run(s); return None; }
    let m = manager()?;
    let mut src = m.sources().into_iter().find(|s| match device[0] { 2 => s.lens.flash && !s.lens.wide, d => s.front == (d == 1) && s.lens.wide == (d == 5) })?;
    if device[0] == 2 { torch(s, &src); return None; }
    let (mut asked_user, mut told) = (false, false);
    loop {
        if !crate::android::camera_allowed(!asked_user) {
            asked_user = true;
        } else if crate::ios::IN_FRONT.load(Relaxed) {
            let mut open = Open::new(&m, &src);
            if open.is_none() && !told && src.still != src.preview {
                // Not every lens fills both streams at once.
                src.still = src.preview;
                open = Open::new(&m, &src);
            }
            if let Some(o) = open {
                let turned = |(w, h): (u32, u32)| if src.turns % 2 == 1 { [h, w] } else { [w, h] };
                let sizes: Vec<u8> = [turned(src.preview), turned(src.still)].concat().iter().flat_map(|v| v.to_le_bytes()).collect();
                if !std::mem::replace(&mut told, true) { s.write_all(&sizes).ok()?; }
                o.frames(&mut s, &src)?;
            }
        }
        // The user's answer, or the camera's return.
        for _ in 0..5 {
            if matches!(asked(&s), Asked::Close) { return None; }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// A picture stream of the open camera. Freed after the session that fills it.
struct Stream { reader: P, output: P, target: P, request: P }

impl Stream {
    fn new(device: P, (w, h): (u32, u32), template: c_int) -> Option<Stream> {
        let mut s = Stream { reader: null_mut(), output: null_mut(), target: null_mut(), request: null_mut() };
        let mut window = null_mut();
        // `s` frees what was made before a step that fails.
        let ok = unsafe {
            AImageReader_new(w as i32, h as i32, YUV, 3, &mut s.reader) == 0 && AImageReader_getWindow(s.reader, &mut window) == 0
                && ACaptureSessionOutput_create(window, &mut s.output) == 0 && ACameraOutputTarget_create(window, &mut s.target) == 0
                && ACameraDevice_createCaptureRequest(device, template, &mut s.request) == 0 && ACaptureRequest_addTarget(s.request, s.target) == 0
        };
        ok.then_some(s)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            if !self.request.is_null() { ACaptureRequest_free(self.request); }
            if !self.target.is_null() { ACameraOutputTarget_free(self.target); }
            if !self.output.is_null() { ACaptureSessionOutput_free(self.output); }
            if !self.reader.is_null() { AImageReader_delete(self.reader); }
        }
    }
}

/// An open camera with its session. `gone`: Android took it away (leaked: its threads may still say so later).
struct Open { device: P, session: P, outputs: P, preview: Option<Stream>, still: Option<Stream>, gone: &'static AtomicBool, led: Option<CString> }

extern "C" fn disconnected(c: P, _: P) { unsafe { &*(c as *const AtomicBool) }.store(true, Relaxed); }
extern "C" fn error(c: P, d: P, code: c_int) { log(&format!("Android's error {code}")); disconnected(c, d); }

impl Open {
    fn new(m: &Manager, src: &Source) -> Option<Open> {
        let gone: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let context = gone as *const AtomicBool as P;
        let led = src.lens.flash.then(|| src.id.clone());
        if led.is_some() { IN_SESSION.fetch_add(1, Relaxed); }
        let mut o = Open { device: null_mut(), session: null_mut(), outputs: null_mut(), preview: None, still: None, gone, led };
        // The NDK keeps the pointer to these for the device's life.
        let calls = Box::leak(Box::new(DeviceCalls { context, disconnected, error }));
        let r = unsafe { ACameraManager_openCamera(m.0, src.id.as_ptr(), calls, &mut o.device) };
        if r != 0 || o.device.is_null() { log(&format!("{:?} does not open: {r}", src.id)); return None; }
        o.preview = Some(Stream::new(o.device, src.preview, 1)?);
        if src.still != src.preview { o.still = Some(Stream::new(o.device, src.still, 2)?); }
        if let Some(z) = src.zoom {
            for s in o.preview.iter().chain(&o.still) { let r = unsafe { ACaptureRequest_setEntry_float(s.request, ZOOM, 1, &z) }; if r != 0 { log(&format!("no zoom to {z}: {r}")); } }
        }
        let calls = SessionCalls { context: null_mut(), closed: None, ready: None, active: None };
        let r = unsafe {
            let mut r = ACaptureSessionOutputContainer_create(&mut o.outputs);
            for s in o.preview.iter().chain(&o.still) { r |= ACaptureSessionOutputContainer_add(o.outputs, s.output); }
            if r == 0 { r = ACameraDevice_createCaptureSession(o.device, o.outputs, &calls, &mut o.session); }
            if r == 0 { r = ACameraCaptureSession_setRepeatingRequest(o.session, null_mut(), 1, &mut o.preview.as_mut()?.request, null_mut()); }
            r
        };
        log(&format!("{:?} opens: {r}", src.id));
        (r == 0).then_some(o)
    }

    /// Has the LED on or off from the next picture on.
    fn light(&mut self, on: bool) {
        for s in self.preview.iter_mut().chain(&mut self.still) { unsafe { ACaptureRequest_setEntry_u8(s.request, FLASH_MODE, 1, &(2 * on as u8)); } }
        let Some(p) = &mut self.preview else { return };
        let r = unsafe { ACameraCaptureSession_setRepeatingRequest(self.session, null_mut(), 1, &mut p.request, null_mut()) };
        log(&format!("LED with the camera: {on}, {r}"));
    }

    /// Sends pictures until Android takes the camera (Some) or iOS closes it (None).
    fn frames(mut self, s: &mut UnixStream, src: &Source) -> Option<()> {
        let mut buf = Vec::new();
        let (mut shutter, mut lit) = (false, false);
        while !self.gone.load(Relaxed) && crate::ios::IN_FRONT.load(Relaxed) {
            match asked(s) {
                Asked::Close => return None,
                Asked::Shutter => match &mut self.still {
                    Some(still) => { let r = unsafe { ACameraCaptureSession_capture(self.session, null_mut(), 1, &mut still.request, null_mut()) }; log(&format!("shutter: {r}")); }
                    None => shutter = true, // the next preview is the photo
                },
                Asked::Nothing => {}
            }
            let on = self.led.is_some() && LED.load(Relaxed) != 0;
            if on != std::mem::replace(&mut lit, on) { self.light(on); }
            let mut sent = false;
            for (stream, size, tag) in [(&self.preview, src.preview, 0u8), (&self.still, src.still, 1)] {
                let Some(image) = stream.as_ref().and_then(|s| Image::next(s.reader)) else { continue };
                let photo = tag == 1 || std::mem::take(&mut shutter);
                sent = true;
                let Some(time) = image.nv12(size, src.turns, &mut buf) else { continue };
                drop(image);
                let mut head = [photo as u8; 9];
                head[1..].copy_from_slice(&time.to_le_bytes());
                s.write_all(&head).and_then(|_| s.write_all(&buf)).ok()?;
            }
            if !sent { std::thread::sleep(Duration::from_millis(4)); }
        }
        log("taken away by Android");
        Some(())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            if !self.session.is_null() { ACameraCaptureSession_close(self.session); }
            if !self.device.is_null() { ACameraDevice_close(self.device); }
            if !self.outputs.is_null() { ACaptureSessionOutputContainer_free(self.outputs); }
        }
        if let Some(id) = &self.led {
            let last = IN_SESSION.fetch_sub(1, Relaxed) == 1;
            let level = LED.load(Relaxed);
            if last && level != 0 { crate::android::torch(&id.to_string_lossy(), level); }
        }
    }
}

struct Image(P);
impl Drop for Image { fn drop(&mut self) { unsafe { AImage_delete(self.0) } } }

impl Image {
    /// The newest picture; older ones go back to the camera.
    fn next(reader: P) -> Option<Image> {
        let mut i = null_mut();
        (unsafe { AImageReader_acquireLatestImage(reader, &mut i) } == 0 && !i.is_null()).then_some(Image(i))
    }

    /// Its time in ns; the picture goes to `out`.
    fn nv12(&self, (w, h): (u32, u32), turns: u32, out: &mut Vec<u8>) -> Option<i64> {
        let plane = |n: c_int| unsafe {
            let (mut p, mut len, mut row, mut pixel) = (null_mut(), 0, 0, 0);
            let ok = AImage_getPlaneData(self.0, n, &mut p, &mut len) == 0 && AImage_getPlaneRowStride(self.0, n, &mut row) == 0
                && AImage_getPlanePixelStride(self.0, n, &mut pixel) == 0 && !p.is_null() && row > 0 && pixel > 0;
            ok.then(|| Plane { bytes: std::slice::from_raw_parts(p, len as usize), row: row as usize, pixel: pixel as usize })
        };
        let mut time = 0;
        if !nv12(w as usize, h as usize, &[plane(0)?, plane(1)?, plane(2)?], turns, out) || unsafe { AImage_getTimestamp(self.0, &mut time) } != 0 { return None; }
        Some(time)
    }
}
