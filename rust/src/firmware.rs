//! The iOS firmwares Androi runs, straight from Apple's servers. The user downloads one in the app, or imports an
//! .ipsw already on the phone. Each has its own folder; one of them is the current one (its card, "Start iOS").

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

pub struct Firmware {
    pub device: &'static str,
    pub identifier: &'static str,
    pub version: &'static str,
    pub build: &'static str,
    pub url: &'static str,
    pub size: u64,
    /// Members of the IPSW, from its BuildManifest (Erase identity); the restore ramdisk only where androk's self-test uses it.
    pub ramdisk: Option<&'static str>,
    pub os: &'static str,
    pub system_os: &'static str,
    pub app_os: &'static str,
    pub device_tree: &'static str,
    /// The iPhone has a Dynamic Island.
    pub island: bool,
    /// Its folder in the app's data; the first one's is from when there was one iOS only.
    folder: &'static str,
    /// Of its state and its file's address there.
    suffix: &'static str,
}

pub static ALL: [Firmware; 4] = [
    Firmware {
        device: "iPhone XR", identifier: "iPhone11,8", version: "18.7.2", build: "22H124", size: 8_683_872_901,
        url: "https://updates.cdn-apple.com/2025FallFCS/fullrestores/089-20598/F931AA9E-D08B-48D9-BA00-E52F26A230D2/iPhone11,8_18.7.2_22H124_Restore.ipsw",
        ramdisk: Some("043-81325-026.dmg"), os: "043-81469-025.dmg.aea", system_os: "043-82189-026.dmg.aea", app_os: "043-81658-026.dmg",
        device_tree: "Firmware/all_flash/DeviceTree.n841ap.im4p", island: false, folder: "ios", suffix: "",
    },
    Firmware {
        device: "iPhone 18 Pro", identifier: "iPhone19,2", version: "27.3", build: "24C69", size: 14_086_689_919,
        url: "https://updates.cdn-apple.com/2026FallFCS/4c230496-5bab-4de7-ba87-8c403bec5394/iPhone19,2,iPhone19,3,iPhone19,7_27.3_24C69_Restore.ipsw",
        ramdisk: None, os: "141-81742-101.dmg.aea", system_os: "141-80755-108.dmg.aea", app_os: "141-82350-110.dmg",
        device_tree: "Firmware/all_flash/DeviceTree.v63ap.im4p", island: true, folder: "ios-24C69", suffix: "-24C69",
    },
    Firmware {
        device: "iPad (7th generation)", identifier: "iPad7,11", version: "18.7.13", build: "22H401", size: 7_891_304_867,
        url: "https://updates.cdn-apple.com/2026WinterFCS/34ac9be4-8e8a-450f-800f-2a4d51a2deb4/iPad_10.2_18.7.13_22H401_Restore.ipsw",
        ramdisk: None, os: "094-32804-048.dmg.aea", system_os: "094-33089-048.dmg.aea", app_os: "094-32850-048.dmg",
        device_tree: "Firmware/all_flash/DeviceTree.j171ap.im4p", island: false, folder: "ios-22H401", suffix: "-22H401",
    },
    Firmware {
        device: "iPhone Duo", identifier: "iPhone19,4", version: "27.3", build: "24C69", size: 14_397_793_469,
        url: "https://updates.cdn-apple.com/2026FallFCS/93115af1-9373-4350-9831-bb3913739d1a/iPhone19,4_27.3_24C69_Restore.ipsw",
        ramdisk: None, os: "141-81758-100.dmg.aea", system_os: "141-80832-108.dmg.aea", app_os: "141-82350-110.dmg",
        device_tree: "Firmware/all_flash/DeviceTree.v68ap.im4p", island: false, folder: "ios-24C69-iphone19,4", suffix: "-24C69-iphone19,4",
    },
];

pub const SPOILT: &str = "root/private/preboot/Cryptexes/OS/System/Library/Caches/com.apple.dyld/.androk-prepared-nopac";

impl Firmware {
    pub fn dir(&self) -> PathBuf { crate::data_dir().join(self.folder) }
    /// An iOS that was started on a CPU without pointer authentication before 0.2 is spoilt (SPOILT in androk's cache.rs).
    /// So is one whose first start was ended by 0.3 or older.
    pub fn prepared(&self) -> bool { self.dir().join("prepared").exists() && !self.dir().join(SPOILT).exists() }
    /// Where its .ipsw is, as Android's file picker gave it.
    pub fn uri(&self) -> PathBuf { crate::data_dir().join(format!("firmware{}.uri", self.suffix)) }
    fn state(&self) -> PathBuf { crate::data_dir().join(format!("firmware{}", self.suffix)) }
    pub fn ipad(&self) -> bool { self.identifier.starts_with("iPad") }
    pub fn duo(&self) -> bool { self.identifier == "iPhone19,4" }
    pub fn key(&self) -> &'static str { if self.duo() { self.identifier } else { self.build } }
    pub fn ios18(&self) -> bool { self.version.starts_with("18.") }
    pub fn name(&self) -> String {
        if self.duo() { return format!("iOS {} · {}", self.version, self.device); }
        format!("{} {}", if self.ipad() { "iPadOS" } else { "iOS" }, self.version)
    }
}

/// The firmware chosen last, as its place in ALL; usize::MAX: not read yet.
static CURRENT: AtomicUsize = AtomicUsize::new(usize::MAX);
fn choice() -> PathBuf { crate::data_dir().join("firmware-current") }

pub fn current() -> &'static Firmware {
    if CURRENT.load(Relaxed) == usize::MAX {
        let build = std::fs::read_to_string(choice()).unwrap_or_default();
        CURRENT.store(ALL.iter().position(|f| f.key() == build.trim()).unwrap_or(0), Relaxed);
    }
    &ALL[CURRENT.load(Relaxed)]
}

pub fn choose(f: &'static Firmware) {
    CURRENT.store(ALL.iter().position(|x| x.key() == f.key()).unwrap_or(0), Relaxed);
    let _ = std::fs::write(choice(), f.key());
}

/// The firmwares there is something of on this phone: a file, or a prepared iOS.
pub fn present() -> Vec<&'static Firmware> { ALL.iter().filter(|f| f.prepared() || State::load(f) != State::None).collect() }

/// The others whose iOS is not on this phone yet, as places in ALL: the start page offers each under the current one.
pub fn others() -> Vec<usize> { (0..ALL.len()).filter(|&i| ALL[i].key() != current().key() && !ALL[i].prepared()).collect() }

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    None,
    /// Bytes done; `paused` after Stop (Play goes on from there), `waiting` while the network is gone.
    Downloading { done: u64, paused: bool, waiting: bool },
    Failed,
    Downloaded,
    /// An .ipsw picked from the phone's storage; `ok` when it is one of ALL.
    Imported { name: String, size: u64, ok: bool },
}

impl State {
    pub fn ready(&self) -> bool { matches!(self, State::Downloaded | State::Imported { ok: true, .. }) }

    pub fn load(f: &Firmware) -> State {
        let s = std::fs::read_to_string(f.state()).unwrap_or_default();
        let mut it = s.trim().splitn(3, '\t');
        match it.next() {
            Some("downloading") => State::Downloading { done: 0, paused: false, waiting: true },
            Some("downloaded") => State::Downloaded,
            Some("imported") => {
                let size: u64 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                let name = it.next().unwrap_or("").to_string();
                State::Imported { ok: matching(&name, size).is_some_and(|m| m.key() == f.key()), name, size }
            }
            _ => State::None,
        }
    }

    pub fn save(&self, f: &Firmware) {
        let s = match self {
            State::Downloading { .. } => "downloading".to_string(),
            State::Downloaded => "downloaded".to_string(),
            State::Imported { name, size, .. } => format!("imported\t{size}\t{name}"),
            State::None | State::Failed => String::new(),
        };
        let _ = std::fs::write(f.state(), s);
    }
}

/// The firmware an imported file is, by its exact size; a renamed file still matches.
/// Where two firmwares ever share a size, the name's device and version separate them.
/// shortcut: file size only; unpacking checks each member's own sums.
pub fn matching(name: &str, size: u64) -> Option<&'static Firmware> {
    let mut same_size = ALL.iter().filter(|f| f.size == size);
    let only = same_size.next()?;
    if same_size.next().is_none() { return Some(only); }
    ALL.iter().find(|f| f.size == size && name.contains(f.identifier) && name.contains(&format!("_{}_{}", f.version, f.build)))
}

pub fn gb(bytes: u64) -> String { format!("{:.2} GB", bytes as f64 / 1e9) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_match() {
        for f in &ALL {
            let name = f.url.rsplit('/').next().unwrap();
            assert_eq!(matching(name, f.size).map(Firmware::key), Some(f.key()));
            assert!(matching(name, f.size - 1).is_none());
        }
        // A renamed file of the right size is still that firmware (phone reports such names).
        assert_eq!(matching("iPhone118_18.7.2_22H124_Restore.ipsw", ALL[0].size).map(|m| m.build), Some(ALL[0].build));
        assert_eq!(matching("restore.ipsw", ALL[1].size).map(|m| m.build), Some(ALL[1].build));
        assert!(matching("restore.ipsw", ALL[0].size + ALL[1].size).is_none());
        assert!(matching("iPhone11,8_18.7.2_22H124_Restore.ipsw", ALL[0].size - 1).is_none());
        assert_eq!(gb(ALL[0].size), "8.68 GB");
    }
}
