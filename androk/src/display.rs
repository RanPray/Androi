//! The screen's swaps, and iOS's word of when each was on the glass. A port of iDroid's swap
//! thread and frame info (kernel/iokit.cpp) and its frame pacing (kernel/frame_pace.h), GPL-3.0.
//!
//! IOMobileFramebuffer's SwapEnd only queues the picture here, as a phone's framebuffer driver
//! does; a thread of the compositor's process has the GPU's host show it. iOS 18.7.2's compositor
//! draws into two surfaces in turn and leaves the waiting to the driver, so the next SwapEnd waits
//! until the picture before it is off its surface. iOS 27's names a shared event of the GPU's to wait for (the
//! picture is drawn) and one to signal (its surface is off the glass) with each swap, and waits for the second itself.
//!
//! Each swap shown is reported back ("Presentation_time", by a data queue, client type 3): the
//! compositor's timer keeps to the screen's refresh by it. The time told is when Android's
//! compositor took the picture, a lead before the panel lit it: that is the deadline iOS's frames
//! have to meet.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::gpu::{self, Shown};
use crate::iosurface;

#[cfg(target_arch = "aarch64")]
use crate::run::commpage::absolute_time as mach_now;
#[cfg(not(target_arch = "aarch64"))]
fn mach_now() -> u64 { now_ns() * 3 / 125 } // no guest runs here

/// iOS's refreshes a second: 30, 60 (the XR's own) or 120, as chosen in the app's Settings.
pub fn hz() -> u64 {
    static HZ: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *HZ.get_or_init(|| std::env::var("ANDROI_HZ").ok().and_then(|v| v.parse().ok()).filter(|h| [30, 60, 120].contains(h)).unwrap_or(60))
}

/// iOS's screen: its pixels, the pixels of a point, and whether it has a Dynamic Island.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Screen { pub w: u32, pub h: u32, pub scale: u32, pub island: bool, pub ipad: bool, pub duo: bool }

/// As chosen in the app's Settings (ANDROI_SCREEN, such as "786x1704@2 island"): the XR's own otherwise.
pub fn screen() -> Screen {
    static S: std::sync::OnceLock<Screen> = std::sync::OnceLock::new();
    *S.get_or_init(|| parse(&std::env::var("ANDROI_SCREEN").unwrap_or_default()).unwrap_or(Screen { w: 828, h: 1792, scale: 2, island: false, ipad: false, duo: false }))
}
fn parse(s: &str) -> Option<Screen> {
    let (s, duo) = s.strip_suffix(" duo").map_or((s, false), |s| (s, true));
    let (s, ipad) = s.strip_suffix(" ipad").map_or((s, false), |s| (s, true));
    let (size, island) = s.strip_suffix(" island").map_or((s, false), |s| (s, true));
    let (px, scale) = size.split_once('@')?;
    let (w, h) = px.split_once('x')?;
    let s = Screen { w: w.parse().ok()?, h: h.parse().ok()?, scale: scale.parse().ok()?, island, ipad, duo };
    let (limit_w, limit_h) = if ipad || duo { (3072, 4096) } else { (1600, 3700) };
    ((1..=3).contains(&s.scale) && !(island && (ipad || duo) || ipad && duo) && (320 * s.scale..=limit_w).contains(&s.w)
        && (568 * s.scale..=limit_h).contains(&s.h)).then_some(s)
}

/// The iPhones with an island this iOS knows: points wide and high, artwork-device-subtype, the corners' radius in points.
const ISLANDS: [(u32, u32, u32, u32); 4] = [(393, 852, 2556, 55), (402, 874, 2622, 62), (430, 932, 2796, 55), (440, 956, 2868, 62)];

impl Screen {
    /// Pixels an inch, on glass as wide as the XR's. With one pixel a point what it would be with two: no iPhone has fewer.
    pub fn ppi(self) -> u32 {
        if self.duo { 430 } else if self.ipad { 264 * self.w * self.art() / self.scale / 1620 } else { 326 * self.w * self.art() / self.scale / 828 }
    }
    /// The scale of iOS's pictures: they come at 2x and 3x.
    fn art(self) -> u32 { self.scale.max(2) }
    /// What the device tree's /product says of this screen, where it is not the XR's, by the nearest phone with an island: UIKit takes the shape (the corners, the status
    /// bar around the camera) from it. After iDroid (GPL-3.0). SpringBoard knows an island's place on real iPhones' widths only: any
    /// other width gets the status bar of a phone with a notch (run/cache.rs, CODE), island or not.
    pub fn product(self) -> Vec<(&'static str, Vec<u32>)> {
        let mut v = vec![];
        if self.duo { return v; }
        if self.art() != 2 { v.push(("artwork-scale-factor", vec![self.art()])); }
        if self.ipad { return v; }
        if self.island { v.push(("island-notch-location", vec![1])); }
        if self.island || self.w != 414 * self.scale {
            let away = |s: &(u32, u32, u32, u32)| s.0.abs_diff(self.w / self.scale).pow(2) + s.1.abs_diff(self.h / self.scale).pow(2);
            let &(.., subtype, corner) = ISLANDS.iter().min_by_key(|s| away(s)).unwrap();
            v.extend([("artwork-device-subtype", vec![subtype]), ("display-corner-radius", vec![corner * self.art(), self.art()])]);
        }
        v
    }
}

fn period() -> u64 { 1_000_000_000 / hz() }
/// The refreshes every picture is kept back for (the app's "Smooth frames": 0 to 2).
fn held() -> u32 { std::env::var("ANDROI_SMOOTH").ok().and_then(|v| v.parse().ok()).unwrap_or(0).min(2) }
/// The client type of the frame info: its notification port's and its memory's.
pub const INFO_TYPE: u32 = 3;
const QUEUE_BYTES: usize = 0x4000;
pub const INFO_NAMES: [&str; 2] = ["Presentation_time", "Requested_presentation"];

fn now_ns() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}
/// CLOCK_MONOTONIC ns as mach time (24 MHz) and back: one counter runs both, and they are read
/// together, so only the time from now is scaled.
fn mach_of(ns: u64) -> u64 { let (n, m) = (now_ns(), mach_now()); if n > ns { m.saturating_sub((n - ns) * 3 / 125) } else { m + (ns - n) * 3 / 125 } }
fn ns_of(mach: u64) -> u64 { let (n, m) = (now_ns(), mach_now()); if m > mach { n.saturating_sub((m - mach) * 125 / 3) } else { n + (mach - m) * 125 / 3 } }

/// A swap as SwapEnd gave it, at `given` (ns); `asked`: the presentation time it asks for (mach).
/// `waits`, `signals`: the events it names and their values.
struct Swap { id: u32, surface: u32, asked: u64, given: u64, waits: Vec<(u64, u64)>, signals: Vec<(u64, u64)> }
/// `given`: while the app reads a surface's pages, the signals given for it.
struct Queue { started: bool, next: VecDeque<Swap>, busy: bool, given: Vec<(u64, u64)> }
static QUEUE: Mutex<Queue> = Mutex::new(Queue { started: false, next: VecDeque::new(), busy: false, given: vec![] });
/// How long a swap waits for its picture before it is shown as it is (ms).
const PICTURE_WAIT: u64 = 1000;
static CHANGED: Condvar = Condvar::new();

impl Queue {
    /// The signals of the swaps in the queue that show the picture being read once more: they wait for no value past the ones given.
    /// The read waits for the frame iOS has posted into the surface next, and that one for these: behind the read, iOS 27 stood still for good.
    fn repeated(&mut self) -> Vec<(u64, u64)> {
        let mut now = vec![];
        for s in &mut self.next {
            let again = |given: &[(u64, u64)], (e, v): (u64, u64)| given.iter().any(|g| g.0 == e && g.1 > v);
            if !s.waits.is_empty() && s.waits.iter().all(|&w| again(&self.given, w)) {
                self.given.extend(&s.signals);
                now.append(&mut s.signals);
            }
        }
        now
    }
}

/// SwapEnd: queues the surface for the screen. Without the kernel lock: it can wait.
pub fn swap_end(id: u32, surface: u32, asked: u64, waits: Vec<(u64, u64)>, signals: Vec<(u64, u64)>) {
    let events = !waits.is_empty() || !signals.is_empty();
    let surface = if iosurface::retain(surface) { surface } else if events { 0 } else { return };
    info().ask(id, asked);
    note_rate(asked, now_ns());
    let mut q = QUEUE.lock().unwrap();
    if !q.started { q.started = true; std::thread::Builder::new().name("display-swap".into()).spawn(show_swaps).unwrap(); }
    // Past the time a picture may take (the host's own wait is 50 ms) the compositor goes on.
    if !events { q = CHANGED.wait_timeout_while(q, Duration::from_millis(100), |q| !q.next.is_empty() || q.busy).unwrap().0; }
    let late = if events { None } else { q.next.pop_back_if(|s| s.waits.is_empty() && s.signals.is_empty()) };
    q.next.push_back(Swap { id, surface, asked, given: now_ns(), waits, signals });
    for (e, value) in q.repeated() { gpu::event_signal(e, value); } // with the lock: an event's values go up
    drop(q);
    CHANGED.notify_all();
    // Held here, iOS draws its next frame for the time it is then; a queue would show each stale one, ever later. Two, as one holds
    // back a phone that has two pictures under way to keep up (after iDroid's iokit.cpp, measured there on a Mali-G615).
    if events && ON_HOST.load(Relaxed) {
        drop(CHANGED.wait_timeout_while(QUEUE.lock().unwrap(), Duration::from_secs(1), |q| q.next.len() + q.busy as usize > 2).unwrap());
    }
    if let Some(s) = late { iosurface::release(s.surface); }
}

/// Whether the GPU host shows the picture on the glass.
static ON_HOST: AtomicBool = AtomicBool::new(false);

/// Every 240 swaps the log tells how fast iOS drew them (pauses left out) and the least step between
/// the times it drew them for: 8.33 ms at 120 Hz. Then how many came 1, 2, 3, 4 and more refreshes after the one before, by
/// those times (iOS chose a lower rate) and how many were ready only after theirs (it was too slow).
fn note_rate(asked: u64, now: u64) {
    static SEEN: Mutex<([u64; 5], [u32; 5], u32)> = Mutex::new(([0; 5], [0; 5], 0));
    let mut seen = SEEN.lock().unwrap();
    let ([n, moving, last, last_asked, step], after, late) = &mut *seen;
    let since = now - std::mem::replace(last, now);
    if since < 250_000_000 { *n += 1; *moving += since; }
    if asked != 0 {
        let d = asked.saturating_sub(std::mem::replace(last_asked, asked)) * 125 / 3;
        if d > 1_000_000 && (*step == 0 || d < *step) { *step = d; }
        if since < 250_000_000 {
            after[((d + period() / 2) / period()).clamp(1, 5) as usize - 1] += 1;
            *late += (now > ns_of(asked)) as u32;
        }
    }
    if *n == 240 {
        crate::ipc::log(&format!("androk: 240 swaps at {:.1} a second, for times {:.2} ms apart, refreshes after the last {after:?}, {late} late", 240e9 / *moving as f64, *step as f64 / 1e6));
        (*n, *moving, *step, *after, *late) = (0, 0, 0, [0; 5], 0);
    }
}

/// The last swaps with events, for a screen that stands still: which signal its next frame waits for.
static LAST: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
pub fn tell_last() {
    for l in LAST.lock().unwrap().iter() { crate::ipc::log(l); }
    let q = QUEUE.lock().unwrap();
    crate::ipc::log(&format!("androk: swaps that wait {:?}, one under way: {}", q.next.iter().map(|s| (s.id, s.surface, &s.waits, &s.signals)).collect::<Vec<_>>(), q.busy));
}

fn show_swaps() {
    #[cfg(target_arch = "aarch64")]
    crate::run::thread::unpin(); // it mostly waits, and the compositor's thread started it
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, -8) }; // this thread
    let (mut on_host, mut held) = (false, 0);
    let mut owed = vec![]; // the signals of the swap on the glass
    loop {
        let mut s = {
            let mut q = CHANGED.wait_while(QUEUE.lock().unwrap(), |q| q.next.is_empty()).unwrap();
            q.busy = true;
            q.next.pop_front().unwrap()
        };
        let not_before = info().not_before(&s);
        let events = (s.waits.clone(), s.signals.clone());
        let shown = put(&mut s, not_before, on_host && owed.is_empty());
        match shown {
            _ if s.surface == 0 => {}
            Some(copied) => {
                on_host = true;
                ON_HOST.store(true, Relaxed);
                if not_before != 0 && copied { info().pace.returned(s.id, now_ns()); }
            }
            None => {
                // One the CPU drew: the app's own view shows it, under the GPU's layer, which goes.
                ON_HOST.store(false, Relaxed);
                if std::mem::take(&mut on_host) { gpu::present_surface(0, 0, 0, 0, 0); }
                // Its signals go first: reading the pages waits for all the work posted on the surface, and iOS 27
                // has posted the next frame into it by then, which waits for them.
                // shortcut: the view can show that frame in place of this one, keep a copy of each if it matters
                {
                    let mut q = QUEUE.lock().unwrap();
                    q.given = owed.drain(..).chain(s.signals.drain(..)).collect();
                    let again = q.repeated();
                    let first = q.given.len() - again.len();
                    for &(e, value) in q.given[..first].iter().chain(&again) { gpu::event_signal(e, value); }
                }
                show(s.surface, s.id);
                QUEUE.lock().unwrap().given.clear();
            }
        }
        if shown.is_none() || info().untold { tell(Shown { swap: s.id, glass: 0, lead: 0, age: 0, transit: 0 }); }
        // iOS 27's: each frame waits on the GPU for the signal of an earlier swap.
        if !(events.0.is_empty() && events.1.is_empty()) {
            let line = format!("androk: swap {} surface {} waits {:?} signals {:?}: {} in {} ms, owed {:?}", s.id, s.surface, events.0, events.1,
                match shown { None => "panel", Some(true) => "copied", Some(false) => "held" }, (now_ns() - s.given) / 1_000_000, owed);
            if s.id <= 60 { crate::ipc::log(&line); }
            let mut last = LAST.lock().unwrap();
            if last.len() == 8 { last.pop_front(); }
            last.push_back(line);
        }
        // A surface the host shows itself is on the glass until the next one.
        let kept = if shown == Some(false) { s.surface } else { 0 };
        for (e, value) in std::mem::replace(&mut owed, std::mem::take(&mut s.signals)) { gpu::event_signal(e, value); }
        if kept == 0 { for (e, value) in owed.drain(..) { gpu::event_signal(e, value); } }
        for id in [std::mem::replace(&mut held, kept), if kept == 0 { s.surface } else { 0 }] { if id != 0 { iosurface::release(id); } }
        QUEUE.lock().unwrap().busy = false;
        CHANGED.notify_all();
    }
}

/// Has the host show the swap once its picture is drawn, as gpu::present_surface. `alone`: no swap before it has a
/// signal left, so the host may give this one's itself (the swap then has none any more).
fn put(s: &mut Swap, not_before: u64, alone: bool) -> Option<bool> {
    if !gpu::here() { return None; }
    if let (true, [wait], [signal]) = (alone && s.surface != 0, &s.waits[..], &s.signals[..]) {
        match gpu::swap(s.surface, s.given, period(), s.id, not_before, *wait, PICTURE_WAIT, *signal) {
            gpu::Swapped::Separate => {}
            gpu::Swapped::Panel => return None,
            gpu::Swapped::Held => return Some(false),
            gpu::Swapped::Copied => return Some(true),
            gpu::Swapped::Released => { s.signals.clear(); return Some(true); }
        }
    }
    for &(e, value) in &s.waits {
        if !gpu::event_wait(e, value, PICTURE_WAIT) { crate::ipc::log(&format!("androk: swap {} is shown before its event {e} reached {value}", s.id)); }
    }
    if s.surface == 0 { return Some(true); }
    gpu::present_surface(s.surface, s.given, period(), s.id, not_before)
}

/// A surface's own pages to the app's view. shortcut: 32-bit pixels only; convert the others when iOS shows one
fn show(id: u32, swap: u32) {
    let Some((p, px)) = iosurface::pixels(id) else { return };
    if swap <= 5 || swap % 60 == 0 {
        let lit = unsafe { std::slice::from_raw_parts(px as *const u8, (p.bpr * p.h) as usize) }.iter().filter(|&&b| b != 0).count();
        crate::ipc::log(&format!("androk: frame {swap} surface {id} {}x{} fmt {:#x}: {lit} nonzero bytes", p.w, p.h, p.fmt));
    }
    if p.bpe == 4 || p.bpr >= p.w * 4 { crate::panel::present(p.w as u32, p.h as u32, p.bpr as usize, px as *const u8, swap); }
}

/// The frame info's client: its queue and port, the values it wants (`mask`, a bit per INFO_NAMES),
/// and what the reports go by.
struct Info {
    queue: usize, port: u32, mask: u64, on: bool,
    carried: bool, // a thread carries the host's reports
    untold: bool,  // the host has none: its swaps are reported as they are shown
    asked: [(u32, u64); 64],
    leads: [u64; 15], n_leads: usize,
    lead: u64,  // the median of the last frames' leads, still until it moves by a sixteenth of a refresh
    told: u64,  // the last time told (mach): they do not go back
    glass: u64, // when the last swap told of was on the glass (ns)
    pace: Pace,
}
static INFO: Mutex<Info> = Mutex::new(Info {
    queue: 0, port: 0, mask: 0, on: false, carried: false, untold: false, asked: [(0, 0); 64],
    leads: [0; 15], n_leads: 0, lead: 0, told: 0, glass: 0, pace: Pace::NEW,
});
fn info() -> MutexGuard<'static, Info> { INFO.lock().unwrap() }

/// io_connect_map_memory_into_task: the reports' IODataQueue. None where nothing tells the times.
pub fn info_queue() -> Option<(u64, u64)> {
    if !gpu::here() { return None; }
    let mut f = info();
    if f.queue == 0 { f.queue = crate::hid::map_queue(QUEUE_BYTES)?; }
    Some((f.queue as u64, QUEUE_BYTES as u64))
}
pub fn set_port(port: u32) { info().port = port; }
pub fn want(mask: u64) { info().mask = mask & ((1 << INFO_NAMES.len()) - 1); }
/// The notification goes on or off. On, a thread starts to carry the host's reports, once.
pub fn enable(on: bool) {
    let mut f = info();
    if !on || !f.on { f.pace = Pace::holding(held()); }
    f.on = on;
    if !on || f.carried || !gpu::here() { return; }
    f.carried = true;
    std::thread::spawn(|| {
        while let Some(swaps) = gpu::shown() { swaps.into_iter().for_each(tell); }
        info().untold = true;
    });
}

/// Reports a swap (`glass` 0: at a time nothing told).
fn tell(s: Shown) {
    let port = info().report(s);
    if port != 0 { crate::ipc::kernel_notify(port); } // takes the kernel lock: not with ours
}

impl Info {
    fn ask(&mut self, swap: u32, at: u64) { if self.on { self.asked[swap as usize % 64] = (swap, at); } }

    /// Before when (ns) the screen is not to show this swap's picture, so that one ready early does
    /// not take the refresh of the one before it. 0: no such time.
    fn not_before(&mut self, s: &Swap) -> u64 {
        let period = period();
        if !self.on || s.asked == 0 || self.lead == 0 || self.glass == 0 { return 0; }
        // The refresh the compositor drew it for: the time asked for plus the lead that was taken
        // off the times told, at the nearest refresh by the last one told within half a second.
        let mut at = ns_of(s.asked) + self.lead;
        if now_ns() < self.glass + 500_000_000 && at + period / 2 > self.glass { at = self.glass + (at + period / 2 - self.glass) / period * period; }
        // A time far from the swap's own is no refresh it was drawn for.
        if at + 2 * period < s.given || at > s.given + 8 * period + self.lead { return 0; }
        self.pace.not_before(s.id, at, s.given, self.lead, period)
    }

    /// Puts the swap's report on the queue: the port to tell, 0 for none.
    fn report(&mut self, s: Shown) -> u32 {
        if !self.on || self.queue == 0 || self.port == 0 || self.mask == 0 { return 0; }
        let now = mach_now();
        let when = if s.glass != 0 {
            self.glass = s.glass;
            if s.lead != 0 && s.lead < 100_000_000 {
                self.leads[self.n_leads % 15] = s.lead;
                self.n_leads += 1;
                let mut l = self.leads[..self.n_leads.min(15)].to_vec();
                l.sort_unstable();
                let median = l[l.len() / 2];
                if self.n_leads <= 15 || median.abs_diff(self.lead) > period() / 16 { self.lead = median; }
            }
            self.pace.shown(&s);
            mach_of(s.glass.saturating_sub(self.lead)).min(now) // QuartzCore drops a time yet to come
        } else {
            // The last beat of the clock the reports so far have kept.
            let beat = 24_000_000 / hz();
            self.told + now.saturating_sub(self.told) / beat * beat
        };
        self.told = when.max(self.told);
        let asked = self.asked[s.swap as usize % 64];
        let mut words = vec![0, s.swap as u64];
        if self.mask & 1 != 0 { words[0] |= 1; words.push(self.told); }
        if self.mask & 2 != 0 && asked.0 == s.swap && asked.1 != 0 { words[0] |= 2; words.push(asked.1); }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        if crate::hid::put(self.queue, crate::hid::queue_size(QUEUE_BYTES), &bytes) { self.port } else { 0 }
    }
}

/// iDroid's FramePace: keeps a steady number of refreshes (`later`) between the one iOS asks for
/// and the one that shows the picture while pictures keep missing it: an even delay is smooth, a
/// picture now and then a refresh late is not. Going back down costs a picture, so that takes more
/// evidence. Times are CLOCK_MONOTONIC ns, 0 for a missing one.
struct Pace {
    pending: [Pending; 32], samples: [u64; 32],
    period: u64, given: u64, last: u64, budget: u64,
    n: usize, missing: u32, later: u32, votes: u32, spare: u32,
    least: u32, // `later` does not go below: what the user chose to hold
}
#[derive(Clone, Copy)]
struct Pending { swap: u32, kept: u32, asked: u64, given: u64, lead: u64, reply: u64 }

impl Pace {
    const NONE: Pending = Pending { swap: 0, kept: 0, asked: 0, given: 0, lead: 0, reply: 0 };
    const NEW: Pace = Pace { pending: [Self::NONE; 32], samples: [0; 32], period: 0, given: 0, last: 0, budget: 0, n: 0, missing: 0, later: 0, votes: 0, spare: 0, least: 0 };
    fn holding(n: u32) -> Pace { Pace { later: n, least: n, ..Self::NEW } }

    /// The most refreshes kept: two of 60 Hz in all.
    fn most(period: u64) -> u32 {
        let whole = (1_000_000_000 / 30 + period / 8) / period;
        if whole < 2 { 0 } else { (whole - 1).min(7) as u32 }
    }
    fn clear_votes(&mut self) { (self.votes, self.spare) = (0, 0); }

    /// A quarter refresh before the refresh the swap's picture is to be on the glass at.
    fn not_before(&mut self, swap: u32, asked: u64, given: u64, lead: u64, period: u64) -> u64 {
        if period != self.period || given < self.given || given - self.given >= 120 * period {
            *self = Pace { period, ..Self::holding(self.least) };
        } else if given - self.given >= 4 * period {
            // A pause is a cheap place to step down, if the frames before it had room.
            if self.later > self.least && self.spare >= 4 { self.later -= 1; }
            self.clear_votes();
            self.pending = [Self::NONE; 32];
        }
        self.given = given;
        self.pending[swap as usize % 32] = Pending { swap, kept: self.later, asked, given, lead, reply: 0 };
        (asked + self.later as u64 * period).saturating_sub(period / 4)
    }

    /// The host's reply came: a rough word of when the picture was ready.
    fn returned(&mut self, swap: u32, now: u64) {
        let f = &mut self.pending[swap as usize % 32];
        if f.swap == swap && f.asked != 0 { f.reply = now; }
    }

    fn shown(&mut self, s: &Shown) {
        let slot = &mut self.pending[s.swap as usize % 32];
        if slot.asked == 0 || slot.swap != s.swap { return; }
        let f = std::mem::replace(slot, Self::NONE);
        let period = self.period;
        if s.glass <= self.last || s.glass < f.given || s.glass - f.given > 16 * period { return; }
        self.last = s.glass;
        let sent = s.age != 0 && s.age <= s.glass - f.given;
        if sent && s.transit != 0 && s.transit < s.age && s.transit <= 2 * period {
            self.samples[self.n % 32] = s.transit;
            self.n += 1;
            let mut v = self.samples[..self.n.min(32)].to_vec();
            v.sort_unstable();
            self.budget = v[(v.len() - 1) * 9 / 10]; // one exceptional copy does not set it
            self.missing = 0;
        } else {
            self.missing += 1;
            if self.missing >= 32 { (self.budget, self.n) = (0, 0); }
        }
        if f.kept != self.later { return; } // on its way before the last step
        let target = (f.asked + self.later as u64 * period) as i64;
        let (glass, period) = (s.glass as i64, period as i64);
        let estimate = sent && self.n >= 4;
        let reply = f.reply >= f.given && f.reply <= s.glass;
        let ready = if estimate { glass - s.age as i64 + self.budget as i64 } else if reply { f.reply as i64 } else { glass };
        let room = target - f.lead as i64 - ready;
        let miss = glass > target + period / 2 || (estimate && room < 0);
        let spare = (estimate || reply) && room >= period + period / 12;
        self.votes = (self.votes << 1 | miss as u32) & 0x3f;
        self.spare = if !miss && spare { (self.spare + 1).min(16) } else { 0 };
        if self.later < Self::most(self.period) && self.votes.count_ones() >= 3 { self.later += 1; self.clear_votes(); }
        else if self.later > self.least && self.spare >= 16 { self.later -= 1; self.clear_votes(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `n` frames whose pictures are ready `work` after they were given, onto a 60 Hz glass
    /// with a 10 ms lead: the refresh each was shown at, less the one it asked for.
    fn run(p: &mut Pace, first: u32, n: u32, work: u64) -> Vec<i64> {
        const LEAD: u64 = 10_000_000;
        (first..first + n).map(|i| {
            let beat = 1_000_000_000 + i as u64 * period();
            let asked = beat + period() + LEAD; // a refresh after the frame's beat, on the glass
            let after = p.not_before(i, asked, beat, LEAD, period());
            let ready = beat + work;
            let mut glass = asked;
            while glass < after || glass < ready + LEAD { glass += period(); }
            p.shown(&Shown { swap: i, glass, lead: LEAD, age: glass - beat, transit: work });
            (glass - asked) as i64 / period() as i64
        }).collect()
    }

    #[test]
    fn a_picture_swapped_twice_gives_both_signals_before_it_is_read() {
        let swap = |id, wait, signal| Swap { id, surface: 1, asked: 0, given: 0, waits: vec![wait], signals: vec![signal] };
        // As iOS 27.3 froze: 2940 is read, 2941 shows the same picture, 2942 another surface's; 2943 is a new picture of the first.
        let next = [swap(2941, (1, 2854), (1, 2856)), swap(2942, (2, 2933), (2, 2934)), swap(2943, (1, 2857), (1, 2858))].into();
        let mut q = Queue { started: true, next, busy: true, given: vec![(1, 2855)] };
        assert_eq!(q.repeated(), [(1, 2856)]);
        assert_eq!(q.repeated(), []);
        assert_eq!(q.next.iter().map(|s| s.signals.len()).collect::<Vec<_>>(), [0, 1, 1]);
        q.given.clear(); // nothing is read
        q.next.push_back(swap(2944, (1, 2857), (1, 2859)));
        assert_eq!(q.repeated(), []);
    }

    #[test]
    fn the_screen_is_the_chosen_one() {
        let s = parse("786x1704@2 island").unwrap();
        assert_eq!((s, s.ppi()), (Screen { w: 786, h: 1704, scale: 2, island: true, ipad: false, duo: false }, 309));
        assert_eq!(s.product(), [("island-notch-location", vec![1]), ("artwork-device-subtype", vec![2556]), ("display-corner-radius", vec![110, 2])]);
        assert_eq!(parse("1242x2760@3 island").unwrap().product()[2], ("artwork-device-subtype", vec![2796]));
        let xr = Screen { w: 828, h: 1792, scale: 2, island: false, ipad: false, duo: false };
        assert_eq!((parse("828x1792@2"), xr.product(), xr.ppi()), (Some(xr), vec![], 326));
        assert_eq!(parse("828x1840@2").unwrap().product(), vec![]);
        assert_eq!(parse("1080x2340@3").unwrap().product(), [("artwork-scale-factor", vec![3]), ("artwork-device-subtype", vec![2556]), ("display-corner-radius", vec![165, 3])]);
        let one = parse("414x920@1").unwrap();
        assert_eq!((one.product(), one.ppi()), (vec![], 326));
        assert!(["", "0x0@2", "828x1792", "828x1792@9"].iter().all(|s| parse(s).is_none()));
        let ipad = parse("1620x2160@2 ipad").unwrap();
        assert_eq!((ipad.w, ipad.h, ipad.ppi(), ipad.product()), (1620, 2160, 264, vec![]));
        assert!(parse("1620x3600@2 ipad").is_some());
        assert!(parse("1620x2160@2").is_none());
        assert_eq!(parse("1878x2670@3 duo").unwrap().ppi(), 430);
    }

    #[test]
    fn smooth_frames_hold_every_picture_as_long_as_chosen() {
        let mut p = Pace::holding(2);
        // A picture now and then late by a refresh is no stutter: all show two after the one asked for.
        for i in 0..20 {
            let l = run(&mut p, 1 + i * 6, 5, 2_000_000).into_iter().chain(run(&mut p, 6 + i * 6, 1, 25_000_000)).collect::<Vec<_>>();
            assert_eq!(l, [2; 6]);
        }
        assert_eq!(p.later, 2);
    }

    #[test]
    fn frames_that_keep_missing_their_refresh_get_one_more_and_give_it_back() {
        let mut p = Pace::NEW;
        assert!(run(&mut p, 1, 60, 5_000_000).iter().all(|&l| l == 0));
        assert_eq!(p.later, 0);
        let slow = run(&mut p, 61, 60, 20_000_000);
        assert_eq!(p.later, 1);
        assert!(slow[10..].iter().all(|&l| l == 1), "{slow:?}");
        let back = run(&mut p, 121, 90, 2_000_000);
        assert_eq!((p.later, &back[70..]), (0, &[0; 20][..]));
    }

    #[test]
    fn a_report_carries_the_swap_and_its_times_in_the_masks_order() {
        let mut f = info();
        f.queue = crate::hid::map_queue(QUEUE_BYTES).unwrap();
        (f.on, f.port, f.mask) = (true, 7, 3);
        f.ask(9, 1234);
        let glass = now_ns() - 1_000_000;
        assert_eq!(f.report(Shown { swap: 9, glass, lead: 4_000_000, age: 0, transit: 0 }), 7);
        let w = |i: usize| unsafe { ((f.queue + 16 + i * 8) as *const u64).read_unaligned() }; // after the entry's size
        assert_eq!((w(0), w(1), w(3)), (3, 9, 1234));
        #[cfg(not(target_arch = "aarch64"))]
        assert!(w(2).abs_diff((glass - 4_000_000) * 3 / 125) < 2400, "{} {}", w(2), (glass - 4_000_000) * 3 / 125);
        // One nothing told a time of: not before the last time told.
        let told = f.told;
        f.report(Shown { swap: 10, glass: 0, lead: 0, age: 0, transit: 0 });
        assert!(f.told >= told);
        *f = Info { queue: 0, port: 0, mask: 0, on: false, carried: false, untold: false, asked: [(0, 0); 64], leads: [0; 15], n_leads: 0, lead: 0, told: 0, glass: 0, pace: Pace::NEW };
    }
}
