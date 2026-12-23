//! Is there a newer Androi? Java asks GitHub (Updates.java, which also tells of one by a notification).
//! The app asks at its start and offers a newer one once a day; Settings › Check for updates always answers.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;

pub const PAGE: &str = "https://github.com/RanPray/Androi/releases/latest";

static BUSY: AtomicBool = AtomicBool::new(false);
static FOUND: Mutex<Option<String>> = Mutex::new(None);
static NEWS: Mutex<Option<String>> = Mutex::new(None);
pub fn busy() -> bool { BUSY.load(Relaxed) }
/// A newer version to offer.
pub fn take_found() -> Option<String> { FOUND.lock().unwrap().take() }
pub fn take_news() -> Option<String> { NEWS.lock().unwrap().take() }

#[cfg(target_os = "android")]
use crate::android::newer_version as newer;
/// Desktop: ANDROI_NEWER=0.2 stands for a release, for screenshots.
#[cfg(not(target_os = "android"))]
fn newer() -> Option<String> { std::env::var("ANDROI_NEWER").ok() }

pub fn check(asked: bool) {
    if BUSY.swap(true, Relaxed) { return; }
    std::thread::spawn(move || {
        let newer = newer();
        log::info!("newer version: {newer:?}");
        match newer {
            Some(v) if !v.is_empty() => if asked || !offered(&v) { *FOUND.lock().unwrap() = Some(v); },
            _ if !asked => {}
            Some(_) => *NEWS.lock().unwrap() = Some(format!("Androi {} is the newest", crate::VERSION)),
            None => *NEWS.lock().unwrap() = Some("GitHub did not answer. Is there internet?".into()),
        }
        BUSY.store(false, Relaxed);
    });
}

/// Whether this version was offered today already; from now on it was.
fn offered(v: &str) -> bool {
    let day = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400);
    let (file, now) = (crate::data_dir().join("update-offered"), format!("{v} {day}"));
    let before = std::fs::read_to_string(&file).is_ok_and(|s| s == now);
    let _ = std::fs::write(file, now);
    before
}
