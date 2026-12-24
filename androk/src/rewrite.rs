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

/// iOS 27's programs for the A20 (`arm64e_x1`), one word for one word: signatures that hold the address of the code become the
/// ones of `arm64e`, which `pac_word` takes away where the CPU has none; the arithmetic on tagged pointers becomes plain.
pub fn x1_word(w: u32) -> Option<u32> {
    let same = match w {
        0xDAC1_A7FE | 0xDAC1_87FE => 0xD503_237F, // pacibsppc, pacnbibsppc: pacibsp
        0xDAC1_A3FE | 0xDAC1_83FE => 0xD503_233F, // paciasppc, pacnbiasppc: paciasp
        0xDAC1_8FFE => 0xD503_215F,               // pacib171615: pacib1716
        0xDAC1_8BFE => 0xD503_211F,
        0xDAC1_BFFE => 0xD503_21DF, // autib171615: autib1716
        0xDAC1_BBFE => 0xD503_219F,
        _ => 0,
    };
    if same != 0 { return Some(same); }
    let b = w & 0x20_0000 != 0; // the key, in the forms with an offset
    if w & 0xFF80_001F == 0xF380_001F || w & 0xFFFF_FC1F == 0xDAC1_941E || w & 0xFFFF_FC1F == 0xDAC1_901E {
        let b = if w >> 24 == 0xF3 { b } else { w & 0x400 != 0 };
        return Some(if b { 0xD503_23FF } else { 0xD503_23BF }); // autibsp, autiasp
    }
    if w & 0xFFC0_001F == 0x5500_001F { return Some(if b { 0xD65F_0FFF } else { 0xD65F_0BFF }); } // retab, retaa
    if w & 0xFFFF_FFE0 == 0xD65F_0FE0 && w & 31 != 31 { return Some(0xD65F_0FFF); }
    if w & 0xFFFF_FFE0 == 0xD65F_0BE0 && w & 31 != 31 { return Some(0xD65F_0BFF); }
    if w & 0xBFE0_E000 == 0x9A00_2000 {
        let (shift, sub, regs) = (w >> 10 & 7, w & 0x4000_0000, w & 0x1F_03FF);
        // With sp only the form with an extended register, which shifts by up to 4.
        return if w & 31 == 31 || w >> 5 & 31 == 31 { (shift <= 4).then_some(0x8B20_6000 | sub | shift << 10 | regs) } else { Some(0x8B00_0000 | sub | shift << 10 | regs) };
    }
    if w & 0xFFE0_0000 == 0x9B60_0000 { return Some(w & !0x0060_0000); } // maddpt, msubpt
    None
}

/// Whether nothing reads the flags that hold before `next`: they are set anew, or a call or return comes first.
fn flags_dead(next: &[u32]) -> bool {
    for &w in next.iter().take(40) {
        let sets = matches!(w & 0x7F20_0000, 0x6B00_0000 | 0x2B00_0000 | 0x6A00_0000 | 0x6A20_0000) || matches!(w & 0x7F00_0000, 0x7100_0000 | 0x3100_0000)
            || w & 0x7F80_0000 == 0x7200_0000 || w & 0xFF20_FC07 == 0x1E20_2000;
        let leaves = w >> 26 == 0x25 || w & 0xFFFF_FC1F == 0xD63F_0000 || w & 0xFEFF_F800 == 0xD63F_0800 || w & 0xFFFF_FC1F == 0xD65F_0000
            || matches!(w, 0xD65F_0FFF | 0xD65F_0BFF) || w & 0xFFC0_001F == 0x5500_001F;
        if sets || leaves { return true; }
        // Only what surely leaves the flags alone goes on: loads, stores, moves, and arithmetic that sets none.
        let quiet = w & 0x0A00_0000 == 0x0800_0000 || w & 0x1F00_0000 == 0x1000_0000 || matches!(w & 0x7F00_0000, 0x1100_0000 | 0x5100_0000 | 0x0B00_0000 | 0x4B00_0000 | 0x2A00_0000 | 0x0A00_0000 | 0x4A00_0000)
            || matches!(w & 0x7F80_0000, 0x5280_0000 | 0x1280_0000 | 0x7280_0000 | 0x1300_0000 | 0x5300_0000 | 0x3300_0000 | 0x1200_0000 | 0x3200_0000 | 0x5200_0000) || w == NOP;
        if !quiet { return false; }
    }
    false
}

/// The A20's instructions that take more than one: min, max, ctz, cnt and abs of general registers. They leave every other
/// register and the flags as they were. What must be put away goes below the 128 bytes under sp that a function may use.
pub fn x1_long(w: u32, next: &[u32]) -> Option<Vec<u32>> {
    let (sf, d, n, m) = (w & 0x8000_0000, w & 31, w >> 5 & 31, w >> 16 & 31);
    const SP: u32 = 31;
    const PUT: u32 = 0xF817_0000 | SP << 5; // stur xT, [sp, #-144]
    const GET: u32 = 0xF857_0000 | SP << 5;
    match w & 0x7FFF_FC00 {
        0x5AC0_1800 => return Some(vec![sf | 0x5AC0_0000 | n << 5 | d, sf | 0x5AC0_1000 | d << 5 | d]), // rbit, clz
        0x5AC0_2000 => {
            let sign = if sf != 0 { 63 << 10 } else { 31 << 10 };
            if d != n { return Some(vec![sf | 0x0B80_0000 | n << 16 | sign | n << 5 | d, sf | 0x4A80_0000 | n << 16 | sign | d << 5 | d]); }
            let t = if n == 16 { 17 } else { 16 };
            // asr t, n, #63; eor d, n, t; sub d, d, t
            let asr = if sf != 0 { 0x937F_FC00 } else { 0x131F_7C00 };
            return Some(vec![PUT | t, asr | n << 5 | t, sf | 0x4A00_0000 | t << 16 | n << 5 | d, sf | 0x4B00_0000 | t << 16 | d << 5 | d, GET | t]);
        }
        0x5AC0_1C00 => {
            // stur q31, [sp, #-160]; fmov d31, n; cnt v31.8b; uaddlv h31; fmov d, s31; ldur q31
            let to = if sf != 0 { 0x9E67_0000 } else { 0x1E27_0000 };
            return Some(vec![0x3C96_03FF, to | n << 5 | 31, 0x0E20_5BFF, 0x2E30_3BFF, 0x1E26_0000 | 31 << 5 | d, 0x3CD6_03FF]);
        }
        _ => {}
    }
    let (reg, imm) = (w & 0x7FE0_F000 == 0x1AC0_6000, w & 0x7FF0_0000 == 0x11C0_0000);
    if !reg && !imm { return None; }
    // smax, umax, smin, umin choose the first by gt, hi, lt, lo.
    let kind = if reg { w >> 10 & 3 } else { w >> 18 & 3 };
    let cond = [12, 8, 11, 3][kind as usize] << 12;
    let mut other = m;
    let mut body = vec![];
    let mut away = None;
    if imm {
        if n == 31 { return None; }
        let v = (w >> 10 & 0xFF) as i32;
        let v = if kind & 1 == 0 { v as u8 as i8 as i32 } else { v };
        body.push(if v < 0 { sf | 0x3100_001F | (-v as u32) << 10 | n << 5 } else { sf | 0x7100_001F | (v as u32) << 10 | n << 5 });
        // csel, csinc and csinv make 0, 1 and -1 out of xzr.
        let zero = match v { 0 => Some(0x1A80_0000), 1 => Some(0x1A80_0400), -1 => Some(0x5A80_0000), _ => None };
        if let Some(op) = zero { body.push(sf | op | 31 << 16 | cond | n << 5 | d); }
        else {
            other = if d != n { d } else { let t = if n == 16 { 17 } else { 16 }; away = Some(t); t };
            body.push(if v < 0 { sf | 0x1280_0000 | (!v as u32) << 5 | other } else { sf | 0x5280_0000 | (v as u32) << 5 | other });
            body.push(sf | 0x1A80_0000 | other << 16 | cond | n << 5 | d);
        }
    } else {
        body.push(sf | 0x6B00_001F | other << 16 | n << 5);
        body.push(sf | 0x1A80_0000 | other << 16 | cond | n << 5 | d);
    }
    if !flags_dead(next) {
        let f = (9..18).rev().find(|r| ![d, n, other].contains(r)).unwrap();
        // stur f, [sp, #-152]; mrs f, nzcv … msr nzcv, f; ldur
        body.insert(0, 0xF816_8000 | SP << 5 | f);
        body.insert(1, 0xD53B_4200 | f);
        body.extend([0xD51B_4200 | f, 0xF856_8000 | SP << 5 | f]);
    }
    if let Some(t) = away { body.insert(0, PUT | t); body.push(GET | t); }
    Some(body)
}

/// Free addresses near code, for what does not fit in one word.
pub struct Room { pub at: u64, pub size: u64, pub words: Vec<u32> }

/// Rewrites `arm64e_x1` code that lies at `at`; what takes more than one word goes into a room and back. Err: none is near.
pub fn x1_code(words: &mut [u32], at: u64, rooms: &mut [Room]) -> Result<usize, String> {
    let mut n = 0;
    for i in 0..words.len() {
        let w = words[i];
        if let Some(v) = x1_word(w) { words[i] = v; n += 1; continue; }
        let Some(body) = x1_long(w, &words[i + 1..]) else { continue };
        let pc = at + i as u64 * 4;
        let to = |r: &Room| (r.at + r.words.len() as u64 * 4).wrapping_sub(pc) as i64;
        let need = (body.len() as u64 + 1) * 4;
        let room = rooms.iter_mut().find(|r| r.words.len() as u64 * 4 + need <= r.size && to(r).abs() < (1 << 27) - 64).ok_or(format!("no room near {pc:#x}"))?;
        let there = to(room);
        let back = 4 - (there + body.len() as i64 * 4);
        room.words.extend(body);
        room.words.push(0x1400_0000 | (back >> 2) as u32 & 0x3FF_FFFF);
        words[i] = 0x1400_0000 | (there >> 2) as u32 & 0x3FF_FFFF;
        n += 1;
    }
    Ok(n)
}

/// HWCAP_PACA: the CPU knows the ARMv8.3 instructions. ANDROK_NOPAC (the CI's): as a phone whose CPU does not.
pub fn pac() -> bool { unsafe { libc::getauxval(libc::AT_HWCAP) & 1 << 30 != 0 && std::env::var_os("ANDROK_NOPAC").is_none_or(|v| v.is_empty()) } }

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
    fn words_of_the_a20() {
        // As llvm-mc writes them.
        for (from, to) in [(0xDAC1_A7FEu32, 0xD503_237Fu32), (0xDAC1_A3FE, 0xD503_233F), (0xDAC1_BFFE, 0xD503_21DF), (0xF3A0_001F, 0xD503_23FF), (0xF380_001F, 0xD503_23BF),
            (0xDAC1_947E, 0xD503_23FF), (0xDAC1_907E, 0xD503_23BF), (0x5520_001F, 0xD65F_0FFF), (0x5500_001F, 0xD65F_0BFF), (0xD65F_0FE3, 0xD65F_0FFF), (0xD65F_0BE3, 0xD65F_0BFF),
            (0x9A03_2041, 0x8B03_0041), (0x9A03_3041, 0x8B03_1041), (0x9A03_205F, 0x8B23_605F), (0xDA03_2041, 0xCB03_0041), (0x9B63_1041, 0x9B03_1041), (0x9B63_9041, 0x9B03_9041)] {
            assert_eq!(x1_word(from), Some(to), "{from:#x}");
            assert_eq!(x1_word(to), None, "{to:#x}");
        }
        // A branch into the room and back to the next word.
        let mut code = [NOP, 0xDAC0_1820, 0xD65F_0FFF]; // ctz x0, x1
        let mut rooms = [Room { at: 0x1_0000, size: 12, words: vec![] }];
        assert_eq!(x1_code(&mut code, 0x2_0000, &mut rooms), Ok(1));
        assert_eq!((code[1], &rooms[0].words[..]), (0x17FF_BFFF, &[0xDAC0_0020, 0xDAC0_1000, 0x1400_4000][..]));
        assert!(x1_code(&mut [0xDAC0_1820], 0x2_0000, &mut rooms).is_err());
    }

    /// ANDROK_CACHE_27: a part of iOS 27's cache with code. What does not fit in one word must fit in the gaps around it.
    #[test]
    #[ignore]
    fn the_new_cache_fits_its_gaps() {
        let b = std::fs::read(std::env::var("ANDROK_CACHE_27").unwrap()).unwrap();
        let at = |o: usize, n: usize| b[o..o + n].iter().rev().fold(0u64, |v, x| v << 8 | *x as u64);
        let m = at(0x10, 4) as usize;
        let (addr, size, off) = (at(m, 8), at(m + 8, 8), at(m + 16, 8) as usize);
        let mut words: Vec<u32> = b[off..off + size as usize].chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        let mut rooms = [Room { at: addr - 0x28_0000, size: 0x28_0000, words: vec![] }, Room { at: addr + size + 0x4_0000, size: 0x28_0000, words: vec![] }];
        let t = std::time::Instant::now();
        let n = x1_code(&mut words, addr, &mut rooms).unwrap();
        println!("{n} of {} words in {:?}; rooms: {:?} KB", words.len(), t.elapsed(), rooms.each_ref().map(|r| r.words.len() * 4 / 1024));
        assert!(words.iter().all(|&w| x1_word(w).is_none()));
    }

    /// Runs what stands in for min, max, ctz, cnt and abs, with each way that the registers can be the same.
    #[cfg(target_arch = "aarch64")]
    #[test]
    fn what_stands_in_for_the_a20s_instructions() {
        let value = |w: u32, a: u64, b: u64| -> u64 {
            let wide = w >> 31 != 0;
            let b = if w & 0x7FF0_0000 == 0x11C0_0000 { let v = w >> 10 & 0xFF; if w >> 18 & 1 == 0 { v as u8 as i8 as i64 as u64 } else { v as u64 } } else { b };
            let kind = if w & 0x7FF0_0000 == 0x11C0_0000 { w >> 18 & 3 } else { w >> 10 & 3 };
            macro_rules! f { ($s:ty, $u:ty) => { match w & 0x7FFF_FC00 {
                0x5AC0_1800 => (a as $u).trailing_zeros() as u64, 0x5AC0_1C00 => (a as $u).count_ones() as u64, 0x5AC0_2000 => (a as $s).wrapping_abs() as $u as u64,
                _ => [(a as $s).max(b as $s) as $u, (a as $u).max(b as $u), (a as $s).min(b as $s) as $u, (a as $u).min(b as $u)][kind as usize] as u64 } } }
            if wide { f!(i64, u64) } else { f!(i32, u32) }
        };
        let mut ops: Vec<(u32, bool)> = vec![(0x5AC0_1800, false), (0x5AC0_1C00, false), (0x5AC0_2000, false)];
        ops.extend((0..4).map(|k| (0x1AC0_6000 | k << 10, true)));
        for k in 0..4 { ops.extend([0u32, 1, 5, 0x7F, 0x80, 0xFF].map(|v| (0x11C0_0000 | k << 18 | v << 10, false))); }
        let mut code: Vec<u32> = vec![];
        let mut tests = vec![];
        for (op, two) in ops { for wide in [0, 1 << 31] { for (d, n, m) in [(0u32, 1u32, 2u32), (1, 1, 2), (2, 1, 2), (16, 16, 17), (17, 16, 17), (0, 16, 15)] {
            let w = op | wide | n << 5 | d | if two { m << 16 } else { 0 };
            // x0: a, x1: b, x2: flags, x3: where the result, the flags and the other registers go
            let start = code.len();
            code.extend([0xD51B_4202, 0xAA00_03E4, 0xAA01_03E5]); // msr nzcv, x2; mov x4, x0; mov x5, x1
            for r in [0, 1, 2, 9, 10, 11, 12, 13, 14, 15, 16, 17] { code.push(0xD280_0000 | (100 + r) << 5 | r); }
            code.extend([0xAA05_03E0 | m, 0xAA04_03E0 | n]); // mov m, x5; mov n, x4
            code.extend(x1_long(w, &[]).unwrap());
            code.push(0xF900_0060 | d); // str d, [x3]
            for (i, r) in [0, 1, 2, 9, 10, 11, 12, 13, 14, 15, 16, 17].into_iter().enumerate() { code.push(0xF900_0060 | (i as u32 + 2) << 10 | r); }
            code.extend([0xD53B_4204, 0xF900_0464, RET]); // mrs x4, nzcv; str x4, [x3, #8]; ret
            tests.push((w, d, n, m, start));
        } } }
        let len = code.len() * 4;
        let page = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) };
        assert_ne!(page, libc::MAP_FAILED);
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u32, code.len());
            crate::run::clear_cache(page as u64, len as u64);
            assert_eq!(libc::mprotect(page, len, libc::PROT_READ | libc::PROT_EXEC), 0);
        }
        for (w, d, n, m, start) in tests {
            let f: extern "C" fn(u64, u64, u64, *mut u64) = unsafe { std::mem::transmute(page as usize + start * 4) };
            for a in [0u64, 1, 5, 0x7F, u64::MAX, i64::MIN as u64, 0x8000_0000, 0xFFFF_FF80, 0x1234_5678_9ABC_DEF0] { for b in [0u64, 2, u64::MAX, 0x8000_0000] { for flags in [0u64, 0xF000_0000, 0x6000_0000] {
                let mut out = [0u64; 14];
                f(a, b, flags, out.as_mut_ptr());
                assert_eq!((out[0], out[1]), (value(w, a, b), flags), "{w:#x} of {a:#x}, {b:#x}");
                for (i, r) in [0, 1, 2, 9, 10, 11, 12, 13, 14, 15, 16, 17].into_iter().enumerate() {
                    let was = if r == n { a } else if r == m { b } else { 100 + r as u64 };
                    if r != d { assert_eq!(out[i + 2], was, "{w:#x} changes x{r}"); }
                }
            } } }
        }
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
