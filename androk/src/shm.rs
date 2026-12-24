//! Kernel memory shared by every guest process (after iDroid's shm.cpp, GPL-3.0): one memfd mapped
//! at a fixed address in each androk process, so pointers into it hold everywhere. Holds the Mach
//! port tables and the queued messages. Its locks and waits are process-shared futexes.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::*};

/// Above the guest range, below 512 GiB (phones with a 39-bit address space).
pub const BASE: u64 = 0x40_0000_0000;
/// Address space, not RAM: a page nobody wrote costs nothing.
pub const SIZE: u64 = 16 << 30;
pub const MAP_FIXED_NOREPLACE: i32 = 0x10_0000;

static FD: AtomicU32 = AtomicU32::new(u32::MAX);

/// The arena's descriptor (kept open across exec for the processes androk spawns).
pub fn fd() -> i32 { FD.load(Relaxed) as i32 }

/// Maps the arena: a new one, or the one inherited as `fd`. Idempotent.
pub fn init(inherit: Option<i32>) -> Result<(), String> {
    static ONCE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _once = ONCE.lock().unwrap(); // tests start it from several threads
    if FD.load(Relaxed) != u32::MAX { return Ok(()); }
    let fd = match inherit {
        Some(fd) => fd,
        None => {
            let fd = unsafe { libc::syscall(libc::SYS_memfd_create, c"androk-kernel".as_ptr(), 0) } as i32;
            if fd < 0 || unsafe { libc::ftruncate(fd, SIZE as i64) } != 0 { return Err(format!("kernel memory: {}", std::io::Error::last_os_error())); }
            fd
        }
    };
    let p = unsafe { libc::mmap(BASE as _, SIZE as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED | MAP_FIXED_NOREPLACE, fd, 0) };
    if p as u64 != BASE { return Err(format!("kernel memory at {BASE:#x}: {}", std::io::Error::last_os_error())); }
    FD.store(fd as u32, Relaxed);
    Ok(())
}

/// A futex word shared between processes.
fn futex(word: &AtomicU32, op: i32, val: u32, timeout: Option<std::time::Duration>) -> i64 {
    let ts = timeout.map(|d| libc::timespec { tv_sec: d.as_secs() as _, tv_nsec: d.subsec_nanos() as _ });
    let tp = ts.as_ref().map_or(std::ptr::null(), |t| t as *const libc::timespec);
    unsafe { libc::syscall(libc::SYS_futex, word as *const AtomicU32, op, val, tp) }
}

/// Waits while *word == expect, at most `timeout`. False when the time ran out.
pub fn wait(word: &AtomicU32, expect: u32, timeout: Option<std::time::Duration>) -> bool {
    futex(word, libc::FUTEX_WAIT, expect, timeout) == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ETIMEDOUT)
}

/// Whether this program's threads watch for what they wait for before they sleep: not one that goes last anyway.
pub static WATCHES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
const WATCH: std::time::Duration = std::time::Duration::from_micros(200);
/// Whether a thread's waits for one thing are worth a watch, learned from its last ones: `found` is the share that found it, of
/// 256. Below one in 32 only every 2nd, 4th ... 64th wait is watched.
#[derive(Clone, Copy)]
struct Budget { found: i32, skip: u32, backoff: u32 }
impl Budget {
    const NEW: Budget = Budget { found: 8, skip: 0, backoff: 0 };
    fn worth(&mut self) -> bool {
        if self.found >= 8 { return true; }
        self.skip += 1;
        if self.skip < 1 << self.backoff { return false; }
        self.skip = 0;
        true
    }
    fn went(&mut self, hit: bool) {
        self.found += (if hit { 256 } else { 0 } - self.found) >> 4;
        self.backoff = if hit { 0 } else { (self.backoff + 1).min(6) };
    }
}
thread_local! { static BUDGETS: std::cell::Cell<[(u32, Budget); 8]> = const { std::cell::Cell::new([(0, Budget::NEW); 8]) }; }
/// Before a thread sleeps: looks for up to 200 us whether `come` is there. The wake of a sleeping thread on another, often slowly
/// clocked CPU costs more than most such waits last; iDroid drew 100 frames a second instead of 75 with it. After its
/// spin_for_change (GPL-3.0). `what` tells this thread's waits apart. Never with a shared lock held.
pub fn watch<T>(what: u32, most: Option<std::time::Duration>, mut come: impl FnMut() -> Option<T>) -> Option<T> {
    static CPUS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    if !WATCHES.load(Relaxed) || *CPUS.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get())) < 2 { return None; }
    let mut all = BUDGETS.get();
    let slot = &mut all[(what.wrapping_mul(0x9e37_79b1) >> 29) as usize];
    if slot.0 != what { *slot = (what, Budget::NEW); }
    let mut found = None;
    if slot.1.worth() {
        let (from, most) = (std::time::Instant::now(), most.map_or(WATCH, |m| m.min(WATCH)));
        loop {
            found = come();
            if found.is_some() || from.elapsed() >= most { break; }
            std::hint::spin_loop();
        }
        slot.1.went(found.is_some());
    }
    BUDGETS.set(all);
    found
}
pub fn wake_all(word: &AtomicU32) { futex(word, libc::FUTEX_WAKE, i32::MAX as u32, None); }

/// shortcut: a process that dies holding it blocks the others; take it back from a dead owner (iDroid
/// stores the owner's tid) when daemons start being killed.
#[repr(C)]
/// A lock every guest process shares: the owner's host thread id, with WAITERS set when someone
/// sleeps on it. A process can end while one of its threads holds it (exit from another thread);
/// a waiter that finds the owner gone takes the lock over instead of waiting forever.
pub struct Lock(AtomicU32);
const WAITERS: u32 = 1 << 31;

thread_local! {
    /// Where this thread last took a shared lock: the thread dump says it for a holder that blocks the others.
    pub static SITE: std::cell::Cell<Option<&'static std::panic::Location<'static>>> = const { std::cell::Cell::new(None) };
}
/// The log, for a lock held too long (set by run).
pub static mut LOG: fn(&str) = |_| {};
/// Whether this thread's wait ends for a signal of the guest (set by run).
pub static mut SIGNALLED: fn() -> bool = || false;
static REPORTED: AtomicU32 = AtomicU32::new(0);

/// A holder that kept the lock 5 s: said once per holder, and its thread asked to dump where it is.
fn stuck(owner: i32) {
    if REPORTED.swap(owner as u32, Relaxed) == owner as u32 { return; }
    let tgid = std::fs::read_to_string(format!("/proc/{owner}/status")).ok()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("Tgid:").map(|v| v.trim().parse::<i32>().unwrap_or(0))))
        .unwrap_or(0);
    unsafe { LOG(&format!("androk: a shared lock held over 5 s by tid {owner} (pid {tgid}); asking it where it is")) };
    if tgid > 0 { unsafe { libc::syscall(libc::SYS_tgkill, tgid, owner, 39) }; }
}

/// Whether a thread has ended: gone, or a zombie its parent has not reaped (kill still finds it,
/// and the parent may be waiting for this very lock).
fn dead(tid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{tid}/stat")).map_or_else(|e| matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ESRCH)),
        |s| s.rsplit(") ").next().is_some_and(|r| r.starts_with(['Z', 'X'])))
}

impl Lock {
    #[track_caller]
    pub fn lock(&self) -> Guard<'_> {
        let site = std::panic::Location::caller();
        if self.mine() {
            // Taking it again would wait on itself for good: every task stops (the GPU boot of Dec 21).
            let first = SITE.with(|s| s.get()).map_or(String::from("?"), |l| l.to_string());
            unsafe { LOG(&format!("androk: shared lock taken again at {site}, held since {first}")) };
            return Guard(self, false);
        }
        let g = self.take();
        SITE.with(|s| s.set(Some(site)));
        g
    }
    /// Whether this thread holds it.
    pub fn mine(&self) -> bool { self.0.load(Relaxed) & !WAITERS == unsafe { libc::gettid() } as u32 }
    /// Lets it go if this thread still holds it where it should not (a guard that never ended): said once in the log.
    pub fn release_if_mine(&self, place: &str) {
        if !self.mine() { return; }
        let first = SITE.with(|s| s.get()).map_or(String::from("?"), |l| l.to_string());
        unsafe { LOG(&format!("androk: shared lock still held at {place}, taken at {first}; let go")) };
        drop(Guard(self, true));
    }
    fn take(&self) -> Guard<'_> {
        let me = unsafe { libc::gettid() } as u32;
        debug_assert!(self.0.load(Relaxed) & !WAITERS != me, "the lock is not reentrant");
        let mut cur = match self.0.compare_exchange(0, me, Acquire, Relaxed) { Ok(_) => return Guard(self, true), Err(c) => c };
        let (mut since, mut holder) = (std::time::Instant::now(), 0u32);
        loop {
            if cur == 0 {
                match self.0.compare_exchange(0, me | WAITERS, Acquire, Relaxed) { Ok(_) => return Guard(self, true), Err(c) => { cur = c; continue; } }
            }
            if cur & !WAITERS != holder { holder = cur & !WAITERS; since = std::time::Instant::now(); }
            else if since.elapsed() > std::time::Duration::from_secs(5) { stuck(holder as i32); since = std::time::Instant::now(); }
            if cur & WAITERS == 0 {
                if let Err(c) = self.0.compare_exchange(cur, cur | WAITERS, Relaxed, Relaxed) { cur = c; continue; }
                cur |= WAITERS;
            }
            let timed_out = !wait(&self.0, cur, Some(std::time::Duration::from_millis(200)));
            let now = self.0.load(Relaxed);
            let owner = (now & !WAITERS) as i32;
            // shortcut: a thread id reused by a new thread in that time is taken as alive.
            if timed_out && now == cur && owner != 0 && dead(owner) {
                if self.0.compare_exchange(now, me | WAITERS, Acquire, Relaxed).is_ok() { return Guard(self, true); }
            }
            cur = self.0.load(Relaxed);
        }
    }
}
/// The lock and whether this guard took it (false: a thread that already held it).
pub struct Guard<'a>(&'a Lock, bool);
impl Lock {
    /// Runs f with the lock let go, for a caller that holds it (a guard further up the stack):
    /// a slow call to another process (the GPU host) must not stop every task's Mach traffic.
    #[track_caller]
    pub fn unlocked<T>(&self, f: impl FnOnce() -> T) -> T {
        drop(Guard(self, true));
        let r = f();
        std::mem::forget(self.lock()); // the caller's guard lets it go again
        r
    }
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        if !self.1 { return; }
        SITE.with(|s| s.set(None));
        if self.0 .0.swap(0, Release) & WAITERS != 0 { futex(&self.0 .0, libc::FUTEX_WAKE, 1, None); }
    }
}

/// The arena's first page: the allocator. Blocks are powers of two from 32 bytes, with a 16-byte
/// head holding their size class. `runs`: whole pages (alloc_pages), a list per size as well.
#[repr(C)]
struct Head { lock: Lock, bump: AtomicU64, free: [AtomicU64; 40], runs: [AtomicU64; 40] }
const _: () = assert!(std::mem::size_of::<Head>() <= 0x1000); // the kernel's tables follow
/// Below START: the fixed tables (ipc).
const START: u64 = BASE + (64 << 20);

fn head() -> &'static Head { unsafe { &*(BASE as *const Head) } }

/// Zeroed memory of `size` bytes from the arena, or None when it is full.
pub fn alloc(size: usize) -> Option<*mut u8> {
    let class = (size + 16).next_power_of_two().max(32).trailing_zeros() as usize;
    let h = head();
    let g = h.lock.lock();
    let top = h.free[class].load(Relaxed);
    let block = if top != 0 {
        h.free[class].store(unsafe { *((top + 16) as *const u64) }, Relaxed);
        top
    } else {
        let b = h.bump.load(Relaxed).max(START);
        let end = b + (1u64 << class);
        if end > BASE + SIZE { return None; }
        h.bump.store(end, Relaxed);
        b
    };
    drop(g); // the block is the caller's: zeroing megabytes need not stop every other alloc
    zero(block, 1 << class);
    unsafe { *(block as *mut u64) = class as u64 };
    Some((block + 16) as *mut u8)
}

/// The size of the run alloc_pages takes for `size` bytes, as a power of two.
fn run_class(size: u64) -> usize { size.max(0x4000).next_power_of_two().trailing_zeros() as usize }

/// Zeroed pages (16 KiB aligned) for a memory entry: their offset in the kernel memory file,
/// which every process maps. free_pages gives them back.
pub fn alloc_pages(size: u64) -> Option<u64> {
    let class = run_class(size);
    let h = head();
    let _g = h.lock.lock();
    let top = h.runs.get(class)?.load(Relaxed);
    if top != 0 { // zeroes but for its first word, the next run's address
        h.runs[class].store(unsafe { *(top as *const u64) }, Relaxed);
        unsafe { *(top as *mut u64) = 0 };
        return Some(top - BASE);
    }
    let b = (h.bump.load(Relaxed).max(START) + 0x3fff) & !0x3fff;
    let end = b + (1u64 << class);
    if end > BASE + SIZE { return None; }
    h.bump.store(end, Relaxed);
    Some(b - BASE)
}

/// Gives the run alloc_pages(size) handed out at `off` back, and its RAM to the system.
pub fn free_pages(off: u64, size: u64) {
    let (class, at) = (run_class(size), BASE + off);
    zero(at, 1 << class);
    let h = head();
    let _g = h.lock.lock();
    unsafe { *(at as *mut u64) = h.runs[class].load(Relaxed) };
    h.runs[class].store(at, Relaxed);
}

/// How much of the arena was ever handed out.
pub fn used() -> u64 { head().bump.load(Relaxed).max(START) - BASE }

/// Zeroes [at, at + len) of the arena. Whole pages are punched out of the file instead of written,
/// so memory nobody touches costs no RAM (a written zero page does).
pub fn zero(at: u64, len: u64) {
    let (lo, hi) = ((at + 0xfff) & !0xfff, (at + len) & !0xfff);
    if hi > lo + 0x4000 {
        unsafe {
            std::ptr::write_bytes(at as *mut u8, 0, (lo - at) as usize);
            std::ptr::write_bytes(hi as *mut u8, 0, (at + len - hi) as usize);
            if libc::fallocate(fd(), libc::FALLOC_FL_PUNCH_HOLE | libc::FALLOC_FL_KEEP_SIZE, (lo - BASE) as i64, (hi - lo) as i64) == 0 { return; }
        }
    }
    unsafe { std::ptr::write_bytes(at as *mut u8, 0, len as usize) };
}

pub fn free(p: *mut u8) {
    if p.is_null() { return; }
    let block = p as u64 - 16;
    let class = unsafe { *(block as *const u64) } as usize;
    if class >= 20 { zero(p as u64, (1 << class) - 16); } // a megabyte or more: its RAM back now, not at the next use
    let h = head();
    let _g = h.lock.lock();
    unsafe { *((block + 16) as *mut u64) = h.free[class].load(Relaxed) };
    h.free[class].store(block, Relaxed);
}

/// A structure that lives at a fixed place in the arena, made on first use.
pub fn fixed<T>(offset: u64) -> &'static mut T { unsafe { &mut *((BASE + offset) as *mut T) } }

#[cfg(test)]
mod tests {
    #[test]
    fn alloc_free_reuse() {
        super::init(None).unwrap();
        // A size class (64 KiB) no other test uses: the arena is shared by tests running at once.
        let a = super::alloc(40_000).unwrap();
        unsafe { *a = 7 };
        super::free(a);
        let b = super::alloc(39_000).unwrap();
        assert_eq!(a, b);
        assert_eq!(unsafe { *b }, 0);
    }

    #[test]
    fn page_runs_come_back_zeroed_and_without_their_ram() {
        super::init(None).unwrap();
        // A size no other test uses (32 MiB runs).
        let size = 20 << 20;
        let a = super::alloc_pages(size).unwrap();
        let p = (super::BASE + a) as *mut u8;
        unsafe { std::ptr::write_bytes(p, 7, size as usize) };
        super::free_pages(a, size);
        let mut in_ram = vec![0u8; (size / 0x1000) as usize];
        assert_eq!(unsafe { libc::mincore(p as _, size as usize, in_ram.as_mut_ptr()) }, 0);
        assert!(in_ram.iter().filter(|&&b| b & 1 != 0).count() <= 4, "the pages kept their RAM");
        assert_eq!(super::alloc_pages(size), Some(a));
        assert!(unsafe { std::slice::from_raw_parts(p, size as usize) }.iter().all(|&b| b == 0));
        assert_ne!(super::alloc_pages(size), Some(a));
    }

    #[test]
    fn a_wait_is_watched_while_that_pays() {
        assert_eq!(super::watch(1, None, || Some(5)), Some(5));
        let t = std::time::Instant::now();
        assert_eq!(super::watch(2, Some(std::time::Duration::ZERO), || None::<u32>), None);
        assert!(t.elapsed() < std::time::Duration::from_millis(100));
        // Nothing ever comes: after 64 waits hardly one is watched. Then one comes, and all are again.
        let mut b = super::Budget::NEW;
        let mut watched = |b: &mut super::Budget, n: usize, hit: bool| (0..n).filter(|_| { let w = b.worth(); if w { b.went(hit); } w }).count();
        assert!(watched(&mut b, 200, false) < 16);
        assert_eq!(watched(&mut b, 640, false), 10);
        assert!((1..=64).contains(&watched(&mut b, 64, true)));
        assert_eq!(watched(&mut b, 20, true), 20);
    }

    #[test]
    fn a_dead_owner_s_lock_is_taken_over() {
        // Held by a thread id no thread has: taken over after one wait, then free again.
        let l = super::Lock(std::sync::atomic::AtomicU32::new(0x3fff_fff0));
        let t = std::time::Instant::now();
        drop(l.lock());
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(l.0.load(std::sync::atomic::Ordering::Relaxed), 0);
        // The same for a zombie: exited, not reaped.
        let mut c = std::process::Command::new("true").spawn().unwrap();
        let l = super::Lock(std::sync::atomic::AtomicU32::new(c.id()));
        let t = std::time::Instant::now();
        drop(l.lock());
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
        c.wait().unwrap();
    }
}
