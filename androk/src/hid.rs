//! Touch: the screen's IOHIDEventService. backboardd's HID event system opens its user client,
//! maps the event queue (an IODataQueue) and gives a port that gets a message when the queue
//! goes from empty to not. The app sends each touch over the panel socket. After iDroid's
//! kernel/iokit.cpp (GPL-3.0): the queue layout, and one hand event with a finger event per contact.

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
    const OPT_RANGE: u32 = 1 << 16; const OPT_TOUCH: u32 = 1 << 17; const OPT_DISPLAY: u32 = 1 << 19; const ABSOLUTE: u32 = 1;
    // mach_absolute_time; a queue's times never go back.
    s.time = now().max(s.time);
    let sender = crate::iokit::reg()[s.node].id;
    // An IOHIDSystemQueueElement header (u64 timestamp, u64 sender, u32 options, u32 attribute
    // length, u32 event count), then the IOHIDDigitizerEventData (104 bytes each). iOS 18 reads
    // kernel event data as IOFixed (IOHIDEventData.h, IOHIDAXISEVENT_BASE); iDroid's iOS 27 doubles
    // put y's high half where iOS 18 reads the path index ("1071731675 >= MAX_PATH_COUNT").
    const SIZE: usize = 104;
    let fixed = |v: f64| (v * 65536.0).round() as i32 as u32;
    let digitizer = |options: u32, depth: u8, x: f64, y: f64, index: u32, ttype: u32, identity: u32, mask: u32, child: u32| {
        let mut b = [0u8; SIZE];
        let w32 = |b: &mut [u8; SIZE], o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        w32(&mut b, 0, SIZE as u32); w32(&mut b, 4, 11); w32(&mut b, 8, options); b[12] = depth;
        w32(&mut b, 16, fixed(x)); w32(&mut b, 20, fixed(y));
        w32(&mut b, 28, index); w32(&mut b, 32, ttype); w32(&mut b, 36, identity); w32(&mut b, 40, mask); w32(&mut b, 44, child);
        if ttype == 2 {
            w32(&mut b, 64, 2); // orientation quality: what the firmware gives a finger
            for o in [68, 72, 76] { w32(&mut b, o, fixed(1.0)) } // quality, density, irregularity
            for o in [80, 84] { w32(&mut b, o, fixed(5.0)) } // major, minor radius
        }
        b
    };
    let mut fingers = Vec::new();
    let (mut active, mut child) = (0, 0);
    for (k, g) in fs.iter().enumerate() {
        let changed = k == finger as usize;
        if !g.down && !changed { continue; }
        if g.down { active += 1; }
        let mask = if changed { change | if g.edge { 1 << 11 } else { 0 } } else { 0 }; // kIOHIDDigitizerEventFromEdgeTip
        child |= mask;
        let opt = ABSOLUTE | if g.down { OPT_RANGE | OPT_TOUCH } else { 0 };
        fingers.push((opt, digitizer(opt, 1, g.x as f64, g.y as f64, k as u32 + 1, 2, k as u32 + 2, mask, 0)));
    }
    let head_opt = ABSOLUTE | if active > 0 { OPT_RANGE | OPT_TOUCH } else { 0 };
    let hand = digitizer(head_opt | OPT_DISPLAY, 0, fx as f64, fy as f64, 0, 3, 0, change, child);
    let n = fingers.len() as u32 + 1;
    // iOS 18's IOHIDEventCreateWithBytes: one header for the entry, then the events back to back,
    // the hand first. (iDroid's iOS 27 layout, a header before each event, made iOS 18 read the
    // second header's timestamp as an event size: "eventDataMaxSize: 188 < eventDataSize".)
    let mut out = Vec::with_capacity(28 + n as usize * SIZE);
    out.extend(s.time.to_le_bytes()); out.extend(sender.to_le_bytes());
    out.extend(head_opt.to_le_bytes()); out.extend(0u32.to_le_bytes()); out.extend(n.to_le_bytes());
    out.extend(hand);
    for (_, e) in fingers { out.extend(e); }
    let port = enqueue(s, &out);
    drop((fs, v));
    tell(port);
}

/// A key of the consumer page from the app (0xE9 volume up, 0xEA volume down) on the buttons' service.
pub fn button(usage: u32, down: bool) {
    let mut v = SVC.lock().unwrap();
    let Some(s) = v.iter_mut().find(|s| crate::iokit::reg()[s.node].name == "buttons") else { return };
    if down { crate::ipc::log(&format!("androk: key {usage:#x} from the app, read by iOS: {}", s.queue != 0 && s.port != 0)); }
    s.time = now().max(s.time);
    const ABSOLUTE: u32 = 1;
    let mut out = Vec::with_capacity(60);
    out.extend(s.time.to_le_bytes()); out.extend(crate::iokit::reg()[s.node].id.to_le_bytes());
    for x in [ABSOLUTE, 0, 1] { out.extend(x.to_le_bytes()); } // options, attribute length, event count
    // IOHIDKeyboardEventData: size, type 3, options, depth; page and usage (u16), down, flags, press count.
    for x in [32, 3, ABSOLUTE, 0, 0x0C | usage << 16, down as u32, 0, 1] { out.extend(x.to_le_bytes()); }
    let port = enqueue(s, &out);
    drop(v);
    tell(port);
}
