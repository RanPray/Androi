//! Reads members of an IPSW (a ZIP64 archive) in place, without unpacking the archive.

use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result};
use std::os::unix::fs::FileExt;

pub struct Member {
    pub name: String,
    /// Offset of the member's data (after its local header).
    pub data: u64,
    pub packed: u64,
    pub size: u64,
    /// 0 stored, 8 deflate.
    pub method: u16,
    pub crc: u32,
}

fn le16(b: &[u8]) -> u16 { u16::from_le_bytes([b[0], b[1]]) }
fn le32(b: &[u8]) -> u32 { u32::from_le_bytes(b[..4].try_into().unwrap()) }
fn le64(b: &[u8]) -> u64 { u64::from_le_bytes(b[..8].try_into().unwrap()) }
fn bad(m: &str) -> Error { Error::new(ErrorKind::InvalidData, format!("IPSW: {m}")) }

pub fn members(f: &File) -> Result<Vec<Member>> {
    let size = f.metadata()?.len();
    let tail_len = size.min(65_536 + 22);
    let mut tail = vec![0; tail_len as usize];
    f.read_exact_at(&mut tail, size - tail_len)?;
    let (cd_size, cd_off) = if let Some(i) = tail.windows(4).rposition(|w| w == b"PK\x06\x06") {
        (le64(&tail[i + 40..]), le64(&tail[i + 48..]))
    } else if let Some(i) = tail.windows(4).rposition(|w| w == b"PK\x05\x06") {
        (le32(&tail[i + 12..]) as u64, le32(&tail[i + 16..]) as u64)
    } else {
        return Err(bad("not a ZIP archive"));
    };
    if cd_off + cd_size > size || cd_size > 64 << 20 { return Err(bad("bad central directory")); }
    let mut cd = vec![0; cd_size as usize];
    f.read_exact_at(&mut cd, cd_off)?;
    let mut out = Vec::new();
    let mut p = 0;
    while p + 46 <= cd.len() && &cd[p..p + 4] == b"PK\x01\x02" {
        let method = le16(&cd[p + 10..]);
        let crc = le32(&cd[p + 16..]);
        let (mut packed, mut usize_, mut off) = (le32(&cd[p + 20..]) as u64, le32(&cd[p + 24..]) as u64, le32(&cd[p + 42..]) as u64);
        let (nl, el, cl) = (le16(&cd[p + 28..]) as usize, le16(&cd[p + 30..]) as usize, le16(&cd[p + 32..]) as usize);
        if p + 46 + nl + el > cd.len() { return Err(bad("bad central entry")); }
        let name = String::from_utf8_lossy(&cd[p + 46..p + 46 + nl]).into_owned();
        // ZIP64 extra field: only the fields that were 0xFFFFFFFF, in this order.
        let mut ex = &cd[p + 46 + nl..p + 46 + nl + el];
        while ex.len() >= 4 {
            let (id, len) = (le16(ex), le16(&ex[2..]) as usize);
            let d = &ex[4..(4 + len).min(ex.len())];
            if id == 1 {
                let mut q = d;
                for v in [&mut usize_, &mut packed, &mut off] {
                    if *v == 0xFFFF_FFFF && q.len() >= 8 { *v = le64(q); q = &q[8..]; }
                }
            }
            ex = &ex[(4 + len).min(ex.len())..];
        }
        let mut lh = [0u8; 30];
        f.read_exact_at(&mut lh, off)?;
        if &lh[..4] != b"PK\x03\x04" { return Err(bad("bad local header")); }
        let data = off + 30 + le16(&lh[26..]) as u64 + le16(&lh[28..]) as u64;
        if data + packed > size { return Err(bad("member past the end")); }
        out.push(Member { name, data, packed, size: usize_, method, crc });
        p += 46 + nl + el + cl;
    }
    Ok(out)
}

pub fn find<'a>(m: &'a [Member], name: &str) -> Result<&'a Member> {
    m.iter().find(|x| x.name == name).ok_or_else(|| bad(&format!("{name} missing")))
}

/// Whole small member (e.g. BuildManifest.plist), inflated if needed.
pub fn read(f: &File, m: &Member) -> Result<Vec<u8>> {
    if m.size > 256 << 20 { return Err(bad("member too large to read whole")); }
    let mut raw = vec![0; m.packed as usize];
    f.read_exact_at(&mut raw, m.data)?;
    match m.method {
        0 => Ok(raw),
        8 => {
            let mut out = Vec::with_capacity(m.size as usize);
            flate2::read::DeflateDecoder::new(&raw[..]).read_to_end(&mut out)?;
            Ok(out)
        }
        n => Err(bad(&format!("compression {n}"))),
    }
}
