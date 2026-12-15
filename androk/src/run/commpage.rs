//! The commpage: the page XNU maps into every process with the CPU's features and the clock.
//! Layout from XNU's osfmk/arm/cpu_capabilities.h, as iDroid fills it (GPL-3.0), minus its fast clock.

use super::vm;

/// mach_absolute_time ticks at 24 MHz, as on the A12.
pub const FREQ: u64 = 24_000_000;

pub fn absolute_time() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    (t.tv_sec as u64) * FREQ + (t.tv_nsec as u64) * 3 / 125
}

fn capabilities(ncpu: u64, lse: bool) -> u64 {
    // AdvSIMD, Vfp, Event, FMA, Cache64, FastThreadLocalStorage, UCNormalMemory.
    let mut c = 0x100 | 0x400 | 0x1000 | 0x2000 | 0x20 | 0x80 | 0x800 | (ncpu & 0xFF) << 16;
    if lse { c |= 0x0200_0000; }
    c
}

pub fn install(lse: bool) -> Result<(), String> {
    let ncpu = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_CONF) }.max(1) as u64;
    let mem = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) as u64 * libc::sysconf(libc::_SC_PAGESIZE) as u64 };
    for a in [vm::COMMPAGE, vm::COMMPAGE_RO] {
        let r = unsafe { libc::mmap(a as _, vm::PAGE as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) };
        if r == libc::MAP_FAILED { return Err("commpage".into()); }
        let p = unsafe { std::slice::from_raw_parts_mut(a as *mut u8, vm::PAGE as usize) };
        let mut put = |o: usize, v: &[u8]| p[o..o + v.len()].copy_from_slice(v);
        let caps = capabilities(ncpu, lse);
        put(0x000, b"commpage 64-bit\0");
        put(0x010, &caps.to_le_bytes());
        put(0x01E, &3u16.to_le_bytes()); // version
        put(0x020, &(caps as u32).to_le_bytes());
        put(0x022, &[ncpu as u8]);
        put(0x024, &[14, 14]); // user page shift, 32 and 64 bit
        put(0x026, &64u16.to_le_bytes()); // cache line
        put(0x02F, &[1]); // clusters
        put(0x034, &[ncpu as u8, ncpu as u8, ncpu as u8, 14]); // physical, logical, active CPUs, kernel page shift
        put(0x038, &mem.to_le_bytes());
        put(0x080, &0x07d34b9fu32.to_le_bytes()); // CPUFAMILY_ARM_VORTEX_TEMPEST (A12)
        // No user-space timebase (0x090 = USER_TIMEBASE_NONE): mach_absolute_time traps, androk answers.
        let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut now) };
        let wall_us = now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1000;
        put(0x0A0, &(wall_us - absolute_time() / (FREQ / 1_000_000)).to_le_bytes()); // boot time
        unsafe { libc::mprotect(a as _, vm::PAGE as usize, libc::PROT_READ) };
    }
    Ok(())
}
