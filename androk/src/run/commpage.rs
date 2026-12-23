//! The commpage: the page XNU maps into every process with the CPU's features and the clock.
//! Layout from XNU's osfmk/arm/cpu_capabilities.h, as iDroid fills it (GPL-3.0), minus its fast clock.

use super::vm;
use std::sync::atomic::{AtomicU64, Ordering::{Relaxed, SeqCst}};

/// mach_absolute_time ticks at 24 MHz, as on the A12.
pub const FREQ: u64 = 24_000_000;

pub fn absolute_time() -> u64 {
    let (int, frac) = scale(rate());
    ticks(counter(), int, frac)
}

/// Where the commpage keeps scale()'s factors for the patched mach_absolute_time (cache.rs): a
/// place XNU leaves empty.
const SCALE: usize = 0xF80;
/// Where it keeps this process's entry for system calls that do not trap (fast.rs).
pub const COMM_ENTRY: u64 = vm::COMMPAGE + SCALE as u64 + 16;
const RATE: &str = "ANDROK_CNTFRQ";

fn counter() -> u64 {
    let v: u64;
    unsafe { std::arch::asm!("isb", "mrs {}, cntvct_el0", out(reg) v, options(nomem, nostack)) };
    v
}

/// Ticks of FREQ per counter tick: the whole part, and the rest in 2^-64ths.
fn scale(hz: u64) -> (u64, u64) { (FREQ / hz, (((FREQ % hz) as u128) << 64).div_euclid(hz as u128) as u64) }
fn ticks(count: u64, int: u64, frac: u64) -> u64 { count.wrapping_mul(int).wrapping_add(((count as u128 * frac as u128) >> 64) as u64) }

/// The counter's rate. The boot's first process measures it and hands it on: some phones' CNTFRQ_EL0
/// is wrong (Exynos 2100, after iDroid's counter.cpp), and every process must scale alike.
fn rate() -> u64 {
    static HZ: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *HZ.get_or_init(|| {
        if let Some(hz) = std::env::var(RATE).ok().and_then(|v| v.parse().ok()).filter(|&h| h != 0) { return hz; }
        let said: u64;
        unsafe { std::arch::asm!("mrs {}, cntfrq_el0", out(reg) said, options(nomem, nostack)) };
        let sample = || {
            // The counter between two clock reads, close together: a preemption is tried again.
            loop {
                let t = std::time::Instant::now();
                let c = counter();
                if t.elapsed().as_micros() < 50 { return (t, c); }
            }
        };
        let (t0, c0) = sample();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let (t1, c1) = sample();
        let hz = ((c1 - c0) as f64 / (t1 - t0).as_secs_f64()) as u64;
        let hz = if hz.abs_diff(said) <= hz / 200 { said } else { ((hz + 50_000) / 100_000 * 100_000).max(100_000) };
        std::env::set_var(RATE, hz.to_string());
        crate::ipc::log(&format!("androk: counter at {hz} Hz (CNTFRQ {said})"));
        hz
    })
}

/// Linux's AT_HWCAP2 bits (asm/hwcap.h), which the libc crate lacks for musl.
pub const HWCAP2_DCPODP: u64 = 1 << 0;
pub const HWCAP2_FLAGM2: u64 = 1 << 7;
pub const HWCAP2_FRINT: u64 = 1 << 8;
pub const HWCAP2_I8MM: u64 = 1 << 13;
pub const HWCAP2_BF16: u64 = 1 << 14;
pub const HWCAP2_BTI: u64 = 1 << 17;

/// cpu_capabilities64: what iOS's libraries choose their code by. The host's features, as iDroid's commpage.cpp
/// names them; pointer authentication and SME stay unsaid.
fn capabilities(ncpu: u64, lse: bool) -> u64 {
    let (hw, hw2) = unsafe { (libc::getauxval(libc::AT_HWCAP), libc::getauxval(libc::AT_HWCAP2)) };
    // AdvSIMD, Vfp, Event, FMA, Cache64, FastThreadLocalStorage, UCNormalMemory.
    let mut c = 0x100 | 0x400 | 0x1000 | 0x2000 | 0x20 | 0x80 | 0x800 | (ncpu & 0xFF) << 16;
    if lse { c |= 0x0200_0000; }
    for (bit, cap) in [(libc::HWCAP_FPHP, 0x8), (libc::HWCAP_ASIMDHP, 0x200), (libc::HWCAP_ASIMDFHM, 0x4000), (libc::HWCAP_AES, 0x0100_0000),
        (libc::HWCAP_CRC32, 0x0400_0000), (libc::HWCAP_SHA512, 0x8000_0000), (libc::HWCAP_SHA3, 1 << 32), (libc::HWCAP_FCMA, 1 << 33),
        (libc::HWCAP_FLAGM, 1 << 40), (libc::HWCAP_ASIMDDP, 1 << 42), (libc::HWCAP_ASIMDRDM, 1 << 43), (libc::HWCAP_SB, 1 << 45),
        (libc::HWCAP_LRCPC, 1 << 48), (libc::HWCAP_ILRCPC, 1 << 49), (libc::HWCAP_JSCVT, 1 << 50), (libc::HWCAP_DCPOP, 1 << 52),
        (libc::HWCAP_USCAT, 1 << 54), (libc::HWCAP_DIT, 1 << 57)] { if hw & bit != 0 { c |= cap; } }
    for (bit, cap) in [(HWCAP2_FLAGM2, 1 << 41), (HWCAP2_FRINT, 1 << 46), (HWCAP2_DCPODP, 1 << 53)] { if hw2 & bit != 0 { c |= cap; } }
    c
}

/// The commpage as androk may write it (the guest's views are read-only).
static WRITABLE: AtomicU64 = AtomicU64::new(0);

/// Moves _COMM_PAGE_CPU_QUIESCENT_COUNTER on, at most every 4 ms, on the way through a system call. A
/// dispatch_once whose work is done says so to everybody only once it has moved by four; it stood still, so every
/// later pass took the slow way for good. After iDroid's commpage.cpp and quiescent.h.
pub fn tick() {
    static DUE: AtomicU64 = AtomicU64::new(0);
    let now: u64;
    unsafe { std::arch::asm!("mrs {}, cntvct_el0", out(reg) now, options(nomem, nostack)) };
    let (due, page) = (DUE.load(Relaxed), WRITABLE.load(Relaxed));
    if now < due || page == 0 || DUE.compare_exchange(due, now + rate() / 250, SeqCst, Relaxed).is_err() { return; }
    unsafe { &*((page + 0x180) as *const AtomicU64) }.fetch_add(1, SeqCst);
}

/// Tells the time of day to the page: for the next second iOS's gettimeofday reads it there, without a system call
/// (libsystem_kernel's __commpage_gettimeofday; XNU's commpage_set_timestamp). TikTok asks 14 000 times a second.
pub fn set_time_of_day(ticks: u64, now: &libc::timespec) {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let page = WRITABLE.load(Relaxed);
    if page == 0 || BUSY.swap(true, SeqCst) { return; }
    let word = |i: u64| unsafe { &*((page + 0x120 + 8 * i) as *const AtomicU64) };
    word(0).store(0, SeqCst); // who reads meanwhile asks androk
    for (i, v) in time_words(now).into_iter().enumerate() { word(i as u64 + 1).store(v, SeqCst); }
    word(0).store(ticks, SeqCst);
    BUSY.store(false, SeqCst);
}
/// Seconds, the rest in 2^-64ths, those a tick, and the ticks this holds for.
fn time_words(now: &libc::timespec) -> [u64; 4] {
    let part = |ns: u128| ((ns << 64) / 1_000_000_000) as u64;
    [now.tv_sec as u64, part(now.tv_nsec as u128), ((1u128 << 64) / FREQ as u128) as u64, FREQ]
}

pub fn install(lse: bool) -> Result<(), String> {
    let ncpu = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_CONF) }.max(1) as u64;
    let mem = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) as u64 * libc::sysconf(libc::_SC_PAGESIZE) as u64 };
    let page = vm::PAGE as usize;
    let fd = unsafe { libc::syscall(libc::SYS_memfd_create, c"androk-commpage".as_ptr(), 1) } as i32;
    let map = |at: u64, prot: i32, fixed: i32| {
        let r = unsafe { libc::mmap(at as _, page, prot, libc::MAP_SHARED | fixed, fd, 0) };
        if r == libc::MAP_FAILED { Err(format!("commpage: {}", std::io::Error::last_os_error())) } else { Ok(r as u64) }
    };
    if fd < 0 || unsafe { libc::ftruncate(fd, page as i64) } != 0 { return Err(format!("commpage: {}", std::io::Error::last_os_error())); }
    let w = map(0, libc::PROT_READ | libc::PROT_WRITE, 0)?;
    {
        let p = unsafe { std::slice::from_raw_parts_mut(w as *mut u8, page) };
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
        // No user-space timebase (0x090 = USER_TIMEBASE_NONE): dyld's own mach_absolute_time and
        // mach_continuous_time trap, androk answers. libsystem_kernel's scales by itself (cache.rs).
        let (int, frac) = scale(rate());
        put(SCALE, &int.to_le_bytes());
        put(SCALE + 8, &frac.to_le_bytes());
        put(SCALE + 16, &super::fast::entry().to_le_bytes());
        let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut now) };
        let wall_us = now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1000;
        put(0x0A0, &(wall_us - absolute_time() / (FREQ / 1_000_000)).to_le_bytes()); // boot time
    }
    for a in [vm::COMMPAGE, vm::COMMPAGE_RO] { map(a, libc::PROT_READ, libc::MAP_FIXED)?; }
    unsafe { libc::close(fd) };
    WRITABLE.store(w, SeqCst);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_time_of_day_goes_on_by_itself() {
        // As ___commpage_gettimeofday_internal reckons.
        let [sec, frac, scale, limit] = time_words(&libc::timespec { tv_sec: 1_798_034_800, tv_nsec: 999_999_000 });
        let at = |ticks: u64| { let t = ((sec as u128) << 64 | frac as u128) + scale as u128 * ticks as u128; ((t >> 64) as u64, ((t as u64 >> 32) * 1_000_000) >> 32) };
        assert_eq!(at(0), (1_798_034_800, 999_998)); // cut, not rounded
        assert_eq!(at(48), (1_798_034_801, 0));
        assert_eq!(at(FREQ / 2), (1_798_034_801, 499_998));
        assert_eq!(limit, FREQ);
    }

    #[test]
    fn a_counter_second_is_a_second_of_ticks() {
        for hz in [19_200_000, 24_000_000, 26_000_000, 13_000_000, 62_500_000, 1_000_000_000] {
            let (int, frac) = scale(hz);
            // Ten days up: within a tick a day.
            assert!(ticks(hz * 864_000, int, frac).abs_diff(FREQ * 864_000) <= 10, "{hz}");
        }
    }
    #[test]
    fn absolute_time_runs_at_24_mhz() {
        rate(); // measured outside the timed part
        let (t, a) = (std::time::Instant::now(), absolute_time());
        std::thread::sleep(std::time::Duration::from_millis(100));
        let (b, d) = (absolute_time(), t.elapsed().as_secs_f64());
        assert!(((b - a) as f64 / FREQ as f64 - d).abs() < 0.02, "{} in {d} s", b - a);
    }
}
