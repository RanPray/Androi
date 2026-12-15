//! Logger: every line goes to logcat (stderr on the desktop) and to `androi.log` in the app's data
//! folder, which Settings › Share logs sends. Each start keeps the previous run as `androi.prev.log`.
use std::io::Write;
use std::sync::Mutex;

struct Logger { file: Mutex<Option<std::fs::File>>, #[cfg(target_os = "android")] cat: android_logger::AndroidLogger }

static LOGGER: std::sync::OnceLock<Logger> = std::sync::OnceLock::new();

pub fn path() -> std::path::PathBuf { crate::data_dir().join("androi.log") }

pub fn init() {
    let dir = crate::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::rename(path(), dir.join("androi.prev.log"));
    let l = LOGGER.get_or_init(|| Logger {
        file: Mutex::new(std::fs::File::create(path()).ok()),
        #[cfg(target_os = "android")]
        cat: android_logger::AndroidLogger::new(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("Androi")),
    });
    if log::set_logger(l).is_ok() { log::set_max_level(log::LevelFilter::Info); }
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool { m.level() <= log::Level::Info }
    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) { return; }
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let line = format!("{t:.3} {} {}: {}\n", r.level(), r.target(), r.args());
        if let Ok(mut f) = self.file.lock() { if let Some(f) = f.as_mut() { let _ = f.write_all(line.as_bytes()); } }
        #[cfg(target_os = "android")]
        self.cat.log(r);
        #[cfg(not(target_os = "android"))]
        eprint!("{line}");
    }
    fn flush(&self) {}
}

/// This run's log, then the previous run's, capped so it fits a share intent.
pub fn collect() -> String {
    let cap = 200_000;
    let cur = std::fs::read_to_string(path()).unwrap_or_default();
    let prev = std::fs::read_to_string(crate::data_dir().join("androi.prev.log")).unwrap_or_default();
    let mut s = format!("Androi {} log\n\n== this run ==\n{cur}\n== previous run ==\n{prev}", env!("CARGO_PKG_VERSION"));
    if s.len() > cap {
        let mut cut = s.len() - cap;
        while !s.is_char_boundary(cut) { cut += 1; }
        s = s[cut..].to_string();
    }
    s
}
