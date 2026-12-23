//! Guest memory: one reserved range of the address space. Guest code lives only there, which is
//! how the seccomp filter tells its system calls from androk's own (by the calling address).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

pub const LO: u64 = 0x1_0000_0000; // 4 GiB: the end of __PAGEZERO
pub const HI: u64 = 0x10_0000_0000; // 64 GiB
pub const PAGE: u64 = 0x4000; // iOS pages are 16 KiB
pub const COMMPAGE: u64 = 0xF_FFFF_C000;
pub const COMMPAGE_RO: u64 = 0xF_FFFF_4000;
pub const STACK_TOP: u64 = 0x1_7000_0000;
pub const STACK_SIZE: u64 = 8 << 20;
/// Which addresses are free. A page is free, or it is somebody's: memory asked for at a fixed address is
/// only given where it is free (libmalloc grows a large block in place so, and got its neighbour's
/// pages: two owners, zeroed for one and unmapped under the other when either let go).
static RANGES: Mutex<Ranges> = Mutex::new(Ranges { free: Vec::new(), next: 0x2_0000_0000, low: 0x2_0000_0000 });

struct Ranges {
    /// What `release` gave back, sorted by address and merged when they touch: allocated again
    /// first-fit. The kernel's own VMAs would otherwise pile up one per freed range (65,517 is
    /// the limit: mmap then fails with ENOMEM, and vm_allocate answers KERN_NO_SPACE).
    free: Vec<(u64, u64)>,
    /// Nothing was ever given from here up.
    next: u64,
    /// Where `next` began: below it lie the program, its stack and the shared cache.
    low: u64,
}

impl Ranges {
    fn alloc(&mut self, size: u64, align: u64) -> Option<u64> {
        let up = |a: u64| (a + align - 1) & !(align - 1);
        // The lowest address that fits.
        let given = self.free.iter().find_map(|&(base, len)| (up(base).checked_add(size)? <= base + len).then_some(up(base)));
        let at = given.unwrap_or(up(self.next));
        if at.checked_add(size)? > COMMPAGE_RO { return None; }
        self.take(at, size);
        Some(at)
    }

    /// Puts a range among the free ones, as one with all it touches or overlaps: munmap may name memory
    /// that is partly free already, and what is there twice would be handed out twice.
    fn put(&mut self, a: u64, len: u64) {
        let end = (a + len).min(self.next); // what lies above `next` is free without being listed
        if a >= end { return; }
        let i = self.free.partition_point(|&(b, l)| b + l < a);
        let n = self.free[i..].iter().take_while(|&&(b, _)| b <= end).count();
        let (mut from, mut to) = (a, end);
        if n != 0 { from = from.min(self.free[i].0); to = to.max(self.free[i + n - 1].0 + self.free[i + n - 1].1); }
        self.free.splice(i..i + n, [(from, to - from)]);
    }

    fn is_free(&self, a: u64, len: u64) -> bool {
        // What `put` merged is one entry, and the last may reach `next`.
        let i = self.free.partition_point(|&(b, l)| b + l <= a);
        let end = (a + len).min(self.next);
        a >= self.next || self.free.get(i).is_some_and(|&(b, l)| b <= a && end <= b + l)
    }

    /// The range is somebody's now, whatever of it was free.
    fn take(&mut self, a: u64, len: u64) {
        let end = a + len;
        if end > self.next {
            let from = std::mem::replace(&mut self.next, end);
            self.put(from, end - from);
        }
        let i = self.free.partition_point(|&(b, l)| b + l <= a);
        let n = self.free[i..].iter().take_while(|&&(b, _)| b < end).count();
        if n == 0 { return; }
        let ((first, _), (last, l)) = (self.free[i], self.free[i + n - 1]);
        let rest = [(first, a.saturating_sub(first)), (end, (last + l).saturating_sub(end))];
        self.free.splice(i..i + n, rest.into_iter().filter(|r| r.1 != 0));
    }
}

const MAP_FIXED_NOREPLACE: i32 = 0x10_0000;

pub fn round(n: u64) -> u64 { (n + PAGE - 1) & !(PAGE - 1) }
pub fn inside(a: u64, len: u64) -> bool { a >= LO && a <= HI && len <= HI - a }

/// Takes the whole range, inaccessible, so nothing of the host lands in it.
pub fn reserve() -> Result<(), String> {
    let r = unsafe { libc::mmap(LO as _, (HI - LO) as usize, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | MAP_FIXED_NOREPLACE, -1, 0) };
    if r as u64 != LO { return Err(format!("cannot reserve guest memory at {LO:#x}: {}", std::io::Error::last_os_error())); }
    Ok(())
}

/// A free range of `size` bytes aligned to `align` (at least a page).
pub fn alloc(size: u64, align: u64) -> Option<u64> { RANGES.lock().unwrap().alloc(round(size), align.clamp(PAGE, HI).next_power_of_two()) }

/// Moves allocations above `end` (the shared region's end).
pub fn above(end: u64) {
    let mut r = RANGES.lock().unwrap();
    r.next = r.next.max(round(end));
    r.low = r.next;
}

/// Where the memory of a Mach call goes: anywhere (VM_FLAGS_ANYWHERE, 1), or at `addr` if that is free or
/// may be replaced (VM_FLAGS_OVERWRITE, 0x4000). None is KERN_NO_SPACE.
pub fn place(addr: u64, size: u64, align: u64, flags: u32) -> Option<u64> {
    if flags & 1 != 0 { return alloc(size, align); }
    let (at, size) = (addr & !(PAGE - 1), round(size));
    if !inside(at, size) { return None; }
    let mut r = RANGES.lock().unwrap();
    if flags & 0x4000 == 0 && !r.is_free(at, size) && !(at + size <= r.low && unmapped(at, size)) { return None; }
    r.take(at, size);
    Some(at)
}

/// Whether the page of this address is somebody's.
pub fn owned(a: u64) -> bool {
    let r = RANGES.lock().unwrap();
    inside(a, 1) && if a < r.low { !unmapped(a, 1) } else { !r.is_free(a, 1) }
}

/// Nothing of the range is mapped: what lies around the program and its stack is not in the list.
fn unmapped(a: u64, len: u64) -> bool {
    std::fs::read_to_string("/proc/self/maps").is_ok_and(|m| m.lines().all(|l| {
        let mut f = l.split_whitespace();
        let Some((lo, hi)) = f.next().and_then(|r| r.split_once('-')) else { return false };
        let (Ok(lo), Ok(hi)) = (u64::from_str_radix(lo, 16), u64::from_str_radix(hi, 16)) else { return false };
        hi <= a || lo >= a + len || f.next().is_some_and(|p| p.starts_with("---"))
    }))
}

/// Gives a range back to the reservation (inaccessible, no memory behind it) and to the free
/// list, so the next alloc takes it again (merged with its neighbours).
pub fn release(a: u64, len: u64) -> i32 {
    let r = unsafe { libc::mmap(a as _, len as usize, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | libc::MAP_FIXED, -1, 0) };
    changed();
    if r == libc::MAP_FAILED { return super::host_err(); }
    if len >= PAGE && a >= LO && a <= COMMPAGE_RO { RANGES.lock().unwrap().put(a, len); }
    0
}

/// The range `share` holds read-only, and until when (monotonic ns; MAX while held) a write fault
/// there means only that.
pub fn still() -> Option<impl Sized> { Some((SHARING.try_lock().ok()?, RANGES.try_lock().ok()?)) }
static HELD: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static SHARING: Mutex<()> = Mutex::new(());

fn now_ns() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

/// A write fault at `addr` that came from `share`: waits for it, then the write can run again.
pub fn write_held(addr: u64) -> bool {
    if addr < HELD[0].load(Ordering::Acquire) || addr >= HELD[1].load(Ordering::Acquire) { return false; }
    while HELD[2].load(Ordering::Acquire) == u64::MAX { unsafe { libc::usleep(50) }; }
    now_ns() < HELD[2].load(Ordering::Acquire)
}

/// Whether what faulted at `addr` is allowed by now: another thread had the page closed for a moment (`share`, or its own
/// mprotect), and XNU makes the one who comes then wait. `need` is libc's PROT_*. The same access refused again and again
/// is a real fault, whatever the list says.
pub fn allowed_now(pc: u64, addr: u64, need: i32) -> bool {
    thread_local! { static LAST: std::cell::Cell<(u64, u64, u32, u64)> = const { std::cell::Cell::new((0, 0, 0, 0)) }; }
    let ((p, a, n, t), now) = (LAST.get(), now_ns());
    let n = if (p, a) == (pc, addr) && now - t < 100_000_000 { n + 1 } else { 0 };
    LAST.set((pc, addr, n, now));
    n < 64 && std::fs::read_to_string("/proc/self/maps").is_ok_and(|m| m.lines().any(|l| {
        let mut f = l.split_whitespace();
        let (Some((lo, hi)), Some(p)) = (f.next().and_then(|r| r.split_once('-')), f.next()) else { return false };
        let at = |s| u64::from_str_radix(s, 16).unwrap_or(0);
        let p = p.as_bytes();
        let has = if p[0] == b'r' { libc::PROT_READ } else { 0 } | if p[1] == b'w' { libc::PROT_WRITE } else { 0 } | if p[2] == b'x' { libc::PROT_EXEC } else { 0 };
        at(lo) <= addr && addr < at(hi) && has & need == need
    }))
}

/// mach_vm_remap without copy: the pages of [src, src + len) at dst too, so a write at either
/// address is read at the other. AttributeGraph grows its table so and goes on using pointers into
/// the old one: with a copy every SwiftUI program stopped at "attribute failed to set an initial
/// value". Private anonymous memory first becomes shared memory of this process. False, with dst
/// to be filled another way, where part of the range is neither. After iDroid's share_range and
/// make_shareable (GPL-3.0).
pub fn share(src: u64, len: u64, dst: u64) -> bool {
    let _one = SHARING.lock().unwrap();
    let Ok(maps) = std::fs::read_to_string("/proc/self/maps") else { return false };
    let mut parts = vec![]; // start, length, protection, shared
    let mut at = src;
    for l in maps.lines() {
        if at >= src + len { break; }
        let mut f = l.split_whitespace();
        let (Some((lo, hi)), Some(p)) = (f.next().and_then(|r| r.split_once('-')), f.next()) else { return false };
        let (Ok(lo), Ok(hi)) = (u64::from_str_radix(lo, 16), u64::from_str_radix(hi, 16)) else { return false };
        if hi <= at { continue; }
        let path = f.nth(3).unwrap_or("");
        let shared = p.as_bytes()[3] == b's';
        if lo > at || !p.starts_with('r') || (!shared && (p.as_bytes()[2] == b'x' || !(path.is_empty() || path.starts_with('[')))) { return false; }
        let prot = libc::PROT_READ | if p.as_bytes()[1] == b'w' { libc::PROT_WRITE } else { 0 } | if p.as_bytes()[2] == b'x' { libc::PROT_EXEC } else { 0 };
        let end = hi.min(src + len);
        parts.push((at, end - at, prot, shared));
        at = end;
    }
    at >= src + len && parts.into_iter().all(|(p, n, prot, shared)| {
        (shared || make_shared(p, n, prot)) && {
            // An old size of 0 maps a shared mapping's pages again and leaves it where it is.
            let r = unsafe { libc::syscall(libc::SYS_mremap, p, 0usize, n as usize, 3, dst + (p - src)) }; // MAYMOVE | FIXED
            r != -1
        }
    })
}

/// Private anonymous memory becomes a memfd's, read-only while its bytes move (write_held).
fn make_shared(addr: u64, len: u64, prot: i32) -> bool {
    let fd = unsafe { libc::syscall(libc::SYS_memfd_create, c"androk-twice".as_ptr(), 1) } as i32; // MFD_CLOEXEC
    if fd < 0 { return false; }
    HELD[2].store(u64::MAX, Ordering::Release);
    HELD[0].store(addr, Ordering::Release);
    HELD[1].store(addr + len, Ordering::Release);
    let ok = unsafe {
        libc::ftruncate(fd, len as i64) == 0 && libc::mprotect(addr as _, len as usize, libc::PROT_READ) == 0
            && (0..len).step_by(PAGE as usize).all(|o| {
                let b = std::slice::from_raw_parts((addr + o) as *const u8, (len - o).min(PAGE) as usize);
                // Untouched pages stay holes: a table is mostly room to grow.
                b.iter().all(|&x| x == 0) || libc::pwrite(fd, b.as_ptr() as _, b.len(), o as i64) == b.len() as isize
            })
            && libc::mmap(addr as _, len as usize, prot, libc::MAP_SHARED | libc::MAP_FIXED, fd, 0) != libc::MAP_FAILED
    };
    unsafe {
        if !ok { libc::mprotect(addr as _, len as usize, prot); }
        libc::close(fd);
    }
    HELD[2].store(now_ns() + 2_000_000_000, Ordering::Release);
    changed();
    ok
}

/// mprotect. Android refuses an app (SELinux, execmod) to make code of a file's own page that was changed while it was no
/// code, as every function hook does: the range becomes memory of the process's own then, which it lets be code.
pub fn mprotect(at: u64, len: u64, prot: i32) -> i32 {
    let r = protect(at, len, prot);
    changed();
    r
}
/// To be called after each change of what is mapped where, and how.
pub fn changed() { crate::ipc::MEMORY.fetch_add(1, Ordering::SeqCst); }
fn protect(at: u64, len: u64, prot: i32) -> i32 {
    let refused = refused(at, len, prot);
    let r = if refused { -1 } else { unsafe { libc::mprotect(at as _, len as usize, prot) } };
    if r == 0 || prot & libc::PROT_EXEC == 0 || !refused && std::io::Error::last_os_error().raw_os_error() != Some(libc::EACCES) { return r; }
    unsafe {
        let n = len as usize;
        let p = libc::mmap(std::ptr::null_mut(), n, prot | libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
        if p == libc::MAP_FAILED { return -1; }
        // shortcut: the whole range must be readable; code that a hook just wrote to is.
        std::ptr::copy_nonoverlapping(at as *const u8, p as *mut u8, n);
        // In one step at its place: other threads may be in it.
        if libc::mprotect(p, n, prot) != 0
            || libc::syscall(libc::SYS_mremap, p, n, n, 3, at) == -1 { // MAYMOVE | FIXED
            libc::munmap(p, n);
            return -1;
        }
    }
    super::clear_cache(at, len);
    0
}
/// With ANDROK_SELINUX set, on hosts that are no Android: what Android would refuse. The CI sets it; without it launchd
/// ran there and on no phone.
#[cfg(not(target_os = "android"))]
fn refused(at: u64, len: u64, prot: i32) -> bool {
    static ASK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if prot & libc::PROT_EXEC == 0 || !*ASK.get_or_init(|| cfg!(test) || std::env::var_os("ANDROK_SELINUX").is_some()) { return false; }
    std::fs::read_to_string("/proc/self/maps").is_ok_and(|m| m.lines().any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        let Some((lo, hi)) = f[0].split_once('-').map(|(a, b)| (u64::from_str_radix(a, 16).unwrap_or(0), u64::from_str_radix(b, 16).unwrap_or(0))) else { return false };
        lo < at + len && at < hi && f[1] == "rw-p" && f.get(5).is_some_and(|p| p.starts_with('/'))
    }))
}
#[cfg(target_os = "android")]
fn refused(_: u64, _: u64, _: i32) -> bool { false }

#[cfg(test)]
mod tests {
    fn ranges() -> super::Ranges { super::Ranges { free: vec![], next: 1000, low: 0 } }

    #[test]
    fn free_ranges_are_there_once() {
        let mut r = ranges();
        for (a, len) in [(100, 10), (200, 10), (50, 10), (110, 5), (95, 10), (40, 5), (205, 20)] { r.put(a, len); }
        assert_eq!(r.free, [(40, 5), (50, 10), (95, 20), (200, 25)]);
        r.put(45, 160);
        assert_eq!(r.free, [(40, 185)]);
        r.put(990, 50); // only what was ever given
        assert_eq!(r.free, [(40, 185), (990, 10)]);
    }

    #[test]
    fn a_block_grows_only_into_free_memory() {
        let mut r = ranges();
        let (a, b) = (r.alloc(64, 1).unwrap(), r.alloc(64, 1).unwrap());
        assert_eq!((a, b), (1000, 1064));
        assert!(!r.is_free(a + 64, 32)); // b's
        r.put(b, 64);
        assert!(r.is_free(a + 64, 32) && r.is_free(a + 64, 200)); // to beyond what was ever given
        r.take(a + 64, 32);
        assert_eq!(r.alloc(32, 1), Some(1096));
        assert_eq!(r.alloc(32, 1), Some(1128));
    }

    #[test]
    fn every_page_has_one_owner() {
        // Random calls against a plain table of owners.
        let mut r = super::Ranges { free: vec![], next: 100, low: 100 };
        let mut owned = [false; 400];
        let mut x = 7u64;
        let mut rnd = |n: u64| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x % n };
        for _ in 0..200_000 {
            let (a, len) = (100 + rnd(200), 1 + rnd(20));
            let part = a as usize..(a + len) as usize;
            match rnd(4) {
                0 | 1 => {
                    let align = 1 << rnd(4);
                    let Some(at) = (r.next < 370).then(|| r.alloc(len, align).unwrap()) else { continue };
                    assert_eq!(at % align, 0);
                    for p in &mut owned[at as usize..(at + len) as usize] { assert!(!*p); *p = true; }
                }
                2 => { r.put(a, len); owned[part].fill(false); }
                _ => {
                    assert_eq!(r.is_free(a, len), !owned[part.clone()].iter().any(|&p| p));
                    if rnd(2) == 0 { r.take(a, len); owned[part].fill(true); }
                }
            }
        }
        assert!(r.free.windows(2).all(|w| w[0].0 + w[0].1 < w[1].0));
    }

    #[test]
    fn changed_code_of_a_file_is_code_again() {
        let f = std::fs::File::open("/proc/self/exe").unwrap();
        let n = super::PAGE as usize;
        unsafe {
            let p = libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ | libc::PROT_EXEC, libc::MAP_PRIVATE, std::os::fd::AsRawFd::as_raw_fd(&f), 0);
            assert_eq!(super::mprotect(p as u64, n as u64, libc::PROT_READ | libc::PROT_WRITE), 0);
            (p as *mut [u32; 2]).write([0x5280_0540, 0xD65F_03C0]); // mov w0, #42; ret
            assert!(super::refused(p as u64, n as u64, libc::PROT_READ | libc::PROT_EXEC));
            assert_eq!(super::mprotect(p as u64, n as u64, libc::PROT_READ | libc::PROT_EXEC), 0);
            assert_eq!(std::mem::transmute::<*mut libc::c_void, extern "C" fn() -> i32>(p)(), 42);
            assert_eq!(*(p as *const u8).add(16), std::fs::read("/proc/self/exe").unwrap()[16]); // the rest is as it was
        }
    }

    #[test]
    fn a_page_closed_for_a_moment_is_no_fault() {
        extern "C" fn handler(_: i32, info: *mut libc::siginfo_t, _: *mut libc::c_void) {
            if !super::allowed_now(1, unsafe { (*info).si_addr() } as u64, libc::PROT_WRITE) { unsafe { libc::usleep(20) }; }
        }
        let n = super::PAGE as usize;
        unsafe {
            let p = libc::mmap(std::ptr::null_mut(), 2 * n, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) as u64;
            libc::mprotect((p + super::PAGE) as _, n, libc::PROT_READ);
            assert!(super::allowed_now(2, p, libc::PROT_WRITE) && super::allowed_now(2, p + super::PAGE, libc::PROT_READ));
            assert!(!super::allowed_now(2, p + super::PAGE, libc::PROT_WRITE) && !super::allowed_now(2, p, libc::PROT_EXEC));
            // One refused for ever is a fault, though the page seems open.
            assert_eq!((0..100).filter(|_| super::allowed_now(3, p, libc::PROT_WRITE)).count(), 64);
            // A thread closes and opens the page while this one writes to it.
            let mut old: libc::sigaction = std::mem::zeroed();
            let mut new: libc::sigaction = std::mem::zeroed();
            new.sa_sigaction = handler as *const () as usize;
            new.sa_flags = libc::SA_SIGINFO;
            libc::sigaction(libc::SIGSEGV, &new, &mut old);
            let t = std::thread::spawn(move || for _ in 0..200 {
                libc::mprotect(p as _, 0x4000, libc::PROT_READ);
                libc::mprotect(p as _, 0x4000, libc::PROT_READ | libc::PROT_WRITE);
                libc::usleep(50);
            });
            let mut i = 0u64;
            while !t.is_finished() { i += 1; (p as *mut u64).write_volatile(i); }
            t.join().unwrap();
            assert_eq!((p as *const u64).read_volatile(), i);
            libc::sigaction(libc::SIGSEGV, &old, std::ptr::null_mut());
            libc::munmap(p as _, 2 * n);
        }
    }

    #[test]
    fn a_shared_remap_reads_writes_of_either_address() {
        const N: usize = 0x8000;
        unsafe {
            let map = |n| libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) as *mut u8;
            // qemu-user refuses an mremap of old size 0; arm64 CI and phones run this for real.
            let probe = libc::mmap(std::ptr::null_mut(), N, libc::PROT_READ, libc::MAP_SHARED | libc::MAP_ANONYMOUS, -1, 0);
            if libc::syscall(libc::SYS_mremap, probe, 0usize, N, 3, map(N)) == -1 { return; }
            let (old, new, third) = (map(N), map(2 * N), map(4 * N));
            *old.add(5) = 7;
            assert!(super::share(old as u64, N as u64, new as u64));
            assert_eq!(*new.add(5), 7);
            *old.add(0x4001) = 8;
            *new.add(6) = 9;
            assert_eq!((*new.add(0x4001), *old.add(6)), (8, 9));
            // Grown again: a shared part and a private one, as AttributeGraph's table is then.
            *new.add(N + 3) = 1;
            assert!(super::share(new as u64, 2 * N as u64, third as u64));
            *third.add(5) = 77;
            *third.add(N + 3) = 2;
            assert_eq!((*old.add(5), *new.add(N + 3)), (77, 2));
        }
    }
}
