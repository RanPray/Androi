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

/// The file beside an imported app's program that names the app, when its signature does not say who it is.
pub const UNSIGNED: &str = ".androi-id";

const TEAM: &str = "ANDROIAPPS";
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">";

/// `s` with an identifier and a keychain group of its own, beside the entitlements it has: iOS gives containers and a
/// keychain only to a program that says who it is. A program may have no signature worth the name, and one made again
/// after Apple's was taken off often has some, but neither of these: securityd then refuses the app its keychain
/// (-34018). After iDroid's adhoc_sign.h.
fn named(mut s: Sig, id: &str) -> Sig {
    let old = String::from_utf8_lossy(s.ents.get(8..).unwrap_or_default()).into_owned();
    let rest = old.split_once("<dict>").and_then(|x| x.1.rsplit_once("</dict>")).map_or("", |x| x.0);
    let full = format!("{TEAM}.{id}");
    let team = if rest.contains("<key>com.apple.developer.team-identifier</key>") { String::new() } else { format!("<key>com.apple.developer.team-identifier</key><string>{TEAM}</string>") };
    let own = format!("<key>application-identifier</key><string>{full}</string>{team}<key>keychain-access-groups</key><array><string>{full}</string></array>");
    if !add(&mut s, &own) { return s; }
    if s.ident.is_empty() { s.ident = id.into(); }
    s.team = TEAM.into();
    s
}

/// Puts `keys` (XML of a dictionary's inside) before the entitlements that `s` has.
fn add(s: &mut Sig, keys: &str) -> bool {
    let old = String::from_utf8_lossy(s.ents.get(8..).unwrap_or_default()).into_owned();
    let rest = old.split_once("<dict>").and_then(|x| x.1.rsplit_once("</dict>")).map_or("", |x| x.0);
    let dict = format!("<dict>{keys}{rest}</dict>");
    // Entitlements that are not understood stay as they are.
    let Some((v, _)) = der_of(&dict, 0) else { return false };
    let blob = |magic: u32, body: &[u8]| [&magic.to_be_bytes()[..], &(body.len() as u32 + 8).to_be_bytes(), body].concat();
    s.ents = blob(0xfade_7171, format!("{HEAD}{dict}</plist>\n").as_bytes());
    s.der = blob(0xfade_7172, &der(0x70, &[vec![2, 1, 1], v].concat()));
    true
}

/// iOS 27's launchd loads a job that is not Apple's only for a program with this entitlement, which the packages' launchctl
/// was not signed with.
const LOADS_JOBS: &str = "<key>com.apple.private.xpc.launchd.system-job-bootstrap</key><true/>";

fn der(tag: u8, body: &[u8]) -> Vec<u8> {
    let n = body.len();
    let len = if n < 0x80 { vec![n as u8] } else if n < 0x100 { vec![0x81, n as u8] } else { vec![0x82, (n >> 8) as u8, n as u8] };
    [&[tag][..], &len, body].concat()
}

/// The XML plist value `x` begins with, in the DER of entitlements, and what follows it. None for a kind that
/// entitlements do not have.
fn der_of(x: &str, deep: u32) -> Option<(Vec<u8>, &str)> {
    if deep > 8 { return None; }
    let (name, mut x) = x.trim_start().strip_prefix('<')?.split_once('>')?;
    fn text<'a>(x: &'a str, end: &str) -> Option<(String, &'a str)> {
        let (t, x) = x.split_once(end)?;
        Some((t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"), x))
    }
    Some(match name {
        "true/" => (der(1, &[0xff]), x),
        "false/" => (der(1, &[0]), x),
        "array/" => (der(0x30, &[]), x),
        "dict/" => (der(0xb0, &[]), x),
        "string/" => (der(0x0c, &[]), x),
        "string" => { let (t, x) = text(x, "</string>")?; (der(0x0c, t.as_bytes()), x) }
        "integer" => {
            let (t, x) = text(x, "</integer>")?;
            let b = t.trim().parse::<i64>().ok()?.to_be_bytes();
            let skip = (0..7).take_while(|&i| (b[i] == 0 && b[i + 1] < 0x80) || (b[i] == 0xff && b[i + 1] >= 0x80)).count();
            (der(2, &b[skip..]), x)
        }
        "array" => {
            let mut all = Vec::new();
            while !x.trim_start().starts_with("</array>") { let (v, r) = der_of(x, deep + 1)?; all.extend(v); x = r; }
            (der(0x30, &all), x.trim_start().strip_prefix("</array>")?)
        }
        "dict" => {
            let mut all = std::collections::BTreeMap::new();
            while let Some(k) = x.trim_start().strip_prefix("<key>") {
                let (k, r) = text(k, "</key>")?;
                let (v, r) = der_of(r, deep + 1)?;
                all.insert(k, v);
                x = r;
            }
            let all: Vec<u8> = all.iter().flat_map(|(k, v)| der(0x30, &[der(0x0c, k.as_bytes()), v.clone()].concat())).collect();
            (der(0xb0, &all), x.trim_start().strip_prefix("</dict>")?)
        }
        _ => return None,
    })
}

/// Whether iOS can tell the program's keychain items from others'.
pub fn has_identity(s: &Sig) -> bool { ["application-identifier", "keychain-access-groups"].iter().any(|k| s.entitlement(k).is_some()) }

/// The name an app that was imported before androk looked for its keychain group goes by: its signature's.
fn imported(p: &std::path::Path, s: &Sig) -> Option<String> {
    let dir = p.parent()?.to_str()?;
    let id = String::from_utf8(s.ident.clone()).ok()?;
    (dir.contains("/containers/Bundle/Application/") && (dir.ends_with(".app") || dir.ends_with(".appex")) && id.contains('.') && !id.starts_with("com.apple.")).then_some(id)
}

static CACHE: Mutex<Option<HashMap<std::path::PathBuf, Arc<Sig>>>> = Mutex::new(None);

/// The signature of the executable at host path `p` (empty when unsigned or unreadable).
pub fn of(p: &std::path::Path) -> Arc<Sig> {
    let mut c = CACHE.lock().unwrap();
    let c = c.get_or_insert_with(HashMap::new);
    c.entry(p.to_path_buf()).or_insert_with(|| Arc::new(read(p))).clone()
}

/// The same, read again.
pub fn read(p: &std::path::Path) -> Sig {
    let mut s = std::fs::File::open(p).and_then(|f| Mapped::new(&f, false)).ok().and_then(|f| parse(&f)).unwrap_or_default();
    if p.ends_with("var/jb/usr/bin/launchctl") { add(&mut s, LOADS_JOBS); }
    fairplay_identity(&mut s, p);
    if has_identity(&s) { return s; }
    let id = std::fs::read_to_string(p.with_file_name(UNSIGNED)).ok().or_else(|| imported(p, &s));
    match id { Some(id) => named(s, &id), None => s }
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

// FairPlay-decrypted apps get a bundle ID identity. This file is also compiled in the rust/ crate
// (via ipa.rs #[path]) where `crate::fairplay` doesn't exist, so the real check lives here and the
// rust/ crate gets a no-op.
#[cfg(not(feature = "ipa-tool"))]
fn fairplay_identity(s: &mut Sig, p: &std::path::Path) {
    if !has_identity(s) {
        if let Some(dir) = p.parent().and_then(|d| d.to_str()) {
            if crate::fairplay::bypass_codesign(dir) {
                let bid = crate::fairplay::bundle_id_from_path(dir);
                if !bid.is_empty() { s.ident = bid.into_bytes(); }
            }
        }
    }
}
#[cfg(feature = "ipa-tool")]
fn fairplay_identity(_s: &mut Sig, _p: &std::path::Path) {}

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
    fn an_app_signed_again_keeps_its_entitlements_and_gets_a_keychain() {
        let xml = "<plist version=\"1.0\">\n<dict>\n\t<key>get-task-allow</key>\n\t<true/>\n\t<key>com.apple.security.application-groups</key>\n\t<array>\n\t\t<string>group.a&amp;b</string>\n\t</array>\n\t<key>n</key><integer>300</integer></dict></plist>";
        let old = super::Sig { ident: b"org.x".to_vec(), ents: [&[0u8; 8][..], xml.as_bytes()].concat(), ..Default::default() };
        assert!(!super::has_identity(&old));
        let s = super::named(old, "org.x");
        assert!(super::has_identity(&s));
        assert_eq!(s.entitlement("application-identifier").as_deref(), Some("ANDROIAPPS.org.x"));
        assert_eq!(s.entitlement("com.apple.security.application-groups").as_deref(), Some("group.a&amp;b"));
        let has = |b: &[u8]| s.der.windows(b.len()).position(|w| w == b);
        assert!(has(b"\x0c\x0eget-task-allow\x01\x01\xff").is_some() && has(b"\x0c\x09group.a&b").is_some() && has(b"\x0c\x01n\x02\x02\x01\x2c").is_some());
        assert!(has(b"application-identifier") < has(b"com.apple.security.application-groups")); // sorted
        assert_eq!(u32::from_be_bytes(s.der[4..8].try_into().unwrap()) as usize, s.der.len());
    }

    #[test]
    fn launchctl_may_load_jobs() {
        let mut s = super::Sig { ents: [&[0u8; 8][..], b"<plist><dict><key>platform-application</key><true/></dict></plist>"].concat(), ..Default::default() };
        assert!(super::add(&mut s, super::LOADS_JOBS));
        for k in ["platform-application", "com.apple.private.xpc.launchd.system-job-bootstrap"] {
            assert!(s.entitlement(k).is_some() && s.der.windows(k.len()).any(|w| w == k.as_bytes()));
        }
    }

    #[test]
    fn an_app_imported_earlier_goes_by_its_signature() {
        let s = |id: &str| super::Sig { ident: id.into(), ..Default::default() };
        let p = std::path::Path::new("/r/private/var/containers/Bundle/Application/1/X.app/X");
        assert_eq!(super::imported(p, &s("org.x")).as_deref(), Some("org.x"));
        assert_eq!(super::imported(p, &s("com.apple.Maps")), None);
        assert_eq!(super::imported(std::path::Path::new("/r/usr/bin/X"), &s("org.x")), None);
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
