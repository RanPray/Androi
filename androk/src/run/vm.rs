//! Guest memory: one reserved range of the address space. Guest code lives only there, which is
//! how the seccomp filter tells its system calls from androk's own (by the calling address).

use std::sync::atomic::{AtomicU64, Ordering};

pub const LO: u64 = 0x1_0000_0000; // 4 GiB: the end of __PAGEZERO
pub const HI: u64 = 0x10_0000_0000; // 64 GiB
pub const PAGE: u64 = 0x4000; // iOS pages are 16 KiB
pub const COMMPAGE: u64 = 0xF_FFFF_C000;
pub const COMMPAGE_RO: u64 = 0xF_FFFF_4000;
pub const STACK_TOP: u64 = 0x1_7000_0000;
pub const STACK_SIZE: u64 = 8 << 20;
/// mmap(NULL) and vm_allocate hand out addresses from here up.
static NEXT: AtomicU64 = AtomicU64::new(0x2_0000_0000);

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
/// shortcut: addresses are never reused after munmap; a free list comes when long-running processes need it.
pub fn alloc(size: u64, align: u64) -> Option<u64> {
    let align = align.max(PAGE);
    let size = round(size);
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

/// Gives a range back to the reservation (inaccessible, no memory behind it).
pub fn release(a: u64, len: u64) -> i32 {
    let r = unsafe { libc::mmap(a as _, len as usize, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | libc::MAP_FIXED, -1, 0) };
    if r == libc::MAP_FAILED { super::host_err() } else { 0 }
}
