//! Import IPA, the way iDroid does it (GPL-3.0): the package is checked and unpacked into an inbox in the
//! root; Androi's own job in iOS (guest/lsrebuild.c) moves the app into its container and tells
//! LaunchServices, now or at the next start.

use crate::prep::{self, zip};
use std::fs::File;
use std::path::Path;
use std::sync::Mutex;

const INBOX: &str = "private/var/db/androi-inbox";
/// Whose apps these are, for one without a signature (androk's codesign.rs says the same).
const TEAM: &str = "ANDROIAPPS";

#[allow(dead_code)]
#[path = "../../androk/src/codesign.rs"]
mod codesign;

/// What to tell the user next.
static NEWS: Mutex<Option<String>> = Mutex::new(None);
pub fn take_news() -> Option<String> { NEWS.lock().unwrap().take() }
fn tell(s: String) { log::info!("IPA: {s}"); *NEWS.lock().unwrap() = Some(s); }
static BUSY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn busy() -> bool { BUSY.load(std::sync::atomic::Ordering::Acquire) > 0 }

/// Installs in the background: `file` as it was picked.
pub fn import(file: File) {
    static ONE: Mutex<()> = Mutex::new(());
    BUSY.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    std::thread::spawn(move || {
        let one = ONE.lock();
        let end = install(&file, &crate::ios::root());
        tell(end.unwrap_or_else(|e| e));
        drop(one);
        BUSY.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    });
}

fn install(file: &File, root: &Path) -> Result<String, String> {
    let (id, name) = unpack(file, root, &mut |n| tell(format!("Unpacking the IPA: {n}%")))?;
    if !crate::ios::running() { return Ok(format!("{name} will be there at the next start of iOS")); }
    tell(format!("Installing {name}…"));
    let said = root.join(INBOX).join(format!("{id}.said"));
    for _ in 0..240 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let Some(s) = std::fs::read_to_string(&said).ok().filter(|s| !s.is_empty()) else { continue };
        return if s == "ok" { Ok(format!("{name} is on the Home Screen")) } else { Err(format!("{name}: {s}")) };
    }
    Ok(format!("iOS has not answered: {name} will be there at its next start"))
}

/// Checks the package and puts it into the inbox: the app's identifier and name. `said` hears the percent done.
pub fn unpack(file: &File, root: &Path, said: &mut dyn FnMut(u64)) -> Result<(String, String), String> {
    let all = zip::members(file).map_err(|_| "This is not an IPA file")?;
    let mut apps = all.iter().filter_map(|m| m.name.strip_prefix("Payload/")?.strip_suffix("/Info.plist")).filter(|a| a.ends_with(".app") && !a.contains('/'));
    let (Some(app), None) = (apps.next(), apps.next()) else { return Err("This IPA has no app in it".into()) };
    let info = zip::find(&all, &format!("Payload/{app}/Info.plist")).and_then(|m| zip::read(file, m)).map_err(|e| e.to_string())?;
    let info = plist::Value::from_reader(std::io::Cursor::new(info)).map_err(|e| format!("Its Info.plist cannot be read: {e}"))?;
    let (id, exe) = identity(&info).ok_or("Its Info.plist names no app")?;
    let text = |k| info.as_dictionary()?.get(k)?.as_string().filter(|s| !s.is_empty());
    let name = text("CFBundleDisplayName").or(text("CFBundleName")).unwrap_or(app.trim_end_matches(".app")).to_string();
    if let Some(v) = text("MinimumOSVersion").filter(|v| version(v) > version("18.7.2")) { return Err(format!("{name} needs iOS {v}, this is iOS 18.7.2")); }

    let (total, mut before, mut shown) = (all.iter().map(|m| m.size).sum::<u64>().max(1), 0, 0);
    said(0);
    let inbox = root.join(INBOX);
    let tmp = inbox.join(".unpack");
    let _ = std::fs::remove_dir_all(&tmp);
    let done = (|| {
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        for m in &all {
            let Some(rel) = m.name.strip_prefix("Payload/").filter(|r| r.split('/').next() == Some(app)) else { continue };
            // Nothing in a package leads out of it.
            if rel.split('/').any(|p| p == ".." || p == ".") || rel.contains("//") { return Err("This IPA is damaged".into()); }
            let out = tmp.join(rel);
            let dir = if rel.ends_with('/') { Some(out.as_path()) } else { out.parent() };
            std::fs::create_dir_all(dir.unwrap()).map_err(|e| e.to_string())?;
            if rel.ends_with('/') { continue; }
            prep::unpack(file, m, &out, &mut |n, _| {
                let now = (before + n) * 100 / total;
                if now >= shown + 5 { shown = now; said(now); }
            }).map_err(|e| e.to_string())?;
            before += m.size;
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
        }
        let mut d = record(&tmp.join(app), "User", &id, &exe)?;
        d.insert("Path".into(), plist::Value::String(app.into()));
        // Its extensions (widgets, keyboards, share sheets) are registered with it.
        let mut plugins = plist::Dictionary::new();
        for e in std::fs::read_dir(tmp.join(app).join("PlugIns")).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "appex")) {
            let Some((pid, pexe)) = plist::Value::from_file(e.path().join("Info.plist")).ok().as_ref().and_then(identity) else { continue };
            let Ok(mut p) = record(&e.path(), "PluginKitPlugin", &pid, &pexe) else { continue };
            p.insert("Path".into(), plist::Value::String(format!("{app}/PlugIns/{}", e.file_name().to_string_lossy())));
            p.insert("PluginOwnerBundleID".into(), plist::Value::String(id.clone()));
            plugins.insert(pid, plist::Value::Dictionary(p));
        }
        d.insert("_LSBundlePlugins".into(), plist::Value::Dictionary(plugins));
        plist::Value::Dictionary(d).to_file_binary(tmp.join("record.plist")).map_err(|e| e.to_string())?;
        // The same app again, not taken by iOS yet: the new one counts.
        let entry = inbox.join(&id);
        let _ = std::fs::remove_dir_all(&entry);
        let _ = std::fs::remove_file(inbox.join(format!("{id}.said")));
        std::fs::rename(&tmp, &entry).map_err(|e| e.to_string())?;
        std::fs::write(inbox.join(".new"), "").map_err(|e| e.to_string())
    })();
    if done.is_err() { let _ = std::fs::remove_dir_all(&tmp); }
    done.map(|_| (id, name))
}

/// The bundle's identifier and program; both become file names.
fn identity(info: &plist::Value) -> Option<(String, String)> {
    let text = |k| info.as_dictionary()?.get(k)?.as_string().map(str::to_owned);
    let id = text("CFBundleIdentifier").filter(|s| s.starts_with(|c: char| c.is_ascii_alphanumeric()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)))?;
    Some((id, text("CFBundleExecutable").filter(|s| !s.is_empty() && !s.contains('/') && s != "..")?))
}

fn version(s: &str) -> Vec<u32> { s.split('.').map(|p| p.parse().unwrap_or(0)).collect() }

/// What LaunchServices is told of a bundle, without its paths: iOS adds them. The keys are installd's.
fn record(bundle: &Path, kind: &str, id: &str, exe: &str) -> Result<plist::Dictionary, String> {
    let f = File::open(bundle.join(exe)).map_err(|_| "Its program is missing")?;
    let len = f.metadata().map_err(|e| e.to_string())?.len() as usize;
    use std::os::fd::AsRawFd;
    // Mapped: a program can be larger than the memory a phone has left beside iOS.
    let p = unsafe { libc::mmap(std::ptr::null_mut(), len.max(1), libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0) };
    if p == libc::MAP_FAILED { return Err(std::io::Error::last_os_error().to_string()); }
    let bytes = unsafe { std::slice::from_raw_parts(p as *const u8, len) };
    let (wrong, sig) = (problem(bytes), codesign::parse(bytes).unwrap_or_default());
    unsafe { libc::munmap(p, len.max(1)) };
    if let Some(w) = wrong { return Err(w.into()); }
    // Without entitlements iOS gives a program no container: androk makes them from this file.
    if sig.ents.is_empty() { std::fs::write(bundle.join(codesign::UNSIGNED), id).map_err(|e| e.to_string())?; }
    let ents = if sig.ents.is_empty() { codesign::app(id).ents } else { sig.ents };
    let ents = plist::Value::from_reader_xml(ents.get(8..).unwrap_or_default()).unwrap_or(plist::Value::Dictionary(Default::default()));

    let mut d = plist::Dictionary::new();
    let team = if sig.team.is_empty() { TEAM.into() } else { String::from_utf8_lossy(&sig.team).into_owned() };
    for (k, v) in [("ApplicationType", kind), ("CFBundleIdentifier", id), ("CodeInfoIdentifier", id), ("TeamIdentifier", &team),
        ("SignerOrganization", "Apple Inc."), ("SignerIdentity", "Apple iPhone OS Application Signing")] { d.insert(k.into(), plist::Value::String(v.into())); }
    for (k, v) in [("CompatibilityState", 0), ("SignatureVersion", 0x20500), ("LSInstallType", 1), ("HasMIDBasedSINF", 0), ("MissingSINF", 0),
        ("FamilyID", 0), ("IsOnDemandInstallCapable", 0)] { d.insert(k.into(), plist::Value::Integer(v.into())); }
    for k in ["IsDeletable", "IsAdHocSigned", "IsContainerized"] { d.insert(k.into(), plist::Value::Boolean(true)); }
    d.insert("Entitlements".into(), ents);
    Ok(d)
}

/// Why iOS cannot run this program, if it cannot.
fn problem(f: &[u8]) -> Option<&'static str> {
    let le = |b: &[u8], o: usize| b.get(o..o + 4).map(|v| u32::from_le_bytes(v.try_into().unwrap()));
    let m = codesign::slice(f).filter(|m| le(m, 0) == Some(0xfeed_facf) && le(m, 4) == Some(0x0100_000c));
    let Some(m) = m else { return Some("It has no 64-bit ARM program") };
    let mut c = 32usize;
    for _ in 0..le(m, 16).unwrap_or(0) {
        let (Some(cmd), Some(size)) = (le(m, c), le(m, c + 4).filter(|&s| s >= 8)) else { return Some("Its program is damaged") };
        // LC_ENCRYPTION_INFO_64, cryptid
        if cmd == 0x2c && le(m, c + 16) != Some(0) { return Some("The App Store encrypted it: only a decrypted IPA runs"); }
        c += size as usize;
    }
    None
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    /// A stored ZIP of these files.
    fn zipped(files: &[(&str, &[u8])]) -> std::fs::File {
        let (mut z, mut dir) = (Vec::new(), Vec::new());
        for (n, b) in files {
            let mut crc = flate2::Crc::new();
            crc.update(b);
            let mut h = vec![20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            for v in [crc.sum(), b.len() as u32, b.len() as u32, n.len() as u32] { h.extend(v.to_le_bytes()); }
            let at = z.len() as u32;
            z.extend([b"PK\x03\x04", &h[..], n.as_bytes(), b].concat());
            dir.extend([b"PK\x01\x02", &[20, 0][..], &h, &[0; 10], &at.to_le_bytes(), n.as_bytes()].concat());
        }
        let (at, n) = (z.len() as u32, files.len() as u16);
        z.extend(&dir);
        z.extend([b"PK\x05\x06", &[0; 4][..], &n.to_le_bytes(), &n.to_le_bytes(), &(dir.len() as u32).to_le_bytes(), &at.to_le_bytes(), &[0; 2]].concat());
        let p = std::env::temp_dir().join(format!("androi-ipa-{}-{:?}.ipa", std::process::id(), std::thread::current().id()));
        std::fs::File::create(&p).unwrap().write_all(&z).unwrap();
        let f = std::fs::File::open(&p).unwrap();
        std::fs::remove_file(p).unwrap();
        f
    }

    fn program(cryptid: u32) -> Vec<u8> {
        let w = [0xfeed_facf, 0x0100_000c, 0, 2, 1, 24, 0, 0, 0x2c, 24, 0, 0, cryptid, 0u32];
        w.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn info(id: &str, more: &str) -> Vec<u8> {
        format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string><key>CFBundleExecutable</key><string>X</string>{more}</dict></plist>").into_bytes()
    }

    #[test]
    fn an_app_goes_into_the_inbox() {
        let root = std::env::temp_dir().join(format!("androi-ipa-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let plain = info("org.x", "<key>CFBundleName</key><string>Test</string>");
        let f = zipped(&[("Payload/", b""), ("Payload/X.app/Info.plist", &plain), ("Payload/X.app/X", &program(0)), ("Payload/X.app/PlugIns/W.appex/Info.plist", &info("org.x.w", "")),
            ("Payload/X.app/PlugIns/W.appex/X", &program(0)), ("iTunesMetadata.plist", b"")]);
        assert_eq!(super::unpack(&f, &root, &mut |_| {}), Ok(("org.x".into(), "Test".into())));
        let e = root.join(super::INBOX).join("org.x");
        let d = plist::Value::from_file(e.join("record.plist")).unwrap();
        let d = d.as_dictionary().unwrap();
        assert_eq!((d["Path"].as_string(), d["TeamIdentifier"].as_string()), (Some("X.app"), Some(super::TEAM)));
        assert_eq!(d["Entitlements"].as_dictionary().unwrap()["application-identifier"].as_string(), Some("ANDROIAPPS.org.x"));
        assert_eq!(d["_LSBundlePlugins"].as_dictionary().unwrap()["org.x.w"].as_dictionary().unwrap()["Path"].as_string(), Some("X.app/PlugIns/W.appex"));
        assert_eq!(std::fs::read(e.join("X.app").join(super::codesign::UNSIGNED)).unwrap(), b"org.x");
        assert!(root.join(super::INBOX).join(".new").exists());

        let refused = |files: &[(&str, &[u8])]| super::unpack(&zipped(files), &root, &mut |_| {}).unwrap_err();
        assert!(refused(&[("Payload/X.app/Info.plist", &plain), ("Payload/X.app/X", &program(1))]).contains("encrypted"));
        assert!(refused(&[("Payload/X.app/Info.plist", &plain), ("Payload/X.app/../../../../evil", b"")]).contains("damaged"));
        assert!(refused(&[("Payload/X.app/Info.plist", &info("../x", "")), ("Payload/X.app/X", &program(0))]).contains("names no app"));
        assert!(refused(&[("Payload/X.app/Info.plist", &info("org.x", "<key>MinimumOSVersion</key><string>26.0</string>"))]).contains("needs iOS 26.0"));
        assert!(refused(&[("a", b"")]).contains("no app"));
        assert!(!root.join(super::INBOX).join(".unpack").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
