//! Guest threads: bsdthread_create and the workqueue, each guest thread on its own host thread.
//! After iDroid's ikernel threads.cpp (GPL-3.0).

use super::{log, vm};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// What bsdthread_register handed over: where threads start and where their TSD lives.
static START: AtomicU64 = AtomicU64::new(0);
static WQ_START: AtomicU64 = AtomicU64::new(0);
static PTHREAD_SIZE: AtomicU64 = AtomicU64::new(0);
static TSD_OFFSET: AtomicU64 = AtomicU64::new(0);
static PORT_OFFSET: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static NICE: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    /// This thread's port (the main thread keeps ipc::THREAD).
    static PORT: Cell<u32> = const { Cell::new(crate::ipc::THREAD) };
    /// A workqueue thread's memory base (0 for other threads): it parks there when it returns.
    static BASE: Cell<u64> = const { Cell::new(0) };
}

/// Work for a parked workqueue thread: flags, event list, count, stack pointer, and what to set up first.
struct Job { flags: u64, list: u64, n: u64, sp: u64, init: Box<dyn FnOnce() + Send> }
type Slot = std::sync::mpsc::Sender<Job>;
/// Parked workqueue threads, by memory base, and those handed out but not started yet.
static IDLE: std::sync::Mutex<Vec<(u64, Slot)>> = std::sync::Mutex::new(Vec::new());
static TAKEN: std::sync::Mutex<Vec<(u64, Slot)>> = std::sync::Mutex::new(Vec::new());
pub fn port() -> u32 { PORT.with(|p| p.get()) }

const TSD_BASE_SET: u64 = 0x0020_0000;
/// WQ_FLAG_THREAD_REUSE: libpthread keeps the pthread_t it set up the first time.
const REUSE: u64 = 0x0002_0000;
const WQ_STACK: u64 = 512 << 10;
const PTHREAD_T_OFFSET: u64 = 12 << 10;

/// Registers a guest thread starts with.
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
            *(d.add(16) as *mut u64) = 1 << (8 + 4 - 1) | 0xff; // main_qos: legacy default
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
fn nice(qos: u32) {
    // Going back up takes RLIMIT_NICE (Android gives every process 40); without it nothing changes.
    static USABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*USABLE.get_or_init(|| unsafe { let mut l: libc::rlimit = std::mem::zeroed(); libc::getrlimit(libc::RLIMIT_NICE, &mut l) == 0 && l.rlim_cur >= 27 }) { return; }
    let n = nice_of(qos) + NICE_BASE.load(Relaxed);
    if NICE.with(|c| c.replace(n)) != n { unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, n) }; }
}
fn nice_of(qos: u32) -> i32 { match qos { 1 | 2 => 6, 3 => 2, 5 => -2, 6 => -4, _ => 0 } }
/// The QoS class (1 to 6) in a pthread priority; 0: none.
fn qos_of(pp: u64) -> u32 {
    if pp & 0x2200_0000 != 0 { return 0; } // a scheduler priority, or the event manager
    match (pp >> 8) & 0x3f { 0 => 0, b => b.trailing_zeros() + 1 }
}
/// bsdthread_ctl SET_SELF: flags 1 sets the QoS, 4 (fixed priority) opts out of it.
pub fn set_self(pp: u64, flags: u64) {
    if flags & 4 != 0 { nice(0); } else if flags & 1 != 0 && qos_of(pp) != 0 { nice(qos_of(pp)); }
}
pub fn background(on: bool) { nice(if on { 2 } else { 0 }); }
/// Added to every thread's niceness: an app extension (widgets, the dozens Settings indexes at its
/// first start) goes after the app on the screen.
static NICE_BASE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// A process starts at the normal niceness, whatever thread spawned it.
pub fn nice_reset(program: &str) {
    NICE_BASE.store(if program.contains(".appex/") { 6 } else { 0 }, Relaxed);
    NICE.with(|c| c.set(i32::MIN));
    nice(0);
}

/// bsdthread_create(func, arg, stack, pthread, flags): libpthread always brings its own stack.
pub fn create(a: [u64; 8]) -> Result<u64, i32> {
    if a[4] & 0x0100_0000 == 0 { return Err(22); } // PTHREAD_START_CUSTOM
    let port = crate::ipc::thread_port();
    let flags = (a[4] & !0x2000_0000) | 0x1000_0000; // not SUSPENDED; TSD_BASE_SET
    let r = Regs { x: [a[3], port as u64, a[0], a[1], a[2], flags], x18: a[3] + TSD_OFFSET.load(Relaxed), sp: a[2], pc: START.load(Relaxed) };
    let qos = if a[4] & 0x0800_0000 != 0 { qos_of(a[4] & 0xff_ffff) } else { 0 }; // PTHREAD_START_QOSCLASS
    spawn(r, port, Box::new(move || nice(qos)))?;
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

/// Starts a kevent thread with n events at list; its stack begins below the message area.
pub fn start_kevent(base: u64, list: u64, n: u64, kind: u64, init: Box<dyn FnOnce() + Send>) {
    // Default QoS (4), NEWSPI | PRIO_QOS, KEVENT and maybe WORKLOOP; the stack starts below the message area.
    let sp = (list - (32 << 10)) & !15;
    // The event manager carries no QoS.
    let qos = if kind & 0x0010_0000 != 0 { 0 } else { 0x0000_4000 | 4 };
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
    spawn(r, port, init)
}

fn spawn(r: Regs, port: u32, init: Box<dyn FnOnce() + Send>) -> Result<(), i32> {
    // The guest's TSD holds its own thread port, as XNU writes it.
    unsafe { *((r.x18 + PORT_OFFSET.load(Relaxed)) as *mut u32) = port };
    let base = r.x[2].wrapping_sub(vm::PAGE);
    let wq = r.pc == WQ_START.load(Relaxed);
    std::thread::Builder::new().stack_size(256 << 10).spawn(move || {
        PORT.with(|p| p.set(port));
        // Linux passes the maker's niceness on.
        NICE.with(|c| c.set(i32::MIN));
        nice(if wq { (r.x[4] & 0xff) as u32 } else { 0 });
        if wq { BASE.with(|b| b.set(base)); }
        init();
        // Made inside the SIGSYS handler, the thread starts with SIGSYS blocked: a trapped call would kill it.
        unsafe { let mut none: libc::sigset_t = std::mem::zeroed(); libc::sigemptyset(&mut none); libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut()) };
        super::altstack();
        unsafe { enter(&r) }
    }).map(|_| ()).map_err(|_| 35) // EAGAIN
}

/// bsdthread_terminate(stack, size, port, sem) and the end of a workqueue thread.
pub fn terminate(a: [u64; 8]) -> Result<u64, i32> {
    if a[0] != 0 && a[1] != 0 { vm::release(a[0], vm::round(a[1])); }
    exit_thread()
}

/// A returning workqueue thread waits for more work (as XNU parks it), and ends after a minute without any.
fn park() -> ! {
    let base = BASE.with(|b| b.get());
    if base == 0 { exit_thread() }
    let (tx, rx) = std::sync::mpsc::channel::<Job>();
    IDLE.lock().unwrap().push((base, tx));
    let job = match rx.recv_timeout(std::time::Duration::from_secs(60)) {
        Ok(j) => j,
        Err(_) => {
            let mine = { let mut i = IDLE.lock().unwrap(); i.iter().position(|t| t.0 == base).map(|k| i.swap_remove(k)) };
            if mine.is_some() { exit_thread() }
            match rx.recv() { Ok(j) => j, Err(_) => exit_thread() } // handed out just now
        }
    };
    nice((job.flags & 0xff) as u32);
    (job.init)();
    let me = pthread_of(base);
    let r = Regs { x: [me, port() as u64, base + vm::PAGE, job.list, job.flags | TSD_BASE_SET | REUSE, job.n], x18: me + TSD_OFFSET.load(Relaxed), sp: job.sp, pc: WQ_START.load(Relaxed) };
    // We are inside the SIGSYS handler: let the next trapped call in.
    unsafe { let mut none: libc::sigset_t = std::mem::zeroed(); libc::sigemptyset(&mut none); libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut()); enter(&r) }
}

fn exit_thread() -> ! {
    if unsafe { libc::gettid() == libc::getpid() } {
        loop { unsafe { libc::pause() }; } // the main thread: exiting it would leave a zombie
    }
    super::kevent::thread_exited(port());
    // shortcut: the guest stack stays (libpthread keeps the pthread_t on it in its thread list) and so
    // do the host thread's stack and thread-locals; park workers when churn costs too much.
    unsafe { libc::syscall(libc::SYS_exit, 0) };
    unreachable!()
}

unsafe fn enter(r: &Regs) -> ! {
    std::arch::asm!(
        "mov sp, {sp}", "mov x18, {tp}", "mov x29, xzr", "mov x30, xzr",
        "br {pc}",
        sp = in(reg) r.sp, tp = in(reg) r.x18, pc = in(reg) r.pc,
        in("x0") r.x[0], in("x1") r.x[1], in("x2") r.x[2], in("x3") r.x[3], in("x4") r.x[4], in("x5") r.x[5],
        options(noreturn)
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn qos_to_nice() {
        // user-interactive, background, none, the event manager
        for (pp, n) in [(0x2000, -4), (0x200, 6), (0, 0), (0x0200_2000, 0)] { assert_eq!(super::nice_of(super::qos_of(pp)), n, "{pp:#x}"); }
    }
}
