//! Code signatures of guest executables, for csops: the identifier, team ID and entitlements
//! from the Mach-O's embedded signature (LC_CODE_SIGNATURE superblob). Nothing is verified.
//! Adapted from iDroid's kernel/codesign.cpp (GPL-3.0).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A file's bytes, read where they are looked at: a program can be larger than the memory a phone has left
/// beside iOS, and its header and signature are all that is wanted of it.
pub struct Mapped(*mut libc::c_void, usize);
impl Mapped {
    pub fn new(f: &std::fs::File, write: bool) -> std::io::Result<Mapped> {
        use std::os::fd::AsRawFd;
        let len = f.metadata()?.len() as usize;
        let (prot, share) = if write { (libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED) } else { (libc::PROT_READ, libc::MAP_PRIVATE) };
        // An empty file cannot be mapped; a page that is never looked at stands for it.
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len.max(1), prot, share, f.as_raw_fd(), 0) };
        if p == libc::MAP_FAILED { Err(std::io::Error::last_os_error()) } else { Ok(Mapped(p, len)) }
    }
}
impl std::ops::Deref for Mapped {
    type Target = [u8];
    fn deref(&self) -> &[u8] { unsafe { std::slice::from_raw_parts(self.0 as *const u8, self.1) } }
}
impl std::ops::DerefMut for Mapped {
    fn deref_mut(&mut self) -> &mut [u8] { unsafe { std::slice::from_raw_parts_mut(self.0 as *mut u8, self.1) } }
}
impl Drop for Mapped {
    fn drop(&mut self) { unsafe { libc::munmap(self.0, self.1.max(1)) }; }
}

#[derive(Default, Clone)]
pub struct Sig { pub ident: Vec<u8>, pub team: Vec<u8>, pub blob: Vec<u8>, pub ents: Vec<u8>, pub der: Vec<u8> }

fn be(b: &[u8], o: usize) -> Option<u32> { Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?)) }
fn le(b: &[u8], o: usize) -> Option<u32> { Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?)) }
fn cstr(b: &[u8], o: usize) -> Vec<u8> { b.get(o..).map(|s| s.split(|&c| c == 0).next().unwrap_or(&[]).to_vec()).unwrap_or_default() }

/// The arm64 slice of a (maybe fat) Mach-O.
pub fn slice(f: &[u8]) -> Option<&[u8]> {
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

/// The file beside an imported app's program that names the app, when its signature gives no entitlements.
pub const UNSIGNED: &str = ".androi-id";

/// The identity of an app whose program has no signature worth the name: iOS gives containers and a
/// keychain only to a program that says who it is.
pub fn app(id: &str) -> Sig {
    const TEAM: &str = "ANDROIAPPS";
    let blob = |magic: u32, body: &[u8]| [&magic.to_be_bytes()[..], &(body.len() as u32 + 8).to_be_bytes(), body].concat();
    fn der(tag: u8, body: &[u8]) -> Vec<u8> {
        let n = body.len();
        let len = if n < 0x80 { vec![n as u8] } else if n < 0x100 { vec![0x81, n as u8] } else { vec![0x82, (n >> 8) as u8, n as u8] };
        [&[tag][..], &len, body].concat()
    }
    let s = |v: &str| der(0x0c, v.as_bytes());
    let full = format!("{TEAM}.{id}");
    let xml = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\
        <key>application-identifier</key><string>{full}</string><key>com.apple.developer.team-identifier</key><string>{TEAM}</string>\
        <key>keychain-access-groups</key><array><string>{full}</string></array></dict></plist>\n");
    let pairs = [("application-identifier", s(&full)), ("com.apple.developer.team-identifier", s(TEAM)), ("keychain-access-groups", der(0x30, &s(&full)))]
        .iter().flat_map(|(k, v)| der(0x30, &[s(k), v.clone()].concat())).collect::<Vec<u8>>();
    Sig { ident: id.into(), team: TEAM.into(), blob: Vec::new(), ents: blob(0xfade_7171, xml.as_bytes()), der: blob(0xfade_7172, &der(0x70, &[vec![2, 1, 1], der(0xb0, &pairs)].concat())) }
}

static CACHE: Mutex<Option<HashMap<std::path::PathBuf, Arc<Sig>>>> = Mutex::new(None);

/// The signature of the executable at host path `p` (empty when unsigned or unreadable).
pub fn of(p: &std::path::Path) -> Arc<Sig> {
    let mut c = CACHE.lock().unwrap();
    let c = c.get_or_insert_with(HashMap::new);
    c.entry(p.to_path_buf()).or_insert_with(|| {
        let s = std::fs::File::open(p).and_then(|f| Mapped::new(&f, false)).ok().and_then(|f| parse(&f)).unwrap_or_default();
        Arc::new(if s.ents.is_empty() { std::fs::read_to_string(p.with_file_name(UNSIGNED)).map_or(s, |id| app(&id)) } else { s })
    }).clone()
}

impl Sig {
    /// The first string at entitlement `key` (empty for one of another type); None without the key.
    fn entitlement(&self, key: &str) -> Option<String> {
        let x = String::from_utf8_lossy(self.ents.get(8..)?);
        let x = x.split_once(&format!("<key>{key}</key>"))?.1;
        let x = x.split("<key>").next()?;
        Some(x.split_once("<string>").and_then(|x| x.1.split("</string>").next()).unwrap_or("").to_string())
    }

    /// Whether iOS puts the program in a sandbox as it starts: its signature names a profile, or it needs a
    /// container. temporary-sandbox restricts nothing and does not count. After iDroid's proc.cpp.
    pub fn sandboxed(&self) -> bool {
        ["com.apple.private.sandbox.profile:embedded", "com.apple.private.sandbox.profile", "seatbelt-profiles",
            "com.apple.private.security.container-required"].iter().any(|k| self.entitlement(k).is_some_and(|v| v != "temporary-sandbox"))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_profile_in_the_entitlements_means_sandboxed() {
        let s = |x: &str| super::Sig { ents: format!("\0\0\0\0\0\0\0\0<dict>{x}</dict>").into_bytes(), ..Default::default() }.sandboxed();
        assert!(s("<key>com.apple.private.sandbox.profile:embedded</key>\n<string>blastdoor-messages</string>"));
        assert!(s("<key>com.apple.private.security.container-required</key><true/><key>x</key><string>temporary-sandbox</string>"));
        assert!(!s("<key>seatbelt-profiles</key><array><string>temporary-sandbox</string></array>") && !s("<key>x</key><true/>"));
    }


    #[test]
    fn an_unsigned_app_has_an_identity() {
        let d = std::env::temp_dir().join(format!("androk-sign-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(super::UNSIGNED), "org.x").unwrap();
        std::fs::write(d.join("X"), "no Mach-O").unwrap();
        let s = super::of(&d.join("X"));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!((&s.ident[..], &s.team[..], s.entitlement("application-identifier").as_deref()), (&b"org.x"[..], &b"ANDROIAPPS"[..], Some("ANDROIAPPS.org.x")));
        assert_eq!((&s.der[..4], &s.der[8..10], s.der[10] as usize + 11), (&0xfade_7172u32.to_be_bytes()[..], &[0x70u8, 0x81][..], s.der.len()));
    }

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
