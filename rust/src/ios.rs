//! Preparing the firmware and starting iOS, each on a thread of its own; the UI reads `status()`.
//! Starting iOS: androk's self-test, then launchd from the prepared root. The frames backboardd
//! presents come over the panel socket (androk/src/panel.rs) and the boot screen shows them.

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
        let root = dir().join("root");
        install_drivers(&root);
        let audio = crate::data_dir().join("audio.sock");
        let _ = std::fs::remove_file(&audio);
        std::thread::spawn({ let p = audio.clone(); move || crate::sound::play(p) });
        let panel = crate::data_dir().join("panel.sock");
        let _ = std::fs::remove_file(&panel);
        std::thread::spawn({ let p = panel.clone(); move || watch(p) });
        let runs: [Vec<String>; 2] = [
            vec!["--log".into(), log.to_string_lossy().into(), "--selftest".into()],
            vec!["--root".into(), root.to_string_lossy().into(), "--log".into(), log.to_string_lossy().into(), "/sbin/launchd".into()],
        ];
        let mut code = 0;
        for args in runs {
            line(&format!("$ androk {}", args.iter().filter(|a| !a.contains('/') || a.starts_with("/bin")).cloned().collect::<Vec<_>>().join(" ")));
            if code != 0 || !busy() { break; }
            let mut cmd = std::process::Command::new(&androk);
            std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
            code = match cmd.args(&args).env("ANDROI_PANEL", &panel).env("ANDROI_AUDIO", &audio).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn() {
                Ok(mut c) => {
                    *CHILD.lock().unwrap() = Some(c.id() as i32);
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
        *CHILD.lock().unwrap() = None;
        if busy() { set(Phase::Ended(code)); }
    });
}

include!(concat!(env!("OUT_DIR"), "/drivers.rs"));

/// Puts the iOS drivers this app carries into the root, as on a phone that has them.
fn install_drivers(root: &std::path::Path) {
    for (rel, bytes) in DRIVERS {
        let p = root.join(rel);
        if std::fs::read(&p).is_ok_and(|b| b == *bytes) { continue; }
        let ok = p.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(&p, bytes).is_ok();
        prep_log(&format!("driver {rel}: {}", if ok { "installed" } else { "not written" }));
    }
}

/// androk's process group while it runs.
static CHILD: Mutex<Option<i32>> = Mutex::new(None);

/// Ends iOS: every androk process of the boot (launchd's children are in its process group).
/// shortcut: a daemon that called setsid leaves the group and runs on; kill by the panel's peers if that bites
pub fn stop() {
    if let Some(pid) = CHILD.lock().unwrap().take() { unsafe { libc::kill(-pid, libc::SIGKILL); } }
    if busy() { set(Phase::Ended(-9)); }
    *SCREEN.lock().unwrap() = None;
}

/// The newest frame iOS presented: width, height, sequence, RGBA.
pub struct Screen { pub w: u32, pub h: u32, pub seq: u32, pub px: Vec<u8> }
static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);

/// Takes the newest frame, if one came since the last call.
pub fn take_frame() -> Option<Screen> { SCREEN.lock().unwrap().take() }

/// Reads frames from the panel socket while iOS runs, connecting again when backboardd restarts.
fn watch(path: PathBuf) {
    use std::io::Read;
    while busy() {
        let Ok(mut c) = std::os::unix::net::UnixStream::connect(&path) else { std::thread::sleep(std::time::Duration::from_millis(250)); continue };
        let mut h = [0u8; 16];
        while c.read_exact(&mut h).is_ok() {
            let v = |i: usize| u32::from_le_bytes(h[i * 4..i * 4 + 4].try_into().unwrap());
            let (w, hh, seq) = (v(1), v(2), v(3));
            if v(0) != u32::from_le_bytes(*b"IDFB") || w == 0 || hh == 0 || w > 8192 || hh > 8192 { break; }
            let mut px = vec![0u8; (w * hh * 4) as usize];
            if c.read_exact(&mut px).is_err() { break; }
            *SCREEN.lock().unwrap() = Some(Screen { w, h: hh, seq, px });
        }
    }
}
