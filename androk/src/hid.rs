//! Touch, the buttons and the phone's motion. The screen's IOHIDEventService: backboardd's HID event system opens its user client,
//! maps the event queue (an IODataQueue) and gives a port that gets a message when the queue
//! goes from empty to not. The app sends each touch over the panel socket. After iDroid's
//! kernel/iokit.cpp (GPL-3.0): the queue layout, and one hand event with a finger event per contact.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::{AcqRel, Acquire, Relaxed, Release, SeqCst}};
use std::sync::Mutex;

const BYTES: usize = 0x10000;
/// The entries' room in an IODataQueueMemory of so many bytes: u32 queueSize, u32 head, u32 tail,
/// entries; then an IODataQueueAppendix.
pub const fn queue_size(bytes: usize) -> u32 { (bytes - 12 - 28) as u32 }

/// Memory for an IODataQueue of so many bytes, empty.
pub fn map_queue(bytes: usize) -> Option<usize> {
    let at = unsafe { libc::mmap(std::ptr::null_mut(), bytes, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) };
    if at == libc::MAP_FAILED { return None; }
    unsafe { *(at as *mut u32) = queue_size(bytes) };
    Some(at as usize)
}

/// A service with a client in this process: its registry node, queue and notify port (global id).
struct Svc { node: usize, queue: usize, port: u32, time: u64 }
static SVC: Mutex<Vec<Svc>> = Mutex::new(Vec::new());
#[derive(Clone, Copy, Default)]
struct Finger { down: bool, edge: bool, x: f32, y: f32 }
static FINGERS: Mutex<[Finger; 5]> = Mutex::new([Finger { down: false, edge: false, x: 0.0, y: 0.0 }; 5]);
/// 2 mm of the XR's panel (326 ppi, 828 x 1792) as parts of its width and height: a finger that lands
/// there came in over the edge. The sensor says so in each report of that finger, and UIKit takes only
/// such a finger for an edge swipe (unlock, Home, Control Center, back).
const RIM: [f32; 2] = [2.0 / 25.4 * 326.0 / 828.0, 2.0 / 25.4 * 326.0 / 1792.0];

fn svc<'a>(v: &'a mut Vec<Svc>, node: usize) -> &'a mut Svc {
    if let Some(i) = v.iter().position(|s| s.node == node) { return &mut v[i]; }
    v.push(Svc { node, queue: 0, port: 0, time: 0 });
    v.last_mut().unwrap()
}

/// io_connect_map_memory_into_task: the queue, mapped once per process.
pub fn queue(node: usize) -> Option<(u64, u64)> {
    let mut v = SVC.lock().unwrap();
    let s = svc(&mut v, node);
    if s.queue == 0 { s.queue = map_queue(BYTES)?; }
    Some((s.queue as u64, BYTES as u64))
}

/// io_connect_set_notification_port.
pub fn set_port(node: usize, port: u32) { svc(&mut SVC.lock().unwrap(), node).port = port; }

/// IOSharedDataQueue::enqueue on the queue at `queue` with room for `room` bytes of entries. True
/// where its reader is to be told: only when the queue goes from empty to not.
pub fn put(queue: usize, room: u32, data: &[u8]) -> bool {
    use std::sync::atomic::{AtomicU32, Ordering::*};
    let q = unsafe { std::slice::from_raw_parts(queue as *const AtomicU32, 3) };
    let (head, tail) = (q[1].load(Acquire), q[2].load(Acquire));
    let e = (queue + 12) as *mut u8;
    let (size, entry) = (data.len() as u32, data.len() as u32 + 4);
    let write = |at: u32| unsafe {
        std::ptr::copy_nonoverlapping(size.to_le_bytes().as_ptr(), e.add(at as usize), 4);
        std::ptr::copy_nonoverlapping(data.as_ptr(), e.add(at as usize + 4), data.len());
    };
    let new_tail = if tail >= head {
        if tail + entry <= room { write(tail); tail + entry }
        else if head > entry {
            // Wraps: the size at the old tail tells the reader so.
            if room - tail >= 4 { unsafe { std::ptr::copy_nonoverlapping(size.to_le_bytes().as_ptr(), e.add(tail as usize), 4) } }
            write(0); entry
        } else { return false } // full: the event is lost
    } else if head - tail > entry { write(tail); tail + entry } else { return false };
    q[2].store(new_tail, Release);
    // As XNU: either the reader's next look sees this entry, or this one sees that it emptied the queue.
    std::sync::atomic::fence(SeqCst);
    tail == q[1].load(Acquire)
}

/// An event on the service's queue; nothing before the client gave its port. The port to tell (0:
/// none), once SVC is let go: telling takes the kernel lock, which set_port's caller holds.
fn enqueue(s: &Svc, data: &[u8]) -> u32 {
    if s.queue != 0 && s.port != 0 && put(s.queue, queue_size(BYTES), data) { s.port } else { 0 }
}
fn tell(port: u32) { if port != 0 { crate::ipc::kernel_notify(port); } }

#[cfg(target_arch = "aarch64")]
use crate::run::commpage::absolute_time as now;
#[cfg(not(target_arch = "aarch64"))]
fn now() -> u64 { 0 } // no guest runs here

/// A touch from the app: finger 0..4, phase 0 down, 1 move, 2 up, 3 cancel; x, y 0..1.
pub fn touch(finger: u32, phase: u32, x: f32, y: f32) {
    if finger >= 5 || phase > 3 { return; }
    let mut v = SVC.lock().unwrap();
    let Some(s) = v.iter_mut().find(|s| crate::iokit::reg()[s.node].name == "touchscreen") else { return };
    let mut fs = FINGERS.lock().unwrap();
    let f = &mut fs[finger as usize];
    if (phase == 0) == f.down { return; } // a second down, or a move or up with no contact
    (f.x, f.y, f.down) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0), phase < 2);
    let (fx, fy) = (f.x, f.y);
    if phase == 0 { f.edge = [(fx, RIM[0]), (fy, RIM[1])].iter().any(|&(at, rim)| at < rim || at > 1.0 - rim); }
    // kIOHIDDigitizerEvent*: range, touch, position, cancel.
    let change = if phase == 1 { 4 } else { 1 | 2 } | if phase == 3 { 1 << 7 } else { 0 };
    const OPT_RANGE: u32 = 1 << 16; const OPT_TOUCH: u32 = 1 << 17; const OPT_DISPLAY: u32 = 1 << 19;
    // mach_absolute_time; a queue's times never go back.
    s.time = now().max(s.time);
    let sender = crate::iokit::reg()[s.node].id;
    // An IOHIDSystemQueueElement header (u64 timestamp, u64 sender, u32 options, u32 attribute
    // length, u32 event count), then the IOHIDDigitizerEventData (104 bytes each). iOS 18 reads
    // kernel event data as IOFixed (IOHIDEventData.h, IOHIDAXISEVENT_BASE); iDroid's iOS 27 doubles
    // put y's high half where iOS 18 reads the path index ("1071731675 >= MAX_PATH_COUNT").
    // iOS 27's has doubles (160 bytes), and an entry's header before each event.
    let ios27 = crate::identity::A20.load(Relaxed);
    let mut fingers = Vec::new();
    let (mut active, mut child) = (0, 0);
    for (k, g) in fs.iter().enumerate() {
        let changed = k == finger as usize;
        if !g.down && !changed { continue; }
        if g.down { active += 1; }
        let mask = if changed { change | if g.edge { 1 << 11 } else { 0 } } else { 0 }; // kIOHIDDigitizerEventFromEdgeTip
        child |= mask;
        let opt = ABSOLUTE | if g.down { OPT_RANGE | OPT_TOUCH } else { 0 };
        fingers.push((opt, digitizer(ios27, opt, 1, g.x as f64, g.y as f64, k as u32 + 1, 2, k as u32 + 2, mask, 0)));
    }
    let head_opt = ABSOLUTE | if active > 0 { OPT_RANGE | OPT_TOUCH } else { 0 };
    let hand = digitizer(ios27, head_opt | OPT_DISPLAY, 0, fx as f64, fy as f64, 0, 3, 0, change, child);
    let n = fingers.len() as u32 + 1;
    // iOS 18's IOHIDEventCreateWithBytes: one header for the entry, then the events back to back,
    // the hand first. (iDroid's iOS 27 layout, a header before each event, made iOS 18 read the
    // second header's timestamp as an event size: "eventDataMaxSize: 188 < eventDataSize".)
    let mut out = Vec::with_capacity(28 + n as usize * 188);
    for (i, (opt, e)) in std::iter::once((head_opt, hand)).chain(fingers).enumerate() {
        if i == 0 || ios27 {
            out.extend(s.time.to_le_bytes()); out.extend(sender.to_le_bytes());
            out.extend(opt.to_le_bytes()); out.extend(0u32.to_le_bytes()); out.extend(n.to_le_bytes());
        }
        out.extend(e);
    }
    let port = enqueue(s, &out);
    drop((fs, v));
    tell(port);
}

/// IOHIDDigitizerEventData: of iOS 18 with fixed-point numbers (104 bytes), of iOS 27 with doubles (160).
#[allow(clippy::too_many_arguments)]
fn digitizer(ios27: bool, options: u32, depth: u32, x: f64, y: f64, index: u32, ttype: u32, identity: u32, mask: u32, child: u32) -> Vec<u8> {
    let mut b = Vec::with_capacity(160);
    let w32 = |b: &mut Vec<u8>, w: &[u32]| for v in w { b.extend(v.to_le_bytes()); };
    let real = |b: &mut Vec<u8>, w: &[f64]| for &v in w {
        if ios27 { b.extend(v.to_le_bytes()) } else { b.extend(((v * 65536.0).round() as i32).to_le_bytes()) }
    };
    let pad: &[u32] = if ios27 { &[0] } else { &[] };
    let f = |v: f64| if ttype == 2 { v } else { 0.0 }; // what the firmware gives a finger
    w32(&mut b, &[if ios27 { 160 } else { 104 }, 11, options, depth]);
    real(&mut b, &[x, y, 0.0]);
    w32(&mut b, &[index, ttype, identity, mask, child, 0]); // the last: the buttons
    real(&mut b, &[0.0; 3]); // the pressures, the twist
    w32(&mut b, &[f(2.0) as u32]); // the orientation is a quality
    w32(&mut b, pad);
    real(&mut b, &[f(1.0), f(1.0), f(1.0), f(5.0), f(5.0), 0.0]); // quality, density, irregularity, the radii, accuracy
    w32(&mut b, &[0; 3]);
    w32(&mut b, pad);
    b
}

/// The ring switch: the telephony page's Ringer key, down at ring.
const RINGER: u32 = 0x0B | 0x2E << 16;
static RINGS: AtomicBool = AtomicBool::new(true);
/// Which way up the phone is, as UIDeviceOrientation numbers it.
static WAY_UP: AtomicU32 = AtomicU32::new(1);

/// A key from the app: its usage page | usage << 16 (0x0C volume 0xE9 up, 0xEA down; RINGER).
pub fn button(key: u32, down: bool) {
    if key == RINGER { RINGS.store(down, Relaxed); }
    else if down { crate::ipc::log(&format!("androk: key {:#x} from the app", key >> 16)); }
    send(if key == RINGER { "ringer" } else { "buttons" }, |b| keyboard(b, key, down));
}

/// A sample of the phone's sensors, in iOS's units and axes: 1 the accelerometer (g), 2 the gyroscope (degrees a second),
/// 3 which way up it is (x).
pub fn sensor(kind: u32, x: f32, y: f32, z: f32) {
    let motion = |b: &mut Vec<u8>, kind: u32| {
        let f = |v: f32| (v as f64 * 65536.0) as i32 as u32;
        // IOHIDMotionEventData: size, type, options, depth; x, y, z; type, subtype, sequence.
        for w in [40, kind, 0, 0, f(x), f(y), f(z), 0, 0, 0] { b.extend(w.to_le_bytes()); }
        1
    };
    match kind {
        1 => send("accel", |b| motion(b, 13)),
        2 => send("gyro", |b| motion(b, 20)),
        3 if (1.0..=6.0).contains(&x) => { WAY_UP.store(x as u32, Relaxed); send("orientation", way_up) }
        _ => {}
    }
}

/// IOHIDKeyboardEventData: size, type 3, options, depth; page and usage (u16), down, flags, press count.
fn keyboard(b: &mut Vec<u8>, key: u32, down: bool) -> u32 {
    for x in [32, 3, ABSOLUTE, 0, key, down as u32, 0, 1] { b.extend(x.to_le_bytes()); }
    1
}

/// IOHIDOrientationEventData (the orientation as a usage, 101 to 106), and in it a vendor event with the sample's time:
/// locationd leaves out an orientation that is not newer than its last.
fn way_up(b: &mut Vec<u8>) -> u32 {
    for x in [36, 10, 0, 0, 100 + WAY_UP.load(Relaxed), 0, 0, 0, 1] { b.extend(x.to_le_bytes()); }
    if crate::identity::A20.load(Relaxed) { b.extend_from_within(..24); b.extend(1u32.to_le_bytes()); } // iOS 27: a header for each
    for x in [36u32, 1, 0, 1, 0xFF15 | 2 << 16, 0, 8] { b.extend(x.to_le_bytes()); }
    b.extend(now().to_le_bytes());
    2
}

const ABSOLUTE: u32 = 1;
/// One queue entry on the named service: its header, then the events that `events` writes (it tells how many).
fn send(name: &str, events: impl FnOnce(&mut Vec<u8>) -> u32) {
    let mut v = SVC.lock().unwrap();
    let Some(s) = v.iter_mut().find(|s| crate::iokit::reg()[s.node].name == name) else { return };
    s.time = now().max(s.time);
    let port = enqueue(s, &entry(s.time, crate::iokit::reg()[s.node].id, events));
    drop(v);
    tell(port);
}
fn entry(time: u64, sender: u64, events: impl FnOnce(&mut Vec<u8>) -> u32) -> Vec<u8> {
    let mut b = [&time.to_le_bytes()[..], &sender.to_le_bytes(), &ABSOLUTE.to_le_bytes(), &[0; 8]].concat();
    let n = events(&mut b);
    b[24..28].copy_from_slice(&n.to_le_bytes()); // after the attribute length
    b
}

/// The event a service has now (IOHIDEventServiceUserClient's copyEvent), of the type and like the one asked for: the ring
/// switch, which backboardd takes for at silent when there is none, and which way up the phone is. Empty for the rest.
pub fn now_at(name: &str, kind: u64, like: &[u8]) -> Vec<u8> {
    let Some(node) = crate::iokit::reg().iter().find(|n| n.name == name && n.cls == "IOHIDEventDriver") else { return vec![] };
    let key = like.get(44..48).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    match (name, kind) {
        ("ringer", 3) if key == RINGER => entry(now(), node.id, |b| keyboard(b, RINGER, RINGS.load(Relaxed))),
        ("orientation", 10) => entry(now(), node.id, way_up),
        _ => vec![],
    }
}

/// What iOS's processes share of the motion sensors: locationd asks, and the process with the panel hears it from the app.
/// `home`: how often a program's own Home button went down or up; it is down while that is odd (user_home).
/// `wanted`: the microseconds between samples of each kind (0: none), the display (not used here), and iOS's brightness slider plus one. `latest`: the last device motion, `at` its time
/// (CLOCK_MONOTONIC ns); `turn` is odd while it is written.
#[repr(C)]
pub struct Motion { word: AtomicU32, wanted: [AtomicU32; 6], turn: AtomicU32, at: AtomicU64, latest: [AtomicU32; MOTION / 4], home: AtomicU32 }
/// Bytes of a device motion event.
const MOTION: usize = 116;

fn kind_of(name: &str) -> usize { match name { "accel" => 1, "gyro" => 2, "orientation" => 3, "devicemotion" => 5, _ => 0 } }
/// What a sensor's ReportInterval was set to, if ever.
pub fn wanted(name: &str) -> Option<u32> {
    let kind = kind_of(name);
    if kind == 0 { return None; }
    Some(crate::ipc::motion().wanted[kind - 1].load(Relaxed)).filter(|&us| us != 0)
}

/// The Home button, as the consumer page's Menu key.
const HOME: u32 = 0x0C | 0x40 << 16;
/// The report descriptor of the HID device that AssistiveTouch makes for its Home button: one bit, the Menu key. After
/// iDroid's kernel/iokit.cpp (button_method).
const HOME_DEVICE: [u8; 25] = [0x05, 0x0c, 0x09, 0x01, 0xa1, 0x01, 0x09, 0x40, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x01, 0x81, 0x02, 0x75, 0x07,
    0x95, 0x01, 0x81, 0x01, 0xc0];
/// The same in the XML that iOS 18 sends.
const HOME_XML: &[u8] = b"<key>ReportDescriptor</key><data>BQwJAaEBCUAVACUBdQGVAYECdQeVAYEBwA==</data>";
/// Whether a program's HID device (IOHIDResource), of these properties, is one whose reports `user_home` reads.
pub fn is_home(descriptor: Option<&[u8]>, raw: &[u8]) -> bool {
    descriptor.map_or_else(|| raw.windows(HOME_XML.len()).any(|w| w == HOME_XML), |d| d == HOME_DEVICE)
}
/// A report of that device: the process with the panel hears of it and tells backboardd's queue.
pub fn user_home(down: bool) {
    let m = crate::ipc::motion();
    if m.home.fetch_update(AcqRel, Acquire, |n| ((n & 1 != 0) != down).then(|| n.wrapping_add(1))).is_err() { return; }
    m.word.fetch_add(1, Release);
    crate::shm::wake_all(&m.word);
}

/// Calls `tell` with each change of what iOS wants of the sensors. Does not return.
pub fn hear(tell: impl Fn(usize, u32)) {
    let m = crate::ipc::motion();
    let mut told = [0; 6];
    let mut home = m.home.load(Acquire);
    loop {
        let word = m.word.load(Acquire);
        while home != m.home.load(Acquire) { home = home.wrapping_add(1); send("buttons", |b| keyboard(b, HOME, home & 1 != 0)); }
        for (i, t) in told.iter_mut().enumerate() {
            let us = m.wanted[i].load(Relaxed);
            if us != *t { *t = us; tell(i + 1, us); }
        }
        crate::shm::wait(&m.word, word, None);
    }
}

/// CoreMotion's report of version 3 in a vendor event of Apple's motion page, as the phone's motion coprocessor sends it. After
/// iDroid's HidDeviceMotionEvent. `sample`: the attitude, the rotation rate and the phone's own acceleration, 10 f32.
fn motion_event(time: u64, sender: u64, sample: &[u8]) -> Vec<u8> {
    entry(time, sender, |b| {
        for x in [88u32, 1, ABSOLUTE, 0, 0xFF0C | 5 << 16, 0, 60] { b.extend(x.to_le_bytes()); }
        b.extend([3, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // version; the attitude is known
        b.extend(sample);
        b.extend([0; 8]);
        1
    })
}

/// A sample of the phone's device motion: kept for locationd's way to the latest one, and put on this process's queue.
pub fn device_motion(sample: &[u8]) {
    let Some(node) = crate::iokit::reg().iter().position(|n| n.name == "devicemotion") else { return };
    let e = motion_event(now(), crate::iokit::reg()[node].id, sample);
    let m = crate::ipc::motion();
    m.turn.fetch_add(1, AcqRel);
    std::sync::atomic::fence(SeqCst);
    for (to, w) in m.latest.iter().zip(e.chunks_exact(4)) { to.store(u32::from_le_bytes(w.try_into().unwrap()), Relaxed); }
    m.at.store(monotonic(), Relaxed);
    m.turn.fetch_add(1, Release);
    let mut v = SVC.lock().unwrap();
    let Some(s) = v.iter_mut().find(|s| s.node == node) else { return };
    let port = enqueue(s, &e);
    drop(v);
    tell(port);
}
fn monotonic() -> u64 {
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

/// The user client of IOHIDLib's FastPath, by which locationd reads the latest device motion.
pub const FAST: u32 = 2;
static FAST_PAGE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
/// Its memory: u32 size, then the event.
pub fn fast_page() -> Option<(u64, u64)> {
    let at = *FAST_PAGE.get_or_init(|| map_queue(BYTES).inspect(|&at| unsafe { *(at as *mut u32) = 0 }).unwrap_or(0));
    (at != 0).then_some((at as u64, BYTES as u64))
}
/// Method 2: the latest event into the memory, none when the app sent none for a while.
pub fn fast_copy() {
    let Some(&at) = FAST_PAGE.get().filter(|&&at| at != 0) else { return };
    let m = crate::ipc::motion();
    let size = unsafe { &*(at as *const AtomicU32) };
    let window = (m.wanted[4].load(Relaxed) as u64 * 2000 + 50_000_000).clamp(250_000_000, 2_000_000_000);
    for _ in 0..100 {
        let turn = m.turn.load(Acquire);
        if turn & 1 != 0 { std::hint::spin_loop(); continue; }
        let time = m.at.load(Relaxed);
        if time == 0 || monotonic().saturating_sub(time) > window { break; }
        for (i, w) in m.latest.iter().enumerate() { unsafe { *((at + 4 + i * 4) as *mut u32) = w.load(Relaxed) } }
        std::sync::atomic::fence(Acquire);
        if m.turn.load(Relaxed) == turn { size.store(MOTION as u32, Release); return; }
    }
    size.store(0, Release);
}

/// Where iOS's brightness slider is, 0 to 65536: the app is told.
pub fn brightness(slider: u32) {
    let m = crate::ipc::motion();
    if m.wanted[5].swap(slider + 1, Relaxed) == slider + 1 { return; }
    crate::ipc::log(&format!("androk: brightness {}%", slider * 100 / 65536));
    m.word.fetch_add(1, Release);
    crate::shm::wake_all(&m.word);
}

/// iOS wants a sample of the sensor every `us` microseconds, or none (0): the app is told, which turns the phone's on or off.
pub fn rate(name: &str, us: u32) {
    let kind = kind_of(name);
    if kind == 0 { return; }
    crate::ipc::log(&format!("androk: {name} every {us} us"));
    let m = crate::ipc::motion();
    m.wanted[kind - 1].store(us, Relaxed);
    m.word.fetch_add(1, Release);
    crate::shm::wake_all(&m.word);
    if kind == 3 && us != 0 { send("orientation", way_up); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_motion_is_core_motions_report() {
        let sample: Vec<u8> = (1..=10).flat_map(|v| (v as f32).to_le_bytes()).collect();
        let b = motion_event(7, 9, &sample);
        let w = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        assert_eq!((b.len(), w(24), w(28), w(32), w(44), w(52)), (MOTION, 1, 88, 1, 0x0005_FF0C, 60));
        assert_eq!((b[56], b[58], f32::from_le_bytes(b[68..72].try_into().unwrap()), f32::from_le_bytes(b[104..108].try_into().unwrap())), (3, 1, 1.0, 10.0));
    }

    #[test]
    fn assistive_touchs_home_button_is_known() {
        assert!(is_home(Some(&HOME_DEVICE), b"") && is_home(None, &[b"<dict>", HOME_XML, b"</dict>"].concat()));
        assert!(!is_home(Some(b"\x05\x0d"), b"") && !is_home(None, b"<dict><key>ReportDescriptor</key><data>BQ0=</data></dict>"));
    }

    #[test]
    fn a_finger_as_each_ios_reads_it() {
        for (ios27, size) in [(false, 104), (true, 160)] {
            let b = digitizer(ios27, 5, 1, 0.5, 0.25, 1, 2, 3, 4, 0);
            let w = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
            assert_eq!((b.len(), w(0), w(4)), (size, size as u32, 11));
            let at = if ios27 { 40 } else { 28 };
            assert_eq!((w(at), w(at + 4), w(at + 8), w(at + 12)), (1, 2, 3, 4));
            if ios27 { assert_eq!((f64::from_le_bytes(b[24..32].try_into().unwrap()), w(88)), (0.25, 2)); } else { assert_eq!((w(20), w(64)), (0x4000, 2)); }
        }
    }

    #[test]
    fn an_entry_says_what_follows() {
        let w = |b: &[u8], i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let e = entry(7, 9, |b| keyboard(b, RINGER, true));
        assert_eq!((e.len(), w(&e, 0), w(&e, 8), w(&e, 24), w(&e, 28), w(&e, 44), w(&e, 48)), (60, 7, 9, 1, 32, RINGER, 1));
        assert_eq!(now_at("ringer", 3, &e)[28..], e[28..]);
        assert!(now_at("buttons", 3, &e).is_empty());
        // Each event's size leads to the next one, the child deeper than its parent.
        let o = now_at("orientation", 10, &[]);
        assert_eq!((w(&o, 24), w(&o, 28), w(&o, 28 + 16), w(&o, 28 + 32), w(&o, 28 + 36 + 12), o.len()), (2, 36, 101, 1, 1, 28 + 72));
    }
}
