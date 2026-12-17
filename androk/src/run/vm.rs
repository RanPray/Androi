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
        let mut free = FREE.lock().unwrap();
        let at = free.partition_point(|&(b, _)| b < a);
        free.insert(at, (a, len));
        // Merge with the neighbours it touches.
        let i = at;
        while i + 1 < free.len() && free[i].0 + free[i].1 == free[i + 1].0 { free[i].1 += free[i + 1].1; free.remove(i + 1); }
        if i > 0 && free[i - 1].0 + free[i - 1].1 == free[i].0 { free[i - 1].1 += free[i].1; free.remove(i); }
    }
    0
}
