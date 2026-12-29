//! Code signatures of guest executables, for csops: the identifier, team ID and entitlements
//! from the Mach-O's embedded signature (LC_CODE_SIGNATURE superblob). Nothing is verified.
//! Adapted from iDroid's kernel/codesign.cpp (GPL-3.0).

use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Default, Clone)]
pub struct Sig { pub ident: Vec<u8>, pub team: Vec<u8>, pub blob: Vec<u8>, pub ents: Vec<u8>, pub der: Vec<u8> }

fn be(b: &[u8], o: usize) -> Option<u32> { Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?)) }
fn le(b: &[u8], o: usize) -> Option<u32> { Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?)) }
fn cstr(b: &[u8], o: usize) -> Vec<u8> { b.get(o..).map(|s| s.split(|&c| c == 0).next().unwrap_or(&[]).to_vec()).unwrap_or_default() }

/// The arm64 slice of a (maybe fat) Mach-O.
fn slice(f: &[u8]) -> Option<&[u8]> {
    if be(f, 0)? != 0xcafe_babe { return Some(f); }
    (0..be(f, 4)? as usize).find_map(|i| {
        let e = 8 + i * 20;
        (be(f, e)? == 0x0100_000c).then(|| f.get(be(f, e + 8)? as usize..(be(f, e + 8)? + be(f, e + 12)?) as usize)).flatten()
    })
}

pub fn parse(f: &[u8]) -> Option<Sig> {
    let m = slice(f)?;
    if le(m, 0)? != 0xfeed_facf { return None; }
    let (n, mut c) = (le(m, 16)?, 32usize);
    let mut cs = None;
    for _ in 0..n {
        if le(m, c)? == 0x1d { cs = Some((le(m, c + 8)? as usize, le(m, c + 12)? as usize)); }
        c += le(m, c + 4)? as usize;
    }
    let (off, size) = cs?;
    let sb = m.get(off..off + size)?;
    if be(sb, 0)? != 0xfade_0cc0 { return None; }
    let len = (be(sb, 4)? as usize).min(sb.len());
    let mut s = Sig { blob: sb[..len].to_vec(), ..Default::default() };
    for i in 0..be(sb, 8)? as usize {
        let (ty, bo) = (be(sb, 12 + i * 8)?, be(sb, 16 + i * 8)? as usize);
        let b = sb.get(bo..)?;
        let bl = (be(b, 4)? as usize).min(b.len());
        match (ty, be(b, 0)?) {
            (0, 0xfade_0c02) => {
                s.ident = cstr(b, be(b, 20)? as usize);
                if be(b, 8)? >= 0x20200 { if let Some(t) = be(b, 48).filter(|&t| t != 0) { s.team = cstr(b, t as usize); } }
            }
            (5, 0xfade_7171) => s.ents = b[..bl].to_vec(),
            (7, 0xfade_7172) => s.der = b[..bl].to_vec(),
            _ => {}
        }
    }
    Some(s)
}

static CACHE: Mutex<Option<HashMap<std::path::PathBuf, Sig>>> = Mutex::new(None);

/// The signature of the executable at host path `p` (empty when unsigned or unreadable).
pub fn of(p: &std::path::Path) -> Sig {
    let mut c = CACHE.lock().unwrap();
    let c = c.get_or_insert_with(HashMap::new);
    c.entry(p.to_path_buf()).or_insert_with(|| {
        let mut sig = std::fs::read(p).ok().and_then(|f| parse(&f)).unwrap_or_default();
        // FairPlay-decrypted apps: .androi_decrypted marker means we decrypted this bundle.
        if sig.ident.is_empty() {
            if let Some(dir) = p.parent().and_then(|d| d.to_str()) {
                if crate::fairplay::bypass_codesign(dir) {
                    let bid = crate::fairplay::bundle_id_from_path(dir);
                    if !bid.is_empty() { sig.ident = bid.into_bytes(); }
                }
            }
        }
        sig
    }).clone()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_identity() {
        // superblob with one CodeDirectory whose identifier is "com.x"
        let mut cd = vec![0u8; 88];
        cd[..4].copy_from_slice(&0xfade_0c02u32.to_be_bytes());
        cd[8..12].copy_from_slice(&0x20100u32.to_be_bytes());
        cd[20..24].copy_from_slice(&88u32.to_be_bytes());
        cd.extend_from_slice(b"com.x\0");
        let l = cd.len() as u32;
        cd[4..8].copy_from_slice(&l.to_be_bytes());
        let mut sb = [0xfade_0cc0u32, 20 + l, 1, 0, 20].iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
        sb.extend(cd);
        let mut m = vec![0u8; 48];
        m[..4].copy_from_slice(&0xfeed_facfu32.to_le_bytes());
        m[16..20].copy_from_slice(&1u32.to_le_bytes());
        for (o, v) in [(32, 0x1du32), (36, 16), (40, 48), (44, sb.len() as u32)] { m[o..o + 4].copy_from_slice(&v.to_le_bytes()); }
        m.extend(sb);
        assert_eq!(super::parse(&m).unwrap().ident, b"com.x");
    }

    #[test]
    fn reads_lsrebuild_entitlements() {
        let f = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../rust/guest/lsrebuild")).unwrap();
        let s = super::parse(&f).unwrap();
        assert_eq!(s.ident, b"com.androi.lsrebuild");
        assert!(s.ents.windows(40).any(|w| w == b"com.apple.lsapplicationworkspace.rebuild"));
        assert_eq!(&s.der[..4], &[0xfa, 0xde, 0x71, 0x72]);
    }
}
