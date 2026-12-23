//! Rewrites of guest code as it is mapped, 4 bytes for 4 bytes so nothing moves:
//! - `mrs xN, tpidrro_el0` reads the guest thread pointer from x18 (Linux keeps TPIDRRO_EL0 at 0),
//!   `mrs xN, tpidr_el0` reads 0 (the host's TLS lives there). Idea from iDroid's loader (GPL-3.0).
//! - On a CPU without pointer authentication, the ARMv8.3 PAC instructions that are not hints become
//!   their plain forms (`pac_word`, from Bergamota's pacstrip, MIT, Moizes Sousa and contributors).

const MRS_TPIDRRO: u32 = 0xD53B_D060;
const MRS_TPIDR: u32 = 0xD53B_D040;
pub const NOP: u32 = 0xD503_201F;
const RET: u32 = 0xD65F_03C0;

/// The rewrite of one word for the thread pointer, if any.
pub fn tls_word(w: u32) -> Option<u32> {
    match w & !31 {
        MRS_TPIDRRO => Some(0xAA12_03E0 | (w & 31)), // mov xN, x18
        MRS_TPIDR => Some(0xD280_0000 | (w & 31)),   // movz xN, #0
        _ => None,
    }
}

/// Where launchd turns the seconds an extension has to check in into nanoseconds (the only such place):
/// `ldr w8, [x19, #0x374]; cbz w8, ..; mov w9, #1000000000 (two words); umull x1, w8, w9`.
pub fn check_in(words: &[u32]) -> Option<usize> {
    words.windows(5).position(|w| w[0] == 0xB943_7668 && w[2] == 0x5299_4009 && w[3] == 0x72A7_7349 && w[4] == 0x9BA9_7D01).map(|i| i + 2)
}
/// `mov w9, #4000000000`: each second counts four.
pub const CHECK_IN_20_S: [u32; 2] = [0x5285_0009, 0x72BD_CD69];

/// Bergamota's pacstrip `rewrite_word`, rewrites only: RETA*, BRA*, BLRA*, LDRA*, PAC*/AUT*/XPAC*, PACGA.
pub fn pac_word(w: u32) -> Option<u32> {
    match w >> 24 {
        0xD6 | 0xD7 => {
            if w == 0xD65F_0BFF || w == 0xD65F_0FFF { return Some(RET); }
            let rn = (w >> 5) & 31;
            if w & 0xFEFF_F800 == 0xD61F_0800 { return Some(0xD61F_0000 | rn << 5); }
            if w & 0xFEFF_F800 == 0xD63F_0800 { return Some(0xD63F_0000 | rn << 5); }
            None
        }
        0xDA if w & 0xFFFF_C000 == 0xDAC1_0000 || w & 0xFFFF_FBE0 == 0xDAC1_43E0 => Some(NOP),
        0x9A if w & 0xFFE0_FC00 == 0x9AC0_3000 => {
            let (rd, rn, rm) = (w & 31, (w >> 5) & 31, (w >> 16) & 31);
            if rm == 31 { return Some(0xAA00_03E0 | rn << 16 | rd); }
            Some(0xCA00_0000 | 3 << 22 | rm << 16 | 13 << 10 | rn << 5 | rd)
        }
        0xF8 if w & 0xFF20_0400 == 0xF820_0400 => {
            let (s, imm9, wb) = ((w >> 22) & 1, (w >> 12) & 0x1FF, (w >> 11) & 1);
            let (rn, rt) = ((w >> 5) & 31, w & 31);
            let imm = (((s << 9) | imm9) as i32 - if s != 0 { 1 << 10 } else { 0 }) * 8;
            if wb != 0 {
                (-256..=255).contains(&imm).then(|| 0xF840_0C00 | ((imm as u32) & 0x1FF) << 12 | rn << 5 | rt)
            } else if imm >= 0 {
                Some(0xF940_0000 | ((imm / 8) as u32) << 10 | rn << 5 | rt)
            } else {
                (imm >= -256).then(|| 0xF840_0000 | ((imm as u32) & 0x1FF) << 12 | rn << 5 | rt)
            }
        }
        _ => None,
    }
}

/// HWCAP_PACA: the CPU knows the ARMv8.3 instructions.
pub fn pac() -> bool { unsafe { libc::getauxval(libc::AT_HWCAP) & 1 << 30 != 0 } }

/// Stands in the header's `reserved` word of a program whose code the importer rewrote in its file (the app's
/// ipa.rs). It is mapped as it lies on the disk then, and only the pages it runs are read, as on an iPhone.
pub fn mark(pac: bool) -> [u8; 4] { (0x616b_0000 | pac as u32).to_le_bytes() }
pub const MARK: u64 = 28;

pub fn done(f: &std::fs::File, pac: bool) -> bool {
    use std::os::unix::fs::FileExt;
    let mut h = [0; 32];
    f.read_exact_at(&mut h, 0).is_ok() && h[..4] == [0xcf, 0xfa, 0xed, 0xfe] && h[MARK as usize..] == mark(pac)
}

/// For tests under QEMU's user mode, which has no seccomp: each `svc #0x80` becomes `brk #0x80` (ANDROK_BRK).
pub static BRK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub const SVC: u32 = 0xD400_1001;
pub const BRK_WORD: u32 = 0xD420_1000;

/// Rewrites an executable range in place; returns how many words changed.
pub fn code(words: &mut [u32], pac: bool) -> usize {
    let mut n = 0;
    if BRK.load(std::sync::atomic::Ordering::Relaxed) {
        for w in words.iter_mut().filter(|w| **w == SVC) { *w = BRK_WORD; n += 1; }
    }
    for w in words.iter_mut() {
        let new = tls_word(*w).or_else(|| if pac { None } else { pac_word(*w) });
        if let Some(v) = new { *w = v; n += 1; }
    }
    n
}

/// The function that the call before `lr` went to, through its stub, and what the stub left in x1 (an Objective-C selector).
/// `at` reads the program's memory. None for a call through a register: that is gone.
pub fn called(lr: u64, at: impl Fn(u64) -> Option<u64>) -> Option<(u64, u64)> {
    let word = |a: u64| at(a & !7).map(|v| (v >> (8 * (a & 4))) as u32);
    let mut pc = lr.wrapping_sub(4);
    let bl = word(pc)?;
    if bl >> 26 != 0x25 { return None; }
    pc = pc.wrapping_add_signed(((bl << 6) as i32 >> 4) as i64);
    let (start, mut x) = (pc, [0u64; 32]);
    for _ in 0..6 {
        let w = word(pc)?;
        let (d, n, imm) = (w as usize & 31, w as usize >> 5 & 31, w as u64 >> 10 & 0xFFF);
        if w & 0x9F00_0000 == 0x9000_0000 { x[d] = (pc & !0xFFF).wrapping_add_signed(((w << 8) as i32 >> 13) as i64 * 0x4000 + ((w >> 29 & 3) as i64) * 0x1000); }
        else if w & 0xFFC0_0000 == 0x9100_0000 { x[d] = x[n].wrapping_add(imm); }
        else if w & 0xFFC0_0000 == 0xF940_0000 { x[d] = at(x[n].wrapping_add(8 * imm) & !7)?; }
        else if w & 0xFFFF_FC1F == 0xD61F_0000 || w & 0xFFFF_FC00 == 0xD71F_0800 { return Some((x[n] & 0xFF_FFFF_FFFF, x[1])); } // br, braa
        else { break }
        pc += 4;
    }
    Some((start, 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_function_called_last() {
        // bl #8 past a nop, to: adrp x1, +1 page; ldr x1, [x1, #16]; adrp x16, +1 page; ldr x16, [x16, #24]; br x16
        let code = [0x9400_0002u32, NOP, 0xB000_0001, 0xF940_0821, 0xB000_0010, 0xF940_0E10, 0xD61F_0200, NOP];
        let at = |a: u64| match a {
            0x5000..0x5020 => Some(code[(a - 0x5000) as usize / 4] as u64 | (code[(a - 0x5000) as usize / 4 + 1] as u64) << 32),
            0x6010 => Some(0x1111), 0x6018 => Some(0x8012_3401_9000_1000), _ => None };
        assert_eq!(called(0x5004, at), Some((0x01_9000_1000, 0x1111)));
        assert_eq!(called(0x5008, at), None); // a nop
        assert_eq!(called(0x9000, at), None);
    }
    #[test]
    fn words() {
        assert_eq!(tls_word(0xD53B_D063), Some(0xAA12_03E3)); // mrs x3, tpidrro_el0 -> mov x3, x18
        assert_eq!(tls_word(0xD53B_D048), Some(0xD280_0008)); // mrs x8, tpidr_el0 -> movz x8, #0
        assert_eq!(pac_word(0xD65F_0FFF), Some(RET));         // retab
        assert_eq!(pac_word(0xD63F_0A1F), Some(0xD63F_0200)); // blraa x16, x31 -> blr x16
        assert_eq!(pac_word(0xDAC1_0A30), Some(NOP));         // pacia x16, x17
        assert_eq!(pac_word(0xD503_233F), None);               // paciasp is a hint: stays
        let mut c = [0xD53B_D060u32, 0xD65F_0BFF];
        assert_eq!(code(&mut c, true), 1);
        assert_eq!(c, [0xAA12_03E0, 0xD65F_0BFF]);
    }
}
