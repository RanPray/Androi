//! Guest threads: bsdthread_create and the workqueue, each guest thread on its own host thread.
//! After iDroid's ikernel threads.cpp (GPL-3.0).

use super::{fast, log, vm};
use crate::shm;
use std::cell::Cell;
use std::sync::atomic::{AtomicI32, AtomicPtr, AtomicU32, AtomicU64, Ordering::{Relaxed, SeqCst}};

/// What bsdthread_register handed over: where threads start and where their TSD lives.
static START: AtomicU64 = AtomicU64::new(0);
static WQ_START: AtomicU64 = AtomicU64::new(0);
static PTHREAD_SIZE: AtomicU64 = AtomicU64::new(0);
static TSD_OFFSET: AtomicU64 = AtomicU64::new(0);
static PORT_OFFSET: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static NICE: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    /// Whether it draws the screen's frames.
    static FRAME: Cell<bool> = const { Cell::new(false) };
    /// This thread's port (the main thread keeps ipc::THREAD).
    static PORT: Cell<u32> = const { Cell::new(crate::ipc::THREAD) };
    /// A workqueue thread's memory base (0 for other threads): it parks there when it returns.
    static BASE: Cell<u64> = const { Cell::new(0) };
    static STOP: Cell<Option<&'static Stop>> = const { Cell::new(None) };
    /// Where on its host stack `androk_thread_back` finds the way back; 0 for the main thread.
    static HOME: Cell<u64> = const { Cell::new(0) };
}

/// How one thread stops another (thread_suspend), after iDroid's signals.cpp (GPL-3.0). JavaScript's
/// garbage collector reads the stacks of threads it stopped so, and libpas empties their caches.
#[derive(Default)]
pub struct Stop {
    tid: AtomicI32,
    pub signals: super::signal::Signals,
    /// thread_suspend calls whose thread_resume is still to come.
    count: AtomicU32,
    /// GUEST, CALL or HELD.
    at: AtomicU32,
    /// In a call or held: the registers it goes on with. None before a new thread runs.
    regs: AtomicPtr<fast::Regs>,
}
/// It runs guest code.
const GUEST: u32 = 0;
/// It is in a call; to stop it, HELD in this place is enough.
const CALL: u32 = 1;
/// It stands still, or will at the end of its call.
const HELD: u32 = 2;
/// This process's threads by port name.
static STOPS: std::sync::Mutex<std::collections::BTreeMap<u32, &'static Stop>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// A call of the guest begins, with these registers.
pub fn enter_call(r: &mut fast::Regs) {
    if let Some(s) = STOP.with(|s| s.get()) { s.regs.store(r, Relaxed); s.at.store(CALL, SeqCst); }
}
/// Back to guest code, once no other thread wants this one to stand still.
pub fn leave_call(r: &mut fast::Regs) {
    crate::ipc::stand_still();
    let Some(s) = STOP.with(|s| s.get()) else { return };
    if s.at.swap(GUEST, SeqCst) == HELD || s.count.load(SeqCst) > 0 { s.hold(r); }
    super::signal::leave(s, r);
}
/// This thread's; none for one of the host's own.
pub fn me() -> Option<&'static Stop> { STOP.with(|s| s.get()) }
/// The thread of this port name.
pub fn named(port: u32) -> Option<&'static Stop> { STOPS.lock().unwrap().get(&port).copied() }
/// The port names of all.
pub fn ports() -> Vec<u32> { STOPS.lock().unwrap().keys().copied().collect() }
/// The main thread when it is such a one, else the first that is.
pub fn first(such: impl Fn(&Stop) -> bool) -> Option<&'static Stop> {
    let main = unsafe { libc::getpid() };
    STOPS.lock().unwrap().values().filter(|s| such(s)).min_by_key(|s| s.tid.load(Relaxed) != main).copied()
}
/// Signal 40, from `Stop::stop`. Between guest code and a call the thread goes on, and is asked again.
pub extern "C" fn on_stop(_: i32, _: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    let m = unsafe { &mut (*(ctx as *mut libc::ucontext_t)).uc_mcontext };
    let Some(s) = STOP.with(|s| s.get()) else { return };
    if vm::inside(m.pc, 4) && s.at.load(SeqCst) == GUEST && s.count.load(SeqCst) > 0 {
        let r = unsafe { &mut *(std::ptr::addr_of_mut!(m.regs) as *mut fast::Regs) };
        s.hold(r);
        // One sent while it stood still found it in no guest code, and may not be told again.
        super::signal::leave(s, r);
    }
}

impl Stop {
    /// The stack pointer of the call it is in.
    pub fn sp(&self) -> u64 { unsafe { self.regs.load(Relaxed).as_ref() }.map_or(0, |r| r.sp) }
    pub fn in_guest(&self) -> bool { self.at.load(SeqCst) == GUEST }
    /// Sends its host thread a signal; false when that has ended.
    pub fn signal(&self, sig: i32) -> bool { unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), self.tid.load(SeqCst), sig) == 0 } }
    fn hold(&self, r: *mut fast::Regs) {
        loop {
            self.regs.store(r, Relaxed);
            self.at.store(HELD, SeqCst);
            shm::wake_all(&self.at);
            loop { match self.count.load(SeqCst) { 0 => break, n => { shm::wait(&self.count, n, None); } } }
            self.at.store(GUEST, SeqCst);
            // One that suspended it just now may have taken HELD for an answer.
            if self.count.load(SeqCst) == 0 { return; }
        }
    }
    /// The thread, another than this, stands still when this returns 0.
    fn stop(&self) -> u32 {
        self.count.fetch_add(1, SeqCst);
        let t = std::time::Instant::now();
        while t.elapsed().as_secs() < 1 {
            if !matches!(self.at.compare_exchange(CALL, HELD, SeqCst, SeqCst), Err(GUEST)) { return 0; }
            if !self.signal(40) { self.go(); return 37; } // KERN_TERMINATED
            shm::wait(&self.at, GUEST, Some(std::time::Duration::from_millis(2)));
        }
        log(&format!("androk: thread {} did not stop in a second", self.tid.load(SeqCst)));
        self.go();
        5 // KERN_FAILURE
    }
    fn go(&self) -> u32 {
        match self.count.fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1)) {
            Ok(1) => { shm::wake_all(&self.count); 0 }
            Ok(_) => 0,
            Err(_) => 5, // KERN_FAILURE: not suspended
        }
    }
}

/// thread_suspend and thread_resume on one of this process's threads, without the kernel lock: its call may need that.
pub fn suspend(name: u32) -> u32 {
    let Some(s) = STOPS.lock().unwrap().get(&name).copied() else { return 37 };
    if name == port() { s.count.fetch_add(1, SeqCst); return 0; } // stops as this call ends
    s.stop()
}
pub fn resume(name: u32) -> u32 { STOPS.lock().unwrap().get(&name).map_or(37, |s| s.go()) }

/// thread_get_state(ARM_THREAD_STATE64): x0 to x30, sp, pc, cpsr, and a flag that says the pointers are not signed.
pub fn state(name: u32) -> Result<[u32; 68], u32> {
    // Held to the end: a thread that ends takes itself off this list before its stack goes.
    let l = STOPS.lock().unwrap();
    let s = l.get(&name).ok_or(37u32)?;
    let mine = name == port();
    if !mine { match s.stop() { 0 => {} e => return Err(e) } }
    let r = unsafe { (s.regs.load(Relaxed) as *const [u32; 68]).as_ref() }.map(|r| { let mut v = *r; v[67] = 1; v });
    if !mine { s.go(); }
    r.ok_or(5)
}

/// thread_info: a flavor's words, after iDroid's thread_info_port. iOS's software H.264 decoder gives up on
/// a thread whose basic info names no policy, and frees what the thread works with.
pub fn info(name: u32, flavor: u32) -> Result<Vec<u32>, u32> {
    const TIMESHARE: u32 = 1;
    let (tid, count, at) = STOPS.lock().unwrap().get(&name).map(|s| (s.tid.load(SeqCst), s.count.load(SeqCst), s.at.load(SeqCst))).ok_or(37u32)?;
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime((!tid << 3) | 6, &mut t) }; // the CPU time of a thread (CPUCLOCK_PERTHREAD | CPUCLOCK_SCHED)
    let (sec, ns) = (t.tv_sec as u64, t.tv_nsec as u64);
    let state = if count > 0 { 2 } else if at == CALL && name != port() { 3 } else { 1 }; // stopped, waiting, running
    let wide = |v: &[u64]| v.iter().flat_map(|v| [*v as u32, (*v >> 32) as u32]).collect::<Vec<_>>();
    Ok(match flavor {
        3 => vec![sec as u32, (ns / 1000) as u32, 0, 0, 0, TIMESHARE, state, 0, count, 0], // THREAD_BASIC_INFO
        4 => { // THREAD_IDENTIFIER_INFO: its id, its TSD, where that names its dispatch queue (__PTK_LIBDISPATCH_KEY0, 20)
            let tsd = self::state(name).map_or(0, |r| r[36] as u64 | (r[37] as u64) << 32);
            wide(&[tid as u64, tsd, if tsd == 0 { 0 } else { tsd + 160 }])
        }
        5 => { // THREAD_EXTENDED_INFO, without a name
            let mut v = wide(&[sec * 1_000_000_000 + ns, 0]);
            v.extend([0, TIMESHARE, state, 0, 0, 31, 31, 63]);
            v.resize(28, 0);
            v
        }
        10 => vec![63, 31, 31, 0, u32::MAX], // THREAD_SCHED_TIMESHARE_INFO
        11 | 12 => return Err(28), // the other policies' infos: KERN_INVALID_POLICY
        _ => return Err(4),
    })
}

/// The main thread, about to run its first guest code.
pub fn main_thread() {
    let s: &'static Stop = Box::leak(Box::default());
    s.tid.store(unsafe { libc::getpid() }, Relaxed);
    STOP.with(|c| c.set(Some(s)));
    STOPS.lock().unwrap().insert(port(), s);
}

pub fn still() -> Option<impl Sized> { Some((THREADS.try_lock().ok()?, STOPS.try_lock().ok()?, IDLE.try_lock().ok()?, TAKEN.try_lock().ok()?)) }
/// In a fork's child: the thread that forked is its only one, and its first.
pub fn alone() {
    THREADS.lock().unwrap().clear();
    STOPS.lock().unwrap().clear();
    IDLE.lock().unwrap().clear();
    TAKEN.lock().unwrap().clear();
    PORT.with(|p| p.set(crate::ipc::THREAD));
    BASE.with(|b| b.set(0));
    let Some(s) = me() else { return };
    s.tid.store(unsafe { libc::getpid() }, Relaxed);
    s.count.store(0, Relaxed);
    super::signal::alone(s);
    STOPS.lock().unwrap().insert(port(), s);
}

/// Work for a parked workqueue thread: flags, event list, count, stack pointer, and what to set up first.
struct Job { flags: u64, list: u64, n: u64, sp: u64, init: Box<dyn FnOnce() + Send> }
type Slot = std::sync::mpsc::Sender<Job>;
/// Parked workqueue threads, by memory base, and those handed out but not started yet.
static IDLE: std::sync::Mutex<Vec<(u64, Slot)>> = std::sync::Mutex::new(Vec::new());
static TAKEN: std::sync::Mutex<Vec<(u64, Slot)>> = std::sync::Mutex::new(Vec::new());
/// This process's threads by port name: the Linux thread (0 until it runs) and the niceness of a fixed
/// priority, which the thread's maker may set before it runs.
static THREADS: std::sync::Mutex<std::collections::BTreeMap<u32, (i32, Option<i32>)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
/// POSIX_SPAWN_PROC_TYPE_*: 0x100 and 0x200 an app, 0x500 a daemon that only works in the background.
static KIND: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn kind() -> u32 { KIND.load(Relaxed) }
/// XNU starts an app's main thread at user-interactive QoS (6), a daemon's at the legacy class (4).
fn main_qos() -> u32 { if matches!(kind(), 0x100 | 0x200) { 6 } else { 4 } }
pub fn port() -> u32 { PORT.with(|p| p.get()) }

const TSD_BASE_SET: u64 = 0x0020_0000;
/// WQ_FLAG_THREAD_REUSE: libpthread keeps the pthread_t it set up the first time.
const REUSE: u64 = 0x0002_0000;
const WQ_STACK: u64 = 512 << 10;
const PTHREAD_T_OFFSET: u64 = 12 << 10;

/// Registers a guest thread starts with.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Regs { x: [u64; 6], x18: u64, sp: u64, pc: u64 }

/// bsdthread_register(thread_start, wqthread, pthread_size, data, data_size, ...)
pub fn register(a: [u64; 8]) -> u64 {
    START.store(a[0], Relaxed);
    WQ_START.store(a[1], Relaxed);
    PTHREAD_SIZE.store(a[2], Relaxed);
    if a[3] != 0 && a[4] >= 56 {
        let d = a[3] as *mut u8;
        unsafe {
            TSD_OFFSET.store(*(d.add(24) as *const u32) as u64, Relaxed);
            PORT_OFFSET.store(*(d.add(32) as *const u32) as u64, Relaxed);
            *(d.add(16) as *mut u64) = 1 << (8 + main_qos() - 1) | 0xff; // main_qos
            *(d.add(40) as *mut u64) = 0x1_6f00_0000; // stack_addr_hint
            *(d.add(48) as *mut u32) = 0x100; // mutex policy: ulock-based, first-fit
        }
    }
    // FINEPRIO | BSDTHREADCTL | SETSELF | QOS_MAINTENANCE | DISPATCHFUNC | KEVENT | WORKLOOP | QOS_DEFAULT:
    // launchd uses workloops either way, and only with WORKLOOP does libdispatch register their function.
    0x4000_00DF
}

/// A thread's QoS as Linux niceness, after iDroid's qos_nice.h (GPL-3.0): the screen's threads go
/// before background work, which else shares the cores evenly with them.
fn nice(qos: u32) { set_nice(nice_of(qos)) }
fn set_nice(n: i32) {
    // Going back up takes RLIMIT_NICE (Android gives every process 40); without it nothing changes.
    static USABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*USABLE.get_or_init(|| unsafe { let mut l: libc::rlimit = std::mem::zeroed(); libc::getrlimit(libc::RLIMIT_NICE, &mut l) == 0 && l.rlim_cur >= 27 }) { return; }
    let n = if FRAME.with(|f| f.get()) { FRAME_NICE } else { ranked(n) };
    if NICE.with(|c| c.replace(n)) != n { unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, n) }; }
}
/// What the GPU host gives its own threads and those that carry the screen's frames.
const FRAME_NICE: i32 = -8;
/// This thread draws the screen's frames: it stays there, whatever iOS asks for it later.
pub fn frame() { frame_thread(true) }
/// `draws`: it does the frame's work, and does not only wait for a word of it.
fn frame_thread(draws: bool) {
    FRAME.with(|f| f.set(true));
    THREADS.lock().unwrap().entry(port()).or_insert((unsafe { libc::gettid() }, None)).1 = Some(FRAME_NICE);
    set_nice(FRAME_NICE);
    if let Err(e) = fast_core() { log(&format!("androk: this kernel has no floor for the screen's threads: {e}")); if draws || fast_ones() > 2 { keep_to(false); } }
}
/// This thread hears from the GPU what is done, and the next frame waits for that: at an ordinary priority iOS 27's many programs
/// kept it from a CPU for up to 40 ms on the Poco F7. A widget's or a daemon's stays with its program.
pub fn hears_the_gpu() {
    if !FRAME.with(|f| f.get()) && NICE_BASE.load(Relaxed) == 0 { frame_thread(false); }
}
/// This thread of androk's own hands the whole program its events. A new thread has its creator's niceness: begun by one that does
/// background work, it did that for good after all the rest. After iDroid's helper threads (GPL-3.0).
pub fn helper() { unpin(); set_nice(-6); }
/// Asks the scheduler to run this thread where it is fast (a utilization floor, of 1024). A phone whose power
/// service takes no performance hints (Poco F5) leaves the screen's threads on a small core when all are busy.
/// 700 is about what a Pixel's gives them while frames run long (reims' frame_hint.hpp); all of a CPU would only heat.
const FLOOR: u32 = 700;
fn fast_core() -> std::io::Result<()> {
    // struct sched_attr: size, policy, flags (keep policy, keep parameters, UTIL_CLAMP_MIN), nice, priority, runtime,
    // deadline, period, the floor and the ceiling.
    let a: [u32; 14] = [56, 0, 0x8 | 0x10 | 0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, FLOOR, 0];
    if unsafe { libc::syscall(libc::SYS_sched_setattr, 0, a.as_ptr(), 0) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}
fn nice_of(qos: u32) -> i32 { match qos { 1 | 2 => 6, 3 => 2, 5 => -2, 6 => -4, _ => 0 } }
/// A scheduler priority as niceness. An app's main thread has 47, the compositor's threads 54 and 55.
fn nice_of_pri(p: i32) -> i32 { match p { ..=4 => 6, 5..=20 => 2, 21..=36 => 0, 37..=46 => -2, 47 => -4, _ => -6 } }
/// What thread_policy (policy, count, base priority) or thread_policy_set (flavor, count, first word) asks for.
fn policy(id: u32, a: [i32; 3]) -> Option<i32> {
    match (id, a[0]) {
        (3616, _) if a[1] > 0 => Some(nice_of_pri(a[2])),
        (3617, 1) if a[1] == 0 => Some(0),                       // THREAD_STANDARD_POLICY: real-time no more
        (3617, 2 | 10) => Some(-6),                              // THREAD_TIME_CONSTRAINT_POLICY
        (3617, 3) if a[1] > 0 => Some(nice_of_pri(31 + a[2])),   // THREAD_PRECEDENCE_POLICY, from the default 31
        (3617, 9) if a[1] > 0 => Some(nice_of(a[2] as u32)),     // THREAD_QOS_POLICY
        _ => None,
    }
}
/// thread_policy(_set) on thread port `name`. Another process's threads stay as they are.
pub fn set_policy(id: u32, name: u32, a: [i32; 3]) {
    let Some(n) = policy(id, a) else { return };
    if name == port() { return set_nice(n); }
    if let Some(t) = THREADS.lock().unwrap().get_mut(&name) {
        if t.1 == Some(FRAME_NICE) { return; }
        t.1 = Some(n);
        if t.0 != 0 { unsafe { libc::setpriority(libc::PRIO_PROCESS, t.0 as libc::id_t, ranked(n)) }; }
    }
}
/// The QoS class (1 to 6) in a pthread priority; 0: none.
fn qos_of(pp: u64) -> u32 {
    if pp & 0x2200_0000 != 0 { return 0; } // a scheduler priority, or the event manager
    match (pp >> 8) & 0x3f { 0 => 0, b => b.trailing_zeros() + 1 }
}
/// bsdthread_ctl SET_SELF: flags 1 sets the QoS. 4 (fixed priority) only stops it from decaying in
/// XNU: the priority stays what it is.
pub fn set_self(pp: u64, flags: u64) {
    if flags & 1 != 0 && qos_of(pp) != 0 { nice(qos_of(pp)); }
}
pub fn background(on: bool) { nice(if on { 2 } else { 0 }); }
/// Added to every thread's niceness: an app extension (widgets, the dozens Settings indexes at its
/// first start) and a background daemon go after the app on the screen. A web page is an extension too,
/// but it is what Safari shows.
static NICE_BASE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// This program shows the screen.
static SHOWS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn shows(program: &str) -> bool { program.ends_with("/SpringBoard.app/SpringBoard") || program.ends_with("/usr/libexec/backboardd") }
fn ranked(n: i32) -> i32 { rank(n, SHOWS.load(Relaxed), NICE_BASE.load(Relaxed)) }
/// A thread's niceness in its program. A frame also waits for the ordinary threads of the programs that show the screen: at the
/// apps' own rank those stood in line for 40 to 100 ms of each second on the Poco F7 (iOS 27). Background work keeps its place.
fn rank(n: i32, shows: bool, base: i32) -> i32 { if shows && (-3..=0).contains(&n) { -4 } else { n + base } }
/// A process starts at its type's niceness, whatever thread spawned it.
pub fn nice_reset(program: &str, kind: u32) {
    KIND.store(kind, Relaxed);
    NICE_BASE.store(base_of(program, kind), Relaxed);
    SHOWS.store(shows(program), Relaxed);
    NICE.with(|c| c.set(i32::MIN));
    nice(main_qos());
    if aside(program) { keep_to(true); }
    crate::shm::WATCHES.store(base_of(program, kind) == 0 && !aside(program), Relaxed);
}
/// Work nobody waits for that keeps whole CPUs busy after a start of iOS 27: 80 % each on the Poco F7, while backboardd's
/// threads stood in line for a CPU and the screen got half its frames. Last in the line was not enough.
/// Not iconservicesagent: SpringBoard and the widgets waited up to 83 s for its icons on a Dimensity 8350, and it keeps what it drew.
fn aside(program: &str) -> bool {
    let name = program.rsplit('/').next().unwrap_or("");
    // The last two unpack Siri's downloads and build its suggestions: 90 % of a CPU each on a Galaxy A36.
    matches!(name, "BackgroundShortcutRunner" | "STExtractionService" | "IntelligencePlatformComputeService"
        // These learn habits, plan background work and index: 100 % of a CPU together on the Poco F7 with iOS 27.
        | "dasd" | "duetexpertd" | "linkd" | "searchpartyd" | "triald" | "biomed") || program.contains(".appex/") && name.contains("Widget") && !wallpaper(name)
}
/// An extension that draws a wallpaper: PhotosClockPoster, WeatherFace, WidgetFaceExtension.
fn wallpaper(name: &str) -> bool { name.contains("Poster") || name.ends_with("Face") || name.ends_with("FaceExtension") }
/// Each core's top speed.
fn speeds() -> &'static [Option<u32>] {
    static S: std::sync::OnceLock<Vec<Option<u32>>> = std::sync::OnceLock::new();
    S.get_or_init(|| (0..64).map(|cpu| std::fs::read_to_string(format!("/sys/devices/system/cpu/cpu{cpu}/cpufreq/cpuinfo_max_freq")).ok()?.trim().parse::<u32>().ok()).collect())
}
/// How many cores are not the slowest: two on a Helio G99, where every thread kept to them stands in line with the compositor.
fn fast_ones() -> usize { faster(speeds(), &slowest(speeds())).len() }
/// The cores this process's threads had before the first of them was kept to the fast ones.
static ALL_CORES: std::sync::OnceLock<libc::cpu_set_t> = std::sync::OnceLock::new();
/// Linux passes the cores that a thread is kept to on to those it starts: all that an app's main thread began, its workers too,
/// shared the two fast cores of a G99 while six stood idle. System calls only, for a fork's child as well.
pub fn unpin() {
    if let Some(all) = ALL_CORES.get() { unsafe { libc::sched_setaffinity(0, std::mem::size_of_val(all), all); } }
}
/// This thread stays on the phone's slowest cores (with those it starts: a process that has one thread yet), or off them: where the
/// scheduler takes no floor, the screen's threads ran on the 1.8 GHz cores of a Galaxy A36.
fn keep_to(slow_ones: bool) {
    let speeds = speeds();
    let mut cores = slowest(speeds);
    if cores.is_empty() { return; }
    cores = if slow_ones { slower_half(speeds, cores) } else { faster(speeds, &cores) };
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        // Never on a core that the app keeps iOS off (Exynos 990's M5, where iOS's programs end the phone's own kernel).
        let mut may: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(0, std::mem::size_of_val(&may), &mut may) != 0 { return; }
        cores.retain(|&c| libc::CPU_ISSET(c, &may));
        if cores.is_empty() { return; }
        for c in cores { libc::CPU_SET(c, &mut set); }
        if !slow_ones { ALL_CORES.get_or_init(|| may); }
        if libc::sched_setaffinity(0, std::mem::size_of_val(&set), &set) != 0 { log(&format!("androk: not kept to the {} cores: {}", if slow_ones { "slow" } else { "fast" }, std::io::Error::last_os_error())); }
    }
}
fn faster(speeds: &[Option<u32>], slow: &[usize]) -> Vec<usize> { (0..speeds.len()).filter(|c| speeds[*c].is_some() && !slow.contains(c)).collect() }
/// The cores of the lowest top speed; none when that is one core or all of them.
fn slowest(speeds: &[Option<u32>]) -> Vec<usize> {
    let Some(low) = speeds.iter().flatten().min() else { return vec![] };
    let slow: Vec<usize> = (0..speeds.len()).filter(|&c| speeds[c].as_ref() == Some(low)).collect();
    if slow.len() < 2 || slow.len() == speeds.iter().flatten().count() { vec![] } else { slow }
}
/// Those and the next slowest, half of the phone's cores at least. On the Poco F7's two slowest alone iOS 27's widgets missed the 10
/// seconds iOS gives them: it ended them and began again, 17 times in three minutes.
fn slower_half(speeds: &[Option<u32>], mut slow: Vec<usize>) -> Vec<usize> {
    let mut rest = faster(speeds, &slow);
    rest.sort_by_key(|&c| speeds[c]);
    let half = (slow.len() + rest.len()) / 2;
    while slow.len() < half { slow.push(rest.remove(0)); }
    slow
}
fn base_of(program: &str, kind: u32) -> i32 {
    // iOS 27 reads every app's actions again after a start: up to a whole CPU for 4 minutes on the Poco F7.
    // A wallpaper has 10 seconds to appear. Last in the line on the Poco F7, CollectionsPoster needed more, was ended and
    // began again, six times in two minutes; just behind the apps it is over at once.
    if program.contains(".appex/") && program.rsplit('/').next().is_some_and(wallpaper) { return 1; }
    if kind == 0x500 || program.ends_with("/BackgroundShortcutRunner") || program.contains(".appex/") && !program.contains("/com.apple.WebKit.") { 6 } else { 0 }
}

/// bsdthread_create(func, arg, stack, pthread, flags): libpthread always brings its own stack.
pub fn create(a: [u64; 8]) -> Result<u64, i32> {
    if a[4] & 0x0100_0000 == 0 { return Err(22); } // PTHREAD_START_CUSTOM
    let port = crate::ipc::thread_port();
    let flags = a[4] | 0x1000_0000; // TSD_BASE_SET
    let r = Regs { x: [a[3], port as u64, a[0], a[1], a[2], flags], x18: a[3] + TSD_OFFSET.load(Relaxed), sp: a[2], pc: START.load(Relaxed) };
    // PTHREAD_START_SETSCHED with a priority, or PTHREAD_START_QOSCLASS.
    let fixed = (a[4] & 0x0200_0000 != 0).then(|| nice_of_pri((a[4] & 0xffff) as i32));
    let qos = if fixed.is_none() && a[4] & 0x0800_0000 != 0 { qos_of(a[4] & 0xff_ffff) } else { 0 };
    spawn(r, port, qos, fixed, a[4] & 0x2000_0000 != 0, Box::new(|| {}))?; // PTHREAD_START_SUSPENDED: until its thread_resume
    Ok(a[3])
}

/// workq_kernreturn(op, item, n, priority)
pub fn workq(a: [u64; 8]) -> Result<u64, i32> {
    match a[0] {
        0x20 | 0x30 => { // QUEUE_REQTHREADS(n, priority)
            for _ in 0..a[2].min(64) { worker(upcall_flags(a[3]))?; }
            Ok(0)
        }
        // THREAD_RETURN, KEVENT_RETURN, WORKLOOP_RETURN: the worker is done.
        0x40 | 0x100 => { super::kevent::returned(a[1], a[2]); park() }
        0x04 => park(),
        0x10 | 0x80 | 0x400 => Ok(0), // NEWSPISUPP, SET_EVENT_MANAGER_PRIORITY, SETUP_DISPATCH
        0x200 => Ok(0),              // SHOULD_NARROW: no
        op => { log(&format!("androk: workq_kernreturn op {op:#x} missing")); Err(45) }
    }
}

fn upcall_flags(pp: u64) -> u64 {
    let bits = (pp >> 8) & 0x3fff;
    let qos = if bits != 0 { bits.trailing_zeros() as u64 + 1 } else { 4 };
    let mut f = 0x0004_0000 | 0x0000_4000 | qos; // NEWSPI | PRIO_QOS
    if pp & 0x8000_0000 != 0 { f |= 0x0001_0000; } // OVERCOMMIT
    if pp & 0x0800_0000 != 0 { f |= 0x0100_0000; } // cooperative pool
    f
}

fn stack_size() -> u64 { vm::round(WQ_STACK + vm::PAGE + PTHREAD_T_OFFSET + PTHREAD_SIZE.load(Relaxed)) }

/// A workqueue thread's memory: guard page, stack, then its pthread_t. Returns the base.
fn new_stack() -> Option<u64> {
    // A parked thread comes with its memory: start() hands it the work.
    if let Some(t) = IDLE.lock().unwrap().pop() { let b = t.0; TAKEN.lock().unwrap().push(t); return Some(b); }
    let base = vm::alloc(stack_size(), vm::PAGE)?;
    let p = unsafe { libc::mmap(base as _, stack_size() as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) };
    if p == libc::MAP_FAILED { return None; }
    unsafe { libc::mprotect(base as _, vm::PAGE as usize, libc::PROT_NONE) }; // guard
    Some(base)
}
fn pthread_of(base: u64) -> u64 { base + WQ_STACK + vm::PAGE + PTHREAD_T_OFFSET }

/// A workqueue thread, entering _pthread_wqthread.
fn worker(flags: u64) -> Result<(), i32> {
    let base = new_stack().ok_or(12)?;
    start(base, flags, 0, 0, pthread_of(base) & !15, Box::new(|| {}))
}

/// A kevent thread's memory: (base, event list, start of the message area below it).
pub fn kevent_stack() -> Option<(u64, u64, u64)> {
    let base = new_stack()?;
    let list = pthread_of(base) - 16 * 72;
    Some((base, list, list - (32 << 10)))
}
pub fn free_stack(base: u64) {
    let t = { let mut k = TAKEN.lock().unwrap(); k.iter().position(|t| t.0 == base).map(|i| k.swap_remove(i)) };
    match t { Some(t) => IDLE.lock().unwrap().push(t), None => { vm::release(base, stack_size()); } }
}

/// Starts a kevent thread with n events at list; its stack begins below the message area. `pp`: the
/// priority its workloop asked for, 0 for none.
pub fn start_kevent(base: u64, list: u64, n: u64, kind: u64, pp: u64, init: Box<dyn FnOnce() + Send>) {
    // NEWSPI | PRIO_QOS, KEVENT and maybe WORKLOOP; the stack starts below the message area.
    let sp = (list - (32 << 10)) & !15;
    // The event manager carries no QoS.
    let qos = if kind & 0x0010_0000 != 0 { 0 } else { 0x0000_4000 | match qos_of(pp) { 0 => 4, q => q as u64 } };
    if start(base, 0x0004_0000 | qos | kind, list, n, sp, init).is_err() { log("androk: kevent thread failed"); }
}

fn start(base: u64, flags: u64, list: u64, n: u64, sp: u64, init: Box<dyn FnOnce() + Send>) -> Result<(), i32> {
    let t = { let mut k = TAKEN.lock().unwrap(); k.iter().position(|t| t.0 == base).map(|i| k.swap_remove(i)) };
    if let Some((_, tx)) = t {
        if tx.send(Job { flags, list, n, sp, init }).is_ok() { return Ok(()); }
        return Err(35); // the parked thread is gone: shortcut, its memory is not taken back
    }
    let port = crate::ipc::thread_port();
    let me = pthread_of(base);
    let r = Regs { x: [me, port as u64, base + vm::PAGE, list, flags | TSD_BASE_SET, n], x18: me + TSD_OFFSET.load(Relaxed), sp, pc: WQ_START.load(Relaxed) };
    spawn(r, port, (flags & 0xff) as u32, None, false, init)
}

fn spawn(r: Regs, port: u32, qos: u32, fixed: Option<i32>, held: bool, init: Box<dyn FnOnce() + Send>) -> Result<(), i32> {
    // The guest's TSD holds its own thread port, as XNU writes it.
    unsafe { *((r.x18 + PORT_OFFSET.load(Relaxed)) as *mut u32) = port };
    let base = r.x[2].wrapping_sub(vm::PAGE);
    let wq = r.pc == WQ_START.load(Relaxed);
    THREADS.lock().unwrap().insert(port, (0, fixed));
    let s: &'static Stop = Box::leak(Box::new(Stop { count: (held as u32).into(), at: CALL.into(), signals: super::signal::Signals::new(wq), ..Stop::default() }));
    STOPS.lock().unwrap().insert(port, s);
    std::thread::Builder::new().stack_size(256 << 10).spawn(move || {
        PORT.with(|p| p.set(port));
        s.tid.store(unsafe { libc::gettid() }, SeqCst);
        STOP.with(|c| c.set(Some(s)));
        // Linux passes the maker's niceness on, and its cores.
        unpin();
        NICE.with(|c| c.set(i32::MIN));
        {
            let mut t = THREADS.lock().unwrap();
            let t = t.entry(port).or_default();
            t.0 = unsafe { libc::gettid() };
            set_nice(t.1.unwrap_or(nice_of(qos)));
        }
        if wq { BASE.with(|b| b.set(base)); }
        init();
        // Made inside the SIGSYS handler, the thread starts with SIGSYS blocked: a trapped call would kill it.
        unsafe { let mut none: libc::sigset_t = std::mem::zeroed(); libc::sigemptyset(&mut none); libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut()) };
        super::altstack();
        unsafe { androk_thread_run(HOME.with(|h| h.as_ptr()), &r) };
        // Back from exit_thread: the host ends the thread and frees its stack and thread-locals.
        super::free_altstack();
    }).map(|_| ()).map_err(|_| { THREADS.lock().unwrap().remove(&port); STOPS.lock().unwrap().remove(&port); 35 }) // EAGAIN
}

/// bsdthread_terminate(stack, size, port, sem) and the end of a workqueue thread.
pub fn terminate(a: [u64; 8]) -> Result<u64, i32> {
    STOPS.lock().unwrap().remove(&port());
    // For a worker too this is all of its memory, guard page included (_pthread_wqthread_setup's freeaddr).
    if a[0] != 0 && a[1] != 0 { vm::release(a[0], vm::round(a[1])); }
    exit_thread()
}

/// A returning workqueue thread waits for more work (as XNU parks it), and ends after a minute without any.
fn park() -> ! {
    let base = BASE.with(|b| b.get());
    if base == 0 { exit_thread() }
    let job = wait_for_a_job(base);
    nice((job.flags & 0xff) as u32);
    (job.init)();
    let me = pthread_of(base);
    let r = Regs { x: [me, port() as u64, base + vm::PAGE, job.list, job.flags | TSD_BASE_SET | REUSE, job.n], x18: me + TSD_OFFSET.load(Relaxed), sp: job.sp, pc: WQ_START.load(Relaxed) };
    // We are inside the SIGSYS handler: let the next trapped call in.
    unsafe { let mut none: libc::sigset_t = std::mem::zeroed(); libc::sigemptyset(&mut none); libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut()); enter(&r) }
}

/// By itself, as park never returns: what it still held there stayed for good (3 KB each time a worker rested).
fn wait_for_a_job(base: u64) -> Job {
    let (tx, rx) = std::sync::mpsc::channel::<Job>();
    IDLE.lock().unwrap().push((base, tx));
    // The next piece of work often follows at once.
    if let Some(j) = crate::shm::watch(u32::MAX, None, || rx.try_recv().ok()) { return j; }
    match rx.recv_timeout(std::time::Duration::from_secs(60)) {
        Ok(j) => j,
        Err(_) => {
            let mine = { let mut i = IDLE.lock().unwrap(); i.iter().position(|t| t.0 == base).map(|k| i.swap_remove(k)) };
            // As XNU ends an idle one: up once more with WORKQ_EXIT_THREAD_NKEVENT, and libpthread runs the
            // thread's destructors. WebKit's allocator suspends every thread that has a cache of it, and
            // crashed on one that was gone without a word.
            if mine.is_some() { Job { flags: 0x4000 | 4, list: 0, n: u64::MAX, sp: pthread_of(base) & !15, init: Box::new(|| {}) } }
            else { match rx.recv() { Ok(j) => j, Err(_) => exit_thread() } } // handed out just now
        }
    }
}

fn exit_thread() -> ! {
    STOPS.lock().unwrap().remove(&port());
    if unsafe { libc::gettid() == libc::getpid() } {
        loop { unsafe { libc::pause() }; } // the main thread: exiting it would leave a zombie
    }
    THREADS.lock().unwrap().remove(&port());
    super::kevent::thread_exited(port());
    let home = HOME.with(|h| h.get());
    if home != 0 { unsafe { androk_thread_back(home) } }
    unsafe { libc::syscall(libc::SYS_exit, 0) };
    unreachable!()
}

// androk_thread_run(home, r) goes into the guest's thread and returns when that calls androk_thread_back(*home),
// from whatever stack it is on: what a function must keep, and x18, are on the host's stack in between.
std::arch::global_asm!(
    ".globl androk_thread_run", ".hidden androk_thread_run", ".type androk_thread_run, %function", ".p2align 4",
    "androk_thread_run:",
    "sub sp, sp, #176",
    "stp x19, x20, [sp]", "stp x21, x22, [sp, #16]", "stp x23, x24, [sp, #32]", "stp x25, x26, [sp, #48]", "stp x27, x28, [sp, #64]",
    "stp x29, x30, [sp, #80]", "stp d8, d9, [sp, #96]", "stp d10, d11, [sp, #112]", "stp d12, d13, [sp, #128]", "stp d14, d15, [sp, #144]",
    "str x18, [sp, #160]",
    "mov x9, sp", "str x9, [x0]", "mov x0, x1", "bl {begin}", "brk #1",
    ".globl androk_thread_back", ".hidden androk_thread_back", ".type androk_thread_back, %function", ".p2align 4",
    "androk_thread_back:",
    "mov sp, x0",
    "ldp x19, x20, [sp]", "ldp x21, x22, [sp, #16]", "ldp x23, x24, [sp, #32]", "ldp x25, x26, [sp, #48]", "ldp x27, x28, [sp, #64]",
    "ldp x29, x30, [sp, #80]", "ldp d8, d9, [sp, #96]", "ldp d10, d11, [sp, #112]", "ldp d12, d13, [sp, #128]", "ldp d14, d15, [sp, #144]",
    "ldr x18, [sp, #160]",
    "add sp, sp, #176", "ret",
    begin = sym begin,
);
extern "C" {
    fn androk_thread_run(home: *mut u64, r: *const Regs);
    fn androk_thread_back(home: u64) -> !;
}
unsafe extern "C" fn begin(r: *const Regs) -> ! { enter(&*r) }

unsafe fn enter(r: &Regs) -> ! {
    // Behind the registers no record of the vector ones (signal::vectors looks for it there): a thread begins without.
    #[repr(C)]
    struct Begin { m: fast::Regs, none: [u64; 2] }
    let mut b = Begin { m: fast::Regs { regs: [0; 31], sp: r.sp, pc: r.pc, pstate: 0 }, none: [0; 2] };
    b.m.regs[..6].copy_from_slice(&r.x);
    b.m.regs[18] = r.x18;
    leave_call(&mut std::hint::black_box(&mut b).m);
    let (m, _) = (&b.m, &b.none);
    // Into its start, or first into the handler of a signal that was there already.
    std::arch::asm!(
        "mov sp, {sp}", "mov x18, {tp}", "mov x29, xzr", "mov x30, {lr}",
        "br {pc}",
        sp = in(reg) m.sp, tp = in(reg) m.regs[18], pc = in(reg) m.pc, lr = in(reg) m.regs[30],
        in("x0") m.regs[0], in("x1") m.regs[1], in("x2") m.regs[2], in("x3") m.regs[3], in("x4") m.regs[4], in("x5") m.regs[5],
        options(noreturn)
    )
}

/// A thread at `pc` with a stack that ends at `sp`.
#[cfg(test)]
pub fn run_for_test(port: u32, pc: u64, sp: u64) {
    let tsd = Box::leak(Box::new([0u64; 8])).as_ptr() as u64;
    spawn(Regs { x18: tsd, sp, pc, ..Regs::default() }, port, 0, None, false, Box::new(|| {})).unwrap();
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_floor_is_the_schedulers_to_take() {
        match super::fast_core() {
            Ok(()) => {
                let mut a = [0u32; 14];
                assert_eq!(unsafe { libc::syscall(libc::SYS_sched_getattr, 0, a.as_mut_ptr(), 56, 0) }, 0);
                assert_eq!((a[0], a[12]), (56, super::FLOOR));
            }
            // A kernel without uclamp, or QEMU: refused as a whole, nothing else changed.
            Err(e) => assert!(matches!(e.raw_os_error(), Some(libc::EOPNOTSUPP | libc::EINVAL | libc::ENOSYS | libc::E2BIG)), "{e}"),
        }
    }
    #[test]
    fn a_suspended_thread_stands_still() {
        use super::{fast, vm, Regs, Stop, STOP, STOPS};
        // Guest code: add x0, x0, #1; b back.
        let page = 0x2_7100_0000u64;
        unsafe {
            let p = libc::mmap(page as _, vm::PAGE as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | 0x10_0000, -1, 0);
            assert_eq!(p as u64, page);
            *(page as *mut [u32; 2]) = [0x9100_0400, 0x17FF_FFFF];
            assert_eq!(libc::mprotect(p, vm::PAGE as usize, libc::PROT_READ | libc::PROT_EXEC), 0);
        }
        super::super::clear_cache(page, 8);
        super::super::handlers();
        let tsd = Box::leak(Box::new([0u64; 8])).as_ptr() as u64;
        let pause = || std::thread::sleep(std::time::Duration::from_millis(5));
        let x0 = |port| { let v = super::state(port).unwrap(); v[0] as u64 | (v[1] as u64) << 32 };
        super::spawn(Regs { x18: tsd, sp: page + 0x2000, pc: page, ..Regs::default() }, 0x7701, 0, None, true, Box::new(|| {})).unwrap();
        while super::state(0x7701).is_err() { pause(); } // it starts
        pause();
        assert_eq!(x0(0x7701), 0, "made suspended");
        assert_eq!((super::resume(0x7701), super::resume(0x7701)), (0, 5));
        // In a call, as sys::call does it.
        let s: &'static Stop = Box::leak(Box::default());
        STOPS.lock().unwrap().insert(0x7702, s);
        std::thread::spawn(move || {
            s.tid.store(unsafe { libc::gettid() }, super::SeqCst);
            STOP.with(|c| c.set(Some(s)));
            let mut m = fast::Regs { regs: [0; 31], sp: 0, pc: 0, pstate: 0 };
            loop { m.regs[0] += 1; super::enter_call(&mut m); super::leave_call(&mut m); }
        });
        while super::state(0x7702).is_err() { pause(); }
        for port in [0x7701, 0x7702] {
            for _ in 0..20 {
                let a = x0(port);
                while x0(port) <= a { pause(); } // it goes on between
                assert_eq!(super::suspend(port), 0);
                let b = x0(port);
                pause();
                assert_eq!(x0(port), b);
                assert_eq!(super::resume(port), 0);
            }
        }
        let v = super::state(0x7701).unwrap();
        assert!(v[64] as u64 | (v[65] as u64) << 32 == page || v[64] as u64 | (v[65] as u64) << 32 == page + 4);
        assert_eq!(super::suspend(0x7703), 37);
        let i = super::info(0x7701, 3).unwrap(); // it ran, by the policy iOS knows, and is not suspended
        assert!(i[0] as u64 * 1_000_000 + i[1] as u64 > 0 && (i[5], i[8]) == (1, 0), "{i:?}");
        let i = super::info(0x7702, 4).unwrap();
        assert_eq!(i[0], s.tid.load(super::SeqCst) as u32);
        assert_eq!((super::info(0x7703, 3), super::info(0x7701, 12)), (Err(37), Err(28)));
    }
    #[test]
    fn a_thread_that_ended_leaves_no_memory() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        extern "C" fn gone() { super::exit_thread() }
        let kb = || std::fs::read_to_string("/proc/self/status").unwrap().lines().find_map(|l| l.strip_prefix("VmSize:")?.trim_end_matches("kB").trim().parse::<u64>().ok()).unwrap();
        let (tsd, stack) = (Box::leak(Box::new([0u64; 8])).as_ptr() as u64, Box::leak(vec![[0u128; 1024]; 100].into_boxed_slice()));
        // Each has a stack of its own: a thread still runs on its stack for a moment after its name is gone.
        // Two stacks of 256 KB each stayed: 50 MB a round. The other tests map memory at the same time, but not in every round.
        let round = || {
            let before = kb();
            for s in stack.iter() {
                super::spawn(super::Regs { x18: tsd, sp: s.as_ptr_range().end as u64, pc: gone as *const () as u64, ..super::Regs::default() }, 0x77A1, 0, None, false, Box::new(|| {})).unwrap();
                while super::named(0x77A1).is_some() { std::thread::yield_now(); }
            }
            kb().saturating_sub(before)
        };
        let more: Vec<u64> = (0..8).map(|_| round()).collect();
        assert!(more.iter().any(|&m| m < 20 << 10), "{more:?} KB more a round");
    }
    #[test]
    fn ranks_of_the_screens_programs() {
        assert!(super::shows("/usr/libexec/backboardd") && super::shows("/System/Library/CoreServices/SpringBoard.app/SpringBoard"));
        assert!(!super::shows("/usr/libexec/runningboardd"));
        assert_eq!([-6, -4, -2, 0, 2, 6].map(|n| super::rank(n, true, 0)), [-6, -4, -4, -4, 2, 6]);
        assert_eq!([-4, 0, 2].map(|n| super::rank(n, false, 6)), [2, 6, 8]);
    }
    #[test]
    fn qos_to_nice() {
        // user-interactive, background, none, the event manager
        for (pp, n) in [(0x2000, -4), (0x200, 6), (0, 0), (0x0200_2000, 0)] { assert_eq!(super::nice_of(super::qos_of(pp)), n, "{pp:#x}"); }
    }
    #[test]
    fn policies_to_nice() {
        // pthread_setschedparam(SCHED_FIFO, 55) as QuartzCore's render server does, real-time, back to normal, importance 16, unknown
        for (id, a, n) in [(3616, [4, 1, 55], Some(-6)), (3616, [1, 1, 31], Some(0)), (3617, [2, 4, 1], Some(-6)), (3617, [1, 0, 0], Some(0)), (3617, [3, 1, 16], Some(-4)), (3617, [7, 1, 1], None)] {
            assert_eq!(super::policy(id, a), n, "{id} {a:?}");
        }
    }
    #[test]
    fn who_goes_last() {
        for (p, kind, n) in [("/System/Library/PrivateFrameworks/WorkflowKit.framework/XPCServices/BackgroundShortcutRunner.xpc/BackgroundShortcutRunner", 0x600, 6), ("/usr/libexec/lsd", 0x600, 0), ("/usr/libexec/x", 0x500, 6), ("/A.app/PlugIns/B.appex/B", 0x100, 6),
            ("/System/Library/ExtensionKit/Extensions/CollectionsPoster.appex/CollectionsPoster", 0x100, 1), ("/x/Stocks.app/PlugIns/StocksWidget.appex/StocksWidget", 0x100, 6),
            ("/System/Library/ExtensionKit/Extensions/WebContentExtension.appex/com.apple.WebKit.WebContent", 0x100, 0)] {
            assert_eq!(super::base_of(p, kind), n, "{p}");
        }
    }
    /// The affinity of a thread kept to some cores is not for the threads it starts.
    #[test]
    fn a_new_thread_has_all_cores() {
        let cores = || unsafe { let mut s: libc::cpu_set_t = std::mem::zeroed(); libc::sched_getaffinity(0, std::mem::size_of_val(&s), &mut s); s };
        let all = cores();
        if unsafe { libc::CPU_COUNT(&all) } < 2 { return; }
        std::thread::spawn(move || {
            super::ALL_CORES.get_or_init(|| all);
            let mut one: libc::cpu_set_t = unsafe { std::mem::zeroed() };
            unsafe { libc::CPU_SET((0..1024).find(|&c| libc::CPU_ISSET(c, &all)).unwrap(), &mut one); libc::sched_setaffinity(0, std::mem::size_of_val(&one), &one); }
            let (before, after) = std::thread::spawn(move || { let b = cores(); super::unpin(); (b, cores()) }).join().unwrap();
            assert!(unsafe { libc::CPU_EQUAL(&before, &one) && libc::CPU_EQUAL(&after, &all) });
        }).join().unwrap();
    }
    #[test]
    fn the_slow_cores_are_for_work_nobody_waits_for() {
        for (p, is) in [("/System/Library/CoreServices/iconservicesagent", false), ("/x/STExtractionService.xpc/STExtractionService", true), ("/private/var/x/Stocks.app/PlugIns/StocksWidget.appex/StocksWidget", true),
            ("/System/Library/CoreServices/SpringBoard.app/SpringBoard", false), ("/x/WebContentExtension.appex/com.apple.WebKit.WebContent", false)] {
            assert_eq!(super::aside(p), is, "{p}");
        }
        // Poco F7: two of 2.0 GHz, three of 3.0, two of 2.8, one of 3.2.
        let f7 = [20, 20, 30, 30, 30, 28, 28, 32].map(Some);
        assert_eq!(super::slowest(&f7), [0, 1]);
        let half = super::slower_half(&f7, vec![0, 1]);
        assert_eq!(half.len(), 4);
        let top = |c: &[usize]| c.iter().map(|&c| f7[c]).max();
        assert!(top(&half) <= super::faster(&f7, &half).iter().map(|&c| f7[c]).min());
        assert_eq!(super::slower_half(&[Some(20), Some(20), Some(20), Some(20), Some(20), Some(20), Some(22), Some(22)], (0..6).collect()).len(), 6); // a Helio G99
        assert!(super::wallpaper("WidgetFaceExtension") && super::wallpaper("WeatherFace") && !super::wallpaper("StocksWidget"));
        assert_eq!(super::faster(&f7, &[0, 1]), [2, 3, 4, 5, 6, 7]);
        assert_eq!((super::slowest(&[Some(20), Some(30), None]), super::slowest(&[Some(20); 4]), super::slowest(&[None; 4])), (vec![], vec![], vec![]));
    }
}
