//! System calls without the trap. A trapped `svc #0x80` costs two trips through the kernel's signal
//! code; libsystem_kernel holds nearly all of them, so its sites branch here instead, as iDroid's
//! fast svc does (kernel/entry.S and loader.cpp, GPL-3.0). Each `svc` in the shared cache's file
//! becomes a branch to its own thunk, which says in x17 which site it was; the thunks share one tail
//! that goes to `androk_fast_entry` by its address in the commpage. The entry keeps the guest's
//! registers on the guest's stack and answers on the thread's signal stack, as the trap does.
//! x16 and x17 are the callee's to use in the functions around these sites. The branch is a conditional one
//! ("always"): a plain one ends a function for ElleKit, which then took it for one too short to hook.

use super::{commpage, sys};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// A cache's libsystem_kernel: its Mach-O header, its __text, and its system calls, without sigreturn and syscall(0).
pub struct Kernel {
    base: u64,
    pub text: (u64, u64),
    sites: usize,
    /// The shared tail: zeroes that a plain branch reaches.
    tail: u64,
    /// The thunks: zeroes after the code of images, which a conditional branch (1 MiB) reaches from every site, and how many fit there.
    room: [(u64, usize); 2],
}
/// iOS 18.7.2 (22H124). The tail is in the last page of the cache's stubs before it.
static K18: Kernel = Kernel { base: 0x1_d3a3_5000, text: (0x1_d3a3_5760, 0x3_3190), sites: 510, tail: 0x1_d223_9400, room: [(0x1_d3ab_90a0, 492), (0x1_d3a1_bca0, 108)] };
/// iOS 27.3 (24C69), as translated for this phone's CPU.
static K27: Kernel = Kernel { base: 0x2_3e2c_d000, text: (0x2_3e2c_d760, 0x3_47f0), sites: 521, tail: 0x2_3e30_cbf0, room: [(0x2_3e2c_2260, 436), (0x2_3e2c_ca50, 182)] };
/// The one of the cache this process has.
pub fn kernel() -> &'static Kernel { if crate::identity::A20.load(Relaxed) { &K27 } else { &K18 } }
/// Its header, for the entry; set as the cache is mapped.
static KERNEL: AtomicU64 = AtomicU64::new(K18.base);
pub fn cache_mapped() { KERNEL.store(kernel().base, Relaxed); }

impl Kernel {
    fn thunk(&self, i: usize) -> u64 {
        let [(a, n), (b, _)] = self.room;
        if i < n { a + 8 * i as u64 } else { b + 8 * (i - n) as u64 }
    }
    /// A site done already, by this version (b.al) or by one before it (b, to thunks after the tail).
    fn done(&self, w: u32, at: u64) -> bool {
        w & 0xFF00_001F == 0x5400_000E || w >> 26 == 5 && (self.tail..self.tail + 0x2000).contains(&at.wrapping_add((((w << 6) as i32 >> 6) as i64 * 4) as u64))
    }
}

const SVC: u32 = 0xD400_1001;
const RET: u32 = 0xD65F_03C0;

fn branch(from: u64, to: u64) -> u32 { 0x1400_0000 | ((to.wrapping_sub(from) >> 2) as u32 & 0x3FF_FFFF) }
fn always(from: u64, to: u64) -> u32 { 0x5400_000E | ((to.wrapping_sub(from) >> 2) as u32 & 0x7_FFFF) << 5 }

/// The words to put in: the tail and the thunks first (where zeroes are), then a branch at each site that has none.
/// `text` is `k.text`'s words; None when they are not the ones this knows.
fn plan(k: &Kernel, text: &[u32], sites: usize) -> Option<Vec<(u64, u32, u32)>> {
    let at = |i: usize| k.text.0 + 4 * i as u64;
    // Followed by the error check or the return: x17 is free there.
    let plain = |w: u32| w == RET || matches!(w & 0xFF00_001F, 0x5400_0002 | 0x5400_0003);
    // movz/movn x16 number before it: sigreturn needs every register back, syscall(0) says too little.
    let kept = |w: u32| matches!(w, 0xD280_1710 | 0x5280_1710 | 0xD280_0010 | 0x5280_0010);
    let found: Vec<usize> = (1..text.len().saturating_sub(1)).filter(|&i| plain(text[i + 1]) && !kept(text[i - 1])
        && (text[i] == SVC || k.done(text[i], at(i)))).collect();
    if found.len() != sites { return None; }
    let entry = commpage::COMM_ENTRY;
    let tail = [
        0xD100_03FF | (FRAME as u32) << 10,                       // sub sp, sp, #FRAME
        0xA900_0000 | 16 << 15 | 17 << 10 | 31 << 5 | 16,         // stp x16, x17, [sp, #128]
        0xD280_0010 | (entry as u32 & 0xFFFF) << 5,               // movz x16, entry
        0xF2A0_0010 | ((entry >> 16) as u32 & 0xFFFF) << 5,
        0xF2C0_0010 | ((entry >> 32) as u32 & 0xFFFF) << 5,
        0xF940_0210,                                              // ldr x16, [x16]
        0xD61F_0200,                                              // br x16
        super::super::rewrite::NOP,
    ];
    let mut v: Vec<_> = tail.iter().enumerate().map(|(i, &w)| (k.tail + 4 * i as u64, 0, w)).collect();
    for (n, &i) in found.iter().enumerate() {
        let t = k.thunk(n);
        v.push((t, 0, 0xD280_0011 | (((at(i) + 4 - k.base) / 4) as u32) << 5)); // movz x17, #(return address - its header) / 4
        v.push((t + 4, 0, branch(t + 4, k.tail)));
    }
    v.extend(found.iter().enumerate().map(|(n, &i)| (at(i), text[i], always(at(i), k.thunk(n)))).filter(|p| p.1 != p.2));
    Some(v)
}
pub fn cache_plan(text: &[u32]) -> Option<Vec<(u64, u32, u32)>> { plan(kernel(), text, kernel().sites) }

fn now(a: u64) -> u32 { unsafe { *(a as *const u32) } }

/// A tweak's hook has written over this call's site and what follows it (Settings, "Enable tweak injection"), and its
/// copy of them makes the call: the words that were here, from the cache's file. ElleKit's copy of the branch goes
/// through x16, so the number is read again.
pub fn hooked(r: &mut Regs, was: impl Fn() -> Option<&'static [u32]>) -> Option<&'static [u32]> {
    let k = kernel();
    if !(k.text.0 + 8..k.text.0 + k.text.1).contains(&r.pc) || now(r.pc - 4) == SVC || k.done(now(r.pc - 4), r.pc - 4) { return None; }
    let was = was()?;
    let set = was[((r.pc - k.text.0) / 4 - 2) as usize];
    let imm = (set >> 5 & 0xFFFF) as u64;
    match set & 0xFFE0_001F { 0xD280_0010 => r.regs[16] = imm, 0x9280_0010 => r.regs[16] = !imm, _ => {} } // movz, movn
    Some(was)
}

/// After such a call: on as the words that were here would.
pub fn past_hook(r: &mut Regs, was: &[u32]) {
    // The error check is a step, the return another.
    for _ in 0..3 {
        let Some(&w) = was.get(((r.pc - kernel().text.0) / 4) as usize) else { return };
        if now(r.pc) == w { return; }
        if w == RET { r.pc = r.regs[30]; return; }
        if w & 0xFF00_001E != 0x5400_0002 { break; }
        let taken = (r.pstate >> 29 & 1 != 0) == (w & 1 == 0); // b.hs, b.lo
        r.pc = r.pc.wrapping_add(if taken { (((w << 8) as i32 >> 13) as i64 * 4) as u64 } else { 4 });
    }
    // An error, and the call of cerror is gone too: errno (the thread's second slot) and -1.
    let errno = unsafe { *((r.regs[18] + 8) as *const u64) };
    if errno != 0 { unsafe { *(errno as *mut i32) = r.regs[0] as i32 } }
    (r.regs[0], r.regs[1], r.pc) = (u64::MAX, u64::MAX, r.regs[30]);
}

/// The entry's frame on the guest's stack: Regs, q0 to q31, fpsr; then the 128 bytes below the
/// guest's sp that are the function's own.
const FRAME: usize = 272 + 512 + 16 + 128;

/// The registers a system call reads and changes: a signal's mcontext holds them in this order too.
#[repr(C)]
pub struct Regs { pub regs: [u64; 31], pub sp: u64, pub pc: u64, pub pstate: u64 }

std::arch::global_asm!(
    ".globl androk_fast_entry", ".hidden androk_fast_entry", ".type androk_fast_entry, %function", ".p2align 4",
    "androk_fast_entry:",
    "stp x0, x1, [sp]", "stp x2, x3, [sp, #16]", "stp x4, x5, [sp, #32]", "stp x6, x7, [sp, #48]",
    "stp x8, x9, [sp, #64]", "stp x10, x11, [sp, #80]", "stp x12, x13, [sp, #96]", "stp x14, x15, [sp, #112]",
    "stp x18, x19, [sp, #144]", "stp x20, x21, [sp, #160]", "stp x22, x23, [sp, #176]", "stp x24, x25, [sp, #192]",
    "stp x26, x27, [sp, #208]", "stp x28, x29, [sp, #224]",
    "add x1, sp, #{frame}", "stp x30, x1, [sp, #240]",
    "adrp x2, {kernel}", "ldr x2, [x2, :lo12:{kernel}]",
    "add x2, x2, x17, lsl #2", "mrs x3, nzcv", "stp x2, x3, [sp, #256]",
    "add x4, sp, #272",
    "stp q0, q1, [x4]", "stp q2, q3, [x4, #32]", "stp q4, q5, [x4, #64]", "stp q6, q7, [x4, #96]",
    "stp q8, q9, [x4, #128]", "stp q10, q11, [x4, #160]", "stp q12, q13, [x4, #192]", "stp q14, q15, [x4, #224]",
    "stp q16, q17, [x4, #256]", "stp q18, q19, [x4, #288]", "stp q20, q21, [x4, #320]", "stp q22, q23, [x4, #352]",
    "stp q24, q25, [x4, #384]", "stp q26, q27, [x4, #416]", "stp q28, q29, [x4, #448]", "stp q30, q31, [x4, #480]",
    "mrs x5, fpsr", "str x5, [x4, #512]",
    "mov x29, xzr", "mov x30, xzr", "mov x19, sp",
    "bl {top}", "mov sp, x0",
    // A frame record of the guest's fp and lr, so a stack walk (perf) goes on into the guest's frames.
    "ldr x8, [x19, #232]", "ldr x9, [x19, #240]", "stp x8, x9, [sp, #-16]!", "mov x29, sp",
    "mov x0, x19", "bl {call}", "mov sp, x19",
    "add x4, sp, #272",
    "ldr x5, [x4, #512]", "msr fpsr, x5",
    "ldp q0, q1, [x4]", "ldp q2, q3, [x4, #32]", "ldp q4, q5, [x4, #64]", "ldp q6, q7, [x4, #96]",
    "ldp q8, q9, [x4, #128]", "ldp q10, q11, [x4, #160]", "ldp q12, q13, [x4, #192]", "ldp q14, q15, [x4, #224]",
    "ldp q16, q17, [x4, #256]", "ldp q18, q19, [x4, #288]", "ldp q20, q21, [x4, #320]", "ldp q22, q23, [x4, #352]",
    "ldp q24, q25, [x4, #384]", "ldp q26, q27, [x4, #416]", "ldp q28, q29, [x4, #448]", "ldp q30, q31, [x4, #480]",
    "ldp x17, x3, [sp, #256]", "msr nzcv, x3",
    "ldp x0, x1, [sp]", "ldp x2, x3, [sp, #16]", "ldp x4, x5, [sp, #32]", "ldp x6, x7, [sp, #48]",
    "ldp x8, x9, [sp, #64]", "ldp x10, x11, [sp, #80]", "ldp x12, x13, [sp, #96]", "ldp x14, x15, [sp, #112]",
    "ldp x18, x19, [sp, #144]", "ldp x20, x21, [sp, #160]", "ldp x22, x23, [sp, #176]", "ldp x24, x25, [sp, #192]",
    "ldp x26, x27, [sp, #208]", "ldp x28, x29, [sp, #224]", "ldp x30, x16, [sp, #240]",
    "mov sp, x16", "br x17", // sp too: a signal's handler has another
    frame = const FRAME, kernel = sym KERNEL,
    top = sym stack_top, call = sym fast_call,
);
extern "C" { fn androk_fast_entry(); }
pub fn entry() -> u64 { androk_fast_entry as *const () as u64 }

extern "C" fn stack_top() -> u64 { super::ALTSTACK.with(|c| c.get()) }
unsafe extern "C" fn fast_call(r: *mut Regs) { sys::call(&mut *r) }

#[cfg(test)]
mod tests {
    use super::*;
    const TEXT: (u64, u64) = K18.text;
    const TAIL: u64 = K18.tail;
    const ROOM: [(u64, usize); 2] = K18.room;
    fn plan(text: &[u32], sites: usize) -> Option<Vec<(u64, u32, u32)>> { super::plan(&K18, text, sites) }
    use crate::run::vm;
    #[test]
    fn every_site_of_either_ios_has_a_thunk_in_reach() {
        for k in [&K18, &K27] {
            assert!(k.room[0].1 + k.room[1].1 >= k.sites);
            for i in 0..k.sites { for at in [k.text.0, k.text.0 + k.text.1] { assert!(k.thunk(i).abs_diff(at) < 1 << 20, "{i}"); } }
            assert!(k.thunk(0).abs_diff(k.tail) < 1 << 27 && (k.text.0 + k.text.1 - k.base) / 4 < 1 << 16);
        }
    }
    #[test]
    fn a_site_reaches_androk_and_returns_with_its_registers() {
        crate::shm::init(None).unwrap(); // every so many calls the cost of one is noted there
        // A page at libsystem_kernel's address and one at the thunks', as the cache has them.
        for a in [TEXT.0 & !0xFFFF, TAIL & !0xFFFF, ROOM[0].0 & !0xFFFF] {
            let r = unsafe { libc::mmap(a as _, 0x10000, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | 0x10_0000, -1, 0) };
            assert_eq!(r as u64, a);
        }
        let r = unsafe { libc::mmap(vm::COMMPAGE as _, vm::PAGE as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | 0x10_0000, -1, 0) };
        assert_eq!(r as u64, vm::COMMPAGE);
        unsafe { *(commpage::COMM_ENTRY as *mut u64) = entry() };
        super::super::altstack();
        // mov x16, #-3; svc #0x80; ret (mach_absolute_time), then syscall 0xFFF (no such call: carry
        // set, errno in x0): mov x16, #0xfff; svc; b.lo +8; neg x0, x0; ret
        let code = [0x9280_0050, SVC, 0xD65F_03C0, 0xD281_FFF0, SVC, 0x5400_0043, 0xCB00_03E0, 0xD65F_03C0u32];
        let words = |n: usize| unsafe { std::slice::from_raw_parts_mut(TEXT.0 as *mut u32, n) };
        words(8).copy_from_slice(&code);
        let p = plan(words(8), 2).unwrap();
        for &(a, old, new) in &p { unsafe { assert_eq!(*(a as *const u32), old); *(a as *mut u32) = new; } }
        // Done already: no site is left. One that an earlier version did is done again.
        assert_eq!(plan(words(8), 2).unwrap(), p[..p.len() - 2]);
        let new = std::mem::replace(&mut words(8)[1], branch(TEXT.0 + 4, TAIL + 32));
        assert_eq!(plan(words(8), 2).unwrap()[p.len() - 2..], [(TEXT.0 + 4, branch(TEXT.0 + 4, TAIL + 32), new)]);
        words(8)[1] = new;
        assert!(plan(words(8), 3).is_none());
        super::super::clear_cache(TEXT.0, 32);
        super::super::clear_cache(TAIL, 32);
        super::super::clear_cache(ROOM[0].0, 16);
        let (t, e): (u64, u64);
        let (mut kept, mut v): (u64, f64) = (0x1234, 2.5);
        unsafe {
            std::arch::asm!("mov x8, sp", "blr {f}", "mov x9, sp", "sub x9, x9, x8", "add {k}, {k}, x9", f = in(reg) TEXT.0, k = inout(reg) kept, inout("d7") v,
                out("x0") t, out("x8") _, out("x9") _, out("x16") _, out("x17") _, out("x30") _);
            std::arch::asm!("blr {f}", f = in(reg) TEXT.0 + 12, in("x0") 0u64, lateout("x0") e, out("x1") _, out("x16") _, out("x17") _, out("x30") _);
        }
        let now = commpage::absolute_time();
        assert!(t <= now && now - t < commpage::FREQ, "{t} {now}");
        assert_eq!((kept, v), (0x1234, 2.5));
        assert!((e as i64) < 0, "errno {e:#x}"); // carry set: b.lo not taken... the neg ran
        // A signal that comes in such a call: the handler's stack is below the registers, and it has them whole.
        words(8)[..3].copy_from_slice(&[0xD280_2910, SVC, 0xD65F_03C0]); // __pthread_kill
        for (a, _, new) in plan(words(8), 2).unwrap() { unsafe { *(a as *mut u32) = new; } }
        super::super::clear_cache(TEXT.0, 32);
        let page = 0x2_7400_0000u64;
        let mov = |r: u32, v: u64, shift: u32| (if shift == 0 { 0xD280_0000 } else { 0xF280_0000 }) | (shift / 16) << 21 | (v >> shift & 0xFFFF) as u32 * 32 + r;
        let own = [mov(0, 0x7721, 0), mov(1, 31, 0), mov(19, 0x1234, 0), mov(8, TEXT.0, 0), mov(8, TEXT.0, 16), mov(8, TEXT.0, 32), 0xD63F_0100, 0x1400_0000]; // blr x8; b .
        unsafe {
            let r = libc::mmap(page as _, 2 * vm::PAGE as usize, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | 0x10_0000, -1, 0);
            assert_eq!(r as u64, page);
            *(page as *mut [u32; 8]) = own;
            *((page + 0x100) as *mut u32) = 0x1400_0000; // _sigtramp: b .
        }
        super::super::clear_cache(page, 0x200);
        super::super::handlers();
        super::super::signal::action(31, &[0x5678u64, page + 0x100, 0x40 << 32] as *const _ as u64, 0).unwrap(); // SA_SIGINFO
        super::super::thread::run_for_test(0x7721, page, page + 2 * vm::PAGE);
        let x = (0..2000).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            let v = super::super::thread::state(0x7721).ok()?;
            let x: Vec<u64> = v.chunks(2).map(|c| c[0] as u64 | (c[1] as u64) << 32).collect();
            (x[0] == 0x5678).then_some(x)
        }).expect("the handler did not run");
        assert_eq!((x[1], x[2]), (30, 31));
        let was = unsafe { *((*((x[4] + 48) as *const u64) + 16) as *const [u64; 33]) };
        assert_eq!((was[0], was[19], was[30], was[31], was[32]), (0, 0x1234, page + 28, page + 2 * vm::PAGE, TEXT.0 + 8));

        // A call that a tweak has hooked goes on as the words that were there: mov x16, #151; the site; b.lo +8 (past the error's way); bl cerror (here a nop); ret
        static WAS: [u32; 6] = [0xD280_12F0, 0x5400_000E, 0x5400_0043, 0xD503_201F, 0xD65F_03C0, 0];
        unsafe { *(TEXT.0 as *mut [u32; 6]) = WAS };
        let mut slots = [0u64, 0];
        let mut errno = 0i32;
        slots[1] = &mut errno as *mut i32 as u64;
        let mut call = |pstate: u64, hook: &[u32]| {
            unsafe { std::ptr::copy_nonoverlapping(hook.as_ptr(), TEXT.0 as *mut u32, hook.len()) };
            let mut r = Regs { regs: [0; 31], sp: 0, pc: TEXT.0 + 8, pstate };
            (r.regs[0], r.regs[16], r.regs[18], r.regs[30]) = (3, 0x1234, slots.as_ptr() as u64, 0x5678);
            let was = hooked(&mut r, || Some(&WAS));
            if let Some(was) = was { past_hook(&mut r, was); }
            (was.is_some(), r.regs[16], r.regs[0], r.pc)
        };
        assert_eq!(call(0, &WAS), (false, 0x1234, 3, TEXT.0 + 8));
        let hook = [0x9000_0011, 0x9100_0231, 0xD61F_0220]; // adrp x17; add x17, x17, #0; br x17
        assert_eq!(call(0, &hook), (true, 151, 3, TEXT.0 + 16), "done: on at the return");
        assert_eq!(call(1 << 29, &hook), (true, 151, 3, TEXT.0 + 12), "an error: its way is still there");
        assert_eq!(call(0, &[hook[0], hook[1], hook[2], 0, 0]), (true, 151, 3, 0x5678));
        assert_eq!(call(1 << 29, &[hook[0], hook[1], hook[2], 0, 0]), (true, 151, u64::MAX, 0x5678));
        assert_eq!(errno, 3);
    }
}
