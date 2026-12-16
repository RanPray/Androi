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
    /// This thread's port (the main thread keeps ipc::THREAD).
    static PORT: Cell<u32> = const { Cell::new(crate::ipc::THREAD) };
    /// A workqueue thread's stack (from new_stack), freed when the thread ends.
    static STACK: Cell<u64> = const { Cell::new(0) };
}
pub fn port() -> u32 { PORT.with(|p| p.get()) }

const TSD_BASE_SET: u64 = 0x0020_0000;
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

/// bsdthread_create(func, arg, stack, pthread, flags): libpthread always brings its own stack.
pub fn create(a: [u64; 8]) -> Result<u64, i32> {
    if a[4] & 0x0100_0000 == 0 { return Err(22); } // PTHREAD_START_CUSTOM
    let port = crate::ipc::thread_port();
    let flags = (a[4] & !0x2000_0000) | 0x1000_0000; // not SUSPENDED; TSD_BASE_SET
    let r = Regs { x: [a[3], port as u64, a[0], a[1], a[2], flags], x18: a[3] + TSD_OFFSET.load(Relaxed), sp: a[2], pc: START.load(Relaxed) };
    spawn(r, port, Box::new(|| {}))?;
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
        // shortcut: the host thread ends instead of parking for the next request; park when thread churn costs too much.
        0x40 | 0x100 => { super::kevent::returned(a[1], a[2]); exit_thread() }
        0x04 => exit_thread(),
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
pub fn free_stack(base: u64) { vm::release(base, stack_size()); }

/// Starts a kevent thread with n events at list; its stack begins below the message area.
pub fn start_kevent(base: u64, list: u64, n: u64, kind: u64, init: Box<dyn FnOnce() + Send>) {
    // Default QoS (4), NEWSPI | PRIO_QOS, KEVENT and maybe WORKLOOP; the stack starts below the message area.
    let sp = (list - (32 << 10)) & !15;
    if start(base, 0x0004_0000 | 0x0000_4000 | 4 | kind, list, n, sp, init).is_err() { log("androk: kevent thread failed"); }
}

fn start(base: u64, flags: u64, list: u64, n: u64, sp: u64, init: Box<dyn FnOnce() + Send>) -> Result<(), i32> {
    let port = crate::ipc::thread_port();
    let me = pthread_of(base);
    let r = Regs { x: [me, port as u64, base + vm::PAGE, list, flags | TSD_BASE_SET, n], x18: me + TSD_OFFSET.load(Relaxed), sp, pc: WQ_START.load(Relaxed) };
    spawn(r, port, Box::new(move || { STACK.with(|s| s.set(base)); init() }))
}

fn spawn(r: Regs, port: u32, init: Box<dyn FnOnce() + Send>) -> Result<(), i32> {
    // The guest's TSD holds its own thread port, as XNU writes it.
    unsafe { *((r.x18 + PORT_OFFSET.load(Relaxed)) as *mut u32) = port };
    std::thread::Builder::new().stack_size(256 << 10).spawn(move || {
        PORT.with(|p| p.set(port));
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

fn exit_thread() -> ! {
    if unsafe { libc::gettid() == libc::getpid() } {
        loop { unsafe { libc::pause() }; } // the main thread: exiting it would leave a zombie
    }
    // Running on the signal stack now: the guest stack and the thread's port can go.
    let base = STACK.with(|s| s.get());
    if base != 0 { free_stack(base); }
    crate::ipc::drop_thread_port(port());
    // shortcut: the host thread's own stack and thread-locals are not freed; park workers when churn costs too much.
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
