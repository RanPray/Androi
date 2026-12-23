//! Mach-O files: the header, the load commands androk needs, and the arm64 slice of a fat file.

use std::io::{Error, ErrorKind, Result};

pub const MH_EXECUTE: u32 = 2;
pub const MH_PIE: u32 = 0x20_0000;
const LC_SEGMENT_64: u32 = 0x19;
const LC_UNIXTHREAD: u32 = 0x5;
const LC_MAIN: u32 = 0x8000_0028;
const LC_LOAD_DYLINKER: u32 = 0xe;
const CPU_ARM64: u32 = 0x0100_000c;

fn bad(m: impl std::fmt::Display) -> Error { Error::new(ErrorKind::InvalidData, format!("Mach-O: {m}")) }
fn le32(b: &[u8], o: usize) -> Result<u32> { b.get(o..o + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap())).ok_or_else(|| bad("truncated")) }
fn le64(b: &[u8], o: usize) -> Result<u64> { b.get(o..o + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap())).ok_or_else(|| bad("truncated")) }
fn be32(b: &[u8], o: usize) -> Result<u32> { b.get(o..o + 4).map(|s| u32::from_be_bytes(s.try_into().unwrap())).ok_or_else(|| bad("truncated")) }

#[derive(Debug, Clone, PartialEq)]
pub struct Segment { pub name: String, pub vmaddr: u64, pub vmsize: u64, pub fileoff: u64, pub filesize: u64, pub initprot: u32 }

#[derive(Debug, Default)]
pub struct Image {
    /// Where the slice starts in the file (fat files), added to every segment's file offset.
    pub base: u64,
    pub filetype: u32,
    pub flags: u32,
    pub segments: Vec<Segment>,
    /// Entry: pc of LC_UNIXTHREAD (unslid), or LC_MAIN's offset from __TEXT.
    pub thread_pc: Option<u64>,
    pub main_off: Option<u64>,
    pub dylinker: Option<String>,
    /// Sections holding instructions (unslid address, size): the only bytes code rewrites touch.
    pub code: Vec<(u64, u64)>,
    /// For the A20 (arm64e_x1), whose instructions rewrite::x1_code writes anew.
    pub x1: bool,
}

impl Image {
    /// Where in the slice a section (unslid address, size) lies, and its size.
    pub fn in_file(&self, (addr, size): (u64, u64)) -> Option<(u64, u64)> {
        let s = self.segments.iter().find(|s| s.vmaddr <= addr && addr - s.vmaddr < s.filesize)?;
        Some((s.fileoff + (addr - s.vmaddr), size.min(s.filesize - (addr - s.vmaddr))))
    }

    /// Lowest and highest address of the segments above `floor` (skips __PAGEZERO).
    pub fn span(&self, floor: u64) -> (u64, u64) {
        let s = self.segments.iter().filter(|s| s.vmsize > 0 && s.vmaddr >= floor);
        let lo = s.clone().map(|s| s.vmaddr).min().unwrap_or(0);
        let hi = s.map(|s| s.vmaddr + s.vmsize).max().unwrap_or(0);
        (lo, hi)
    }
}

/// Parses a thin or fat file. `head` holds at least the header and load commands of the slice;
/// for a fat file, call again with the slice's bytes after reading `Err` for `need`.
pub fn parse(file: &[u8]) -> Result<Image> { parse_at(file, None) }

/// As `parse`, but of a fat file the slice with the file offset `at`: dyld chooses a library's itself.
pub fn parse_at(file: &[u8], at: Option<u64>) -> Result<Image> {
    let magic = be32(file, 0)?;
    if magic == 0xcafe_babe {
        let n = be32(file, 4)? as usize;
        for i in 0..n.min(16) {
            let a = 8 + i * 20;
            let (off, size) = (be32(file, a + 8)? as usize, be32(file, a + 12)? as usize);
            if be32(file, a)? == CPU_ARM64 && at.is_none_or(|x| (off..off + size).contains(&(x as usize))) {
                let mut img = parse(file.get(off..).ok_or_else(|| bad("fat slice outside the file"))?)?;
                img.base += off as u64;
                return Ok(img);
            }
        }
        return Err(bad("no arm64 slice"));
    }
    if le32(file, 0)? != 0xfeed_facf || le32(file, 4)? != CPU_ARM64 { return Err(bad("not an arm64 Mach-O")); }
    let mut img = Image { filetype: le32(file, 12)?, flags: le32(file, 24)?, x1: le32(file, 8)? & 0xFF_FFFF == 12, ..Default::default() };
    let (ncmds, size) = (le32(file, 16)? as usize, le32(file, 20)? as usize);
    if 32 + size > file.len() || ncmds > 4096 { return Err(bad("load commands outside the file")); }
    let mut off = 32;
    for _ in 0..ncmds {
        let (cmd, len) = (le32(file, off)?, le32(file, off + 4)? as usize);
        if len < 8 || off + len > 32 + size { return Err(bad("bad load command")); }
        let c = &file[off..off + len];
        match cmd {
            LC_SEGMENT_64 => {
                let name = String::from_utf8_lossy(&c[8..24]).trim_end_matches('\0').to_string();
                img.segments.push(Segment { name, vmaddr: le64(c, 24)?, vmsize: le64(c, 32)?, fileoff: le64(c, 40)?, filesize: le64(c, 48)?, initprot: le32(c, 60)? });
                // section_64 records follow: flags at +64; S_ATTR_PURE_INSTRUCTIONS | S_ATTR_SOME_INSTRUCTIONS.
                for k in 0..le32(c, 64)? as usize {
                    let sc = 72 + k * 80;
                    if sc + 80 > len { return Err(bad("bad section")); }
                    if le32(c, sc + 64)? & 0x8000_0400 != 0 { img.code.push((le64(c, sc + 32)?, le64(c, sc + 40)?)); }
                }
            }
            // ARM_THREAD_STATE64 (flavor 6): x0..x28, fp, lr, sp, pc.
            LC_UNIXTHREAD if le32(c, 8)? == 6 => img.thread_pc = Some(le64(c, 16 + 32 * 8)?),
            LC_MAIN => img.main_off = Some(le64(c, 8)?),
            LC_LOAD_DYLINKER => {
                let o = le32(c, 8)? as usize;
                let s = c.get(o..).ok_or_else(|| bad("bad dylinker name"))?;
                img.dylinker = Some(String::from_utf8_lossy(&s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())]).into_owned());
            }
            _ => {}
        }
        off += len;
    }
    Ok(img)
}
