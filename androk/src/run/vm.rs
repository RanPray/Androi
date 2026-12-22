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
/// mmap(NULL) and vm_allocate hand out addresses from here up.
static NEXT: AtomicU64 = AtomicU64::new(0x2_0000_0000);
/// Ranges `release` gave back, sorted by address and merged when they touch: allocated again
/// first-fit. The kernel's own VMAs would otherwise pile up one per freed range (65,517 is
/// the limit: mmap then fails with ENOMEM, and vm_allocate answers KERN_NO_SPACE).
static FREE: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());

const MAP_FIXED_NOREPLACE: i32 = 0x10_0000;

pub fn round(n: u64) -> u64 { (n + PAGE - 1) & !(PAGE - 1) }
pub fn inside(a: u64, len: u64) -> bool { a >= LO && a <= HI && len <= HI - a }

/// Takes the whole range, inaccessible, so nothing of the host lands in it.
pub fn reserve() -> Result<(), String> {
    let r = unsafe { libc::mmap(LO as _, (HI - LO) as usize, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | MAP_FIXED_NOREPLACE, -1, 0) };
    if r as u64 != LO { return Err(format!("cannot reserve guest memory at {LO:#x}: {}", std::io::Error::last_os_error())); }
    Ok(())
}

/// A free range of `size` bytes aligned to `align` (a power of two, at least a page).
pub fn alloc(size: u64, align: u64) -> Option<u64> {
    let align = align.max(PAGE);
    let size = round(size);
    // A range `release` gave back first (lowest address that fits), splitting it when larger.
    {
        let mut free = FREE.lock().unwrap();
        for i in 0..free.len() {
            let (base, len) = free[i];
            let a = (base + align - 1) & !(align - 1);
            let Some(end) = a.checked_add(size) else { continue };
            if end > base + len { continue; }
            if a == base && end == base + len { free.remove(i); }
            else if a == base { free[i] = (end, base + len - end); }
            else { free[i] = (base, a - base); free.insert(i + 1, (end, base + len - end)); }
            return Some(a);
        }
    }
    let mut cur = NEXT.load(Ordering::Relaxed);
    loop {
        let a = (cur + align - 1) & !(align - 1);
        let end = a.checked_add(size)?;
        if end > COMMPAGE_RO { return None; }
        match NEXT.compare_exchange(cur, end, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Some(a),
            Err(v) => cur = v,
        }
    }
}

/// Moves allocations above `end` (the shared region's end).
pub fn above(end: u64) { NEXT.fetch_max(round(end), Ordering::Relaxed); }

/// Gives a range back to the reservation (inaccessible, no memory behind it) and to the free
/// list, so the next alloc takes it again (merged with its neighbours).
pub fn release(a: u64, len: u64) -> i32 {
    let r = unsafe { libc::mmap(a as _, len as usize, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | libc::MAP_FIXED, -1, 0) };
    if r == libc::MAP_FAILED { return super::host_err(); }
    if len >= PAGE && a >= LO && a <= COMMPAGE_RO {
        put(&mut FREE.lock().unwrap(), a, len);
    }
    0
}

/// Puts a range among the free ones, as one with all it touches or overlaps: munmap may name memory
/// that is partly free already, and what is there twice would be handed out twice.
fn put(free: &mut Vec<(u64, u64)>, a: u64, len: u64) {
    let i = free.partition_point(|&(b, l)| b + l < a);
    let n = free[i..].iter().take_while(|&&(b, _)| b <= a + len).count();
    let (mut from, mut to) = (a, a + len);
    if n != 0 { from = from.min(free[i].0); to = to.max(free[i + n - 1].0 + free[i + n - 1].1); }
    free.splice(i..i + n, [(from, to - from)]);
}

/// The range `share` holds read-only, and until when (monotonic ns; MAX while held) a write fault
/// there means only that.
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
    ok
}

#[cfg(test)]
mod tests {
    #[test]
    fn free_ranges_are_there_once() {
        let mut f = vec![];
        for (a, len) in [(100, 10), (200, 10), (50, 10), (110, 5), (95, 10), (40, 5), (205, 20)] { super::put(&mut f, a, len); }
        assert_eq!(f, [(40, 5), (50, 10), (95, 20), (200, 25)]);
        super::put(&mut f, 45, 160);
        assert_eq!(f, [(40, 185)]);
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
