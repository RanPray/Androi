//! The guest's signals, after XNU's bsd/dev/arm/unix_signal.c and iDroid's signals.cpp (GPL-3.0). A handler runs on the guest's
//! stack, or the one it named for that, by way of libsystem_platform's _sigtramp, which comes back with sigreturn. A program
//! that asks the CPU what it can do by trying (OpenSSL's start does) needs one, as do those that wake their threads this way.

use super::{fast::Regs, thread, vm};
use crate::{darwin, shm};
use std::cell::Cell;
use std::time::{Duration, Instant};
use std::sync::atomic::{AtomicU32, Ordering::{Relaxed, SeqCst}};

/// What sigaction takes: the handler (0 the default, 1 none), _sigtramp, the signals blocked meanwhile, SA_* flags.
#[repr(C)]
#[derive(Clone, Copy)]
struct Action { handler: u64, tramp: u64, mask: u32, flags: u32 }
const DEFAULT: Action = Action { handler: 0, tramp: 0, mask: 0, flags: 0 };
const ONSTACK: u32 = 1;
const RESETHAND: u32 = 4;
const NODEFER: u32 = 0x10;
const SIGINFO: u32 = 0x40;
static ACTIONS: std::sync::Mutex<[Action; 32]> = std::sync::Mutex::new([DEFAULT; 32]);

/// The host signal by which one thread tells another that one is there for it.
pub const TELL: i32 = 41;
/// Sent to the process and taken by no thread yet; a set of signals has bit n - 1 for signal n.
static PENDING: AtomicU32 = AtomicU32::new(0);
/// Goes up with each signal sent, for sigwait.
static SENT: AtomicU32 = AtomicU32::new(0);
/// SIGKILL and SIGSTOP: never blocked, never caught.
const ALWAYS: u32 = 1 << 8 | 1 << 16;
/// What a thread of a work queue does not block, as XNU starts it: the faults, SIGABRT, SIGSYS, SIGPIPE, SIGPROF.
const WORKER: u32 = 1 << 3 | 1 << 4 | 1 << 5 | 1 << 7 | 1 << 9 | 1 << 10 | 1 << 11 | 1 << 12 | 1 << 26;

/// One thread's: sent to it and not taken yet, and those it blocks.
#[derive(Default)]
pub struct Signals { pending: AtomicU32, blocked: AtomicU32 }

thread_local! {
    /// sigaltstack's: where it is and how large, 0 without one.
    static ALT: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    /// What sigsuspend's mask replaced, until a signal ends it.
    static ASIDE: Cell<Option<u32>> = const { Cell::new(None) };
}

type Answer = Result<(u64, u64), i32>;

pub fn still() -> Option<impl Sized> { Some((ACTIONS.try_lock().ok()?, ALARM.try_lock().ok()?)) }
/// In a fork's child: what was sent to its parent is not for it.
pub fn alone(s: &thread::Stop) { PENDING.store(0, Relaxed); s.signals.pending.store(0, Relaxed); }

impl Signals {
    /// A new thread blocks what its maker does; one of a work queue nearly all.
    pub fn new(worker: bool) -> Signals {
        let maker = thread::me().map_or(0, |s| s.signals.blocked.load(Relaxed));
        Signals { blocked: (if worker { !WORKER } else { maker }).into(), ..Signals::default() }
    }
    fn due(&self) -> u32 { (self.pending.load(Relaxed) | PENDING.load(Relaxed)) & !self.blocked.load(Relaxed) }
    /// The next of these signals, off the lists.
    fn take(&self, of: u32) -> Option<u32> {
        for p in [&self.pending, &PENDING] {
            loop {
                let here = p.load(SeqCst) & of;
                if here == 0 { break; }
                let bit = here & here.wrapping_neg();
                if p.fetch_and(!bit, SeqCst) & bit != 0 { shm::wake_all(p); return Some(bit.trailing_zeros() + 1); }
            }
        }
        None
    }
}

/// Whether a wait ends here: a signal is there for this thread.
pub fn waiting() -> bool { thread::me().is_some_and(|s| s.signals.due() != 0) }

/// sigaction(signal, new, old); the old one is without its trampoline.
pub fn action(sig: u64, new: u64, old: u64) -> Answer {
    if !(1..32).contains(&sig) || new != 0 && ALWAYS & 1 << (sig - 1) != 0 { return Err(22); }
    let mut all = ACTIONS.lock().unwrap();
    let was = all[sig as usize];
    if new != 0 {
        let a = unsafe { (new as *const Action).read_unaligned() };
        all[sig as usize] = a;
        // From another process, or for a child that ended, it comes as the host's. shortcut: one that is ignored
        // still ends the process then, as launchd's SIGTERM must while kevent has no EVFILT_SIGNAL.
        let host = darwin::signal(sig);
        // SIGPIPE stays ignored, as Rust's runtime starts us: a write to a connection that is gone only fails (EPIPE), what
        // SO_NOSIGPIPE promises. TikTok ended with every change of the Wi-Fi: Android closes all connections then.
        if !matches!(host, libc::SIGSEGV | libc::SIGBUS | libc::SIGILL | libc::SIGTRAP | libc::SIGFPE | libc::SIGSYS | libc::SIGPIPE) {
            unsafe {
                let mut sa: libc::sigaction = std::mem::zeroed();
                sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                sa.sa_sigaction = on_signal as *const () as usize;
                if a.handler > 1 { libc::sigaction(host, &sa, std::ptr::null_mut()); }
                else if was.handler > 1 { libc::signal(host, libc::SIG_DFL); }
            }
        }
    }
    drop(all);
    if old != 0 { unsafe { (old as *mut (u64, u32, u32)).write_unaligned((was.handler, was.mask, was.flags)) }; }
    Ok((0, 0))
}

/// sigprocmask and pthread_sigmask(how, new, old).
pub fn mask(how: u64, new: u64, old: u64) -> Answer {
    let Some(s) = thread::me() else { return Ok((0, 0)) };
    let was = s.signals.blocked.load(Relaxed);
    if new != 0 {
        let set = unsafe { (new as *const u32).read_unaligned() };
        let now = match how { 1 => was | set, 2 => was & !set, 3 => set, _ => return Err(22) };
        s.signals.blocked.store(now & !ALWAYS, SeqCst);
    }
    if old != 0 { unsafe { (old as *mut u32).write_unaligned(was) }; }
    Ok((0, 0))
}

/// sigpending's set.
pub fn pending() -> u32 { thread::me().map_or(0, |s| s.signals.pending.load(Relaxed)) | PENDING.load(Relaxed) }

/// sigaltstack(new, old): where, how large, flags (1 in use, 4 none).
pub fn alt_stack(new: u64, old: u64, sp: u64) -> Answer {
    let (at, size) = ALT.with(|c| c.get());
    let on = sp.wrapping_sub(at) < size;
    if new != 0 {
        let (a, n, flags) = unsafe { (new as *const (u64, u64, u32)).read_unaligned() };
        if on { return Err(1); }
        if flags & 4 == 0 && n < 32768 { return Err(12); } // MINSIGSTKSZ
        ALT.with(|c| c.set(if flags & 4 != 0 { (0, 0) } else { (a, n) }));
    }
    if old != 0 { unsafe { (old as *mut [u64; 3]).write_unaligned([at, size, if on { 1 } else if size == 0 { 4 } else { 0 }]) }; }
    Ok((0, 0))
}

/// Sends a signal to the thread of this port name, or to the process: to a thread that does not block it.
pub fn send(port: Option<u32>, sig: u64) -> Answer {
    if sig > 31 { return Err(22); }
    let to = match port { Some(p) => Some(thread::named(p).ok_or(3)?), None => None };
    if sig == 0 { return Ok((0, 0)); }
    let bit = 1u32 << (sig - 1);
    if bit & ALWAYS != 0 { unsafe { libc::kill(libc::getpid(), darwin::signal(sig)) }; return Ok((0, 0)); }
    match to.or_else(|| thread::first(|s| s.signals.blocked.load(Relaxed) & bit == 0)) {
        Some(s) => { s.signals.pending.fetch_or(bit, SeqCst); SENT.fetch_add(1, SeqCst); shm::wake_all(&SENT); tell(s); }
        None => { PENDING.fetch_or(bit, SeqCst); SENT.fetch_add(1, SeqCst); shm::wake_all(&SENT); }
    }
    Ok((0, 0))
}

/// setitimer's real timer: whose process, when it goes off next, and every how long after that (0: once).
static ALARM: std::sync::Mutex<(i32, Option<Instant>, Duration)> = std::sync::Mutex::new((0, None, Duration::ZERO));
static ALARM_SET: std::sync::Condvar = std::sync::Condvar::new();

/// setitimer(which, new, old) and, without a new one, getitimer: SIGALRM to the process. Linux in Andarium lives by it until all its CPUs run.
/// The host's own timer would take any of its threads, ours too, so one of ours keeps the time and `send` finds the thread.
pub fn timer(which: u64, new: u64, old: u64) -> Answer {
    if which != 0 {
        if which > 2 { return Err(22); }
        super::log(&format!("androk: setitimer {which} counts CPU time: never goes off"));
        if old != 0 { unsafe { (old as *mut [u64; 4]).write_unaligned([0; 4]) }; }
        return Ok((0, 0));
    }
    let mut t = ALARM.lock().unwrap();
    let pid = unsafe { libc::getpid() };
    let started = t.0 == pid;
    if !started { *t = (pid, None, Duration::ZERO); } // a fork's child has no timer
    let was = [t.2, t.1.map_or(Duration::ZERO, |at| at.saturating_duration_since(Instant::now()).max(Duration::from_micros(1)))];
    if new != 0 {
        // Interval and value: seconds, then microseconds in 32 bits.
        let v = unsafe { (new as *const [(i64, i32); 2]).read_unaligned() };
        if v.iter().any(|v| !(0..=100_000_000).contains(&v.0) || !(0..1_000_000).contains(&v.1)) {
            if !started { t.0 = 0; }
            return Err(22);
        }
        let [every, first] = v.map(|v| Duration::new(v.0 as u64, v.1 as u32 * 1000));
        (t.1, t.2) = ((!first.is_zero()).then(|| Instant::now() + first), every);
    }
    if !started { std::thread::spawn(alarms); }
    drop(t);
    ALARM_SET.notify_one();
    if old != 0 { unsafe { (old as *mut [(i64, i64); 2]).write_unaligned(was.map(|d| (d.as_secs() as i64, d.subsec_micros() as i64))) }; }
    Ok((0, 0))
}

fn alarms() {
    thread::helper();
    let mut t = ALARM.lock().unwrap();
    loop {
        let now = Instant::now();
        match t.1 {
            None => t = ALARM_SET.wait(t).unwrap(),
            Some(at) if at > now => t = ALARM_SET.wait_timeout(t, at - now).unwrap().0,
            Some(at) => {
                // Late ones are not made up for, as on XNU.
                t.1 = (!t.2.is_zero()).then(|| (at + t.2).max(now));
                drop(t);
                let _ = send(None, 14);
                t = ALARM.lock().unwrap();
            }
        }
    }
}

/// Gets a thread to look: it may be in guest code, in a call that waits, or, for a moment, between the two, where it sees
/// nothing: it is told again then.
fn tell(s: &'static thread::Stop) {
    if thread::me().is_some_and(|me| std::ptr::eq(me, s)) { return; } // as this call ends
    for _ in 0..8 {
        let there = s.signals.pending.load(SeqCst);
        if there & !s.signals.blocked.load(Relaxed) == 0 || !s.signal(TELL) { return; }
        shm::wait(&s.signals.pending, there, Some(std::time::Duration::from_millis(1)));
    }
}

/// sigsuspend(mask): until a signal comes that the mask lets through.
pub fn suspend(mask: u32) -> Answer {
    let Some(s) = thread::me() else { return Err(4) };
    ASIDE.with(|c| c.set(Some(s.signals.blocked.swap(mask & !ALWAYS, SeqCst))));
    while s.signals.due() == 0 { unsafe { libc::pause() }; }
    Err(4)
}

/// sigwait(set, &signal): takes one of these, which the caller blocks.
pub fn wait(set: u64, out: u64) -> Answer {
    let Some(s) = thread::me() else { return Err(4) };
    let of = unsafe { (set as *const u32).read_unaligned() };
    loop {
        let sent = SENT.load(SeqCst);
        if let Some(sig) = s.signals.take(of) { unsafe { (out as *mut u32).write_unaligned(sig) }; return Ok((0, 0)); }
        if waiting() { return Err(4); }
        shm::wait(&SENT, sent, None);
    }
}

/// The host's signal: TELL, or one from outside for a handler of the guest. In guest code it is taken here, in a call at
/// the call's end, which it brings about.
pub extern "C" fn on_signal(sig: i32, _: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    if let Some(n) = (1..32).find(|&n| sig != TELL && darwin::signal(n) == sig) { PENDING.fetch_or(1 << (n - 1), SeqCst); SENT.fetch_add(1, SeqCst); }
    let m = unsafe { &mut (*(ctx as *mut libc::ucontext_t)).uc_mcontext };
    let Some(s) = thread::me() else { return };
    if vm::inside(m.pc, 4) && s.in_guest() { leave(s, unsafe { &mut *(std::ptr::addr_of_mut!(m.regs) as *mut Regs) }); }
}

/// Before guest code goes on with these registers: the signals that are there for its thread.
#[inline]
pub fn leave(s: &thread::Stop, r: &mut Regs) {
    if s.signals.due() != 0 || ASIDE.with(|c| c.get()).is_some() { deliver(s, r); }
}
#[cold]
fn deliver(s: &thread::Stop, r: &mut Regs) {
    while let Some(sig) = s.signals.take(!s.signals.blocked.load(Relaxed)) {
        let a = taken(sig);
        match a.handler {
            // Ignored unless caught: SIGURG, SIGCONT, SIGCHLD, SIGIO, SIGWINCH, SIGINFO; and those that stop a process.
            0 if matches!(sig, 16..=23 | 28 | 29) => {}
            0 => unsafe {
                let host = darwin::signal(sig as u64);
                super::log(&format!("androk: ends by signal {sig}"));
                // As exit does; and no core file: one of a program this large takes minutes, and launchd sees the end only after it.
                crate::ipc::task_end();
                libc::prctl(libc::PR_SET_DUMPABLE, 0);
                libc::signal(host, libc::SIG_DFL);
                libc::kill(libc::getpid(), host);
                loop { libc::pause(); }
            },
            1 => {}
            _ => { frame(s, r, sig, a, 0x10001, 0); } // SI_USER
        }
    }
    if let Some(m) = ASIDE.with(|c| c.take()) { s.signals.blocked.store(m, SeqCst); }
}
fn taken(sig: u32) -> Action {
    let mut all = ACTIONS.lock().unwrap();
    let a = all[sig as usize];
    if a.handler > 1 && a.flags & RESETHAND != 0 { all[sig as usize] = DEFAULT; }
    a
}

/// A fault of guest code, for the guest's own handler; false when it has none or blocks it: that is a crash.
pub fn fault(host: i32, addr: u64, r: &mut Regs) -> bool {
    let Some(s) = thread::me().filter(|s| s.in_guest()) else { return false };
    let (sig, code) = match host {
        // XNU: a page whose protection refuses it, and none at all.
        libc::SIGSEGV if vm::owned(addr) => (10, 2),
        libc::SIGSEGV => (11, 1),
        libc::SIGBUS => (10, 1),
        libc::SIGILL => (4, 1),
        libc::SIGTRAP => (5, 1),
        libc::SIGFPE => (8, 1),
        _ => return false,
    };
    if s.signals.blocked.load(Relaxed) & 1 << (sig - 1) != 0 || ACTIONS.lock().unwrap()[sig as usize].handler <= 1 { return false; }
    // Its handler may end it without a word (ElleKit's does, and starts without tweaks): the log has the first ones.
    static TOLD: AtomicU32 = AtomicU32::new(0);
    if TOLD.fetch_add(1, Relaxed) < 3 { super::log(&format!("androk: the program's own handler takes signal {sig} at pc {:#x} (fault address {addr:#x}) lr {:#x}{}\nat the address: {}\nat the pc: {}", r.pc, r.regs[30], super::state(&r.regs, r.pc), vm::whereabouts(addr), vm::whereabouts(r.pc))); }
    frame(s, r, sig, taken(sig), code, addr)
}

/// What the handler and sigreturn find on the stack: siginfo_t (104 bytes), ucontext_t (56) at 112, the machine's context at
/// 176: the exception (16), x0 to x28, fp, lr, sp, pc, cpsr, flags (272), then v0 to v31, fpsr, fpcr (528).
const FRAME: u64 = 992;
const UCONTEXT: u64 = 112;
const MCONTEXT: u64 = 176;
const STATE: u64 = MCONTEXT + 16;
const NEON: u64 = STATE + 272;

fn frame(s: &thread::Stop, r: &mut Regs, sig: u32, a: Action, code: u32, addr: u64) -> bool {
    let (alt, size) = ALT.with(|c| c.get());
    let on = r.sp.wrapping_sub(alt) < size;
    // Below the red zone (128) and what rewrite::x1_long puts under it, and below the registers when they are in the frame of fast.rs, which reads them from there last.
    let own = r as *const Regs as u64;
    let low = r.sp.wrapping_sub(176).min(if vm::inside(own, 1) { own } else { u64::MAX });
    let top = if a.flags & ONSTACK != 0 && size != 0 && !on { alt + size } else { low };
    let at = top.wrapping_sub(FRAME) & !15;
    if !vm::inside(at, FRAME) { return false; }
    let was = s.signals.blocked.load(Relaxed);
    unsafe {
        std::ptr::write_bytes(at as *mut u8, 0, FRAME as usize);
        (at as *mut [u32; 3]).write([sig, 0, code]);
        ((at + 12) as *mut u32).write(super::sys::pid() as u32);
        ((at + 24) as *mut u64).write(addr);
        ((at + UCONTEXT) as *mut [u32; 2]).write([on as u32, ASIDE.with(|c| c.take()).unwrap_or(was)]);
        ((at + UCONTEXT + 8) as *mut [u64; 6]).write([alt, size, if on { 1 } else if size == 0 { 4 } else { 0 }, 0, 816, at + MCONTEXT]);
        ((at + MCONTEXT) as *mut u64).write(addr);
        ((at + STATE) as *mut [u64; 33]).write(std::mem::transmute_copy::<Regs, [u64; 33]>(r)); // x0 to x30, sp, pc
        ((at + STATE + 264) as *mut [u32; 2]).write([r.pstate as u32, 1]); // the pointers are not signed
        if let Some((v, fpsr)) = vectors(r) {
            std::ptr::copy_nonoverlapping(v, (at + NEON) as *mut u8, 512);
            std::ptr::copy_nonoverlapping(fpsr, (at + NEON + 512) as *mut u32, 1);
        }
    }
    s.signals.blocked.store((was | a.mask | if a.flags & NODEFER == 0 { 1 << (sig - 1) } else { 0 }) & !ALWAYS, SeqCst);
    r.regs[..6].copy_from_slice(&[a.handler, if a.flags & SIGINFO != 0 { 30 } else { 1 }, sig as u64, at, at + UCONTEXT, 0]);
    r.regs[30] = r.pc;
    (r.sp, r.pc) = (at, a.tramp);
    r.pstate &= !0xF000_0000;
    true
}

/// sigreturn(ucontext, style, token): back to where the signal found the thread, or where its handler sends it. Without a
/// context it is longjmp's word about the signal stack, which the stack pointer tells here.
pub fn back(r: &mut Regs) {
    let u = r.regs[0];
    if u == 0 { r.regs[0] = 0; r.pstate &= !0x2000_0000; return; }
    unsafe {
        let m = ((u + 48) as *const u64).read_unaligned();
        if let Some(s) = thread::me() { s.signals.blocked.store(((u + 4) as *const u32).read_unaligned() & !ALWAYS, SeqCst); }
        let v = ((m + 16) as *const [u64; 33]).read_unaligned();
        r.regs.copy_from_slice(&v[..31]);
        (r.sp, r.pc) = (v[31], v[32]);
        r.pstate = r.pstate & !0xF000_0000 | ((m + 16 + 264) as *const u32).read_unaligned() as u64 & 0xF000_0000;
        if let Some((v, fpsr)) = vectors(r) {
            std::ptr::copy_nonoverlapping((m + 16 + 272) as *const u8, v, 512);
            std::ptr::copy_nonoverlapping((m + 16 + 272 + 512) as *const u32, fpsr, 1);
        }
    }
}

/// Where the thread's v0 to v31 and fpsr are kept: after a trap in the host's context, in the record it has for them behind
/// the registers; else in the frame of fast.rs on the guest's stack.
fn vectors(r: &mut Regs) -> Option<(*mut u8, *mut u32)> {
    let r = r as *mut Regs as u64;
    if vm::inside(r, 1) { return Some(((r + 272) as *mut u8, (r + 272 + 512) as *mut u32)); }
    let mut at = r + 280;
    loop {
        match unsafe { *(at as *const [u32; 2]) } {
            [0x4650_8001, _] => return Some(((at + 16) as *mut u8, (at + 8) as *mut u32)),
            [0, _] | [_, 0] => return None,
            [_, size] => at += size as u64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn guest_page(at: u64, exec: bool, code: &[(u64, u32)]) {
        unsafe {
            let p = libc::mmap(at as _, vm::PAGE as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | 0x10_0000, -1, 0);
            assert_eq!(p as u64, at);
            for (o, w) in code { *((at + o) as *mut u32) = *w; }
            if exec { assert_eq!(libc::mprotect(p, vm::PAGE as usize, libc::PROT_READ | libc::PROT_EXEC), 0); }
        }
        crate::run::clear_cache(at, vm::PAGE);
    }

    #[test]
    fn a_write_to_a_connection_that_is_gone_only_fails() {
        // A handler, then the default: what ended TikTok. This would end the tests.
        for handler in [0x1_9000_0000, 0] {
            let a = Action { handler, tramp: 0, mask: 0, flags: 0 };
            action(13, &a as *const _ as u64, 0).unwrap();
            let (here, gone) = std::os::unix::net::UnixStream::pair().unwrap();
            drop(gone);
            use std::os::fd::AsRawFd;
            assert_eq!(unsafe { libc::write(here.as_raw_fd(), b"x".as_ptr() as _, 1) }, -1);
            assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::EPIPE));
        }
    }

    #[test]
    fn sigreturn_undoes_what_a_signal_did() {
        let page = 0x2_7200_0000u64;
        guest_page(page, false, &[]);
        // As fast.rs keeps them: the registers, then v0 to v31 and fpsr at 272.
        let r = unsafe { &mut *((page + 0x2000) as *mut Regs) };
        for i in 0..31 { r.regs[i] = 100 + i as u64; }
        (r.sp, r.pc, r.pstate) = (page + 0x1800, 0x1_8000_1234, 0x6000_0000);
        let v = |i: u64| (page + 0x2000 + 272 + i) as *mut u8;
        for i in 0..512 { unsafe { *v(i) = i as u8 }; }
        let s = thread::Stop::default();
        let a = Action { handler: 0x1_9000_0000, tramp: 0x1_9000_0100, mask: 1 << 14, flags: SIGINFO };
        assert!(frame(&s, r, 11, a, 1, 0xdead));
        assert_eq!((r.pc, r.regs[..3].to_vec(), r.sp % 16, r.pstate), (a.tramp, vec![a.handler, 30, 11], 0, 0));
        assert_eq!(s.signals.blocked.load(Relaxed), 1 << 14 | 1 << 10);
        assert!(r.sp + FRAME <= page + 0x1800 - 176);
        let info = unsafe { *(r.regs[3] as *const [u32; 8]) };
        assert_eq!((info[0], info[2], info[6]), (11, 1, 0xdead));
        // The handler sends the thread elsewhere, and its own registers are gone.
        let m = unsafe { *((r.regs[4] + 48) as *const u64) };
        unsafe { *((m + 16 + 32 * 8) as *mut u64) += 4 };
        for i in 0..512 { unsafe { *v(i) = 0 }; }
        let context = r.regs[4];
        r.regs = [7; 31];
        r.regs[0] = context;
        back(r);
        assert_eq!((r.pc, r.sp, r.pstate, r.regs[0], r.regs[30]), (0x1_8000_1238, page + 0x1800, 0x6000_0000, 100, 130));
        assert!((0..512).all(|i| unsafe { *v(i) } == i as u8));
    }

    #[test]
    fn a_timer_goes_off_again_and_again() {
        let set = |v: [(i64, i64); 2], old: u64| timer(0, &v as *const _ as u64, old);
        // Ignored: a guest's thread that another test left may take it.
        action(14, &Action { handler: 1, ..DEFAULT } as *const Action as u64, 0).unwrap();
        let sent = SENT.load(SeqCst);
        assert_eq!(set([(0, 2000), (0, 1000)], 0), Ok((0, 0)));
        let since = Instant::now();
        while SENT.load(SeqCst).wrapping_sub(sent) < 3 {
            assert!(since.elapsed().as_secs() < 10, "no signal");
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut old = [(9i64, 9i64); 2];
        assert_eq!(set([(0, 0); 2], old.as_mut_ptr() as u64), Ok((0, 0)));
        assert!(old[0] == (0, 2000) && old[1].0 == 0 && (1..=2000).contains(&old[1].1), "{old:?}");
        assert_eq!((timer(0, 0, old.as_mut_ptr() as u64), old), (Ok((0, 0)), [(0, 0); 2]));
        assert_eq!(set([(0, 0), (0, 1_000_000)], 0), Err(22));
    }

    #[test]
    fn a_thread_gets_its_faults_and_what_others_send() {
        // udf; at 0x100, for _sigtramp: b .
        let page = 0x2_7300_0000u64;
        guest_page(page, true, &[(0, 0), (0x100, 0x1400_0000)]);
        guest_page(page + vm::PAGE, false, &[]);
        crate::run::handlers();
        for (sig, handler) in [(4, 0x1234), (30, 0x5678)] {
            let a = Action { handler, tramp: page + 0x100, mask: 0, flags: SIGINFO };
            assert_eq!(action(sig, &a as *const Action as u64, 0), Ok((0, 0)));
        }
        let mut old = [0u32; 4];
        action(30, 0, old.as_mut_ptr() as u64).unwrap();
        assert_eq!((old, action(9, 1, 0)), ([0x5678, 0, 0, SIGINFO], Err(22)));
        thread::run_for_test(0x7711, page, page + 2 * vm::PAGE);
        let at = |what: u64| {
            for _ in 0..2000 {
                if let Ok(v) = thread::state(0x7711) {
                    let x = |i: usize| v[2 * i] as u64 | (v[2 * i + 1] as u64) << 32;
                    if x(0) == what { return (x(32), x(1), x(2), x(3)); }
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            panic!("the handler {what:#x} did not run");
        };
        let (pc, style, sig, info) = at(0x1234);
        assert_eq!((pc, style, sig), (page + 0x100, 30, 4));
        assert_eq!(unsafe { *((info + 24) as *const u64) }, page); // where it happened
        // It loops there: a signal from here reaches it, once it does not block it.
        assert_eq!(send(Some(0x7711), 30), Ok((0, 0)));
        assert_eq!(at(0x5678).2, 30);
        assert_eq!(send(Some(0x7712), 30), Err(3));
    }
}
