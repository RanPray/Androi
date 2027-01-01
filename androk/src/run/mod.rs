//! Running a guest: map the program and dyld into guest memory, build the stack XNU would, install
//! the seccomp filter and the SIGSYS handler, and jump in. Every `svc #0x80` the guest makes then
//! comes back as SIGSYS (or, from libsystem_kernel, straight: fast.rs) and is answered by `sys`. The design follows iDroid's ikernel (GPL-3.0).

pub mod commpage;
pub mod sys;
mod signal;
pub mod thread;
mod kevent;
mod mutex;
mod rwlock;
mod proc;
mod cache;
mod fast;

pub(crate) mod vm;

use crate::macho;
use crate::path::Fs;
use std::ffi::CString;
use std::io::Write;
use std::os::fd::AsRawFd;

pub fn host_err() -> i32 { crate::darwin::errno(std::io::Error::last_os_error().raw_os_error().unwrap_or(5)) }

/// The log androk writes, away from the guest's descriptors.
pub static mut LOG_FD: i32 = 2;
pub static mut TRACE: bool = false;
/// os_log lines (stderr) of this process go to the log, without the syscall trace.
pub static mut OSLOG: bool = false;
static mut OSLOG_DEBUG: bool = false;
/// Of the debug lines only those that tell why nothing is loaded or played.
static mut OSLOG_TOLD: bool = false;
/// This is Andarium: what it prints goes into the log too (sys.rs `printed`), and it needs a few things of its own.
pub static mut ANDARIUM: bool = false;
/// Whether a line of os_log goes into the log.
pub fn told(line: &str) -> bool {
    static LEFT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(4000);
    const WORDS: [&str; 22] = ["<<<<", "SampleBuffer", "rror", "ailed", "Task <", "status", "timed out", "denied", "refused", "unsatisfied", "No route", "offline", "AVAudioSession",
        "AudioQueue", "AVPlayer", "FigPlayer", "VTDecompression", "trust", "Guard", "eychain", "ttest", "could not"];
    if !unsafe { OSLOG_TOLD } { return true; }
    WORDS.iter().any(|w| line.contains(w)) && LEFT.fetch_update(std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed, |n| n.checked_sub(1)).is_ok()
}
/// Libraries are inserted into this process (tweaks): its system functions may be hooked.
pub static mut HOOKS: bool = false;

pub fn log(s: &str) {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
    // A program that loops on a call androk lacks must not fill the disk with one line.
    static LAST: AtomicU64 = AtomicU64::new(0);
    static TIMES: AtomicU32 = AtomicU32::new(0);
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    let same = LAST.swap(h.finish(), Relaxed) == h.finish();
    let n = if same { TIMES.fetch_add(1, Relaxed) + 1 } else { TIMES.store(1, Relaxed); 1 };
    if n > 8 && !n.is_power_of_two() { return; }
    // Every guest process writes to the same log: each line says whose it is.
    let mut line = format!("[{}] {s}", unsafe { libc::getpid() });
    if n > 8 { line += &format!(" ({n} times)"); }
    line.push('\n');
    unsafe { libc::write(LOG_FD, line.as_ptr() as _, line.len()) };
}

pub struct Options { pub root: std::path::PathBuf, pub trace: bool, pub log: Option<String>, pub argv: Vec<String>, pub argv0: Option<String>, pub env: Vec<String>, pub shm: Option<i32>, pub task: Option<i32>, pub kind: u32 }

struct Loaded { mh: u64, entry: u64, end: u64 }

/// Maps one Mach-O at `slide` and rewrites its code. Returns its header address and entry point.
fn map(file: &std::fs::File, img: &macho::Image, slide: u64, pac: bool) -> Result<Loaded, String> {
    let (mut mh, mut end) = (0, 0);
    for s in img.segments.iter().filter(|s| s.vmsize > 0 && s.vmaddr + slide >= vm::LO) {
        let a = s.vmaddr + slide;
        if !vm::inside(a, s.vmsize) { return Err(format!("segment {} at {a:#x} is outside guest memory", s.name)); }
        let prot = (s.initprot & 7) as i32;
        let filesize = s.filesize.min(s.vmsize);
        let mapped = (filesize + 4095) & !4095;
        if filesize > 0 {
            let r = unsafe { libc::mmap(a as _, mapped as usize, prot | libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_FIXED, file.as_raw_fd(), (img.base + s.fileoff) as libc::off_t) };
            if r == libc::MAP_FAILED { return Err(format!("map {}: {}", s.name, std::io::Error::last_os_error())); }
            if s.fileoff == 0 { mh = a; }
        }
        if s.vmsize > mapped {
            let r = unsafe { libc::mmap((a + mapped) as _, (s.vmsize - mapped) as usize, prot | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) };
            if r == libc::MAP_FAILED { return Err(format!("zero-fill {}: {}", s.name, std::io::Error::last_os_error())); }
        }
        if mapped > filesize {
            // The rest of the last file page is not part of the segment's file bytes.
            unsafe { std::ptr::write_bytes((a + filesize) as *mut u8, 0, (mapped - filesize).min(s.vmsize - filesize) as usize) };
        }
        end = end.max(a + s.vmsize);
    }
    if img.x1 { end = x1_rewrite(&img.code.iter().map(|&(a, n)| (a + slide, n)).collect::<Vec<_>>(), vm::round(end))?; }
    let done = crate::rewrite::done(file, pac);
    let changed: usize = img.code.iter().filter(|_| !done).map(|&(addr, size)| rewrite(addr + slide, size, pac)).sum();
    for s in img.segments.iter().filter(|s| s.vmsize > 0 && s.vmaddr + slide >= vm::LO) {
        let a = s.vmaddr + slide;
        vm::mprotect(a, s.vmsize, (s.initprot & 7) as i32);
    }
    if mh == 0 { return Err("no Mach-O header mapped".into()); }
    let entry = match (img.thread_pc, img.main_off) { (Some(pc), _) => pc + slide, (None, Some(off)) => mh + off, _ => 0 };
    if unsafe { TRACE } { log(&format!("androk: mapped {:#x}..{end:#x}, entry {entry:#x}, {changed} code words rewritten", mh)); }
    Ok(Loaded { mh, entry, end })
}

/// How much may follow a program for the A20: what of its code did not fit in its place.
const X1_ROOM: u64 = 1 << 20;

/// The code of a library for the A20 that dyld has mapped: the longer pieces go where memory is free, which is near.
pub fn x1_library(code: &[(u64, u64)]) -> Result<(), String> {
    let at = vm::alloc_near(X1_ROOM, code.first().map_or(0, |c| c.0)).ok_or("no room for the A20's instructions")?;
    let end = x1_rewrite(code, at);
    let from = *end.as_ref().unwrap_or(&at);
    vm::release(from, at + X1_ROOM - from);
    end.map(|_| ())
}

/// The code (addresses and sizes) of a program for the A20 in words that every arm64 CPU has; what takes more than one goes
/// to `at`. Returns where that ends.
fn x1_rewrite(code: &[(u64, u64)], at: u64) -> Result<u64, String> {
    let mut rooms = [crate::rewrite::Room { at, size: X1_ROOM, words: vec![] }];
    for &(addr, size) in code {
        let words = unsafe { std::slice::from_raw_parts_mut(addr as *mut u32, (size / 4) as usize) };
        crate::rewrite::x1_code(words, addr, &mut rooms, crate::rewrite::no_unscaled())?;
        clear_cache(addr, size);
    }
    let words = &rooms[0].words;
    if words.is_empty() { return Ok(at); }
    let len = vm::round(words.len() as u64 * 4);
    let r = unsafe { libc::mmap(at as _, len as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) };
    if r == libc::MAP_FAILED { return Err(format!("room for the A20's instructions: {}", std::io::Error::last_os_error())); }
    unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), at as *mut u32, words.len()) };
    vm::mprotect(at, len, libc::PROT_READ | libc::PROT_EXEC);
    clear_cache(at, len);
    Ok(at + len)
}

/// launchd ends an extension that has not checked in after its 5 s, and what wants it asks again: on a slow phone the
/// wallpaper's program never got there and the wallpaper stayed white. It waits four times as long here.
fn patient(img: &macho::Image, slide: u64) -> bool {
    img.code.iter().any(|&(addr, size)| {
        let at = addr + slide;
        let words = unsafe { std::slice::from_raw_parts_mut(at as *mut u32, (size / 4) as usize) };
        let Some(i) = crate::rewrite::check_in(words) else { return false };
        let page = (at + i as u64 * 4) & !(vm::PAGE - 1);
        // Code all the while: Android lets no app make a changed page of a file code again (SELinux, execmod).
        if vm::mprotect(page, 2 * vm::PAGE, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC) != 0 { return false; }
        words[i..i + 2].copy_from_slice(&crate::rewrite::CHECK_IN_20_S);
        vm::mprotect(page, 2 * vm::PAGE, libc::PROT_READ | libc::PROT_EXEC);
        clear_cache(at + i as u64 * 4, 8);
        true
    })
}

/// Rewrites mapped code and makes it visible to the CPU; returns how many words changed.
pub fn rewrite(at: u64, len: u64, pac: bool) -> usize {
    let words = unsafe { std::slice::from_raw_parts_mut(at as *mut u32, (len / 4) as usize) };
    words.chunks_mut(1024).map(|c| {
        let n = crate::rewrite::code(c, pac);
        if n != 0 { clear_cache(c.as_ptr() as u64, c.len() as u64 * 4); }
        n
    }).sum()
}

/// Make rewritten code visible to the CPU. Android's libgcc has no `__clear_cache`, so do it by hand
/// (64-byte lines: the smallest on arm64 phones; CTR_EL0 is not read).
pub fn clear_cache(a: u64, len: u64) {
    let (start, end) = (a & !63, a + len);
    unsafe {
        let mut p = start;
        while p < end { core::arch::asm!("dc cvau, {0}", in(reg) p); p += 64; }
        core::arch::asm!("dsb ish");
        p = start;
        while p < end { core::arch::asm!("ic ivau, {0}", in(reg) p); p += 64; }
        core::arch::asm!("dsb ish", "isb");
    }
}

fn open_image(fs: &Fs, guest: &str) -> Result<(std::fs::File, macho::Image), String> {
    let host = fs.host(guest.as_bytes(), true).map_err(|e| format!("{guest}: error {e}"))?;
    let file = std::fs::File::open(&host).map_err(|e| format!("{guest}: {e}"))?;
    let img = crate::codesign::Mapped::new(&file, false).and_then(|m| macho::parse(&m)).map_err(|e| format!("{guest}: {e}"))?;
    Ok((file, img))
}

/// The main stack as XNU builds it for dyld: mach_header, argc, argv, envp, apple[], then the strings.
fn stack(exe: &Loaded, argv: &[String], argv0: Option<&String>, env: &[String]) -> Result<u64, String> {
    let lo = vm::STACK_TOP - vm::STACK_SIZE;
    let r = unsafe { libc::mmap(lo as _, vm::STACK_SIZE as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) };
    if r == libc::MAP_FAILED { return Err("stack".into()); }
    let mut rnd = [0u64; 4];
    unsafe { libc::getrandom(rnd.as_mut_ptr() as _, 32, 0) };
    let apple = [
        format!("executable_path={}", argv[0]),
        format!("ptr_munge=0x{:x}", rnd[0]),
        format!("main_stack=0x{:x},0x{:x},0x{lo:x},0x0", vm::STACK_TOP, vm::STACK_SIZE),
        "executable_cdhash=0000000000000000000000000000000000000000".into(),
        "executable_boothash=0000000000000000000000000000000000000000".into(),
        "arm64e_abi=os".into(),
        format!("th_port=0x{:x}", crate::ipc::THREAD),
        format!("stack_guard=0x{:x}", rnd[1] & !0xFF),
        format!("malloc_entropy=0x{:x},0x{:x}", rnd[2], rnd[3]),
    ];
    let mut sp = vm::STACK_TOP;
    let mut push = |s: &str| -> u64 {
        let c = CString::new(s).unwrap_or_default();
        let b = c.as_bytes_with_nul();
        sp -= b.len() as u64;
        unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), sp as *mut u8, b.len()) };
        sp
    };
    let mut p = vec![exe.mh, argv.len() as u64];
    p.extend(argv0.or(argv.first()).into_iter().chain(&argv[1..]).map(|a| push(a)));
    p.push(0);
    p.extend(env.iter().map(|e| push(e)));
    p.push(0);
    p.extend(apple.iter().map(|a| push(a)));
    p.push(0);
    sp &= !15;
    sp -= p.len() as u64 * 8;
    sp &= !15;
    unsafe { std::ptr::copy_nonoverlapping(p.as_ptr(), sp as *mut u64, p.len()) };
    Ok(sp)
}

/// Lets androk's own system calls through and traps those made from guest memory.
fn seccomp() -> Result<(), String> {
    if crate::rewrite::BRK.load(std::sync::atomic::Ordering::Relaxed) { return Ok(()); }
    let f = |code: u16, k: u32, jt: u8, jf: u8| libc::sock_filter { code, jt, jf, k };
    // seccomp_data: nr, arch, instruction_pointer (u64, little-endian: high word at 12).
    const LD_W_ABS: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
    const JGE_K: u16 = 0x35; // BPF_JMP | BPF_JGE | BPF_K
    const RET_K: u16 = 0x06; // BPF_RET | BPF_K
    let prog = [
        f(LD_W_ABS, 12, 0, 0),
        f(JGE_K, (vm::LO >> 32) as u32, 0, 2),
        f(JGE_K, (vm::HI >> 32) as u32, 1, 0),
        f(RET_K, libc::SECCOMP_RET_TRAP, 0, 0),
        f(RET_K, libc::SECCOMP_RET_ALLOW, 0, 0),
    ];
    let fp = libc::sock_fprog { len: prog.len() as u16, filter: prog.as_ptr() as *mut _ };
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 { return Err(format!("no_new_privs: {}", std::io::Error::last_os_error())); }
        if libc::syscall(libc::SYS_seccomp, libc::SECCOMP_SET_MODE_FILTER, 0, &fp as *const _) != 0 {
            return Err(format!("seccomp: {}", std::io::Error::last_os_error()));
        }
    }
    Ok(())
}

extern "C" fn on_sigsys(_: i32, _: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    let uc = unsafe { &mut *(ctx as *mut libc::ucontext_t) };
    // regs, sp, pc, pstate: the part of the context a call may change.
    sys::call(unsafe { &mut *(std::ptr::addr_of_mut!(uc.uc_mcontext.regs) as *mut fast::Regs) });
}

/// The guest's return addresses along its frame-pointer chain.
pub fn frames(mut fp: u64) -> String {
    let mut s = String::from("\nframes:");
    for _ in 0..24 {
        if fp & 7 != 0 || !vm::inside(fp, 16) { break; }
        // A thread that ended meanwhile takes its stack along: SpringBoard ended here once (iOS 27.3, a report of threads that wait).
        let (Some(next), Some(lr)) = (peek(fp), peek(fp + 8)) else { break };
        if lr == 0 { break; }
        s += &format!(" {:#x}", lr & 0xff_ffff_ffff);
        if next <= fp { break; }
        fp = next;
    }
    s
}

/// The program's memory, or None where nothing can be read.
fn peek(at: u64) -> Option<u64> {
    let mut v = 0u64;
    let local = libc::iovec { iov_base: std::ptr::from_mut(&mut v).cast(), iov_len: 8 };
    let remote = libc::iovec { iov_base: at as *mut libc::c_void, iov_len: 8 };
    (unsafe { libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) } == 8).then_some(v)
}

/// What a crash is read from without the program at hand: the registers, its code up to there, the function called last
/// (often the one whose answer it could not take) and the callers.
fn state(regs: &[u64], pc: u64) -> String {
    let mut s = String::new();
    for (i, r) in regs.iter().take(31).enumerate() { s += &format!("{}x{i}={r:#x}", if i % 4 == 0 { "\n" } else { " " }); }
    s += "\ncode before and at pc:";
    let from = (pc & !7).wrapping_sub(48);
    for i in 0..8 { s += &peek(from + 8 * i).map_or(" ?".into(), |v| format!(" {:08x} {:08x}", v as u32, v >> 32)); }
    if let Some((f, x1)) = crate::rewrite::called(regs[30] & 0xFF_FFFF_FFFF, peek) {
        let text: Vec<u8> = (0..8).map_while(|i| peek(x1 + 8 * i).filter(|_| x1 != 0)).flat_map(u64::to_le_bytes).take_while(|b| (32..127).contains(b)).collect();
        s += &format!("\ncalled last: {f:#x} {}", String::from_utf8_lossy(&text));
    }
    s + &frames(regs[29])
}

/// The text at an address, in quotes behind a space; nothing where there is none.
fn text(at: u64, most: usize) -> String {
    let b: Vec<u8> = (0..most as u64 / 8).map_while(|i| peek(at.wrapping_add(8 * i))).flat_map(u64::to_le_bytes).take_while(|b| (32..127).contains(b)).collect();
    if b.len() < 3 { String::new() } else { format!(" \"{}\"", String::from_utf8_lossy(&b)) }
}

/// Of a program that aborts: the first function outside of iOS's own code that led there, its code up to the call, and
/// its part of the stack. Where that is __stack_chk_fail, something wrote past a buffer in it.
fn aborted(mut fp: u64) -> String {
    for _ in 0..24 {
        let (Some(next), Some(lr)) = (peek(fp), peek(fp + 8).map(|l| l & 0xff_ffff_ffff)) else { break };
        if next <= fp || lr == 0 { break; }
        if !(0x1_8000_0000..0x2_8600_0000).contains(&lr) {
            let words = |from: u64, n: u64| (0..n).map(|i| peek(from + 8 * i).map_or(" ?".into(), |v| format!(" {v:x}"))).collect::<String>();
            let (code, stack) = ((lr & !7) - 1200, (next + 16).saturating_sub(1024).max(fp + 16));
            return format!("\ncode at {code:#x}:{}\nstack at {stack:#x}:{}", words(code, 152), words(stack, (next + 16 - stack) / 8));
        }
        fp = next;
    }
    String::new()
}

/// What a faulting instruction needed: Linux's esr_context, behind the registers, tells a write.
fn need(m: &libc::mcontext_t, addr: u64) -> i32 {
    if addr == m.pc { return libc::PROT_EXEC; }
    // The records start at the first multiple of 16 behind pstate: magic, size, data. The kernel ends them with a 0.
    let mut at = (std::ptr::addr_of!(m.pstate) as u64 + 8 + 15) & !15;
    let end = at + 4096;
    while at + 16 <= end {
        let (magic, size) = unsafe { (*(at as *const u32), *((at + 4) as *const u32)) };
        if magic == 0x4553_5201 { return if unsafe { *((at + 8) as *const u64) } & 1 << 6 != 0 { libc::PROT_WRITE } else { libc::PROT_READ }; }
        if magic == 0 || size < 16 { break; }
        at += size as u64;
    }
    libc::PROT_READ | libc::PROT_WRITE
}

/// A crash of the guest: where, and the frame-pointer chain, then the same signal for the parent.
extern "C" fn on_fault(sig: i32, info: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    let uc = unsafe { &*(ctx as *const libc::ucontext_t) };
    let m = &uc.uc_mcontext;
    let addr = unsafe { (*info).si_addr() } as u64;
    if sig == libc::SIGSEGV && vm::write_held(addr) { return; }
    if sig == libc::SIGSEGV && vm::inside(m.pc, 4) && vm::allowed_now(m.pc, addr, need(m, addr)) {
        static TOLD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if TOLD.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 3 { log(&format!("androk: {addr:#x} was closed for a moment, pc {:#x} goes on", m.pc)); }
        return;
    }
    if sig == libc::SIGTRAP && crate::rewrite::BRK.load(std::sync::atomic::Ordering::Relaxed) && unsafe { *(m.pc as *const u32) } == crate::rewrite::BRK_WORD {
        unsafe { (*(ctx as *mut libc::ucontext_t)).uc_mcontext.pc += 4 };
        return on_sigsys(sig, info, ctx);
    }
    if sig == libc::SIGILL && crate::isa::on_sigill(ctx as *mut libc::ucontext_t) { return; }
    if signal::fault(sig, addr, unsafe { &mut *(std::ptr::addr_of_mut!((*(ctx as *mut libc::ucontext_t)).uc_mcontext.regs) as *mut fast::Regs) }) { return; }
    crate::ipc::stay_if_ending(); // exit() has begun: this thread lives on without its ports
    let mut s = format!("androk: guest crashed: signal {sig} at pc {:#x} (fault address {addr:#x}) lr {:#x} sp {:#x}", m.pc, m.regs[30], m.sp);
    s += &state(&m.regs, m.pc);
    // libmalloc keeps the block it complains of in x8.
    if sig == libc::SIGTRAP && vm::inside(m.regs[8], vm::PAGE) { s += &vm::page_of(m.regs[8], peek); }
    s += &sys::latest();
    log(&s);
    crate::ipc::task_end();
    unsafe {
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
        libc::_exit(128 + sig);
    }
}

thread_local! {
    /// The top of this thread's signal stack, for fast.rs.
    static ALTSTACK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

const ALTSTACK_SIZE: usize = 256 << 10;
/// Each host thread answers its guest's system calls on a stack of its own.
pub fn altstack() {
    // For perf in the CI: it only walks up, and stacks below the guest's memory have its frames above them.
    static LOW: std::sync::OnceLock<Option<std::sync::atomic::AtomicUsize>> = std::sync::OnceLock::new();
    let size = ALTSTACK_SIZE;
    let at = LOW.get_or_init(|| std::env::var_os("ANDROK_LOW_STACKS").map(|_| 0x1000_0000.into())).as_ref().map_or(0, |a| a.fetch_add(size, std::sync::atomic::Ordering::Relaxed));
    unsafe {
        let st = libc::stack_t { ss_sp: libc::mmap(at as _, size, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0), ss_flags: 0, ss_size: size };
        libc::sigaltstack(&st, std::ptr::null_mut());
        ALTSTACK.with(|c| c.set(st.ss_sp as u64 + size as u64));
    }
}

/// As its thread ends, on the host's own stack again.
pub fn free_altstack() {
    let top = ALTSTACK.with(|c| c.replace(0));
    unsafe {
        let st = libc::stack_t { ss_sp: std::ptr::null_mut(), ss_flags: libc::SS_DISABLE, ss_size: 0 };
        libc::sigaltstack(&st, std::ptr::null_mut());
        libc::munmap((top - ALTSTACK_SIZE as u64) as _, ALTSTACK_SIZE);
    }
}

/// The system's allocator, which knows when this thread is in it: a thread dump that allocates there waits for a lock its own
/// thread holds, for good. So backboardd's drawing thread, and the screen with it, ended at a dump (iOS 27.3).
pub struct Counted;
thread_local! { static ALLOCATING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }
fn counted<T>(f: impl FnOnce() -> T) -> T {
    use std::sync::atomic::{compiler_fence, Ordering::SeqCst};
    ALLOCATING.with(|c| c.set(c.get() + 1));
    compiler_fence(SeqCst);
    let r = f();
    compiler_fence(SeqCst);
    ALLOCATING.with(|c| c.set(c.get() - 1));
    r
}
unsafe impl std::alloc::GlobalAlloc for Counted {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 { counted(|| unsafe { std::alloc::System.alloc(l) }) }
    unsafe fn alloc_zeroed(&self, l: std::alloc::Layout) -> *mut u8 { counted(|| unsafe { std::alloc::System.alloc_zeroed(l) }) }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, n: usize) -> *mut u8 { counted(|| unsafe { std::alloc::System.realloc(p, l, n) }) }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) { counted(|| unsafe { std::alloc::System.dealloc(p, l) }) }
}

/// Signal 38 (the CI's timeout sends it) makes every thread log where its guest is: 39 to the others.
extern "C" fn on_dump(sig: i32, _: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    tell_where(sig, ctx);
    #[cfg(target_os = "android")]
    let at = unsafe { libc::__errno() };
    #[cfg(not(target_os = "android"))]
    let at = unsafe { libc::__errno_location() };
    unsafe { *at = errno }; // the call this came into has yet to read its own
}

fn tell_where(sig: i32, ctx: *mut libc::c_void) {
    let uc = unsafe { &*(ctx as *const libc::ucontext_t) };
    let m = &uc.uc_mcontext;
    let tid = unsafe { libc::gettid() };
    if sig == 39 && ALLOCATING.with(|c| c.get()) != 0 {
        use std::io::Write;
        let mut line = [0u8; 80];
        let mut left = &mut line[..];
        let _ = writeln!(left, "[{}] androk: thread {tid} allocates memory", unsafe { libc::getpid() });
        let n = 80 - left.len();
        unsafe { libc::write(LOG_FD, line.as_ptr().cast(), n) };
        return;
    }
    let port = thread::port();
    // Host-only helpers also see the default port in TLS. Only the guest main thread owns it.
    let port = if port == crate::ipc::THREAD && tid != unsafe { libc::getpid() } { 0 } else { port };
    log(&format!("androk: thread {tid} port {port:#x} at pc {:#x} lr {:#x} x16 {:#x}{}", m.pc, m.regs[30], m.regs[16], frames(m.regs[29])));
    // In androk's own code (a call that waits): where the guest made that call.
    let (pc, lr, fp, x16) = sys::LAST.with(|c| c.get());
    if pc != 0 && !vm::inside(m.pc, 4) {
        let wait = sys::WAIT.with(|c| c.get());
        let detail = wait.map_or_else(String::new, |wait| format!(" wait: {wait}"));
        log(&format!("androk:   guest call {} tid {tid} port {port:#x} at pc {pc:#x} lr {lr:#x}{detail}{}", x16 as i64, frames(fp)));
    }
    if let Some(site) = crate::shm::SITE.with(|s| s.get()) { log(&format!("androk:   tid {tid} holds a shared lock taken at {site}")); }
    if sig == 38 {
        kevent::dump();
        let me = unsafe { libc::gettid() };
        for t in std::fs::read_dir("/proc/self/task").into_iter().flatten().flatten() {
            let tid: i32 = t.file_name().to_string_lossy().parse().unwrap_or(0);
            if tid != me && tid != 0 { unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), tid, 39) }; }
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        unsafe { libc::_exit(124) };
    }
}

/// Every other thread of the process logs where its guest is.
pub fn dump_threads(pid: i32) {
    let me = unsafe { libc::gettid() };
    for t in std::fs::read_dir(format!("/proc/{pid}/task")).into_iter().flatten().flatten() {
        let tid: i32 = t.file_name().to_string_lossy().parse().unwrap_or(0);
        if tid != me && tid != 0 { unsafe { libc::syscall(libc::SYS_tgkill, pid, tid, 39) }; }
    }
}

fn handlers() {
    altstack();
    unsafe {
        for sig in [38, 39] {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_dump as *const () as usize;
            sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
        // Without SA_RESTART: a call that waits ends for a signal of the guest.
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = signal::on_signal as *const () as usize;
        sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
        libc::sigaction(signal::TELL, &sa, std::ptr::null_mut());
        for (sig, f) in [(40, thread::on_stop as *const () as usize), (libc::SIGSYS, on_sigsys as *const () as usize), (libc::SIGSEGV, on_fault as *const () as usize), (libc::SIGBUS, on_fault as *const () as usize), (libc::SIGILL, on_fault as *const () as usize), (libc::SIGTRAP, on_fault as *const () as usize), (libc::SIGFPE, on_fault as *const () as usize)] {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = f;
            sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_RESTART;
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
    }
}

/// Pointer authentication keys off, as iDroid does: signed and plain pointers are then the same.
fn pac_off() -> bool {
    const PR_PAC_SET_ENABLED_KEYS: i32 = 60;
    unsafe { libc::prctl(PR_PAC_SET_ENABLED_KEYS, 0xf, 0, 0, 0) }; // refused where the CPU has none
    crate::rewrite::pac()
}

/// Jumps into guest code with a fresh register file; never returns.
unsafe fn enter(pc: u64, sp: u64) -> ! {
    std::arch::asm!(
        "mov sp, {sp}",
        "mov x18, xzr", "mov x0, xzr", "mov x1, xzr", "mov x2, xzr", "mov x3, xzr", "mov x4, xzr", "mov x5, xzr",
        "mov x6, xzr", "mov x7, xzr", "mov x29, xzr", "mov x30, xzr",
        "br {pc}",
        sp = in(reg) sp, pc = in(reg) pc, options(noreturn)
    )
}

pub fn run(o: Options) -> Result<(), String> {
    proc::mark();
    thread::nice_reset(o.argv.first().map_or("", |p| p), o.kind);
    // Yama lets only a parent take a child's descriptors (pidfd_getfd); launchd gives its children sockets. No effect on Android.
    unsafe { libc::prctl(libc::PR_SET_PTRACER, libc::PR_SET_PTRACER_ANY, 0, 0, 0) };
    // A spawned process's stderr is often /dev/null: a panic is told in the log as well.
    std::panic::set_hook(Box::new(|i| log(&format!("androk: panic: {i}"))));
    unsafe {
        // ANDROK_TRACE_FOR=a,b: trace only the processes whose program path holds one of them (a phone's log stays small).
        let t = o.trace || std::env::var("ANDROK_TRACE_FOR").is_ok_and(|n| o.argv.first().is_some_and(|p| n.split(',').any(|x| !x.is_empty() && p.contains(x))));
        TRACE = t;
        // ANDROK_DUMP_FOR=name:secs,...: that long after start, every thread of the process logs where
        // it is (signal 39, as the CI's timeout dump), to see what a process that hangs waits for.
        // With name:secs:address the eight bytes there instead (hexadecimal, as the shared cache has them).
        if let Some((secs, at)) = std::env::var("ANDROK_DUMP_FOR").ok().and_then(|v| v.split(',').find_map(|e| {
            let mut f = e.split(':');
            let named = o.argv.first()?.contains(f.next()?);
            let secs = f.next()?.parse::<u64>().ok()?;
            named.then(|| (secs, f.next().and_then(|a| u64::from_str_radix(a, 16).ok())))
        })) {
            if at.is_none() { crate::ipc::keep_asks(); }
            std::thread::spawn(move || loop {
                // Again every `secs`: a later dump shows whether the process moved on.
                std::thread::sleep(std::time::Duration::from_secs(secs));
                if let Some(at) = at {
                    log(&format!("androk: at {at:#x}: {:x?}", peek(at).map(u64::to_le_bytes)));
                    continue;
                }
                log(&format!("androk: thread dump at {:.2} s", crate::ipc::monotonic().as_secs_f64()));
                for l in crate::ipc::unanswered() { log(&format!("androk:   no answer: {l}")); }
                kevent::dump_ownership();
                dump_threads(libc::getpid());
            });
        }
        // ANDROK_OSLOG_FOR=a,+b,~c: only the os_log lines of those processes, of b the debug ones too, of c what `told` picks from them.
        let logged = std::env::var("ANDROK_OSLOG_FOR").unwrap_or_default();
        let named = |x: &str| !x.is_empty() && o.argv.first().is_some_and(|p| p.contains(x));
        OSLOG = t || logged.split(',').any(|x| named(x.trim_start_matches(['+', '~'])));
        ANDARIUM = named("/Andarium.app/");
        if ANDARIUM { crate::ipc::VM_HELD = vm::held; }
        OSLOG_TOLD = !t && logged.split(',').filter_map(|x| x.strip_prefix('~')).any(named);
        OSLOG_DEBUG = OSLOG_TOLD || logged.split(',').filter_map(|x| x.strip_prefix('+')).any(named);
        // No GPU for cameracaptured (iDroid's --gpu-not) unless the camera is on:
        // it compiles some 470 video pipelines as it starts, holding the GPU host for minutes
        // while SpringBoard and backboardd wait.
        crate::iokit::NO_GPU = o.argv.first().is_some_and(|p| p.ends_with("/cameracaptured") && !crate::camera::on()
            || crate::gpu::kept_from(p, &std::env::var("ANDROI_GPU_ONLY").unwrap_or_default()));
        crate::ipc::WHERE = || frames(sys::LAST.with(|c| c.get()).2);
        crate::ipc::LOG = log; // before any path is opened: path traces go through it
        crate::shm::LOG = log;
        crate::shm::SIGNALLED = signal::waiting;
        crate::ipc::TRACE.store(t, std::sync::atomic::Ordering::Relaxed);
        if let Some(l) = &o.log {
            let f = std::fs::OpenOptions::new().create(true).append(true).open(l).map_err(|e| format!("{l}: {e}"))?;
            LOG_FD = libc::fcntl(f.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 900);
        }
    }
    // Absolute, so the host paths of open files (fchdir, F_GETPATH) map back under it.
    let root = std::fs::canonicalize(&o.root).map_err(|e| format!("{}: {e}", o.root.display()))?;
    let fs = Fs::new(root);
    let hw = unsafe { libc::getauxval(libc::AT_HWCAP) };
    let lse = hw & (1 << 8) != 0; // HWCAP_ATOMICS
    crate::rewrite::BRK.store(std::env::var_os("ANDROK_BRK").is_some(), std::sync::atomic::Ordering::Relaxed);
    let pac = pac_off();
    log(&format!("androk {}: {} (LSE {lse}, PAC {pac}) at {:.2} s", env!("CARGO_PKG_VERSION"), o.argv.join(" "), crate::ipc::monotonic().as_secs_f64()));
    if o.argv[0].ends_with("/com.apple.WebKit.GPU") { crate::iosurface::TELLS.store(true, std::sync::atomic::Ordering::Relaxed); }
    if o.argv[0].contains("/containers/Bundle/Application/") {
        if let Ok(p) = fs.host(o.argv[0].as_bytes(), true) {
            let own = std::fs::File::open(&p).and_then(|f| crate::codesign::Mapped::new(&f, false)).ok().and_then(|f| crate::codesign::parse(&f)).unwrap_or_default();
            if !own.ident.starts_with(b"com.apple.") {
                crate::iosurface::TELLS.store(true, std::sync::atomic::Ordering::Relaxed);
                log(&format!("androk: an app of its own signature: {} bytes of entitlements, a keychain group: {}, with androk's: {}",
                    own.ents.len(), crate::codesign::has_identity(&own), crate::codesign::has_identity(&crate::codesign::of(&p))));
            }
        }
    }
    vm::reserve()?;
    commpage::install(lse)?;
    // The shared cache first: it takes fixed addresses, and allocations go above it.
    let end = cache::map(&fs.root, pac, o.shm.is_none())?;
    let _ = crate::iokit::DEVICETREE.set(fs.root.join("usr/standalone/androi/DeviceTree.bin"));
    let _ = crate::passcode::STORE.set(fs.root.join("private/var/keybags/androi.passcode"));
    if end != 0 { vm::above(end); }
    // The self-test of Apple's cryptography compares its own code with a sum, and launchd restarts the phone when it fails:
    // the code for the A20 (rewrite::x1_code) and for CPUs without pointer authentication is not the one that was summed.
    if !crate::identity::IPAD.load(std::sync::atomic::Ordering::Relaxed)
        && !crate::identity::DUO.load(std::sync::atomic::Ordering::Relaxed)
        && (!pac || crate::identity::A20.load(std::sync::atomic::Ordering::Relaxed))
        && std::env::var_os("ANDROK_FIPS").is_none() && o.argv[0] == "/usr/libexec/cc_fips_test"
    { log("androk: the cryptography's self-test is left out"); std::process::exit(0); }
    let (ef, eimg) = open_image(&fs, &o.argv[0])?;
    if eimg.filetype != macho::MH_EXECUTE { return Err(format!("{} is not an executable", o.argv[0])); }
    let (lo, hi) = eimg.span(vm::LO);
    let slide = if eimg.flags & macho::MH_PIE != 0 { vm::PAGE * (1 + (std::process::id() as u64 % 1024)) } else { 0 };
    let _ = (lo, hi);
    let exe = map(&ef, &eimg, slide, pac)?;
    log(&format!("androk: {} at {:#x} (slide {slide:#x})", o.argv[0], exe.mh));
    if o.argv[0] == "/sbin/launchd" && !patient(&eimg, slide) { log("androk: launchd is not the one known here: its extensions keep 5 s to check in"); }
    let mut entry = exe.entry;
    if let Some(dl) = &eimg.dylinker {
        let (df, dimg) = open_image(&fs, dl)?;
        let (_, dhi) = dimg.span(0);
        let base = vm::alloc(dhi + if dimg.x1 { X1_ROOM } else { 0 }, vm::PAGE).ok_or("no room for dyld")?;
        let d = map(&df, &dimg, base, pac)?;
        entry = d.entry;
        log(&format!("androk: dyld {dl} at {base:#x}"));
    }
    let _ = exe.end;
    sys::init(fs, o.argv[0].clone());
    crate::shm::init(o.shm)?;
    crate::ipc::init(o.task);
    if crate::ipc::task() < 0 { return Err("no Mach task".into()); }
    crate::ipc::set_task(crate::ipc::task(), unsafe { libc::getpid() }, &o.argv[0]);
    if o.argv[0] == "/sbin/launchd" { crate::ipc::set_init_pid(unsafe { libc::getpid() }); }
    // A child starts in its starter's folder, so the log's path must not depend on it.
    let log = o.log.as_ref().map(|l| std::path::absolute(l).map_or(l.clone(), |p| p.to_string_lossy().into_owned()));
    unsafe { proc::SPAWN = Some(proc::Spawn { root: std::fs::canonicalize(&o.root).unwrap_or(o.root.clone()), log, trace: o.trace }) };
    unsafe {
        crate::gpu::WINDOW = |size| vm::alloc(size, vm::PAGE);
        crate::ipc::VM_PLACE = vm::place;
        crate::ipc::VM_FREE = |addr, size| { let _ = vm::release(addr, size); };
        crate::ipc::VM_PROTECT = vm::mprotect;
        crate::ipc::MAP = |size| {
            let size = vm::round(size);
            let at = vm::alloc(size, vm::PAGE)?;
            let p = libc::mmap(at as _, size as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0);
            (p != libc::MAP_FAILED).then_some(at)
        };
    }
    unsafe { HOOKS = o.env.iter().any(|e| e.starts_with("DYLD_INSERT_LIBRARIES=")); }
    // Traced runs: os_log also goes to stderr, which the trace shows (as iDroid's --guest-env).
    let mut env = o.env.clone();
    if unsafe { OSLOG } && !env.iter().any(|e| e.starts_with("OS_ACTIVITY_DT_MODE=")) { env.push("OS_ACTIVITY_DT_MODE=1".into()); }
    if unsafe { OSLOG_DEBUG } { env.push("OS_ACTIVITY_MODE=debug".into()); }
    // Which plug-in for the cameras dyld takes (cache.rs, drop_camera).
    if unsafe { OSLOG_DEBUG } && o.argv.first().is_some_and(|p| p.ends_with("/cameracaptured")) { env.push("DYLD_PRINT_SEARCHING=1".into()); }
    // Drawn on the CPU, Core Animation's asynchronous layers can stall or abort backboardd (iDroid's Kernel.java).
    let cpu = std::env::var("ANDROI_GPU").map_or(true, |g| g.is_empty()) || std::env::var("ANDROI_GPU_ONLY").is_ok_and(|o| !o.is_empty());
    if cpu && !env.iter().any(|e| e.starts_with("CA_DISABLE_ASYNCHRONOUS=")) {
        env.push("CA_DISABLE_ASYNCHRONOUS=1".into());
    }
    if o.argv[0] == "/sbin/launchd" { std::thread::spawn(crate::jetsam::run); }
    crate::jetsam::tell_android(unsafe { libc::getpid() }, &o.argv[0], false);
    if o.argv[0] == "/usr/libexec/configd" { std::thread::spawn(crate::config::publish); }
    let sp = stack(&exe, &o.argv, o.argv0.as_ref(), &env)?;
    handlers();
    seccomp()?;
    let _ = std::io::stdout().flush();
    thread::main_thread();
    proc::mark();
    unsafe { enter(entry, sp) }
}
