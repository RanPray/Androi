//! Preparing the firmware and starting iOS, each on a thread of its own; the UI reads `status()`.
//! Stage 2 boots as far as androk goes: its self-test, then `/bin/expr 6 '*' 7` from the ramdisk.

use crate::prep::{self, Step};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Idle,
    /// `frac` of the whole preparation; `left` in seconds, once it can be guessed.
    Preparing { step: Step, frac: f32, left: Option<u32> },
    Failed(String),
    Booting,
    /// androk ended: its exit code (0 when the program ran to the end).
    Ended(i32),
}

pub struct Status { pub phase: Phase, pub lines: Vec<String> }

static S: Mutex<Status> = Mutex::new(Status { phase: Phase::Idle, lines: Vec::new() });

pub fn status() -> std::sync::MutexGuard<'static, Status> { S.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn set(p: Phase) { status().phase = p; }
pub fn line(l: &str) {
    let mut s = status();
    s.lines.push(l.to_string());
    let n = s.lines.len();
    if n > 200 { s.lines.drain(..n - 200); }
}

pub fn dir() -> PathBuf { crate::data_dir().join("ios") }
pub fn prepared() -> bool { dir().join("prepared").exists() }
pub fn busy() -> bool { matches!(status().phase, Phase::Preparing { .. } | Phase::Booting) }

fn prep_log(l: &str) {
    log::info!("prep: {l}");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::data_dir().join("prep.log")) {
        let _ = writeln!(f, "{l}");
    }
}

/// Unpacks the IPSW into `dir()`. `fetch` downloads the decryption key's URL.
pub fn prepare(ipsw: std::fs::File, fetch: fn(&str) -> std::io::Result<Vec<u8>>) {
    if busy() { return; }
    set(Phase::Preparing { step: Step::Ramdisk, frac: 0.0, left: None });
    std::thread::spawn(move || {
        let t = std::time::Instant::now();
        prep_log("preparing iOS 18.7.2 (22H124)");
        let mut last = (Step::Done, 0u32);
        let r = prep::prepare(&ipsw, &dir(), &fetch, &mut |step, frac| {
            let s = t.elapsed().as_secs_f32();
            set(Phase::Preparing { step, frac, left: remaining(s, frac) });
            let pct = (frac * 100.0) as u32;
            if (step, pct / 5) != last { last = (step, pct / 5); prep_log(&format!("{step:?} {pct}% at {s:.0} s")); }
        });
        match r {
            Ok(()) => { prep_log(&format!("done in {:.0} s", t.elapsed().as_secs_f32())); set(Phase::Idle); }
            Err(e) => { prep_log(&format!("failed: {e}")); set(Phase::Failed(e.to_string())); }
        }
    });
}

/// Seconds left, from the time so far: the bar's parts are weighted by time, so it moves evenly.
/// No guess for the first 3% or 10 s.
pub fn remaining(elapsed: f32, frac: f32) -> Option<u32> {
    (frac >= 0.03 && elapsed >= 10.0 && frac < 1.0).then(|| (elapsed / frac * (1.0 - frac)) as u32)
}

/// Runs androk: the self-test, then the first iOS program. Output lines go to the boot screen.
pub fn boot(androk: PathBuf) {
    if busy() { return; }
    status().lines.clear();
    set(Phase::Booting);
    std::thread::spawn(move || {
        let log = crate::data_dir().join("androk.log");
        let _ = std::fs::remove_file(&log);
        let root = dir().join("ramdisk");
        let runs: [Vec<String>; 2] = [
            vec!["--log".into(), log.to_string_lossy().into(), "--selftest".into()],
            vec!["--root".into(), root.to_string_lossy().into(), "--log".into(), log.to_string_lossy().into(), "/bin/expr".into(), "6".into(), "*".into(), "7".into()],
        ];
        let mut code = 0;
        for args in runs {
            line(&format!("$ androk {}", args.iter().filter(|a| !a.contains('/') || a.starts_with("/bin")).cloned().collect::<Vec<_>>().join(" ")));
            code = match std::process::Command::new(&androk).args(&args).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn() {
                Ok(mut c) => {
                    let err = c.stderr.take();
                    let t = std::thread::spawn(move || if let Some(e) = err { for l in std::io::BufReader::new(e).lines().map_while(Result::ok) { line(&l); } });
                    if let Some(o) = c.stdout.take() { for l in std::io::BufReader::new(o).lines().map_while(Result::ok) { line(&l); } }
                    let _ = t.join();
                    c.wait().map(|s| s.code().unwrap_or_else(|| 128 + std::os::unix::process::ExitStatusExt::signal(&s).unwrap_or(0))).unwrap_or(-1)
                }
                Err(e) => { line(&format!("cannot start androk: {e}")); -1 }
            };
            line(&format!("exit code {code}"));
            log::info!("androk ended with {code}");
        }
        set(Phase::Ended(code));
    });
}
