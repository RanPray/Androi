//! Sileo and the rootless bootstrap (Settings, off at first), the way iDroid has them (GPL-3.0): Procursus's tools for
//! iOS 15 to 18 with dpkg and apt under /var/jb, and Sileo, both from Procursus's own server, and ElleKit, which loads
//! tweaks (androk's proc.rs starts it), from its own. Their own scripts set them up, in an androk of their own beside
//! iOS's; Androi's job in iOS (guest/lsrebuild.c) then tells LaunchServices of the app, or forgets it once /var/jb is gone.

use std::io::{Error, Read, Result};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct Part { url: &'static str, file: &'static str, size: u64, sha256: &'static str }
pub const PARTS: [Part; 5] = [
    Part { url: "https://apt.procurs.us/bootstraps/1900/bootstrap-iphoneos-arm64.tar.zst", file: "bootstrap.tar.zst", size: 20_772_810,
        sha256: "8354c3aa1ecdad8ebc47d9a76dfca6f830a2b757278068bd33b98bf1d638a9cb" },
    Part { url: "https://apt.procurs.us/pool/main/iphoneos-arm64-rootless/1900/sileo/org.coolstar.sileo_2.5.1_iphoneos-arm64.deb", file: "sileo.deb", size: 2_909_972,
        sha256: "8e3c90e5a7d32f4ca207a0ac30d3cfa8a13dca86a2b4e11cb3f9e5c68d7bc97a" },
    Part { url: "https://ellekit.space/pool/ellekit_1.2_iphoneos-arm64.deb", file: "ellekit.deb", size: 331_444,
        sha256: "e21dc91bdc1be193dc915daecfff45256239b4fe583a36861e662ab1f43906dc" },
    // The bootstrap has libkrw0 and leaves the plugin it depends on to the jailbreak: without one apt calls the whole
    // system broken and installs no package that needs another.
    Part { url: "https://apt.procurs.us/pool/main/iphoneos-arm64-rootless/1900/libkrw/libkrw0-tfp0_1.1.1-2_iphoneos-arm64.deb", file: "libkrw0-tfp0.deb", size: 3_924,
        sha256: "be27d936f73ee220160058cac7f7360988232da1053979ffaa7651a14f15ec80" },
    // Most tweaks have their settings in iOS's Settings through this; it needs ElleKit.
    Part { url: "https://apt.procurs.us/pool/main/iphoneos-arm64-rootless/1900/preferenceloader_2.2.6-1_iphoneos-arm64.deb", file: "preferenceloader.deb", size: 30_260,
        sha256: "96733512819f7bfddb7b010df1e2b81f3a19edd2209102b958f39d0d3d242de0" },
];
/// Those a set-up by Androi 0.1 lacks.
const LATER: std::ops::Range<usize> = 3..5;
const JB: &str = "private/var/jb";
/// There once all of it is set up; empty when Androi 0.1 did it.
const DONE: &str = "private/var/db/androi-sileo";
const VERSION: &str = "2";
/// Sileo's root helper looks for Sileo where a jailbreak with a writable system has it.
const LINK: &str = "Applications/Sileo.app";
/// The bootstrap's own preparation (it removes itself when it is through), then Sileo and ElleKit, which leaves
/// launchd alone where Dopamine's mark says that something else starts it.
const SET_UP: &str = "cd /var/jb/tmp && if [ -f /var/jb/prep_bootstrap.sh ]; then sh /var/jb/prep_bootstrap.sh; fi \
    && touch /var/jb/.installed_dopamine && dpkg -i *.deb && rm *.deb";
const SET_UP_LATER: &str = "cd /var/jb/tmp && dpkg -i libkrw0-tfp0.deb preferenceloader.deb && rm libkrw0-tfp0.deb preferenceloader.deb";

/// What goes on now, empty during the download; None at rest.
static STEP: Mutex<Option<&str>> = Mutex::new(None);
static NEWS: Mutex<Option<String>> = Mutex::new(None);
pub fn take_news() -> Option<String> { NEWS.lock().unwrap().take() }
pub fn on() -> bool { crate::ios::root().join(DONE).exists() }

/// For the row in Settings while something goes on.
pub fn step() -> Option<String> {
    let step = (*STEP.lock().unwrap())?;
    if !step.is_empty() { return Some(step.into()); }
    let have: u64 = PARTS.iter().filter_map(|p| Some(folder().join(p.file).metadata().ok()?.len())).sum();
    Some(format!("{}%", have * 100 / PARTS.iter().map(|p| p.size).sum::<u64>()))
}

fn folder() -> PathBuf { crate::data_dir().join("sileo") }

/// Runs `work` in the background, unless something goes on already; `done` is told at its end.
fn start(first: &'static str, done: &'static str, work: impl FnOnce() -> Result<()> + Send + 'static) {
    let mut step = STEP.lock().unwrap();
    if step.is_some() { return; }
    *step = Some(first);
    std::thread::spawn(move || {
        let end = work().map_or_else(|e| format!("Sileo: {e}"), |()| done.into());
        log::info!("{end}");
        *NEWS.lock().unwrap() = Some(end);
        *STEP.lock().unwrap() = None;
    });
}

pub fn install(androk: PathBuf, fetch: fn(&str, &Path) -> Result<()>) {
    start("", "Sileo is ready: look on iOS's Home Screen", move || {
        get(&folder(), &PARTS, fetch)?;
        *STEP.lock().unwrap() = Some("Setting up");
        set_up(&crate::ios::root(), &folder(), &androk)?;
        std::fs::remove_dir_all(folder())
    });
}

/// At the app's start: a set-up by Androi 0.1 gets the parts that came later. Without a network the next start does it.
pub fn complete(androk: PathBuf, fetch: fn(&str, &Path) -> Result<()>) {
    let root = crate::ios::root();
    // Without ElleKit (its server was away) there are no tweaks.
    if !root.join(DONE).metadata().is_ok_and(|m| m.len() == 0) || !root.join(JB).join("usr/lib/libellekit.dylib").exists() { return; }
    std::thread::spawn(move || {
        if let Err(e) = get(&folder(), &PARTS[LATER], fetch) { return log::warn!("Sileo's later parts: {e}"); }
        start("Updating", "Sileo installs tweaks that need others now", move || {
            for p in &PARTS[LATER] { std::fs::copy(folder().join(p.file), root.join(JB).join("tmp").join(p.file))?; }
            run(&root, &androk, SET_UP_LATER)?;
            std::fs::write(root.join(DONE), VERSION)?;
            std::fs::remove_dir_all(folder())
        });
    });
}

/// These parts, those that are in `folder` already kept. ElleKit's own server is a small one: Sileo does without.
pub fn get(folder: &Path, parts: &[Part], fetch: fn(&str, &Path) -> Result<()>) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    for p in parts {
        let at = folder.join(p.file);
        if let Err(e) = check(&at, p).or_else(|_| fetch(p.url, &at).and_then(|()| check(&at, p))) {
            if p.file != "ellekit.deb" { return Err(e); }
            log::warn!("without ElleKit: {e}");
            let _ = std::fs::remove_file(at);
        }
    }
    Ok(())
}

/// With all that was installed through it.
pub fn remove() {
    start("Removing", "Sileo and its packages are gone", || {
        let (root, old) = (crate::ios::root(), crate::ios::root().join("private/var/jb.old"));
        std::fs::remove_file(root.join(DONE))?;
        let _ = std::fs::remove_file(root.join(LINK));
        let _ = std::fs::remove_dir_all(&old);
        std::fs::rename(root.join(JB), &old)?;
        tell_ios(&root)?;
        std::fs::remove_dir_all(old)
    });
}

fn check(at: &Path, p: &Part) -> Result<()> {
    use sha2::Digest;
    let mut sum = sha2::Sha256::new();
    std::io::copy(&mut std::fs::File::open(at)?, &mut sum)?;
    let sum: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if sum == p.sha256 { Ok(()) } else { Err(Error::other(format!("{} came damaged, try again", p.file))) }
}

/// The downloaded parts in `folder` become /var/jb of `root`. One that was not finished is made anew.
pub fn set_up(root: &Path, folder: &Path, androk: &Path) -> Result<()> {
    let jb = root.join(JB);
    if jb.exists() { std::fs::remove_dir_all(&jb)?; }
    let packed = std::io::BufReader::new(std::fs::File::open(folder.join(PARTS[0].file))?);
    unpack(ruzstd::decoding::StreamingDecoder::new(packed).map_err(Error::other)?, &root.join("private"))?;
    let tweaks = folder.join("ellekit.deb").exists();
    for p in PARTS[1..].iter().filter(|p| tweaks || !["ellekit.deb", "preferenceloader.deb"].contains(&p.file)) { std::fs::copy(folder.join(p.file), jb.join("tmp").join(p.file))?; }
    run(root, androk, SET_UP)?;
    let _ = std::fs::remove_file(root.join(LINK));
    std::os::unix::fs::symlink("/var/jb/Applications/Sileo.app", root.join(LINK))?;
    std::fs::write(root.join(DONE), VERSION)?;
    tell_ios(root)
}

/// A script of the bootstrap's shell, as root.
fn run(root: &Path, androk: &Path, script: &str) -> Result<()> {
    let mut c = std::process::Command::new(androk);
    c.arg("--root").arg(root);
    for e in ["PATH=/var/jb/usr/bin:/var/jb/bin:/var/jb/usr/sbin:/var/jb/sbin:/usr/bin:/bin:/usr/sbin:/sbin", "HOME=/var/root", "NO_PASSWORD_PROMPT=1", "DEBIAN_FRONTEND=noninteractive"] {
        c.args(["-e", e]);
    }
    let out = c.args(["/var/jb/usr/bin/dash", "-c", script]).stdin(std::process::Stdio::null()).output()?;
    if !out.status.success() {
        for l in String::from_utf8_lossy(&out.stderr).lines().chain(String::from_utf8_lossy(&out.stdout).lines()).filter(|l| !l.contains("androk: ")).take(60) { log::warn!("{l}"); }
        return Err(Error::other(format!("its setup ended with {}", out.status)));
    }
    Ok(())
}

fn tell_ios(root: &Path) -> Result<()> {
    let inbox = root.join(crate::ipa::INBOX);
    std::fs::create_dir_all(&inbox)?;
    std::fs::write(inbox.join(".sileo"), "")
}

/// Unpacks the bootstrap's tar, files, folders and links with short names under ./var/jb, into the folder that /var is in.
fn unpack(mut tar: impl Read, private: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let bad = |what: &str| Error::other(format!("the bootstrap has {what}"));
    let mut h = [0u8; 512];
    loop {
        tar.read_exact(&mut h)?;
        if h[0] == 0 { return Ok(()); }
        let text = |from: usize, to: usize| String::from_utf8_lossy(h[from..to].split(|&b| b == 0).next().unwrap_or_default()).into_owned();
        let number = |from: usize, to: usize| u64::from_str_radix(text(from, to).trim(), 8).map_err(|_| bad("a broken header"));
        let (name, size) = (text(0, 100), number(124, 136)?);
        if !Path::new(&name).components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) { return Err(bad("a path that leads out")); }
        let (at, mode) = (private.join(&name), std::fs::Permissions::from_mode(number(100, 108)? as u32 & 0o777));
        match h[156] {
            b'5' if !name.starts_with("./var/jb") => {}
            _ if !name.starts_with("./var/jb/") => return Err(bad("something outside /var/jb")),
            b'5' => { std::fs::create_dir_all(&at)?; std::fs::set_permissions(at, mode)?; }
            b'2' => std::os::unix::fs::symlink(text(157, 257), at)?,
            b'0' => {
                if std::io::copy(&mut (&mut tar).take(size), &mut std::fs::File::create(&at)?)? != size { return Err(bad("a file cut short")); }
                std::fs::set_permissions(at, mode)?;
                std::io::copy(&mut (&mut tar).take(size.next_multiple_of(512) - size), &mut std::io::sink())?;
            }
            _ => return Err(bad("an entry of an unknown kind")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(name: &str, kind: u8, mode: u32, link: &str, data: &[u8]) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..107].copy_from_slice(format!("{mode:07o}").as_bytes());
        h[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        h[156] = kind;
        h[157..157 + link.len()].copy_from_slice(link.as_bytes());
        h.extend(data);
        h.resize(h.len().next_multiple_of(512), 0);
        h
    }

    #[test]
    fn a_bootstrap_unpacks_under_var_jb_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("androi-sileo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pack = |entries: &[Vec<u8>]| ruzstd::encoding::compress_to_vec(&[entries.concat(), vec![0; 1024]].concat()[..], ruzstd::encoding::CompressionLevel::Fastest);
        let open = |packed: &[u8]| unpack(ruzstd::decoding::StreamingDecoder::new(packed).unwrap(), &dir);
        let folders = [entry("./", b'5', 0o755, "", b""), entry("./var/", b'5', 0o755, "", b""), entry("./var/jb/usr/", b'5', 0o755, "", b"")];
        let good = [&folders[..], &[entry("./var/jb/usr/su", b'0', 0o4755, "", &[7; 700]), entry("./var/jb/sh", b'2', 0o777, "/var/jb/usr/su", b"")]].concat();
        open(&pack(&good)).unwrap();
        let su = dir.join("var/jb/usr/su");
        assert_eq!((std::fs::read(&su).unwrap(), su.metadata().unwrap().permissions().mode() & 0o7777), (vec![7; 700], 0o755));
        assert_eq!(std::fs::read_link(dir.join("var/jb/sh")).unwrap(), Path::new("/var/jb/usr/su"));
        for name in ["./var/jb/../../x", "/x", "./var/db/x", "./var/jbx"] { assert!(open(&pack(&[entry(name, b'0', 0o644, "", b"x")])).is_err(), "{name}"); }
        assert!(open(&pack(&good)[..60]).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
