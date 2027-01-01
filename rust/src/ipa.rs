//! Import IPA, the way iDroid does it (GPL-3.0): the package is checked and unpacked into an inbox in the
//! root; Androi's own job in iOS (guest/lsrebuild.c) moves the app into its container and tells
//! LaunchServices, now or at the next start.

use crate::firmware::Firmware;
use crate::prep::{self, zip};
use std::fs::File;
use std::path::Path;
use std::sync::Mutex;

pub const INBOX: &str = "private/var/db/androi-inbox";
/// Whose apps these are, for one without a signature (androk's codesign.rs says the same).
const TEAM: &str = "ANDROIAPPS";

#[allow(dead_code)]
#[path = "../../androk/src/codesign.rs"]
mod codesign;
#[allow(dead_code)]
#[path = "../../androk/src/macho.rs"]
mod macho;
#[allow(dead_code)]
#[path = "../../androk/src/rewrite.rs"]
mod rewrite;

/// What to tell the user next.
static NEWS: Mutex<Option<String>> = Mutex::new(None);
pub fn take_news() -> Option<String> { NEWS.lock().unwrap().take() }
fn tell(s: String) { log::info!("IPA: {s}"); *NEWS.lock().unwrap() = Some(s); }
static BUSY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn busy() -> bool { BUSY.load(std::sync::atomic::Ordering::Acquire) > 0 }

/// One package at a time: they share the folder they are unpacked in.
static ONE: Mutex<()> = Mutex::new(());

/// Installs into `fw`'s iOS in the background: `file` as it was picked.
pub fn import(file: File, fw: &'static Firmware) {
    BUSY.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    std::thread::spawn(move || {
        let one = ONE.lock();
        let end = install(&file, fw);
        tell(end.unwrap_or_else(|e| e));
        drop(one);
        BUSY.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    });
}

fn install(file: &File, fw: &Firmware) -> Result<String, String> {
    let root = &fw.dir().join("root");
    let (id, name) = unpack(file, root, fw.version, &mut |n| tell(format!("Unpacking the IPA: {n}%")))?;
    if !crate::ios::running() || fw.key() != crate::firmware::current().key() { return Ok(format!("{name} will be there at the next start of iOS")); }
    tell(format!("Installing {name}…"));
    answer(root, &id, &name)
}

/// What iOS says of an app from the inbox.
fn answer(root: &Path, id: &str, name: &str) -> Result<String, String> {
    let said = root.join(INBOX).join(format!("{id}.said"));
    for _ in 0..600 { // iOS 27 looks through all its apps for it
        std::thread::sleep(std::time::Duration::from_millis(500));
        let Some(s) = std::fs::read_to_string(&said).ok().filter(|s| !s.is_empty()) else { continue };
        return if s == "ok" { Ok(format!("{name} is on the Home Screen")) } else { Err(format!("{name}: {s}")) };
    }
    Ok(format!("iOS has not answered: {name} will be there at its next start"))
}

/// Where Androi Store (androstore/Store.m), an app in iOS, puts the IPAs it downloaded.
const DROP: &str = "private/var/db/androi-store";
const STORE: &[u8] = include_bytes!("../../androstore/Store.ipa");

/// Androi Store goes into iOS once: again only when it has changed, so one that was deleted stays away until then.
pub fn store(root: &Path, ios: &str) -> Result<(), String> {
    let (drop, text) = (root.join(DROP), |e: std::io::Error| e.to_string());
    let _ = std::fs::remove_dir_all(&drop); // what an earlier start left behind
    std::fs::create_dir_all(&drop).map_err(text)?;
    let mark = root.join("private/var/db/.androi-store");
    if std::fs::read(&mark).is_ok_and(|b| b == STORE) { return Ok(()); }
    let ipa = drop.join("store");
    std::fs::write(&ipa, STORE).map_err(text)?;
    unpack(&File::open(&ipa).map_err(text)?, root, ios, &mut |_| {})?;
    std::fs::rename(&ipa, &mark).map_err(text)
}

/// Installs what Androi Store downloads, one after the other, for as long as `on`. Beside X.ipa, X.said is told how far it is.
pub fn serve(root: &Path, ios: &str, on: impl Fn() -> bool) {
    while on() {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let _one = ONE.lock();
        for e in std::fs::read_dir(root.join(DROP)).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "ipa")) {
            let ipa = e.path();
            // Whole or not at all: iOS reads it at any time.
            let say = |s: &str| { let new = ipa.with_extension("new"); let _ = std::fs::write(&new, s).and_then(|()| std::fs::rename(&new, ipa.with_extension("said"))); };
            let end = File::open(&ipa).map_err(|e| e.to_string()).and_then(|f| unpack(&f, root, ios, &mut |n| say(&n.to_string())));
            let _ = std::fs::remove_file(&ipa);
            let end = end.and_then(|(id, name)| { answer(root, &id, &name)?; Ok(id) });
            match end {
                Ok(id) => { log::info!("Androi Store: {id} is in iOS"); say(&format!("ok {id}")) }
                Err(e) => { log::warn!("Androi Store: {e}"); say(&format!("!{}", crate::i18n::tr(&e))) }
            }
        }
    }
}

/// Checks the package and puts it into the inbox: the app's identifier and name. `said` hears the percent done.
pub fn unpack(file: &File, root: &Path, ios: &str, said: &mut dyn FnMut(u64)) -> Result<(String, String), String> {
    let all = zip::members(file).map_err(|_| "This is not an IPA file")?;
    let mut apps = all.iter().filter_map(|m| m.name.strip_prefix("Payload/")?.strip_suffix("/Info.plist")).filter(|a| a.ends_with(".app") && !a.contains('/'));
    let (Some(app), None) = (apps.next(), apps.next()) else { return Err("This IPA has no app in it".into()) };
    let info = zip::find(&all, &format!("Payload/{app}/Info.plist")).and_then(|m| zip::read(file, m)).map_err(|e| e.to_string())?;
    let info = plist::Value::from_reader(std::io::Cursor::new(info)).map_err(|e| format!("Its Info.plist cannot be read: {e}"))?;
    let (id, exe) = identity(&info).ok_or("Its Info.plist names no app")?;
    let text = |k| info.as_dictionary()?.get(k)?.as_string().filter(|s| !s.is_empty());
    let name = text("CFBundleDisplayName").or(text("CFBundleName")).unwrap_or(app.trim_end_matches(".app")).to_string();
    if let Some(v) = text("MinimumOSVersion").filter(|v| version(v) > version(ios)) { return Err(format!("{name} needs iOS {v}, this is iOS {ios}")); }

    let total = all.iter().map(|m| m.size).sum::<u64>().max(1);
    said(0);
    let inbox = root.join(INBOX);
    let tmp = inbox.join(".unpack");
    let _ = std::fs::remove_dir_all(&tmp);
    let done = (|| {
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        let (done, mut shown) = (std::sync::atomic::AtomicU64::new(0), 0);
        let one = |m: &zip::Member| {
            let Some(rel) = m.name.strip_prefix("Payload/").filter(|r| r.split('/').next() == Some(app)) else { return Ok(()) };
            // Nothing in a package leads out of it.
            if rel.split('/').any(|p| p == ".." || p == ".") || rel.contains("//") { return Err("This IPA is damaged".into()); }
            let out = tmp.join(rel);
            let dir = if rel.ends_with('/') { Some(out.as_path()) } else { out.parent() };
            std::fs::create_dir_all(dir.unwrap()).map_err(|e| e.to_string())?;
            if rel.ends_with('/') { return Ok(()); }
            prep::unpack(file, m, &out, &mut |_, _| {}).map_err(|e| e.to_string())?;
            done.fetch_add(m.size, std::sync::atomic::Ordering::Relaxed);
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
            if let Err(e) = prepare(&out) { log::warn!("IPA: {rel}: its code is made ready at every start: {e}"); }
            Ok(())
        };
        // By several at a time, large files first: an app is hundreds of frameworks or one large program.
        let mut left: Vec<_> = all.iter().collect();
        left.sort_by_key(|m| m.size);
        let left = Mutex::new(left);
        std::thread::scope(|s| {
            let work: Vec<_> = (0..std::thread::available_parallelism().map_or(2, |n| n.get().min(6))).map(|_| s.spawn(|| -> Result<(), String> {
                loop {
                    let Some(m) = left.lock().unwrap().pop() else { return Ok(()) };
                    if let Err(e) = one(m) { left.lock().unwrap().clear(); return Err(e); }
                }
            })).collect();
            while work.iter().any(|w| !w.is_finished()) {
                std::thread::sleep(std::time::Duration::from_millis(20));
                let now = done.load(std::sync::atomic::Ordering::Relaxed) * 100 / total;
                if now >= shown + 5 { shown = now; said(now); }
            }
            work.into_iter().try_for_each(|w| w.join().unwrap_or(Err("This IPA is damaged".into())))
        })?;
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

/// A program's code as androk runs it, made once: iOS then opens the app as fast as an iPhone does, however large.
/// Of a file for several kinds of iPhone only the part for this one stays.
fn prepare(p: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    let f = File::options().read(true).write(true).open(p)?;
    let mut magic = [0; 4];
    if f.read_exact_at(&mut magic, 0).is_err() || ![0xfeed_facf, 0xbeba_feca].contains(&u32::from_le_bytes(magic)) { return Ok(()); }
    let all = codesign::Mapped::new(&f, false)?;
    let Some(one) = codesign::slice(&all) else { return Ok(()) };
    if one.len() == all.len() { return rewrite(&f); }
    let thin = p.with_extension("androi-thin");
    std::fs::write(&thin, one)?;
    std::fs::set_permissions(&thin, f.metadata()?.permissions())?;
    std::fs::rename(&thin, p)?;
    rewrite(&File::options().read(true).write(true).open(p)?)
}

fn rewrite(f: &File) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    let (mut m, pac) = (codesign::Mapped::new(f, true)?, rewrite::pac());
    let img = macho::parse(&m)?;
    for (at, len) in img.code.iter().filter_map(|&c| img.in_file(c)) {
        let code = m.get_mut(at as usize..(at + len) as usize).ok_or(std::io::ErrorKind::UnexpectedEof)?;
        rewrite::code(unsafe { code.align_to_mut().1 }, pac);
    }
    drop(m);
    // The mark never reaches the disk before what it says.
    f.sync_data()?;
    f.write_all_at(&rewrite::mark(pac), rewrite::MARK)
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
    let bytes = codesign::Mapped::new(&f, false).map_err(|e| e.to_string())?;
    let (wrong, sig) = (problem(&bytes), codesign::parse(&bytes).unwrap_or_default());
    drop(bytes);
    if let Some(w) = wrong { return Err(w.into()); }
    // Without an identifier iOS gives a program no container and no keychain: androk makes one from this file.
    if !codesign::has_identity(&sig) { std::fs::write(bundle.join(codesign::UNSIGNED), id).map_err(|e| e.to_string())?; }
    let sig = codesign::read(&bundle.join(exe));
    let ents = sig.ents;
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
pub mod tests {
    use std::io::Write;

    /// A stored ZIP of these files.
    pub fn zipped(files: &[(&str, &[u8])]) -> std::fs::File {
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
    fn code_is_made_ready_once() {
        const TLS: u32 = 0xD53B_D063; // mrs x3, tpidrro_el0
        let text = |s: &str| { let mut b = [0; 16]; b[..s.len()].copy_from_slice(s.as_bytes()); b };
        let words = |w: &[u32]| w.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        let longs = |w: &[u64]| w.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        let section = |name, addr: u64, flags| [&text(name)[..], &text("__TEXT"), &longs(&[addr, 8]), &words(&[0, 2, 0, 0, flags, 0, 0, 0])].concat();
        // Two words of code, then two that only look like it.
        let mut one = [words(&[0xfeed_facf, 0x0100_000c, 0, 6, 1, 232, 0, 0, 0x19, 232]), text("__TEXT").to_vec(), longs(&[0x4000, 0x4000, 0, 280]), words(&[5, 5, 2, 0]),
            section("__text", 0x4000 + 264, 0x8000_0400), section("__const", 0x4000 + 272, 0)].concat();
        one.extend(words(&[TLS, 0xD65F_03C0, TLS, 7]));
        let be = |w: &[u32]| w.iter().flat_map(|w| w.to_be_bytes()).collect::<Vec<u8>>();
        let fat = [be(&[0xcafe_babe, 2, 12, 9, 48, 0, 0, 0x0100_000c, 0, 64, 280, 4]), vec![0; 16], one.clone()].concat();
        let p = std::env::temp_dir().join(format!("androi-code-{}", std::process::id()));
        for f in [&one, &fat] {
            std::fs::write(&p, f).unwrap();
            super::prepare(&p).unwrap();
            let got = std::fs::read(&p).unwrap();
            let mut want = one.clone();
            want[28..32].copy_from_slice(&super::rewrite::mark(super::rewrite::pac()));
            want[264..268].copy_from_slice(&0xAA12_03E3u32.to_le_bytes()); // mov x3, x18
            assert_eq!(got, want);
            assert!(super::rewrite::done(&std::fs::File::open(&p).unwrap(), super::rewrite::pac()));
        }
        // What is no program stays as it is.
        for other in [&b""[..], b"\xca\xfe\xba\xbe\0\0\0\x34 a Java class", b"text"] {
            std::fs::write(&p, other).unwrap();
            super::prepare(&p).unwrap();
            assert_eq!(std::fs::read(&p).unwrap(), other);
        }
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn an_app_goes_into_the_inbox() {
        let root = std::env::temp_dir().join(format!("androi-ipa-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let plain = info("org.x", "<key>CFBundleName</key><string>Test</string>");
        let f = zipped(&[("Payload/", b""), ("Payload/X.app/Info.plist", &plain), ("Payload/X.app/X", &program(0)), ("Payload/X.app/PlugIns/W.appex/Info.plist", &info("org.x.w", "")),
            ("Payload/X.app/PlugIns/W.appex/X", &program(0)), ("iTunesMetadata.plist", b"")]);
        assert_eq!(super::unpack(&f, &root, "18.7.2", &mut |_| {}), Ok(("org.x".into(), "Test".into())));
        let e = root.join(super::INBOX).join("org.x");
        let d = plist::Value::from_file(e.join("record.plist")).unwrap();
        let d = d.as_dictionary().unwrap();
        assert_eq!((d["Path"].as_string(), d["TeamIdentifier"].as_string()), (Some("X.app"), Some(super::TEAM)));
        assert_eq!(d["Entitlements"].as_dictionary().unwrap()["application-identifier"].as_string(), Some("ANDROIAPPS.org.x"));
        assert_eq!(d["_LSBundlePlugins"].as_dictionary().unwrap()["org.x.w"].as_dictionary().unwrap()["Path"].as_string(), Some("X.app/PlugIns/W.appex"));
        assert_eq!(std::fs::read(e.join("X.app").join(super::codesign::UNSIGNED)).unwrap(), b"org.x");
        assert!(root.join(super::INBOX).join(".new").exists());

        let refused = |files: &[(&str, &[u8])]| super::unpack(&zipped(files), &root, "18.7.2", &mut |_| {}).unwrap_err();
        assert!(refused(&[("Payload/X.app/Info.plist", &plain), ("Payload/X.app/X", &program(1))]).contains("encrypted"));
        assert!(refused(&[("Payload/X.app/Info.plist", &plain), ("Payload/X.app/../../../../evil", b"")]).contains("damaged"));
        assert!(refused(&[("Payload/X.app/Info.plist", &info("../x", "")), ("Payload/X.app/X", &program(0))]).contains("names no app"));
        assert!(refused(&[("Payload/X.app/Info.plist", &info("org.x", "<key>MinimumOSVersion</key><string>26.0</string>"))]).contains("needs iOS 26.0"));
        assert!(refused(&[("a", b"")]).contains("no app"));
        assert!(!root.join(super::INBOX).join(".unpack").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn androi_store_goes_in_once_and_its_downloads_are_answered() {
        let root = std::env::temp_dir().join(format!("androi-store-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (inbox, drop) = (root.join(super::INBOX), root.join(super::DROP));
        super::store(&root, "18.7.2").unwrap();
        std::fs::remove_dir_all(inbox.join("com.androi.store")).unwrap();
        super::store(&root, "18.7.2").unwrap();
        assert!(!inbox.join("com.androi.store").exists());

        let plain = info("org.y", "");
        let copy = |n: &str, files: &[(&str, &[u8])]| { std::io::copy(&mut zipped(files), &mut std::fs::File::create(drop.join(n)).unwrap()).unwrap(); };
        copy("good.ipa", &[("Payload/X.app/Info.plist", &plain), ("Payload/X.app/X", &program(0))]);
        copy("bad.ipa", &[("a", b"")]);
        let said = |n: &str| std::fs::read_to_string(drop.join(n)).unwrap_or_default();
        let on = std::sync::atomic::AtomicBool::new(true);
        std::thread::scope(|s| {
            s.spawn(|| super::serve(&root, "18.7.2", || on.load(std::sync::atomic::Ordering::Relaxed)));
            for _ in 0..100 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if inbox.join("org.y").exists() { std::fs::write(inbox.join("org.y.said"), "ok").unwrap(); }
                if said("good.said").starts_with("ok") && said("bad.said").starts_with('!') { break; }
            }
            on.store(false, std::sync::atomic::Ordering::Relaxed);
        });
        assert_eq!((&said("good.said")[..], &said("bad.said")[..]), ("ok org.y", "!This IPA has no app in it"));
        assert!(!drop.join("good.ipa").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
