//! Firmware preparation: turns the IPSW into folders androk can run from.
//! Restore ramdisk (a complete iOS userland, as Bergamota found) first, then the OS image and the
//! SystemOS and AppOS cryptexes.

pub mod aea;
pub mod apfs;
mod lzbitmap;
pub mod zip;

use std::fs::{self, File};
use std::io::{BufWriter, Error, ErrorKind, Read, Result, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;

fn bad(m: impl std::fmt::Display) -> Error { Error::new(ErrorKind::InvalidData, m.to_string()) }

/// Members of iOS 18.7.2 (22H124) for iPhone11,8, from its BuildManifest (Erase identity).
pub const RAMDISK: &str = "043-81325-026.dmg";
pub const OS: &str = "043-81469-025.dmg.aea";
pub const SYSTEM_OS: &str = "043-82189-026.dmg.aea";
pub const APP_OS: &str = "043-81658-026.dmg";

/// What the preparation is doing, for the progress screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step { Ramdisk, Decrypt, System, Cryptex, Apps, Done }

/// Seconds each part took on a Poco F7 (459 s in all): the bar moves at the same speed throughout.
const WEIGHT: [(Step, f32); 5] = [(Step::Ramdisk, 3.0), (Step::Decrypt, 160.0), (Step::System, 220.0), (Step::Cryptex, 62.0), (Step::Apps, 15.0)];

/// Turns each part's own progress into one fraction of the whole preparation.
struct Bar<'a> { f: &'a mut dyn FnMut(Step, f32) }
impl Bar<'_> {
    fn set(&mut self, step: Step, done: u64, total: u64) {
        let all: f32 = WEIGHT.iter().map(|w| w.1).sum();
        let before: f32 = WEIGHT.iter().take_while(|w| w.0 != step).map(|w| w.1).sum();
        let w = WEIGHT.iter().find(|w| w.0 == step).map_or(0.0, |w| w.1);
        let k = (done as f32 / total.max(1) as f32).min(1.0);
        (self.f)(step, ((before + w * k) / all).min(1.0));
    }
}

/// Streams one member out of the IPSW, checking its CRC.
pub fn unpack(f: &File, m: &zip::Member, out: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    struct At<'a> { f: &'a File, pos: u64, end: u64 }
    impl Read for At<'_> {
        fn read(&mut self, b: &mut [u8]) -> Result<usize> {
            let n = (b.len() as u64).min(self.end - self.pos) as usize;
            let n = self.f.read_at(&mut b[..n], self.pos)?;
            self.pos += n as u64;
            Ok(n)
        }
    }
    let raw = std::io::BufReader::with_capacity(1 << 20, At { f, pos: m.data, end: m.data + m.packed });
    let mut src: Box<dyn Read> = match m.method {
        0 => Box::new(raw),
        8 => Box::new(flate2::read::DeflateDecoder::new(raw)),
        n => return Err(bad(format!("IPSW: compression {n}"))),
    };
    let mut w = BufWriter::with_capacity(1 << 20, File::create(out)?);
    let mut crc = flate2::Crc::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 { break; }
        crc.update(&buf[..n]);
        w.write_all(&buf[..n])?;
        done += n as u64;
        progress(done, m.size);
    }
    w.flush()?;
    if done != m.size || crc.sum() != m.crc { return Err(bad(format!("IPSW: {} is damaged", m.name))); }
    Ok(())
}

/// Offset of the payload inside an IM4P wrapper (DER: SEQUENCE { "IM4P", type, desc, OCTET STRING }).
pub fn im4p_payload(head: &[u8]) -> Result<(u64, u64)> {
    fn tlv(b: &[u8], at: usize) -> Result<(u8, usize, usize)> {
        let t = *b.get(at).ok_or_else(|| bad("IM4P: truncated"))?;
        let l = *b.get(at + 1).ok_or_else(|| bad("IM4P: truncated"))? as usize;
        if l < 0x80 { return Ok((t, at + 2, l)); }
        let n = l & 0x7f;
        if n == 0 || n > 8 || at + 2 + n > b.len() { return Err(bad("IM4P: bad length")); }
        let len = b[at + 2..at + 2 + n].iter().fold(0usize, |a, &x| a << 8 | x as usize);
        Ok((t, at + 2 + n, len))
    }
    let (t, mut at, _) = tlv(head, 0)?;
    if t != 0x30 { return Err(bad("IM4P: not a sequence")); }
    for i in 0..4 {
        let (t, body, len) = tlv(head, at)?;
        if i == 0 && (t != 0x16 || head.get(body..body + 4) != Some(b"IM4P")) { return Err(bad("IM4P: no magic")); }
        if i == 3 {
            if t != 0x04 { return Err(bad("IM4P: no payload")); }
            return Ok((body as u64, len as u64));
        }
        at = body + len;
    }
    unreachable!()
}

/// The payload of an IM4P (LZFSE-compressed or plain), such as the DeviceTree.
pub fn im4p_decode(b: &[u8]) -> Result<Vec<u8>> {
    let (at, len) = im4p_payload(b)?;
    let p = b.get(at as usize..(at + len) as usize).ok_or_else(|| bad("IM4P: truncated"))?;
    if !p.starts_with(b"bvx") { return Ok(p.to_vec()); }
    let mut out = Vec::new();
    lzfse_rust::decode_bytes(p, &mut out).map_err(|e| bad(format!("LZFSE: {e:?}")))?;
    Ok(out)
}

/// Where androk reads the phone's DeviceTree (the IOKit registry's IODeviceTree plane).
pub const DEVICETREE: &str = "usr/standalone/androi/DeviceTree.bin";

/// Opens an APFS image: a raw image, or one wrapped in IM4P (the restore ramdisk).
pub fn open_image(path: &Path) -> Result<apfs::Reader> {
    let f = File::open(path)?;
    let size = f.metadata()?.len();
    let mut head = [0u8; 64];
    f.read_exact_at(&mut head, 0)?;
    let (base, len) = if &head[32..36] == b"NXSB" { (0, size) } else { im4p_payload(&head)? };
    let mut magic = [0u8; 4];
    f.read_exact_at(&mut magic, base)?;
    if &magic == b"bvx2" { return Err(bad("compressed IM4P payloads are not supported yet")); }
    if base + len > size { return Err(bad("image is truncated")); }
    apfs::Reader::open(apfs::Source { f, base, size: len })
}

/// Decrypts an AEA member of the IPSW to `out`. `fetch` downloads the wrapping key's URL.
pub fn decrypt(f: &File, m: &zip::Member, keys: &Path, fetch: &dyn Fn(&str) -> Result<Vec<u8>>, out: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    if m.method != 0 { return Err(bad("AEA member is compressed")); }
    let a = aea::Archive { f, base: m.data, size: m.size };
    let md = aea::metadata(&a)?;
    // The private key is cached so a second preparation needs no network.
    let cached = keys.join(format!("{}.pem", m.name));
    let pem = match fs::read(&cached) {
        Ok(p) => p,
        Err(_) => {
            let url = aea::key_url(&md).ok_or_else(|| bad("AEA: no key URL"))?;
            let p = fetch(&url)?;
            fs::create_dir_all(keys)?;
            fs::write(&cached, &p)?;
            p
        }
    };
    let sym = aea::key(&md, &pem)?;
    let mut w = BufWriter::with_capacity(4 << 20, File::create(out)?);
    aea::decrypt(&a, &sym, &mut w, progress)?;
    w.flush()
}

/// Runs the whole preparation into `dir`. Work files go to `dir/tmp` and are removed after use,
/// also when a step fails (they take gigabytes).
/// `progress(step, fraction of the whole preparation)`.
pub fn prepare(ipsw: &File, dir: &Path, fetch: &dyn Fn(&str) -> Result<Vec<u8>>, progress: &mut dyn FnMut(Step, f32)) -> Result<()> {
    let tmp = dir.join("tmp");
    let r = steps(ipsw, dir, &tmp, fetch, &mut Bar { f: &mut *progress });
    let _ = fs::remove_dir_all(&tmp);
    r?;
    fs::write(dir.join("prepared"), "22H124\n")?;
    progress(Step::Done, 1.0);
    Ok(())
}

fn steps(f: &File, dir: &Path, tmp: &Path, fetch: &dyn Fn(&str) -> Result<Vec<u8>>, bar: &mut Bar) -> Result<()> {
    let m = zip::members(f)?;
    fs::create_dir_all(tmp)?;
    let keys = dir.join("keys");
    let skip = |_: &str| false;

    let rd = tmp.join("ramdisk.im4p");
    unpack(f, zip::find(&m, RAMDISK)?, &rd, &mut |a, b| bar.set(Step::Ramdisk, a, b))?;
    replace(&dir.join("ramdisk"), |d| { open_image(&rd)?.extract(d, &skip, &mut |_, _| {})?; boot_dirs(d) })?;
    fs::remove_file(&rd)?;

    let root = dir.join("root");
    let img = tmp.join("os.dmg");
    decrypt(f, zip::find(&m, OS)?, &keys, fetch, &img, &mut |a, b| bar.set(Step::Decrypt, a, b))?;
    replace(&root, |d| {
        let mut r = open_image(&img)?;
        let total = r.files;
        r.extract(d, &skip, &mut |n, _| bar.set(Step::System, n, total))?;
        data(d)
    })?;
    fs::remove_file(&img)?;
    let dt = tmp.join("devicetree.im4p");
    unpack(f, zip::find(&m, "Firmware/all_flash/DeviceTree.n841ap.im4p")?, &dt, &mut |_, _| {})?;
    fs::create_dir_all(root.join(DEVICETREE).parent().unwrap())?;
    fs::write(root.join(DEVICETREE), im4p_decode(&fs::read(&dt)?)?)?;

    // /System/Cryptexes/OS and /App are links into the preboot volume, as on an iPhone.
    let cryptexes = root.join("private/preboot/Cryptexes");
    fs::create_dir_all(&cryptexes)?;
    let img = tmp.join("systemos.dmg");
    decrypt(f, zip::find(&m, SYSTEM_OS)?, &keys, fetch, &img, &mut |a, b| bar.set(Step::Cryptex, a, b))?;
    bar.set(Step::Apps, 0, 1);
    replace(&cryptexes.join("OS"), |d| open_image(&img)?.extract(d, &skip, &mut |_, _| {}))?;
    bar.set(Step::Apps, 2, 3);
    fs::remove_file(&img)?;
    let img = tmp.join("appos.dmg");
    unpack(f, zip::find(&m, APP_OS)?, &img, &mut |_, _| {})?;
    replace(&cryptexes.join("App"), |d| open_image(&img)?.extract(d, &skip, &mut |_, _| {}))?;
    fs::remove_file(&img)
}

/// What a restore leaves in the Data volume, so the first boot finds a set-up phone. After
/// iDroid's tools/fwprep/data.go (GPL-3.0), reduced.
pub fn data(root: &Path) -> Result<()> {
    boot_dirs(root)?;
    // The xART gigalocker the SEP makes at restore, named after the platform UUID (gethostuuid).
    fs::create_dir_all(root.join("private/xarts"))?;
    fs::write(root.join("private/xarts/6B0E3C9A-0841-4F2A-9C11-A1984A000001.gl"), [])?;
    let v = root.join("private/var");
    for d in ["tmp", "vm", "boot", "containers/Shared/SystemGroup", "containers/Data/System", "containers/Bundle/Application",
        "mobile/Library/Preferences", "mobile/Library/Caches", "mobile/Media", "root/Library/Preferences", "root/Library/Caches",
        "db/timezone", "run/lockdown", "logs/CrashReporter", "installd/Library/Caches", "keybags", "Managed Preferences/mobile"] {
        fs::create_dir_all(v.join(d))?;
    }
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(v.join("tmp"), fs::Permissions::from_mode(0o1777))?;
    fs::set_permissions(v.join("keybags"), fs::Permissions::from_mode(0o700))?;
    let lt = v.join("db/timezone/localtime");
    let _ = fs::remove_file(&lt);
    std::os::unix::fs::symlink("/usr/share/zoneinfo/UTC", lt)?;
    // usermanagerd: persona manifest version 1, no users yet (a first boot after erase install).
    let persona = v.join("keybags/persona.kb");
    if !persona.exists() {
        plist(&persona, "<key>UsePersonaManifestVersion</key><integer>1</integer><key>UsePersonaGenerationID</key><integer>1</integer><key>UserPersonaDictionary</key><dict/>")?;
    }
    // Setup Assistant has run, so SpringBoard goes to the Home Screen.
    plist(&v.join("mobile/Library/Preferences/com.apple.purplebuddy.plist"), "<key>SetupDone</key><true/><key>SetupFinishedAllSteps</key><true/>\
<key>SetupState</key><string>SetupUsingAssistant</string><key>SetupVersion</key><integer>11</integer><key>ForceNoBuddy</key><true/>\
<key>setupMigratorVersion</key><integer>13</integer><key>Language</key><string>en-US</string><key>Locale</key><string>en_US</string>")?;
    // No lock screen (Android has its own), plain clock; an 8-bit framebuffer (BGRA).
    let managed = v.join("Managed Preferences/mobile");
    plist(&managed.join("com.apple.springboard.plist"), "<key>SBDontLockEver</key><true/><key>SBDisallowGlassTime</key><true/>")?;
    plist(&managed.join(".GlobalPreferences.plist"), "<key>CAEnableDeepFramebuffer</key><false/>")
}

/// An XML property list holding one dictionary with these entries.
fn plist(path: &Path, entries: &str) -> Result<()> {
    fs::write(path, format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>{entries}</dict></plist>\n"))
}

/// Folders iOS makes at boot and the images do not ship.
fn boot_dirs(root: &Path) -> Result<()> {
    for d in ["private/tmp", "private/var/tmp", "private/var/run"] { fs::create_dir_all(root.join(d))?; }
    // The restore ramdisk has no /tmp at all.
    if fs::symlink_metadata(root.join("tmp")).is_err() { std::os::unix::fs::symlink("private/tmp", root.join("tmp"))?; }
    Ok(())
}

/// Builds `path` in a sibling folder and swaps it in, so a failed run never leaves half a tree.
fn replace(path: &Path, build: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let work = path.with_extension("part");
    let _ = fs::remove_dir_all(&work);
    build(&work)?;
    let _ = fs::remove_dir_all(path);
    fs::rename(&work, path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn im4p_header() {
        // Header of the 22H124 restore ramdisk: payload starts at 0x1B.
        let h = [0x30, 0x84, 0x0a, 0x80, 0x00, 0x15, 0x16, 0x04, b'I', b'M', b'4', b'P', 0x16, 0x04, b'r', b'd', b's', b'k',
            0x16, 0x01, b'0', 0x04, 0x84, 0x0a, 0x80, 0x00, 0x00, 0, 0];
        assert_eq!(super::im4p_payload(&h).unwrap(), (0x1B, 0x0a80_0000));
    }
}
