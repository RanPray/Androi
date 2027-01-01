//! Preparing the firmware and starting iOS, each on a thread of its own; the UI reads `status()`.
//! Starting iOS: androk's self-test, then launchd from the prepared root. The frames backboardd
//! presents come over the panel socket (androk/src/panel.rs) and the boot screen shows them.

use crate::firmware;
use crate::prep::{self, Step};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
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

/// Whether the Exynos 990 note was already shown this run.
static OFF_M5: AtomicBool = AtomicBool::new(false);

static S: Mutex<Status> = Mutex::new(Status { phase: Phase::Idle, lines: Vec::new() });

pub fn status() -> std::sync::MutexGuard<'static, Status> { S.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn set(p: Phase) { status().phase = p; }
pub fn line(l: &str) {
    let mut s = status();
    s.lines.push(l.to_string());
    let n = s.lines.len();
    if n > 200 { s.lines.drain(..n - 200); }
}

/// The current firmware's folder; it stays the same one while iOS runs or is prepared (ui.rs).
pub fn dir() -> PathBuf { firmware::current().dir() }
pub fn root() -> PathBuf { dir().join("root") }
pub fn prepared() -> bool { firmware::current().prepared() }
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
    let fw = firmware::current();
    std::thread::spawn(move || {
        let t = std::time::Instant::now();
        prep_log(&format!("preparing {} ({}) for {}", fw.name(), fw.build, fw.device));
        #[cfg(target_os = "android")]
        if !crate::android::preparing(true) { prep_log("no notification: Android may stop this behind other apps"); }
        let mut last = (Step::Done, 0u32);
        let r = prep::prepare(fw, &ipsw, &fw.dir(), &fetch, &mut |step, frac| {
            let s = t.elapsed().as_secs_f32();
            set(Phase::Preparing { step, frac, left: remaining(s, frac) });
            let pct = (frac * 100.0) as u32;
            if (step, pct / 5) != last { last = (step, pct / 5); prep_log(&format!("{step:?} {pct}% at {s:.0} s")); }
        });
        #[cfg(target_os = "android")]
        crate::android::preparing(false);
        match r {
            Ok(()) => { prep_log(&format!("done in {:.0} s", t.elapsed().as_secs_f32())); set(Phase::Idle); }
            Err(e) => { prep_log(&format!("failed: {e}")); set(Phase::Failed(e.to_string())); }
        }
    });
}

const GONE: &str = "root.gone";
/// Deletes the prepared iOS of `dir` with what is in it; the .ipsw stays. It is out of the way at once, its files go behind it.
pub fn remove(dir: &std::path::Path) -> std::io::Result<()> {
    sweep(dir)?;
    std::fs::rename(dir.join("root"), dir.join(GONE))?;
    std::fs::remove_file(dir.join("prepared"))?;
    let dir = dir.to_owned();
    std::thread::spawn(move || { let r = sweep(&dir); prep_log(&format!("iOS removed: {r:?}")); });
    Ok(())
}
/// What is left of a removed iOS, also when Androi was ended in the middle.
fn sweep(dir: &std::path::Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir.join(GONE)) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e), _ => Ok(()) }
}
pub fn sweep_all() { std::thread::spawn(|| for f in &firmware::ALL { if let Err(e) = sweep(&f.dir()) { log::warn!("{}: {e}", f.name()); } }); }

/// What every boot needs in the root first (CI's UI test runs it too, ci.rs). The result is the
/// timezone link's: tzinit exits 17 on later boots (launchd then reboots), so its links go back as
/// prep made them, in both places: on some phones /var is a real folder, not iOS's link to private/var.
pub fn ready(root: &std::path::Path) -> Result<(), String> {
    install_drivers(root);
    if build(root) == "22H401" {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(root.join(LSREBUILD.0), std::fs::Permissions::from_mode(0o755)) {
            prep_log(&format!("iPadOS app installer: {e}"));
        }
    }
    crate::sileo::launchctl(root);
    disable_daemons(root);
    if let Err(e) = prune_launchd(root) { prep_log(&format!("launchd jobs: not pruned ({e})")); }
    first_boot_done(root);
    if let Some((lang, country)) = crate::i18n::for_ios() {
        if let Err(e) = crate::i18n::set_ios(root, lang, &country) { line(&format!("the language was not set: {e}")); }
    }
    network_service(root);
    if screen_changed(root, &screen(), QUALITY[quality()].1).is_err() { prep_log("screen: not written"); }
    if matches!(build(root).as_ref(), "22H124" | "24C69") && plain_speaker(root).is_err() { prep_log("speaker tuning: not written"); }
    if looks(root, LOOKS.map(|l| setting(l.0, false))).is_err() { prep_log("looks: not written"); }
    if let Err(e) = crate::camera::configure(root, &crate::camera::lenses()) { prep_log(&format!("camera profile: not written ({e})")); }
    stage_system_apps(root);
    if let Err(e) = crate::ipa::store(root, &version(root)) { prep_log(&format!("Androi Store: not installed ({e})")); }
    reset_timezone(root)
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
        while ENDING.load(Relaxed) != 0 { std::thread::sleep(std::time::Duration::from_millis(20)); }
        end_all(&["androk", "libandrok.so", "libgpuhost.so"]);
        let log = crate::data_dir().join("androk.log");
        // A run that froze is over when its logs are shared: the next start keeps them.
        for name in ["androk", "gpu-host"] {
            let _ = std::fs::rename(crate::data_dir().join(format!("{name}.log")), crate::data_dir().join(format!("{name}.prev.log")));
        }
        let root = dir().join("root");
        match ready(&root) {
            Ok(()) => line(&format!("timezone: {}", zone(&root))),
            Err(e) => line(&format!("timezone: its link could not be put back ({e})")),
        }
        crate::gallery::settle(&root);
        let audio = crate::data_dir().join("audio.sock");
        let _ = std::fs::remove_file(&audio);
        std::thread::spawn({ let p = audio.clone(); let undo = match build(&root).as_ref() { "22H124" => Some(crate::sound::undone as fn(f32) -> f32), "24C69" => Some(crate::sound::undone_27 as _), _ => None }; move || crate::sound::play(p, undo) });
        let haptic = crate::data_dir().join("haptic.sock");
        let _ = std::fs::remove_file(&haptic);
        std::thread::spawn({ let p = haptic.clone(); move || crate::haptics::play(p) });
        let mic = crate::data_dir().join("mic");
        crate::sound::listen(&mic);
        let panel = crate::data_dir().join("panel.sock");
        let _ = std::fs::remove_file(&panel);
        std::thread::spawn({ let p = panel.clone(); move || watch(p) });
        // Also the way to the video decoders, which apps need with the cameras off too.
        let camera = crate::data_dir().join("camera.sock");
        crate::camera::serve(&camera);
        let lenses = if setting("lenses", crate::camera::by_default()) { "1" } else { "0" };
        line(&format!("cameras for iOS: {}", if lenses == "1" { "on" } else { "off" }));
        #[cfg(target_os = "android")]
        { std::thread::spawn(phone_link); std::thread::spawn(meter); std::thread::spawn(crate::motion::run); std::thread::spawn(crate::root::keep); }
        #[cfg(target_os = "android")]
        let (battery, network) = (crate::android::battery().unwrap_or_default(), crate::android::network().unwrap_or_default());
        #[cfg(not(target_os = "android"))]
        let (battery, network) = ("", "");
        // Without iDroid's Metal driver in the root, the GPU host has no one to serve.
        let cpu = cpu_chosen();
        if cpu { line("renderer: CPU, chosen in Settings"); }
        let gpu = if root.join("System/Library/Extensions/reims-graphics.bundle").exists() {
                let _ = std::fs::remove_dir_all(crate::data_dir().join("refused-air"));
                start_gpu(&androk)
            }
            else { line("no Metal driver for iOS in this build"); None };
        if gpu.is_none() && !cpu {
            // No accelerator then: CoreAnimation falls back to its CPU renderer (SWContext), as on Bergamota.
            line("GPU not used: iOS draws on the CPU");
            CPU_NOTICE.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if gpu.is_some() { let androk = androk.clone(); std::thread::spawn(move || keep_gpu(&androk)); }
        let poor = gpu.is_some() && !cpu && (DRIVER.lock().unwrap().starts_with("PanVK") || GPU_NAME.get().is_some_and(|n| n.contains("Mali")));
        if poor && icons(&root).is_err() { line("icons: not drawn anew"); }
        let screen = screen();
        let hz = rate();
        line(&format!("display: {screen} at {hz} Hz"));
        let runs: [Vec<String>; 2] = [
            vec!["--log".into(), log.to_string_lossy().into(), "--selftest".into()],
            vec!["--root".into(), root.to_string_lossy().into(), "--log".into(), log.to_string_lossy().into(), "/sbin/launchd".into()],
        ];
        let (mut code, mut mine) = (0, None);
        for args in runs {
            line(&format!("$ androk {}", args.iter().filter(|a| !a.contains('/') || a.starts_with("/bin")).cloned().collect::<Vec<_>>().join(" ")));
            if code != 0 || !busy() { break; }
            let mut cmd = std::process::Command::new(&androk);
            std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
            // Exynos 990's Mongoose-M5 cores fault and panic the stock kernel on iOS guests: keep
            // androk (and everything it spawns) on cores 0-5 (iDroid Pin.java, tiann/iDroid#1961).
            if crate::device::mongoose_m5() {
                if !OFF_M5.swap(true, Relaxed) { line("CPU: keeping iOS off the Mongoose-M5 cores (Exynos 990)"); }
                unsafe {
                    use std::os::unix::process::CommandExt;
                    cmd.pre_exec(|| {
                        let mut set: libc::cpu_set_t = std::mem::zeroed();
                        for c in 0..6 { libc::CPU_SET(c, &mut set); }
                        libc::sched_setaffinity(0, std::mem::size_of_val(&set), &set);
                        Ok(())
                    });
                }
            }
            code = match cmd.args(&args).env("ANDROK_TRACE_FOR", "").env("ANDROK_OSLOG_FOR", "").env("ANDROI_HZ", hz.to_string()).env("ANDROI_SMOOTH", smooth().to_string()).env("ANDROI_PANEL", &panel).env("ANDROI_AUDIO", &audio).env("ANDROI_HAPTIC", &haptic).env("ANDROI_BATTERY", &battery).env("ANDROI_GPU", gpu.as_deref().unwrap_or(""))
                .env("ANDROI_SYSTEM_ENV", [if gpu.is_some() { GPU_ENV } else { "" }, if is_ios27(&root) { ENV_27 } else { "" }].join(";"))
                .env("ANDROI_GPU_ONLY", if cpu && gpu.is_some() { GPU_ONLY } else { "" }).env("ANDROI_CPU_ICONS", if poor { "1" } else { "" }).env("ANDROI_NET", &network).env("ANDROI_SCREEN", &screen).env("ANDROI_CAMERA", &camera).env("ANDROI_LENSES", lenses).env("ANDROI_MIC", &mic).env("ANDROI_TWEAKS", if setting("tweaks", false) { "1" } else { "" }).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn() {
                Ok(mut c) => {
                    mine = Some(c.id() as i32);
                    BEFORE.store(FRAMES.load(Relaxed), Relaxed);
                    *CHILD.lock().unwrap() = mine;
                    if args.iter().any(|a| a == "/sbin/launchd") { let root = root.clone(); std::thread::spawn(move || crate::ipa::serve(&root, &version(&root), running)); }
                    let err = c.stderr.take();
                    let t = std::thread::spawn(move || if let Some(e) = err { for l in std::io::BufReader::new(e).lines().map_while(Result::ok) { line(&l); } });
                    if let Some(o) = c.stdout.take() { for l in std::io::BufReader::new(o).lines().map_while(Result::ok) { line(&l); } }
                    let _ = t.join();
                    c.wait().map(|s| s.code().unwrap_or_else(|| 128 + std::os::unix::process::ExitStatusExt::signal(&s).unwrap_or(0))).unwrap_or(-1)
                }
                Err(e) => { line(&format!("cannot start androk: {e}")); -1 }
            };
            line(&format!("exit code {code}"));
            // launchd exits 0 after asking for a reboot too: name the task that stopped the boot.
            if let Some(why) = stop_reason(&log) { line(&format!("stopped: {why}")); }
            // The selftest's /bin/hello exits 7 on purpose: that is a pass.
            if args.iter().any(|a| a == "--selftest") && code == 7 { code = 0; }
            log::info!("androk ended with {code}");
        }
        // Another child, or none: stop() was here, and the next start may be under way.
        if !(|c: &mut Option<i32>| { let own = *c == mine; if own { *c = None; } own })(&mut CHILD.lock().unwrap()) { return; }
        end_all(&IOS);
        stop_gpu();
        if busy() { set(Phase::Ended(code)); }
        #[cfg(target_os = "android")]
        crate::ios_window::close(true);
    });
}

/// Why androk's run ended early, from the last line of its log that says so (`androk.log`):
/// launchd's "boot task failure" (a boot task exited or crashed) or androk's "guest crashed".
/// None when the log has no such line (a boot that ran to its end, or the selftest).
fn stop_reason(log: &std::path::Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(log).ok()?;
    let size = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(size.saturating_sub(64 << 10))).ok()?;
    let mut tail = Vec::new();
    f.read_to_end(&mut tail).ok()?;
    let tail = String::from_utf8_lossy(&tail);
    let l = tail.lines().rev().find(|l| l.contains("boot task failure") || l.contains("guest crashed"))?;
    Some(l.split_once("] ").map_or(l, |(_, rest)| rest).to_string())
}

include!(concat!(env!("OUT_DIR"), "/drivers.rs"));

/// Puts the network service that androk tells configd of (its config.rs) first in iOS's list, as its Wi-Fi.
/// wifid writes that list on the first boot with a service of its own, whose DHCP nobody answers.
fn network_service(root: &std::path::Path) -> Option<()> {
    use plist::{Dictionary, Value};
    const ID: &str = "416E6472-6F69-4E65-7477-6F726B303031";
    fn dict<'a>(d: &'a mut Dictionary, k: &str) -> &'a mut Dictionary {
        if d.get(k).and_then(Value::as_dictionary).is_none() { d.insert(k.into(), Value::Dictionary(Dictionary::new())); }
        d.get_mut(k).unwrap().as_dictionary_mut().unwrap()
    }
    let p = root.join("private/var/preferences/SystemConfiguration/preferences.plist");
    let mut d = Value::from_file(&p).ok()?.into_dictionary()?;
    let was = d.clone();
    let set = d.get("CurrentSet")?.as_string()?.strip_prefix("/Sets/")?.to_owned();
    let service = dict(dict(&mut d, "NetworkServices"), ID);
    service.insert("UserDefinedName".into(), Value::String("Wi-Fi".into()));
    for (k, v) in [("DeviceName", "en0"), ("Hardware", "AirPort"), ("Type", "Ethernet"), ("UserDefinedName", "Wi-Fi")] {
        dict(service, "Interface").insert(k.into(), Value::String(v.into()));
    }
    let network = dict(dict(dict(&mut d, "Sets"), &set), "Network");
    dict(dict(network, "Service"), ID).insert("__LINK__".into(), Value::String(format!("/NetworkServices/{ID}")));
    let v4 = dict(dict(network, "Global"), "IPv4");
    let mut order = v4.get("ServiceOrder").and_then(Value::as_array).cloned().unwrap_or_default();
    order.retain(|s| s.as_string() != Some(ID));
    order.insert(0, Value::String(ID.into()));
    v4.insert("ServiceOrder".into(), Value::Array(order));
    if d != was { Value::Dictionary(d).to_file_binary(&p).ok()?; }
    Some(())
}

/// What androk's key store checks iOS's passcode with (androk/src/passcode.rs): there while iOS has one.
fn passcode() -> std::path::PathBuf { dir().join("root/private/var/keybags/androi.passcode") }
pub fn has_passcode() -> bool { passcode().exists() }
/// A forgotten one: the key store reads its file at each start of iOS.
pub fn remove_passcode() -> bool { std::fs::remove_file(passcode()).is_ok() }

/// Puts the iOS drivers this app carries into the root, as on a phone that has them.
/// Turns off the daemons of hardware this phone does not have (iDroid's list): launchd would
/// otherwise respawn them every 10 s, holding their services and costing RAM and boot time.
/// shortcut: labels the system disabled itself are replaced; merge them if one matters.
/// The build number of the iOS in `root`.
fn build(root: &std::path::Path) -> String { system(root, "ProductBuildVersion").unwrap_or_else(|| "22H124".into()) }
fn is_ios27(root: &std::path::Path) -> bool { build(root) == "24C69" }
pub fn version(root: &std::path::Path) -> String { system(root, "ProductVersion").unwrap_or_else(|| "18.7.2".into()) }
fn system(root: &std::path::Path, key: &str) -> Option<String> {
    let v = plist::Value::from_file(root.join("System/Library/CoreServices/SystemVersion.plist")).ok()?;
    Some(v.as_dictionary()?.get(key)?.as_string()?.to_owned())
}

/// What a phone looks like after its first-boot setup (after iDroid's fwprep data.go, GPL-3.0):
/// the Setup Assistant has run, so SpringBoard goes to the Home Screen, and this build counts as
/// migrated, so DataMigrator does not run and SpringBoard does not wait for it at the Apple logo.
fn first_boot_done(root: &std::path::Path) {
    let prefs = root.join("private/var/mobile/Library/Preferences");
    let plist = |body: &str| format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>{body}</dict></plist>\n");
    let mut ok = std::fs::create_dir_all(&prefs).is_ok();
    // Written every time: the migrators rewrite this file.
    ok &= std::fs::write(prefs.join("com.apple.purplebuddy.plist"), plist("<key>SetupDone</key><true/><key>SetupFinishedAllSteps</key><true/>\
        <key>SetupState</key><string>SetupUsingAssistant</string><key>SetupVersion</key><integer>11</integer><key>ForceNoBuddy</key><true/>\
        <key>SetupLastExit</key><date>2026-12-01T00:00:00Z</date><key>setupMigratorVersion</key><integer>13</integer>\
        <key>HSA2UpgradeMiniBuddy3Ran</key><true/><key>PaymentMiniBuddy4Ran</key><true/><key>Language</key><string>en-US</string><key>Locale</key><string>en_US</string>")).is_ok();
    // As a configuration profile leaves them: an 8-bit framebuffer, which the CPU renderer and the
    // app's screen read (the firmware's deep one keeps alpha in a plane of its own). After iDroid.
    // And a Lock Screen that stays lit for 30 s: iOS's 10 s can end before a first start has drawn its wallpaper.
    let managed = root.join("private/var/Managed Preferences/mobile");
    ok &= std::fs::create_dir_all(&managed).is_ok();
    // An iPhone's display itself blackens the island while it is empty: for "always" iOS draws it.
    let island = if screen().ends_with("island") && island() != 1 { "<key>SBAlwaysRenderSystemApertureFillOnGPU</key><true/>" } else { "" };
    ok &= std::fs::write(managed.join("com.apple.springboard.plist"), plist(&format!("<key>SBMinimumLockscreenIdleTime</key><real>30</real>{island}"))).is_ok();
    ok &= std::fs::write(managed.join(".GlobalPreferences.plist"), plist("<key>CAEnableDeepFramebuffer</key><false/>")).is_ok();
    // iOS keeps its list of cameras and microphones here while the camera's firmware stays loaded. That is always so with
    // androcam: the list of an older Androi, without a microphone, stayed for good.
    let _ = std::fs::remove_file(prefs.join("com.apple.cameracapture.volatile.plist"));
    // Always: a boot that stopped half way may have left DataMigrator's own record.
    let migration = prefs.join("com.apple.migration.plist");
    {
        let b = format!("<string>{}</string>", build(root));
        ok &= std::fs::write(&migration, plist(&format!("<key>DMLastMigrationResults</key><dict><key>buildVersion</key>{b}<key>success</key><true/></dict>\
            <key>DMUserDataDisposition</key><dict><key>EraseIsRapidReturnToService</key><false/><key>SyntheticDidUpgrade</key><false/><key>buildVersion</key>{b}</dict>\
            <key>LastSystemVersion</key>{b}"))).is_ok();
    }
    // Siri's daemons fill this key in once they know the offline dictation languages. While it is
    // missing, the keyboard's microphone button hears "changed" for each time it asks, asks again,
    // and the app's main thread never gets to a key press.
    let siri = prefs.join("com.apple.assistant.support.plist");
    let mut d = plist::Value::from_file(&siri).ok().and_then(plist::Value::into_dictionary).unwrap_or_default();
    if !d.contains_key("Offline Dictation Status") {
        d.insert("Offline Dictation Status".into(), plist::Value::Dictionary(Default::default()));
        ok &= plist::Value::Dictionary(d).to_file_binary(&siri).is_ok();
    }
    // The screen recorder writes HEVC, which nothing here encodes ("Cannot Encode"), unless this switch is off: then H.264.
    // After iDroid's fwprep data.go.
    let flags = root.join("private/var/preferences/FeatureFlags/Domain");
    let replay = flags.join("ReplayKit.plist");
    let mut d = plist::Value::from_file(&replay).ok().and_then(plist::Value::into_dictionary).unwrap_or_default();
    if !d.contains_key("recordingHEVC") {
        d.insert("recordingHEVC".into(), plist::Value::Dictionary([("Enabled".to_string(), plist::Value::Boolean(false))].into_iter().collect()));
        ok &= std::fs::create_dir_all(&flags).is_ok() && plist::Value::Dictionary(d).to_file_xml(&replay).is_ok();
    }
    ok &= crate::camera::first_settings(&prefs);
    if !ok { prep_log("first boot settings: not written"); }
}

/// Removable system apps (Notes, Safari, Messages, ...) wait in staged_system_apps for
/// SystemAppMigrator, which Androi skips; each goes into a bundle container the way it installs
/// them, so LaunchServices registers them. After iDroid's fwprep data.go (GPL-3.0). Wallpaper
/// proxy apps are put aside, as there: PosterBoard would wake them all at boot.
fn stage_system_apps(root: &std::path::Path) {
    const PRUNED: [&str; 7] = ["AegirProxyApp.app", "EmojiPoster.app", "GradientPoster.app", "KaleidoscopePosterApp.app", "PridePosterApp.app",
        "UnityPosterApp.app", "WeatherPosterApp.app"];
    let staged = root.join("private/var/staged_system_apps");
    let bundles = root.join("private/var/containers/Bundle/Application");
    let Ok(rd) = std::fs::read_dir(&staged) else { return };
    let (mut moved, mut failed) = (0, 0);
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".app") { continue; }
        let src = e.path();
        if PRUNED.contains(&name.as_str()) {
            let _ = std::fs::create_dir_all(staged.join(".pruned"));
            if std::fs::rename(&src, staged.join(".pruned").join(&name)).is_err() { failed += 1; }
            continue;
        }
        let id = plist::Value::from_file(src.join("Info.plist")).ok()
            .and_then(|v| v.as_dictionary()?.get("CFBundleIdentifier")?.as_string().map(str::to_owned));
        let Some(id) = id else { failed += 1; continue };
        // The same container at every boot: its UUID comes from the bundle identifier.
        use sha2::Digest;
        let h = sha2::Sha256::digest(id.as_bytes());
        let hex: String = h[..16].iter().map(|b| format!("{b:02X}")).collect();
        let uuid = format!("{}-{}-4{}-{}-{}", &hex[..8], &hex[8..12], &hex[13..16], &hex[16..20], &hex[20..32]);
        let dir = bundles.join(&uuid);
        let meta = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\
            <key>MCMMetadataActiveDPClass</key><integer>-1</integer><key>MCMMetadataContentClass</key><integer>1</integer>\
            <key>MCMMetadataCreator</key><string>com.apple.mobile.installd</string><key>MCMMetadataIdentifier</key><string>{id}</string>\
            <key>MCMMetadataInfo</key><dict><key>com.apple.MobileInstallation.ContentProtectionClass</key><integer>-1</integer></dict>\
            <key>MCMMetadataOwnership</key><dict><key>gid</key><integer>33</integer><key>mode</key><string>u+rwx,g+rx,o+rx</string><key>uid</key><integer>33</integer><key>version</key><integer>1</integer></dict>\
            <key>MCMMetadataSchemaVersion</key><integer>1</integer><key>MCMMetadataUUID</key><string>{uuid}</string><key>MCMMetadataVersion</key><integer>11</integer></dict></plist>\n");
        let ok = std::fs::create_dir_all(&dir).is_ok() && std::fs::write(dir.join(".com.apple.mobile_container_manager.metadata.plist"), meta).is_ok()
            && { let _ = std::fs::remove_dir_all(dir.join(&name)); std::fs::rename(&src, dir.join(&name)).is_ok() };
        if ok { moved += 1 } else { failed += 1 }
    }
    // guest/lsrebuild.c: new apps, so LaunchServices scans again.
    if moved > 0 { let _ = std::fs::remove_file(root.join("private/var/db/.androi-apps-registered")); }
    if moved + failed > 0 { prep_log(&format!("staged system apps: {moved} installed, {failed} not")); }
}

fn disable_daemons(root: &std::path::Path) {
    let labels: String = include_str!("disabled-daemons.txt").lines().filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| format!("<key>{l}</key><true/>")).collect();
    let dir = root.join("private/var/db/com.apple.xpc.launchd");
    let ok = std::fs::create_dir_all(&dir).is_ok() && std::fs::write(dir.join("disabled.plist"), format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>{labels}</dict></plist>\n")).is_ok();
    if !ok { prep_log("disabled daemons: not written"); }
}

fn labels(list: &'static str) -> std::collections::HashSet<&'static str> {
    list.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).collect()
}

/// Rewrites launchd's job cache so that a boot starts the core daemons only: the disabled jobs go,
/// and the rest lose what starts them early (about 300 of 628 jobs), keeping their Mach services,
/// so they start on demand. After iDroid's fwprep pruneLaunchdCache (GPL-3.0). Made from the
/// firmware's file, which stays as launchd.plist.orig, again whenever a list changed; bump the number in `pruned` when a rule did.
fn prune_launchd(root: &std::path::Path) -> Result<(), String> {
    let ios18 = !is_ios27(root);
    let ipad = build(root) == "22H401";
    let lists = [include_str!("disabled-daemons.txt"), include_str!("kept-daemons.txt"), &OFF_27.concat()].concat();
    // FNV-1a
    let sum = lists.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    // Settings' "Without widgets": chronod starts every widget's program, again and again in iOS 27.
    let bare = setting("no_widgets", false);
    let pruned = format!("{} {sum:016x}{}", if ipad { "ipad-1" } else if ios18 { "8" } else { "27-7" }, if bare { " bare" } else { "" });
    let dir = root.join("System/Library/xpc");
    let (cache, orig, stamp) = (dir.join("launchd.plist"), dir.join("launchd.plist.orig"), dir.join(".launchd.pruned"));
    if std::fs::read_to_string(&stamp).is_ok_and(|s| s == pruned) { return Ok(()); }
    let e = |e: std::io::Error| e.to_string();
    if !orig.exists() {
        let tmp = dir.join("launchd.plist.tmp");
        std::fs::copy(&cache, &tmp).map_err(e)?;
        std::fs::rename(&tmp, &orig).map_err(e)?;
    }
    let mut doc = plist::Value::from_file(&orig).map_err(|e| e.to_string())?;
    let jobs = doc.as_dictionary_mut().and_then(|d| d.get_mut("LaunchDaemons")?.as_dictionary_mut()).ok_or("no LaunchDaemons")?;
    let all = jobs.len();
    let on_demand = prune_jobs(jobs, ios18);
    if ipad { add_ipad_app_installer(jobs); }
    if bare { jobs.retain(|_, j| j.as_dictionary().and_then(|j| j.get("Label")?.as_string()) != Some("com.apple.chronod")); }
    let left = jobs.len();
    let tmp = dir.join("launchd.plist.tmp");
    doc.to_file_binary(&tmp).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &cache).map_err(e)?;
    std::fs::write(&stamp, &pruned).map_err(e)?;
    prep_log(&format!("launchd jobs: {left} of {all} kept, {on_demand} now start on demand"));
    Ok(())
}

/// Off in iOS 27 as well (iDroid's list, GPL-3.0), though kept-daemons.txt may name them: PerfPowerServices took a whole CPU on
/// the Poco F7 all the time; cloudd ends without a volume that has data protection, again and again; promotedcontentd, for
/// advertisements, has an instruction that only Apple's CPUs know.
const OFF_27: [&str; 3] = ["PerfPowerServices", "ap.promotedcontentd", "cloudd"];

/// How many jobs start on demand now and did not before.
fn prune_jobs(jobs: &mut plist::Dictionary, ios18: bool) -> usize {
    let (mut off, mut kept) = (labels(include_str!("disabled-daemons.txt")), labels(include_str!("kept-daemons.txt")));
    let more = OFF_27.map(|l| format!("com.apple.{l}"));
    if !ios18 {
        off.extend(more.iter().map(|l| l.as_str()));
        kept.retain(|l| !more.iter().any(|m| m == l));
    }
    let label = |j: &plist::Value| j.as_dictionary().and_then(|j| j.get("Label")?.as_string()).unwrap_or("").to_owned();
    jobs.retain(|_, j| { let l = label(j); kept.contains(&*l) || !off.contains(&*l) });
    let mut n = 0;
    for (_, j) in jobs.iter_mut() {
        let l = label(j);
        let Some(j) = j.as_dictionary_mut() else { continue };
        // Androi's own job (LSREBUILD) stays, to install apps: launchd ends an idle one when memory runs short.
        if l == "com.apple.peakpowermanagerd" {
            j.remove("EnablePressuredExit");
            j.remove("EnableTransactions");
            j.insert("KeepAlive".into(), true.into());
        }
        if kept.contains(&*l) { continue; }
        let mut early = false;
        for key in ["RunAtLoad", "KeepAlive", "LaunchEvents"] {
            // Alerts set before a restart come from these two's own stores; weatherd wakes by its events.
            let stays = matches!((&*l, key), ("com.apple.remindd" | "com.apple.mobiletimerd", "RunAtLoad") | ("com.apple.weatherd", "LaunchEvents"));
            early |= !stays && j.remove(key).is_some();
        }
        // Gated on a separate APFS data volume, which Androi's root has not; iPhone Storage needs it.
        if l == "com.apple.spaceattributiond" { j.remove("_LimitLoadToDeviceTree"); }
        n += early as usize;
    }
    n
}

/// iPadOS needs its own job because the iPhone's peakpowermanagerd job never starts there.
fn add_ipad_app_installer(jobs: &mut plist::Dictionary) {
    jobs.retain(|_, job| job.as_dictionary().and_then(|j| j.get("Label")?.as_string()) != Some("com.apple.peakpowermanagerd"));
    let mut job = plist::Dictionary::new();
    job.insert("Label".into(), "com.androi.lsrebuild".into());
    job.insert("ProgramArguments".into(), plist::Value::Array(vec![format!("/{}", LSREBUILD.0).into()]));
    job.insert("RunAtLoad".into(), true.into());
    job.insert("KeepAlive".into(), true.into());
    jobs.insert("/System/Library/LaunchDaemons/com.androi.lsrebuild.plist".into(), plist::Value::Dictionary(job));
}

/// The app installer takes the place of an unused root daemon on iPhone firmware.
const LSREBUILD: (&str, &[u8]) = ("usr/libexec/peakpowermanagerd", include_bytes!("../guest/lsrebuild"));

fn install_drivers(root: &std::path::Path) {
    let ios18 = !is_ios27(root);
    for (rel, bytes) in DRIVERS.iter().chain([&LSREBUILD]) {
        if !ios18 && rel.ends_with("ShutterLiquid.metallib") { continue; } // in place of 18.7.2's own shaders
        // The same plug-in under the name iOS 27 looks for.
        let rel = if ios18 { rel.to_string() } else { rel.replace("H16ISP.mediacapture", "ISP.mediacapture") };
        let p = root.join(&rel);
        if std::fs::read(&p).is_ok_and(|b| b == *bytes) { continue; }
        let ok = p.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(&p, bytes).is_ok();
        prep_log(&format!("driver {rel}: {}", if ok { "installed" } else { "not written" }));
    }
}

/// Set when a boot falls back to the CPU renderer; the UI shows it once (take_cpu_notice).
static CPU_NOTICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn take_cpu_notice() -> bool { CPU_NOTICE.swap(false, std::sync::atomic::Ordering::Relaxed) }

/// The programs that use the GPU though the CPU draws iOS's screen (the CPU renderer, where a GPU is there): the camera's pictures and
/// web pages are made with Metal, and stayed empty. After iDroid's "services only" (gpu/README.md).
const GPU_ONLY: &str = "cameracaptured,com.apple.WebKit.GPU";

/// What iOS's daemons are told with the GPU host, as iDroid's boot tells them: CoreAnimation and
/// RenderBox leave out what the host's Metal does not carry (precompiled pipelines, compute blurs).
const GPU_ENV: &str = "CA_DISABLE_PRECOMPILED_PIPELINES=1;CA_DISABLE_COMPRESSED_CG_IMAGES=1;RB_DISABLE_GPU=1;CA_DISABLE_COMPUTE_BLUR=1;CA_DISABLE_BACKDROP_COMPUTE=1;CA_DISABLE_COMPUTE_COPY_BASE_MIP=1;CA_DISABLE_COMPUTE_DOWNSAMPLE_BLUR=1;CA_VIBRANT_CLAMP_LIMIT=1;CA_DISPLAY_EDR_HEADROOM=1.0;CA_DISABLE_HDR_DISPLAY_COMPENSATION=1";

/// iOS 27 as well. CoreAnimation draws what asks for no rate of its own at 60 a second on an iPhone with ProMotion
/// (CAPrefers60HzAPT), so a frame that is late costs two refreshes; 2 turns that off, as on the iPhone XR that iOS 18 is.
const ENV_27: &str = "CA_FRAME_RATE_POLICY=2";

static GPU: Mutex<Option<std::process::Child>> = Mutex::new(None);

/// The phone's GPU, as its own driver names it (lib.rs).
pub static GPU_NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Turnip without compressed pictures (UBWC), iDroid's "Safe": with them parts of iOS's screen flickered, as what one driver writes
/// compressed another reads wrong (its docs/gpu/adreno-740-turnip.md). On an Adreno 710 (Galaxy A36, iOS 27.3) whole tiles of the
/// wallpaper were black too: there it draws straight into memory, iDroid's "Sysmem Fallback".
fn turnip_env(gpu: &str) -> &'static str { if gpu.ends_with(" 710") { "TU_DEBUG=sysmem,noubwc" } else { "TU_DEBUG=noubwc" } }

/// Starts the GPU's host (androgpu/reims: gpu-host, beside androk among the app's native
/// libraries) and waits for its socket, which it opens once it has a device. None: no host in
/// this build, or no GPU it takes; iOS then boots without Metal. Its log is gpu-host.log.
/// Gives every folder under `p` the owner's rwx (iOS made some read-only; androk is not root).
fn writable(p: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(m) = std::fs::symlink_metadata(p) else { return };
    if !m.is_dir() { return; }
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(m.permissions().mode() | 0o700));
    for e in std::fs::read_dir(p).into_iter().flatten().flatten() { writable(&e.path()); }
}

/// A switch of Settings (ui::TOGGLES) as it is now; `unset` until Settings was ever saved.
pub fn setting(name: &str, unset: bool) -> bool {
    let s = std::fs::read_to_string(crate::data_dir().join("settings")).unwrap_or_default();
    s.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('=')).map_or(unset, |v| v == "1")
}

/// Android's time zone if this iOS knows it: its clock was the phone's less the offset from UTC.
fn zone(root: &std::path::Path) -> String {
    #[cfg(target_os = "android")]
    {
        let mut v = [0; 92];
        unsafe { libc::__system_property_get(c"persist.sys.timezone".as_ptr(), v.as_mut_ptr()) };
        let z = unsafe { std::ffi::CStr::from_ptr(v.as_ptr()) }.to_string_lossy().into_owned();
        if !z.is_empty() && !z.contains("..") && root.join("usr/share/zoneinfo.default").join(&z).is_file() { return z; }
    }
    let _ = root;
    "UTC".into()
}

/// Puts `localtime -> /usr/share/zoneinfo/<zone>` back in both timezone folders at every boot:
/// tzinit exits 17 later if the links are not as prep made them.
fn reset_timezone(root: &std::path::Path) -> Result<(), String> {
    let utc = std::path::Path::new("/usr/share/zoneinfo").join(zone(root));
    let utc = utc.as_path();
    let mut failed = 0;
    for tz in [root.join("private/var/db/timezone"), root.join("var/db/timezone")] {
        if std::fs::symlink_metadata(&tz).is_ok_and(|m| m.is_dir()) {
            writable(&tz); // iOS leaves it read-only: removing needs the owner's write bit
            let link = tz.join("localtime");
            let r = std::fs::remove_dir_all(&tz).and_then(|_| std::fs::create_dir_all(&tz))
                .and_then(|_| std::os::unix::fs::symlink(utc, &link))
                .and_then(|_| std::fs::read_link(&link));
            if !r.is_ok_and(|p| p.as_path() == utc) { failed += 1; }
        }
    }
    if failed == 0 { Ok(()) } else { Err(format!("{failed} of 2")) }
}

/// The user chose the CPU renderer in Settings (file data/renderer): no GPU host, no notice.
pub fn cpu_chosen() -> bool { std::fs::read_to_string(crate::data_dir().join("renderer")).is_ok_and(|s| s.trim() == "cpu") }
pub fn choose_cpu(cpu: bool) { let _ = std::fs::write(crate::data_dir().join("renderer"), if cpu { "cpu" } else { "gpu" }); }

/// iOS's refreshes a second (Settings, file data/refresh): the XR's own 60 unless chosen. iOS 27 has a choice of its own: at 120 Hz
/// a Snapdragon 8s Gen 4 that draws iOS 18 in time was late with every picture of iOS 27, and smooth at 60.
pub fn refresh() -> u32 { chosen_refresh().min(max_refresh()) }
pub fn max_refresh() -> u32 {
    let fw = firmware::current();
    if fw.ipad() { 60 } else { fastest(GPU_NAME.get().map_or("", |n| n), !fw.ios18()) }
}
/// The highest rate offered. An Adreno 710 takes 7 to 11 ms for a picture of iOS 27: of 240 at 120 Hz, 187 to 222 came too late.
/// The slower ones with it (Snapdragon 720G: 618, 695: 619), which nobody measured.
pub fn fastest(gpu: &str, ios27: bool) -> u32 {
    let weak = gpu.strip_prefix("Adreno (TM) ").and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n < 640 || (700..=710).contains(&n));
    if ios27 && weak { 60 } else { 120 }
}
fn refresh_file() -> std::path::PathBuf {
    let fw = firmware::current();
    crate::data_dir().join(if fw.ipad() { "refresh-ipad" } else if fw.ios18() { "refresh" } else { "refresh-27" })
}
fn chosen_refresh() -> u32 { std::fs::read_to_string(refresh_file()).ok().and_then(|s| s.trim().parse().ok()).filter(|h| REFRESH.contains(h)).unwrap_or(60) }
/// What iOS is told: 60 at most on a GPU that only PanVK's small floor takes. The first, a Mali-G57 with 120 chosen, drew 28 to 47
/// a second, three of four too late for their refresh. After iDroid's Gpu.java.
pub fn rate() -> u32 { let hz = refresh(); if *DRIVER.lock().unwrap() == SMALL { hz.min(60) } else { hz } }
const SMALL: &str = "PanVK (small floor)";
pub fn set_refresh(hz: u32) { let _ = std::fs::write(refresh_file(), hz.to_string()); }
pub const REFRESH: [u32; 3] = [30, 60, 120];

/// Smooth frames (Settings, file data/smooth): the finished frames held back, 0 (off) to 2.
pub fn smooth() -> u32 { std::fs::read_to_string(crate::data_dir().join("smooth")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0).min(2) }
pub fn set_smooth(n: u32) { let _ = std::fs::write(crate::data_dir().join("smooth"), n.to_string()); }

/// Frame generation (ahead.rs): how long after a picture its guess shows: half of the time between the last two, None where the screen has no refresh left
/// between them or iOS stood still.
pub fn guess_after(between: i64, refresh: i64) -> Option<i64> { (between * 5 >= refresh * 8 && between <= 100_000_000).then_some(between / 2) }

/// How sharp iOS draws (Settings, file data/quality, a place in this list): pixels a point, and whether without blurs. New ones go last.
/// 1.5 was tried: parts of iOS take a scale as a whole number, and the interface falls apart.
pub const QUALITY: [(u32, bool); 5] = [(2, true), (2, false), (3, false), (1, false), (1, true)];
/// The same from the sharpest to the lightest, for Settings.
pub const SHARPEST: [usize; 5] = [2, 1, 0, 3, 4];
pub(crate) fn quality_file() -> &'static str { if firmware::current().ipad() { "quality-ipad" } else { "quality" } }
pub fn quality() -> usize {
    let fw = firmware::current();
    // At the same logical iPad size, 1x needs a quarter as many pixels as 2x.
    let saved = choice(quality_file(), if fw.ipad() { 3 } else { 1 });
    offered(if fw.ipad() && saved == 2 { 1 } else { saved }, fw.ios18())
}
/// Only iOS 18 draws right at one pixel a point: iOS 27 lays its screen out for two, too large for the panel. It gets 2x then.
pub fn offered(q: usize, ios18: bool) -> usize { match q { 3 if !ios18 => 1, 4 if !ios18 => 0, 0..=4 => q, _ => 1 } }
/// iOS's Dynamic Island (Settings, file data/island): 0 off, 1 while a Live Activity runs, 2 always. An iPhone that has one always shows it.
pub fn island() -> usize { if firmware::current().ipad() || firmware::current().duo() { 0 } else if firmware::current().island { 2 } else { choice("island", 0).min(2) } }
/// How wide iOS's screen is in points (Settings, file data/size): fewer make everything larger; 0 fits the phone's pixels.
pub fn points() -> usize { choice("size", 0) }
pub const POINTS: [usize; 8] = [0, 320, 346, 360, 390, 414, 460, 520];
pub(crate) fn choice(file: &str, unset: usize) -> usize { std::fs::read_to_string(crate::data_dir().join(file)).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(unset) }
pub fn choose(file: &str, n: usize) {
    if std::fs::write(crate::data_dir().join(file), n.to_string()).is_err() { return; }
    let saved = match file { "ipad_fullscreen" => &IPAD_FULLSCREEN, "duo_fullscreen" => &DUO_FULLSCREEN, _ => return };
    saved.get_or_init(|| AtomicBool::new(n != 0)).store(n != 0, Relaxed);
}

/// The app's window in pixels: iOS's screen takes its shape.
pub static PHONE: Mutex<(u32, u32)> = Mutex::new((0, 0));

/// iOS's screen in points and the pixels of a point, for these choices. After iDroid's PhoneDisplay (GPL-3.0): an iPhone's own shape
/// where the window's is no phone's (tablets, unfolded ones).
pub fn sizes(quality: usize, points: usize) -> (u32, u32, u32) {
    let (w, h) = *PHONE.lock().unwrap();
    if firmware::current().duo() {
        let height = h.saturating_sub(home_gap(h));
        return duo_size((w, height), QUALITY[quality].0, display_fullscreen());
    }
    if firmware::current().ipad() {
        let height = h.saturating_sub(home_gap(h));
        let tall = if display_fullscreen() && w > 0 && height > 0 { (810 * height / w).max(810) } else { 1080 };
        let scale = QUALITY[quality].0.min(2);
        return (810, tall.min(4096 / scale), scale);
    }
    fit(quality, points, (w, h), home_gap(h))
}

static IPAD_FULLSCREEN: std::sync::OnceLock<AtomicBool> = std::sync::OnceLock::new();
static DUO_FULLSCREEN: std::sync::OnceLock<AtomicBool> = std::sync::OnceLock::new();
pub(crate) fn display_fit_file() -> &'static str { if firmware::current().duo() { "duo_fullscreen" } else { "ipad_fullscreen" } }
pub(crate) fn display_fullscreen() -> bool {
    let file = display_fit_file();
    let saved = if file == "duo_fullscreen" { &DUO_FULLSCREEN } else { &IPAD_FULLSCREEN };
    saved.get_or_init(|| AtomicBool::new(choice(file, 0) != 0)).load(Relaxed)
}

fn duo_size((w, h): (u32, u32), scale: u32, fullscreen: bool) -> (u32, u32, u32) {
    let (short, long) = (w.min(h), w.max(h));
    if !fullscreen || short == 0 { return (626, 890, scale); }
    // Start with portrait dimensions even if Android is landscape. The guest handles rotation.
    let limit = 4096 / scale;
    let tall = 626 * long / short;
    if tall <= limit { return (626, tall, scale); }
    ((limit * short / long).max(320), limit, scale)
}

/// Rectangle in the Android window, in pixels. Both the frame and its touches use it.
pub fn ipad_viewport(w: i32, h: i32) -> (i32, i32, i32, i32) {
    let fw = firmware::current();
    if w <= 0 || h <= 0 || !(fw.ipad() || fw.duo()) || display_fullscreen() { return (0, 0, w, h); }
    if fw.duo() {
        let (wide, tall) = if w > h { (890, 626) } else { (626, 890) };
        return fit_guest(w, h, wide, tall);
    }
    fit_ipad(w, h)
}

fn fit_ipad(w: i32, h: i32) -> (i32, i32, i32, i32) {
    fit_guest(w, h, 3, 4)
}

fn fit_guest(w: i32, h: i32, wide: i32, tall: i32) -> (i32, i32, i32, i32) {
    let (width, height) = if w * tall <= h * wide { (w, (w * tall / wide).max(1)) } else { ((h * wide / tall).max(1), h) };
    ((w - width) / 2, (h - height) / 2, width, height)
}

/// Ignore a finger placed on a margin. Clamp a drag that began in the picture when it leaves it.
pub fn ipad_touch(finger: u64, phase: u8, x: f32, y: f32, w: i32, h: i32, gap: i32) -> bool {
    static FINGERS: Mutex<Vec<u64>> = Mutex::new(Vec::new());
    let (left, top, width, height) = ipad_viewport(w, h - gap);
    let x = (x * w as f32 - left as f32) / width.max(1) as f32;
    let y = (y * h as f32 - top as f32) / height.max(1) as f32;
    let mut fingers = FINGERS.lock().unwrap();
    if phase == 0 {
        fingers.retain(|&f| f != finger);
        if !((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)) { return true; }
        fingers.push(finger);
    } else if !fingers.contains(&finger) { return true; }
    if phase == 2 { fingers.retain(|&f| f != finger); }
    drop(fingers);
    touch(finger, phase, x.clamp(0.0, 1.0), y.clamp(0.0, 1.0))
}

/// How high Android's own swipe up begins, in pixels (MainActivity.gestureBar).
pub static GESTURES: AtomicU32 = AtomicU32::new(0);
/// Samsung's Android: its swipe up is easily hit instead of iOS's home bar.
pub fn one_ui() -> bool {
    #[cfg(target_os = "android")]
    {
        let mut v = [0; 92];
        return unsafe { libc::__system_property_get(c"ro.build.version.oneui".as_ptr(), v.as_mut_ptr()) } > 0;
    }
    #[cfg(not(target_os = "android"))]
    false
}
/// The pixels of a dp, as an f32's bits.
pub static DENSITY: AtomicU32 = AtomicU32::new(0);
/// A usual phone's while not known.
pub fn density() -> f32 { match f32::from_bits(DENSITY.load(Relaxed)) { k if k > 0.0 => k, _ => 3.0 } }
/// How far iOS's home bar is raised (Settings, Navigation; file data/home_bar): dp, 0 for not at all, 1 for as high as Android's own swipe
/// up reaches.
pub fn raised() -> usize { choice("home_bar", setting("home_gap", one_ui()) as usize) } // home_gap: the switch of 0.4
pub const RAISES: [usize; 7] = [0, 1, 16, 24, 32, 40, 48];
/// The pixels under iOS's picture in a window this high.
pub fn home_gap(h: u32) -> u32 { gap_for(raised(), h) }
pub fn gap_for(raise: usize, h: u32) -> u32 {
    match raise { 0 => 0, 1 => gap(h, GESTURES.load(Relaxed)), dp => gap(h, (dp as f32 * density()) as u32) }
}
/// Not known: a usual phone's. Never more than a small part of the window.
fn gap(h: u32, want: u32) -> u32 { if want == 0 { h / 36 } else { want.min(h / 16) } }
fn fit(quality: usize, points: usize, (w, h): (u32, u32), gap: u32) -> (u32, u32, u32) {
    const XR: f32 = 896.0 / 414.0;
    let scale = QUALITY[quality].0;
    let fits = scale.max(2); // at 1 the points stay as they are at 2
    let (short, long) = (w.min(h), w.max(h));
    let shape = long as f32 / short.max(1) as f32;
    let phone = (XR..=21.0 / 9.0).contains(&shape);
    // No iPhone with a home bar is shorter than the XR: a raised picture is pressed a little (under 3 %) rather than laid out for less.
    let shape = ((long - gap) as f32 / short.max(1) as f32).max(XR);
    let wide = if POINTS[1..].contains(&points) { points }
        else if phone { *POINTS[1..].iter().filter(|p| **p <= 414 && **p as u32 * fits <= short).max().unwrap_or(&POINTS[1]) }
        else { 414 } as u32;
    (wide, 2 * (wide as f32 * if phone { shape } else { XR } / 2.0).round() as u32, scale)
}

/// The same for androk and the GPU host: "<pixels>x<pixels>@<pixels a point>", with " island" for a Dynamic Island. CI says its own.
fn screen() -> String {
    std::env::var("ANDROI_SCREEN").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| {
        let (w, h, scale) = sizes(quality(), points());
        let family = if firmware::current().duo() { " duo" } else if firmware::current().ipad() { " ipad" } else if island() > 0 { " island" } else { "" };
        format!("{}x{}@{scale}{family}", w * scale, h * scale)
    })
}

/// Makes iOS see another screen than at its last start: MobileGestalt keeps its answers, the screen's size among them, until a new iOS
/// version. Low quality is also Reduce Transparency, whose blurs are the GPU's heaviest work; it is written once, so iOS's own switch stays the user's.
fn screen_changed(root: &std::path::Path, screen: &str, plain: bool) -> std::io::Result<()> {
    let mark = root.join("private/var/db/.androi-screen");
    let last = std::fs::read_to_string(&mark).unwrap_or_else(|_| "828x1792@2,false".into());
    let now = format!("{screen},{plain}");
    if last == now { return Ok(()); }
    let (was, was_plain) = last.split_once(',').unwrap_or_default();
    if was != screen {
        let kept = root.join("private/var/containers/Shared/SystemGroup/systemgroup.com.apple.mobilegestaltcache/Library/Caches/com.apple.MobileGestalt.plist");
        match std::fs::remove_file(kept) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e), _ => {} }
    }
    if was_plain != plain.to_string() {
        let p = root.join("private/var/mobile/Library/Preferences/com.apple.Accessibility.plist");
        let mut d = plist::Value::from_file(&p).ok().and_then(plist::Value::into_dictionary).unwrap_or_default();
        d.insert("EnhancedBackgroundContrastEnabled".into(), plain.into());
        plist::Value::Dictionary(d).to_file_binary(&p).map_err(|e| std::io::Error::other(e.to_string()))?;
    }
    std::fs::create_dir_all(mark.parent().unwrap())?;
    std::fs::write(mark, now)
}

/// iOS shapes its sound for the iPhone's own speakers (made-up bass, a compressor, crosstalk cancellation, equalizers), which is wrong
/// for the phone's, and turns it down there by its volume, which the phone's media volume does once more. All effects
/// are bypassed. iOS switches the two that follow its volume on again: the crosstalk filter goes, and the equalizer gets flat settings. What is
/// left is one even step down for each volume, which sound.rs, `undone` takes back. iOS 27 leaves all of its own bypassed but the volume's.
fn plain_speaker(root: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let tunings = root.join("Library/Audio/Tunings");
    for model in std::fs::read_dir(&tunings)?.flatten() {
        for f in std::fs::read_dir(model.path().join("VAD")).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let new = name.starts_with("speaker_");
            if !(new || name.contains("_speaker_")) || !name.ends_with(".austrip") { continue; }
            let mut v = plist::Value::from_file(f.path())?;
            let mut changed = false;
            for strip in v.as_dictionary_mut().and_then(|d| d.get_mut("strips")?.as_array_mut()).into_iter().flatten() {
                let Some(effects) = strip.as_dictionary_mut().and_then(|d| d.get_mut("effects")?.as_array_mut()) else { continue };
                let kind = |e: &plist::Value| e.as_dictionary()?.get("aupreset")?.as_dictionary()?.get("subtype")?.as_unsigned_integer().map(|n| (n as u32).to_be_bytes());
                let all = effects.len();
                effects.retain(|e| new || kind(e) != Some(*b"axtc"));
                changed |= effects.len() != all;
                for effect in effects {
                    let equalizer = kind(effect) == Some(*b"vrq2");
                    let Some(e) = effect.as_dictionary_mut() else { continue };
                    changed |= e.insert("bypass".into(), 1.into()) != Some(1.into());
                    let Some(preset) = e.get_mut("aupreset").and_then(|p| p.as_dictionary_mut()) else { continue };
                    if let Some(plist::Value::Data(d)) = preset.get_mut("data").filter(|_| equalizer) { changed |= flat(d); }
                }
            }
            if changed { v.to_file_binary(f.path())?; }
        }
    }
    Ok(())
}

/// The equalizer that follows the volume, without a gain and with its bands off at every volume. Its settings: scope, element and count,
/// then as many pairs of a parameter and its f32, all big endian. Element n of scope 4 is the n-th volume.
fn flat(data: &mut [u8]) -> bool {
    let word = |d: &[u8], at: usize| d.get(at..at + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap()));
    let (mut at, mut changed) = (0, false);
    while let (Some(scope), Some(count)) = (word(data, at), word(data, at + 8)) {
        at += 12;
        for _ in 0..count {
            let Some(id) = word(data, at) else { return changed };
            let to = match id { 0 => 0f32, 1000..=1007 => 1.0, _ => { at += 8; continue } };
            if let Some(v) = data.get_mut(at + 4..at + 8).filter(|v| scope == 4 && **v != to.to_be_bytes()) { v.copy_from_slice(&to.to_be_bytes()); changed = true; }
            at += 8;
        }
    }
    changed
}

#[test]
fn the_speaker_has_no_tuning() {
    let root = std::env::temp_dir().join(format!("androi-speaker-{}", std::process::id()));
    let vad = root.join("Library/Audio/Tunings/N841/VAD");
    std::fs::create_dir_all(&vad).unwrap();
    let strip = "<plist version=\"1.0\"><dict><key>strips</key><array><dict><key>effects</key><array><dict><key>bypass</key><integer>0</integer></dict><dict/><dict><key>aupreset</key><dict><key>subtype</key><integer>1635284067</integer></dict></dict></array></dict></array></dict></plist>";
    for f in ["n841_speaker_general.austrip", "n841_bottom_mic_general.austrip"] { std::fs::write(vad.join(f), strip).unwrap(); }
    plain_speaker(&root).unwrap();
    let bypass = |f: &str| {
        let v = plist::Value::from_file(vad.join(f)).unwrap();
        let effects = v.as_dictionary().unwrap()["strips"].as_array().unwrap()[0].as_dictionary().unwrap()["effects"].as_array().unwrap().clone();
        effects.iter().map(|e| e.as_dictionary().unwrap().get("bypass").and_then(plist::Value::as_signed_integer)).collect::<Vec<_>>()
    };
    assert_eq!(bypass("n841_speaker_general.austrip"), [Some(1), Some(1)]);
    assert_eq!(bypass("n841_bottom_mic_general.austrip"), [Some(0), None, None]);
    let settings = |gain: f32, off: f32| [0u32, 0, 1, 1, 0.5f32.to_bits(), 4, 1, 3, 0, gain.to_bits(), 1000, off.to_bits(), 2000, 7f32.to_bits()].iter().flat_map(|w| w.to_be_bytes()).collect::<Vec<u8>>();
    let mut d = settings(-12.0, 0.0);
    assert!(flat(&mut d) && d == settings(0.0, 1.0) && !flat(&mut d));
    flat(&mut d[..21]);
    let _ = std::fs::remove_dir_all(&root);
}

/// Settings' switches (ui::TOGGLES) that are iOS's own: the name here, iOS's file and key, and the values for off and on.
pub const LOOKS: [(&str, &str, &str, [i64; 2]); 4] = [
    ("flat", "com.apple.Accessibility", "EnhancedBackgroundContrastEnabled", [0, 1]),
    ("calm", "com.apple.Accessibility", "ReduceMotionEnabled", [0, 1]),
    ("bold", "com.apple.Accessibility", "EnhancedTextLegibilityEnabled", [0, 1]),
    ("dark", "com.apple.uikitservices.userInterfaceStyleMode", "UserInterfaceStyleMode", [1, 2]),
];
/// Writes a switch only when it changed since iOS's last start, so what is chosen in iOS's own Settings stays.
fn looks(root: &std::path::Path, now: [bool; 4]) -> std::io::Result<()> {
    let mark = root.join("private/var/db/.androi-looks");
    let line = |l: [bool; 4]| l.map(|on| if on { '1' } else { '0' }).iter().collect::<String>();
    let last = std::fs::read_to_string(&mark).unwrap_or_else(|_| line([false; 4]));
    if last == line(now) { return Ok(()); }
    for (i, (_, file, key, values)) in LOOKS.iter().enumerate() {
        if last.as_bytes().get(i) == Some(&(b'0' + now[i] as u8)) { continue; }
        let p = root.join(format!("private/var/mobile/Library/Preferences/{file}.plist"));
        let mut d = plist::Value::from_file(&p).ok().and_then(plist::Value::into_dictionary).unwrap_or_default();
        let v = values[now[i] as usize];
        d.insert((*key).into(), if values[0] == 0 { (v == 1).into() } else { v.into() });
        std::fs::create_dir_all(p.parent().unwrap())?;
        plist::Value::Dictionary(d).to_file_binary(&p).map_err(|e| std::io::Error::other(e.to_string()))?;
    }
    std::fs::create_dir_all(mark.parent().unwrap())?;
    std::fs::write(mark, line(now))
}

/// iOS draws an icon once and keeps it. With PanVK on a Mali-G57 the first iOS had Settings without icons, start after start; iDroid's
/// GPU host made such ones too (its IconCache.java). There iOS's icon service draws on the CPU (ANDROI_CPU_ICONS), and what it kept
/// before goes, once. Arm's own r44p1 driver lost every kernel's pipeline (Mali-G615), so its icons go too.
fn icons(root: &std::path::Path) -> std::io::Result<()> {
    let mark = root.join("private/var/db/.androi-icons-2");
    if mark.exists() { return Ok(()); }
    let kept = root.join("private/var/containers/Shared/SystemGroup/systemgroup.com.apple.lsd.iconscache/Library/Caches/com.apple.IconsCache");
    match std::fs::remove_dir_all(kept) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e), _ => {} }
    std::fs::create_dir_all(mark.parent().unwrap())?;
    std::fs::write(mark, "")
}

/// GPU driver mode (Settings): 0 Auto, 1 System, 2 Turnip (bundled), 3 Imported, 4 PanVK (bundled).
pub fn driver_mode() -> u8 { std::fs::read_to_string(crate::data_dir().join("driver-mode")).ok().and_then(|s| s.trim().parse().ok()).filter(|m| *m < 5).unwrap_or(0) }
pub fn set_driver_mode(m: u8) { let _ = std::fs::write(crate::data_dir().join("driver-mode"), m.to_string()); }
pub const DRIVER_MODES: [&str; 5] = ["Auto", "System", "Turnip", "Imported", "PanVK"];

/// Whether this build carries the loader and the named bundled Vulkan driver.
pub fn bundled_driver(lib: &str) -> bool {
    #[cfg(target_os = "android")]
    {
        let Some(dir) = crate::android::native_dir() else { return false };
        let p = std::path::Path::new(&dir);
        p.join("libidroid_vulkan.so").exists() && p.join(lib).exists()
    }
    #[cfg(not(target_os = "android"))]
    { let _ = lib; false }
}
pub fn panvk_available() -> bool { bundled_driver("libvulkan_panfrost.so") }
/// ARM Mali's kbase kernel interface, the node PanVK loads against.
fn mali_kbase() -> bool { std::path::Path::new("/dev/mali0").exists() || std::path::Path::new("/dev/mali").exists() }
/// The driver modes offered in Settings, in the order its row cycles them.
fn driver_modes() -> Vec<u8> {
    let mut modes = vec![0, 1, 2];
    if panvk_available() { modes.push(4); }
    if driver().is_some() { modes.push(3); }
    modes
}
fn next_in(modes: &[u8], m: u8) -> u8 {
    match modes.iter().position(|&x| x == m) {
        Some(i) => modes[(i + 1) % modes.len()],
        None => modes.first().copied().unwrap_or(0),
    }
}
pub fn next_driver_mode(m: u8) -> u8 { next_in(&driver_modes(), m) }

/// The phone driver imported in Settings (data/driver, Turnip and others): (name, library).
pub fn driver() -> Option<(String, String)> {
    let t = std::fs::read_to_string(crate::data_dir().join("driver/driver.txt")).ok()?;
    let mut l = t.lines();
    Some((l.next()?.to_string(), l.next()?.to_string()))
}

fn start_gpu(androk: &std::path::Path) -> Option<String> {
    let exe = androk.with_file_name("libgpuhost.so");
    if !exe.exists() { line("no GPU host in this build"); return None; }
    let dir = crate::data_dir().join("gpu");
    let _ = std::fs::create_dir_all(dir.join(".cache/mesa"));
    let sock = dir.join("gpu.sock");
    // The host's pipeline answers are kept per build; its path changes at each install, its bytes
    // only when the host does, so the cache outlives an APK update that keeps the same host.
    let build = std::fs::read(&exe).map(|b| {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        b.hash(&mut h);
        // The shaders are the library's work: a new one makes them anew.
        std::fs::read(exe.with_file_name("libreims_vgpu.so")).unwrap_or_default().hash(&mut h);
        format!("{:016x}-{}", h.finish(), b.len())
    }).unwrap_or_default();
    let log = std::fs::File::options().create(true).append(true).open(crate::data_dir().join("gpu-host.log")).ok()?;
    // Tried in turn until one takes a device (as iDroid does), the mode's choice first: the
    // imported driver, the phone's own, the bundled Turnip, then the phone's through the Vulkan
    // 1.3 adapter (1.1 and 1.2 drivers, older Mali), and Mesa's PanVK for ARM Mali on kbase.
    // PanVK is tried in Auto only where kbase exists; its small-floor attempt leaves out what
    // old Mali drivers lack (1024-thread workgroups, shaderOutputLayer).
    let loader = exe.with_file_name("libidroid_vulkan.so").exists();
    let libs = exe.parent()?.to_path_buf();
    let mode = driver_mode();
    let imported = driver().filter(|_| loader).map(|(n, lib)| (format!("driver {n}"), Some((crate::data_dir().join("driver"), lib)), false, false));
    let turnip = (loader && libs.join("libvulkan_freedreno.so").exists())
        .then(|| ("Turnip".to_string(), Some((libs.clone(), "libvulkan_freedreno.so".to_string())), false, false));
    let system = Some(("the phone's driver".to_string(), None, false, false));
    let adapter = loader.then(|| ("the phone's driver, Vulkan 1.3 adapter".to_string(), None, true, false));
    let panvk = (loader && libs.join("libvulkan_panfrost.so").exists() && (mali_kbase() || mode == 4))
        .then(|| ("PanVK".to_string(), Some((libs.clone(), "libvulkan_panfrost.so".to_string())), false, false));
    let panvk_small = panvk.as_ref().map(|_| (SMALL.to_string(), Some((libs.clone(), "libvulkan_panfrost.so".to_string())), false, true));
    if mode == 2 && turnip.is_none() { line("Turnip is not in this build: the phone's driver is used"); }
    if mode == 3 && imported.is_none() { line("no imported driver: the phone's driver is used"); }
    if mode == 4 && panvk.is_none() { line("PanVK is not in this build: the phone's driver is used"); }
    let tries: Vec<(String, Option<(std::path::PathBuf, String)>, bool, bool)> = match mode {
        1 => [system, adapter, turnip, imported, panvk, panvk_small],
        2 => [turnip, system, adapter, imported, panvk, panvk_small],
        4 => [panvk, panvk_small, system, adapter, turnip, imported],
        _ => [imported, system, turnip, adapter, panvk, panvk_small],
    }.into_iter().flatten().collect();
    for (what, lib, adapt, small) in tries {
        line(&format!("GPU host with {what}"));
        let from = std::fs::metadata(crate::data_dir().join("gpu-host.log")).map_or(0, |m| m.len()) as usize;
        let mut cmd = std::process::Command::new(&exe);
        // Andarium experiment: the shaders the translator refuses are kept for Share logs. They are
        // the guest's own programs, so this must not go to main.
        cmd.env("REIMS_VGPU_REFUSED_AIR_DIR", crate::data_dir().join("refused-air"));
        cmd.args(["-v", "--mode", screen().split('@').next().unwrap()]);
        let panvk_lib = lib.as_ref().is_some_and(|(_, l)| l == "libvulkan_panfrost.so");
        if let Some((dir, lib)) = &lib { cmd.arg("--driver").arg(dir).env("IDROID_VULKAN_DRIVER_NAME", lib); }
        if panvk_lib {
            cmd.args(["--env", "IDROID_VULKAN_DRIVER_NAME=libvulkan_panfrost.so",
                "--env", "PAN_I_WANT_A_BROKEN_VULKAN_DRIVER=1", "--env", "MESA_VK_ENABLE_SUBMIT_THREAD=1"]);
            if small { cmd.args(["--env", "M2V_SMALL_FLOOR=1"]); }
        }
        let turnip_lib = lib.as_ref().is_some_and(|(_, l)| l == "libvulkan_freedreno.so") || what.contains("Turnip");
        if turnip_lib {
            let env = turnip_env(GPU_NAME.get().map_or("", |n| n));
            line(&format!("Turnip with {env}"));
            cmd.args(["--env", env]);
        }
        if adapt { cmd.arg("--adapt"); }
        // The display link (display.rs): the host draws iOS's frames into buffers the app shows,
        // straight from the GPU. Direct to the app, its parent; the relay is never run.
        #[cfg(target_os = "android")]
        cmd.arg("--display").arg(libs.join("libidroidrelay.so")).env("IDROID_DISPLAY_DIRECT", "1");
        let child = cmd.arg(&sock).current_dir(&dir)
            .env("REIMS_VGPU_BUILD_ID", &build).env("HOME", &dir).env("XDG_CACHE_HOME", dir.join(".cache")).env("MESA_SHADER_CACHE_DIR", dir.join(".cache/mesa"))
            .stdout(log.try_clone().ok()?).stderr(log.try_clone().ok()?).spawn();
        let mut child = match child { Ok(c) => c, Err(e) => { line(&format!("GPU host: {e}")); return None } };
        let mut up = false;
        for _ in 0..200 {
            // The socket opens before the device: "listening on" comes once a device was taken.
            let said = std::fs::read(crate::data_dir().join("gpu-host.log")).unwrap_or_default();
            if said.get(from..).is_some_and(|t| t.windows(13).any(|w| w == b"listening on ")) { up = true; break; }
            if let Ok(Some(s)) = child.try_wait() { line(&format!("GPU host ended: {s} (see gpu-host.log)")); break; }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if up { line("GPU host is up"); *DRIVER.lock().unwrap() = if cpu_chosen() { String::new() } else { short_name(&what) }; *GPU.lock().unwrap() = Some(child); return Some(sock.to_string_lossy().into()); }
        if child.try_wait().ok().flatten().is_none() { line("GPU host took no device in 20 s"); let _ = child.kill(); let _ = child.wait(); }
    }
    None
}

/// Starts the GPU's host again where it ends while iOS runs. iOS's screen server ends with it and
/// starts anew, and androk's processes wait for the new one (androk/src/gpu.rs, `device`): the user
/// sees iOS come back as after a respring. Its socket goes when it is given up: no one waits then.
/// A host whose device is lost (PanVK on a Mali-G615) lives on and draws nothing more: it is ended here.
fn keep_gpu(androk: &std::path::Path) {
    let log = crate::data_dir().join("gpu-host.log");
    for again in 0..=5 {
        let mut at = std::fs::metadata(&log).map_or(0, |m| m.len());
        let mut looks = 0u32;
        let ended = loop {
            std::thread::sleep(std::time::Duration::from_millis(100));
            looks += 1;
            if looks % 10 == 0 && device_lost(&log, &mut at) {
                line("the GPU's device was lost: its host starts again");
                if let Some(c) = GPU.lock().unwrap().as_mut() { let _ = c.kill(); }
            }
            match GPU.lock().unwrap().as_mut() { None => return, Some(c) => if let Ok(Some(s)) = c.try_wait() { break s } }
        };
        *GPU.lock().unwrap() = None;
        line(&format!("GPU host ended: {ended} (see gpu-host.log)"));
        if again == 5 || !running() || start_gpu(androk).is_none() { break; }
        if !running() { return stop_gpu(); }
    }
    let _ = std::fs::remove_file(crate::data_dir().join("gpu/gpu.sock"));
}

/// Whether the host has told of its device's loss since `at`, which moves on past the whole lines read.
fn device_lost(log: &std::path::Path, at: &mut u64) -> bool {
    use std::io::{Read, Seek};
    let mut new = Vec::new();
    let read = std::fs::File::open(log).and_then(|mut f| { f.seek(std::io::SeekFrom::Start(*at))?; f.read_to_end(&mut new) });
    let Some(end) = read.ok().and_then(|_| new.iter().rposition(|b| *b == b'\n')) else { return false };
    *at += end as u64 + 1;
    new[..end].windows(16).any(|w| w == b"(rt-device-lost)")
}

/// SIGTERM first: the host takes it as a quiesce and writes its pipeline cache (up to 2.5 s), so
/// the next boot does not compile again what this one did (iDroid's Kernel.killAll). Killed
/// after 3 s.
fn stop_gpu() { if let Some(c) = GPU.lock().unwrap().take() { quiesce(c); } }
fn quiesce(mut c: std::process::Child) {
    unsafe { libc::kill(c.id() as i32, libc::SIGTERM) };
    for _ in 0..30 {
        if c.try_wait().ok().flatten().is_some() { return; }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = c.kill();
    let _ = c.wait();
}

/// androk's process group while it runs.
static CHILD: Mutex<Option<i32>> = Mutex::new(None);
/// androk is running: the app UI can be shown while iOS keeps going.
pub fn running() -> bool { CHILD.lock().unwrap().is_some() }

/// How a program of iOS calls itself: launchd by its file, those it starts by the name androk gives them.
const IOS: [&str; 2] = ["androk", "libandrok.so"];

/// Ends every process of the app whose program has one of these names, of whatever start of iOS. Most of iOS's
/// programs leave launchd's process group (setsid): once they stayed and took CPU and memory from every later start.
fn end_all(names: &[&str]) {
    for _ in 0..40 {
        let left = processes(names);
        if left.is_empty() { return; }
        for pid in left { unsafe { libc::kill(pid, libc::SIGKILL) }; }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
pub(crate) fn processes(names: &[&str]) -> Vec<i32> {
    let me = unsafe { libc::getuid() };
    std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| {
        let pid: i32 = e.file_name().to_str()?.parse().ok()?;
        if std::os::unix::fs::MetadataExt::uid(&e.metadata().ok()?) != me { return None; }
        let line = std::fs::read(e.path().join("cmdline")).ok()?; // empty for one that has ended
        let program = std::str::from_utf8(line.split(|&b| b == 0).next()?).ok()?;
        names.contains(&program.rsplit('/').next()?).then_some(pid)
    }).collect()
}

/// GPU hosts that are still writing their cache: the next start waits for them.
static ENDING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Ends iOS.
pub fn stop() {
    if let Some(pid) = CHILD.lock().unwrap().take() { unsafe { libc::kill(-pid, libc::SIGKILL); } }
    end_all(&IOS);
    if let Some(c) = GPU.lock().unwrap().take() { // up to 3 s: not on the UI thread
        ENDING.fetch_add(1, Relaxed);
        std::thread::spawn(move || { quiesce(c); ENDING.fetch_sub(1, Relaxed); });
    }
    if busy() { set(Phase::Ended(-9)); }
    #[cfg(target_os = "android")]
    crate::ios_window::close(false);
    *SCREEN.lock().unwrap() = None;
}

/// The newest frame iOS presented: width, height, sequence, RGBA.
pub struct Screen { pub w: u32, pub h: u32, pub seq: u32, pub px: Vec<u8> }
static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);

static TOUCH: Mutex<Option<std::os::unix::net::UnixStream>> = Mutex::new(None);

/// iOS's own display is on (androk tells). Off, a touch wakes it, as on the iPhone.
static AWAKE: AtomicBool = AtomicBool::new(true);
pub fn awake() -> bool { AWAKE.load(Relaxed) }
fn display_power(on: bool) {
    AWAKE.store(on, Relaxed);
    #[cfg(target_os = "android")]
    {
        crate::display::set_visible(on && (IN_FRONT.load(Relaxed) || crate::ios_window::own()) && running());
        crate::android::front(None);
    }
}

/// The iPhone's side button, pressed for a moment.
fn power_key() {
    std::thread::spawn(|| for down in [1, 0] {
        send_panel(&[u32::from_le_bytes(*b"IDKY"), 0x0C | 0x30 << 16, down, 0, 0]);
        std::thread::sleep(std::time::Duration::from_millis(80));
    });
}

/// The phone's power button is iOS's while iOS is in front: with the phone's screen it sleeps and locks, and wakes.
#[cfg(target_os = "android")]
pub fn follow_screen() {
    static ON: Mutex<bool> = Mutex::new(true);
    if !IN_FRONT.load(Relaxed) || !running() { return; }
    let on = !crate::android::screen_off();
    let mut was = ON.lock().unwrap();
    if *was != on {
        *was = on;
        if on != awake() { power_key(); }
    }
}

/// A touch on the iOS screen to backboardd (androk/src/hid.rs): finger, phase 0 down, 1 move,
/// 2 up, x and y across the screen 0..1. False while no frame came yet.
pub fn touch(finger: u64, phase: u8, x: f32, y: f32) -> bool {
    use std::io::Write;
    static WAKES: AtomicBool = AtomicBool::new(false); // this touch, until it lifts
    if phase == 0 && !awake() { WAKES.store(true, Relaxed); power_key(); }
    if WAKES.load(Relaxed) { WAKES.store(phase != 2, Relaxed); return true; }
    let mut g = TOUCH.lock().unwrap();
    let Some(c) = g.as_mut() else { return false };
    let mut b = Vec::with_capacity(20);
    for v in [u32::from_le_bytes(*b"IDTC"), (finger % 5) as u32, phase as u32, x.to_bits(), y.to_bits()] { b.extend(v.to_le_bytes()); }
    if c.write_all(&b).is_err() { *g = None; }
    TOUCHED.store(true, Relaxed);
    true
}

/// iOS's brightness slider, 1 to 65537, once the user moved it; 0: the phone keeps its own brightness.
static BRIGHTNESS: AtomicU32 = AtomicU32::new(0);
/// Since iOS started, a finger was on its screen: from then on a new position is the user's, before it is what iOS begins with.
static TOUCHED: AtomicBool = AtomicBool::new(false);
fn brightness(slider: u32) {
    static LAST: AtomicU32 = AtomicU32::new(0);
    if LAST.swap(slider, Relaxed) != slider && slider != 0 && TOUCHED.load(Relaxed) { BRIGHTNESS.store(slider, Relaxed); show_brightness(); }
}
/// For iOS's own window only: Android's setting stays as it is.
pub fn show_brightness() {
    #[cfg(target_os = "android")]
    if let Some(s) = BRIGHTNESS.load(Relaxed).checked_sub(1) { crate::android::brightness(s as f32 / 65536.0); }
}

/// Sends words on the panel socket; false while backboardd is not there.
fn send_panel(words: &[u32]) -> bool {
    use std::io::Write;
    let mut g = TOUCH.lock().unwrap();
    let Some(c) = g.as_mut() else { return false };
    let b: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
    if c.write_all(&b).is_err() { *g = None; return false; }
    true
}

/// A volume key for iOS: consumer usage 0xE9 up, 0xEA down.
pub fn volume_key(up: bool, down: bool) -> bool {
    send_panel(&[u32::from_le_bytes(*b"IDKY"), 0x0C | if up { 0xE9 } else { 0xEA } << 16, down as u32, 0, 0])
}

/// The iPhone's Home: the app on the screen goes, the Home Screen comes.
/// False while iOS is not there to take it.
pub fn home() -> bool { [1, 0].map(|down| send_panel(&[u32::from_le_bytes(*b"IDKY"), 0x0C | 0x40 << 16, down, 0, 0]))[0] }

/// A sample of a motion sensor for iOS (motion.rs); false while iOS is not there to take it.
pub fn sensor(kind: u32, v: [f32; 3]) -> bool {
    send_panel(&[u32::from_le_bytes(*b"IDSN"), kind, v[0].to_bits(), v[1].to_bits(), v[2].to_bits()])
}

/// Which way the phone is turned in space, how fast it turns and how it is moved, for iOS's wallpapers (motion.rs).
pub fn device_motion(v: [f32; 10]) -> bool {
    let mut w = [0; 12];
    w[0] = u32::from_le_bytes(*b"IDDM");
    for (to, v) in w[1..].iter_mut().zip(v) { *to = v.to_bits(); }
    send_panel(&w)
}

/// The words of a network for androk (its net.rs, Link) from Android's line about it.
#[cfg(any(target_os = "android", test))]
fn network_words(s: &str) -> Option<Vec<u32>> {
    let p: Vec<&str> = s.splitn(8, ' ').collect();
    let n = |i: usize| p.get(i)?.parse::<i32>().ok().map(|v| v as u32);
    let ip = |s: &str| s.parse::<std::net::Ipv4Addr>().ok().map(|a| u32::from_le_bytes(a.octets()));
    let (a, prefix) = p.get(2)?.split_once('/')?;
    let (text, mut name) = (p.get(7)?.as_bytes(), [0u8; 32]);
    let len = text.len().min(32);
    name[..len].copy_from_slice(&text[..len]);
    let mut w = vec![u32::from_le_bytes(*b"IDNT"), n(0)?, n(1)?, ip(a)?, prefix.parse().ok()?, ip(p[3])?, n(4)?, n(5)?, n(6)?, len as u32];
    w.extend(name.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())));
    Some(w)
}

/// Frames of iOS that reached the screen, and what draws them, for the line of the "Frame rate" switch.
pub static FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// FRAMES when this iOS started, and when the first after that came.
static BEFORE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static FIRST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
/// Whether iOS has its own screen up. Its first pictures are black with a small logo, a dozen of them, and stay for minutes at
/// a phone's first start: testers took that for a crash. The Lock Screen moves and is past `few` at once.
pub fn has_picture() -> bool {
    let n = FRAMES.load(Relaxed).wrapping_sub(BEFORE.load(Relaxed));
    let mut first = FIRST.lock().unwrap();
    if n == 0 { *first = None; return false; }
    // shortcut: counts pictures, does not look at them; ask the GPU host for their brightness when an iOS stands still at fewer.
    past(n, first.get_or_insert_with(std::time::Instant::now).elapsed().as_secs())
}
fn past(pictures: u32, secs: u64) -> bool { pictures >= 24 || secs >= 240 }
static DRIVER: Mutex<String> = Mutex::new(String::new());
/// Whether iOS's screen is in front (not one of the app's own pages).
pub static IN_FRONT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn short_name(what: &str) -> String { if what.starts_with("the phone's driver") { "System".into() } else { what.trim_start_matches("driver ").into() } }

#[cfg(any(target_os = "android", test))]
fn meter_line(frames: u32, ms: u128, driver: &str) -> String {
    let fps = (frames as f32 * 1000.0 / ms.max(1) as f32).round();
    // iOS draws only what changes: a still screen has no rate.
    format!("{} · {}", if frames == 0 { "Still".into() } else { format!("{fps} FPS") }, if driver.is_empty() { "CPU" } else { driver })
}

/// The frame rate and the GPU driver over iOS's screen, each second, while the switch is on.
#[cfg(target_os = "android")]
fn meter() {
    let mut shown = false;
    while busy() {
        let (n, t) = (FRAMES.load(Relaxed), std::time::Instant::now());
        std::thread::sleep(std::time::Duration::from_secs(1));
        let on = IN_FRONT.load(Relaxed) && setting("fps", false);
        if on { crate::android::overlay(&meter_line(FRAMES.load(Relaxed).wrapping_sub(n), t.elapsed().as_millis(), &DRIVER.lock().unwrap())); }
        else if shown { crate::android::overlay(""); }
        shown = on;
    }
    if shown { crate::android::overlay(""); }
}

/// The phone's battery and network to iOS while it runs: the battery when the percent, the charger or the
/// socket changed, and every minute for the rest; the network when it is another one or its signal moved.
#[cfg(target_os = "android")]
fn phone_link() {
    let (mut last, mut left) = (String::new(), 0);
    let (mut net, mut rings) = (String::new(), true); // iOS starts at ring
    let mut gone: Option<std::time::Instant> = None; // since when Android has no network
    let mut heat = String::new();
    while busy() {
        if let Some(h) = crate::android::heat().filter(|h| *h != heat) {
            if let Some((hot, saving)) = h.split_once(' ') { log::info!("phone: heat {hot} of 6{}", if saving == "1" { ", saving power" } else { "" }); }
            heat = h;
        }
        follow_screen();
        crate::android::front(None);
        let there = TOUCH.lock().unwrap().is_some();
        if !there { (last, net) = Default::default(); rings = true; }
        // The ring switch is Android's ring mode: the telephony page's Ringer key, down at ring.
        let now = crate::android::rings();
        if there && now != rings && send_panel(&[u32::from_le_bytes(*b"IDKY"), 0x0B | 0x2E << 16, now as u32, 0, 0]) { rings = now; }
        // From one Wi-Fi to the next Android has none for a moment. Apps told so say that there is no Internet, and some keep
        // to it; so iOS hears of it after 15 s, as in iDroid.
        let now = crate::android::network();
        gone = if now.as_ref().is_some_and(|s| s.starts_with("0 ")) { gone.or_else(|| Some(std::time::Instant::now())) } else { None };
        let soon = gone.is_some_and(|t| t.elapsed().as_secs() < 15) && !net.is_empty();
        if let Some(s) = now.filter(|s| there && !soon && *s != net) {
            if network_words(&s).is_some_and(|w| send_panel(&w)) { net = s; }
        }
        if !there {}
        else if let Some(s) = crate::android::battery() {
            let key = s.split(' ').take(4).collect::<Vec<_>>().join(" ");
            let v: Vec<u32> = s.split(' ').filter_map(|n| n.parse::<i32>().ok()).map(|n| n as u32).collect();
            if v.len() == 9 && (key != last || left == 0) && send_panel(&[&[u32::from_le_bytes(*b"IDBT")], &v[..]].concat()) { last = key; left = 30; }
        }
        left = i32::max(left - 1, 0);
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    crate::android::front(None);
}

/// Takes the newest frame, if one came since the last call.
pub fn take_frame() -> Option<Screen> { SCREEN.lock().unwrap().take() }

/// Reads frames from the panel socket while iOS runs, connecting again when backboardd restarts.
fn watch(path: PathBuf) {
    use std::io::Read;
    TOUCHED.store(false, Relaxed);
    BRIGHTNESS.store(0, Relaxed);
    while busy() {
        let Ok(mut c) = std::os::unix::net::UnixStream::connect(&path) else { std::thread::sleep(std::time::Duration::from_millis(250)); continue };
        *TOUCH.lock().unwrap() = c.try_clone().ok();
        let mut h = [0u8; 16];
        while c.read_exact(&mut h).is_ok() {
            let v = |i: usize| u32::from_le_bytes(h[i * 4..i * 4 + 4].try_into().unwrap());
            let (w, hh, seq) = (v(1), v(2), v(3));
            if v(0) == u32::from_le_bytes(*b"IDSR") { if w == 4 { display_power(hh == 1); } else if w == 6 { brightness(hh); } else { crate::motion::want(w, hh); } continue; }
            if v(0) != u32::from_le_bytes(*b"IDFB") || w == 0 || hh == 0 || w > 8192 || hh > 8192 { break; }
            let mut px = vec![0u8; (w * hh * 4) as usize];
            if c.read_exact(&mut px).is_err() { break; }
            FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            *SCREEN.lock().unwrap() = Some(Screen { w, h: hh, seq, px });
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ipad_picture_is_centered_in_the_phone_window() {
        assert_eq!(super::fit_ipad(1080, 2400), (0, 480, 1080, 1440));
        assert_eq!(super::fit_ipad(1000, 1200), (50, 0, 900, 1200));
        assert_eq!(super::fit_ipad(1620, 2160), (0, 0, 1620, 2160));
    }

    #[test]
    fn duo_keeps_its_ratio_or_matches_the_window_in_both_orientations() {
        assert_eq!(super::duo_size((1080, 2400), 3, false), (626, 890, 3));
        assert_eq!(super::duo_size((1080, 2400), 3, true), (614, 1365, 3));
        assert_eq!(super::duo_size((2400, 1080), 3, true), (614, 1365, 3));
        assert_eq!(super::duo_size((1080, 2400), 2, true), (626, 1391, 2));
        assert_eq!(super::duo_size((0, 0), 2, true), (626, 890, 2));
    }
    /// A Mali-G720 stood at 12 black pictures while iOS went on starting.
    #[test]
    fn a_removed_ios_leaves_the_rest() {
        let dir = std::env::temp_dir().join(format!("androi-remove-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("root/private/var")).unwrap();
        for f in ["prepared", "kept", "root/private/var/x"] { std::fs::write(dir.join(f), b"").unwrap(); }
        super::remove(&dir).unwrap();
        assert!(!dir.join("root").exists() && !dir.join("prepared").exists() && dir.join("kept").exists());
        assert!(super::remove(&dir).is_err()); // nothing there
        for _ in 0..100 { if !dir.join(super::GONE).exists() { break; } std::thread::sleep(std::time::Duration::from_millis(20)); }
        assert!(!dir.join(super::GONE).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_boot_logo_is_no_screen() { use super::past; assert!(!past(12, 90) && past(24, 1) && past(12, 240)); }

    #[test]
    fn a_program_that_left_its_group_ends_too() {
        let dir = std::env::temp_dir().join(format!("androi-left-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = format!("left-{}", std::process::id());
        std::os::unix::fs::symlink("/bin/sh", dir.join(&name)).unwrap(); // not sleep: uutils' ends when its name is another
        let mut cmd = std::process::Command::new(dir.join(&name));
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut c = cmd.args(["-c", "read x"]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        let find = || super::processes(&[&name]);
        while find().is_empty() { std::thread::yield_now(); } // between fork and exec it is still this test
        assert_eq!((find(), super::processes(&["left"])), (vec![c.id() as i32], vec![]));
        super::end_all(&[&name]);
        assert_eq!(std::os::unix::process::ExitStatusExt::signal(&c.wait().unwrap()), Some(libc::SIGKILL));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn our_network_service_comes_first() {
        let root = std::env::temp_dir().join(format!("androi-net-{}", std::process::id()));
        let dir = root.join("private/var/preferences/SystemConfiguration");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("preferences.plist");
        assert!(super::network_service(&root).is_none() && !p.exists()); // before the first boot
        std::fs::write(&p, r#"<plist version="1.0"><dict><key>CurrentSet</key><string>/Sets/S</string><key>NetworkServices</key><dict><key>W</key><dict/></dict>
            <key>Sets</key><dict><key>S</key><dict><key>Network</key><dict><key>Global</key><dict><key>IPv4</key><dict><key>ServiceOrder</key><array><string>W</string></array></dict></dict></dict></dict></dict></dict></plist>"#).unwrap();
        for _ in 0..2 {
            super::network_service(&root).unwrap();
            let d = plist::Value::from_file(&p).unwrap().into_dictionary().unwrap();
            let net = d["Sets"].as_dictionary().unwrap()["S"].as_dictionary().unwrap()["Network"].as_dictionary().unwrap();
            let order = net["Global"].as_dictionary().unwrap()["IPv4"].as_dictionary().unwrap()["ServiceOrder"].as_array().unwrap();
            assert_eq!(order.iter().map(|s| s.as_string().unwrap()).collect::<Vec<_>>(), ["416E6472-6F69-4E65-7477-6F726B303031", "W"]);
            assert_eq!(d["NetworkServices"].as_dictionary().unwrap().len(), 2);
            assert_eq!(net["Service"].as_dictionary().unwrap().len(), 1);
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_lost_device_is_seen_once_and_only_in_whole_lines() {
        let f = std::env::temp_dir().join(format!("androi-lost-{}", std::process::id()));
        let mut at = 0;
        let mut look = |text: &str| { std::fs::write(&f, text).unwrap(); super::device_lost(&f, &mut at) };
        assert!(!look("up\nwas lost (rt-dev"));
        assert!(look("up\nwas lost (rt-device-lost)\n"));
        assert!(!look("up\nwas lost (rt-device-lost)\nlost in flight (rt-device-lost-in-flight)\n"));
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn the_phone_tells_its_network_and_rate() {
        let w = super::network_words("5 1 10.20.30.40/29 10.20.30.41 0 0 0 by.U Telkomsel").unwrap();
        assert_eq!((w.len(), &w[..5], w[9], w[10]), (18, &[u32::from_le_bytes(*b"IDNT"), 5, 1, u32::from_le_bytes([10, 20, 30, 40]), 29][..], 14, u32::from_le_bytes(*b"by.U")));
        assert_eq!(super::network_words("0 0 0.0.0.0/0 0.0.0.0 0 0 0 ").unwrap()[1], 0);
        assert_eq!(super::network_words(""), None);
        assert_eq!((super::fastest("Adreno (TM) 710", true), super::fastest("Adreno (TM) 710", false), super::fastest("Adreno (TM) 825", true)), (60, 120, 120));
        assert_eq!(["Adreno (TM) 618", "Adreno (TM) 619", "Adreno (TM) 650", "Adreno (TM) 730", "Mali-G615 MC6", ""].map(|g| super::fastest(g, true)), [60, 60, 120, 120, 120, 120]);
        assert_eq!((super::turnip_env("Adreno (TM) 710"), super::turnip_env("Adreno (TM) 825"), super::turnip_env("")), ("TU_DEBUG=sysmem,noubwc", "TU_DEBUG=noubwc", "TU_DEBUG=noubwc"));
        assert_eq!((super::meter_line(60, 1004, "Turnip"), super::meter_line(0, 1000, "")), ("60 FPS · Turnip".into(), "Still · CPU".into()));
        assert_eq!((super::short_name("the phone's driver, Vulkan 1.3 adapter"), super::short_name("driver Turnip v26")), ("System".into(), "Turnip v26".into()));
        assert_eq!(super::short_name("PanVK"), "PanVK".to_string());
        assert_eq!((super::next_in(&[0, 1, 2, 4, 3], 2), super::next_in(&[0, 1, 2, 4, 3], 4), super::next_in(&[0, 1], 9)), (4, 3, 0));
    }

    #[test]
    fn pruned_jobs_start_on_demand() {
        let dir = std::env::temp_dir().join(format!("androi-prune-{}", std::process::id()));
        let xpc = dir.join("System/Library/xpc");
        std::fs::create_dir_all(&xpc).unwrap();
        let job = |l: &str| format!("<key>/{l}.plist</key><dict><key>Label</key><string>{l}</string><key>RunAtLoad</key><true/><key>MachServices</key><dict><key>{l}</key><true/></dict></dict>");
        std::fs::write(xpc.join("launchd.plist"), format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>LaunchDaemons</key><dict>{}{}{}</dict></dict></plist>",
            job("com.apple.SpringBoard"), job("com.apple.watchdogd"), job("com.apple.siriinferenced"))).unwrap();
        for _ in 0..2 {
            super::prune_launchd(&dir).unwrap();
            let v = plist::Value::from_file(xpc.join("launchd.plist")).unwrap();
            let jobs = v.as_dictionary().unwrap()["LaunchDaemons"].as_dictionary().unwrap();
            let runs = |l: &str| jobs.get(&format!("/{l}.plist")).map(|j| j.as_dictionary().unwrap().contains_key("RunAtLoad"));
            assert_eq!((runs("com.apple.SpringBoard"), runs("com.apple.watchdogd"), runs("com.apple.siriinferenced")), (Some(true), None, Some(false)));
            assert!(jobs["/com.apple.siriinferenced.plist"].as_dictionary().unwrap().contains_key("MachServices"));
            assert!(!jobs.contains_key("/System/Library/LaunchDaemons/com.androi.lsrebuild.plist"));
        }
        let core = dir.join("System/Library/CoreServices");
        std::fs::create_dir_all(&core).unwrap();
        let mut version = plist::Dictionary::new();
        version.insert("ProductBuildVersion".into(), "22H401".into());
        plist::Value::Dictionary(version).to_file_binary(core.join("SystemVersion.plist")).unwrap();
        super::prune_launchd(&dir).unwrap();
        let plist = plist::Value::from_file(xpc.join("launchd.plist")).unwrap();
        let jobs = plist.as_dictionary().unwrap()["LaunchDaemons"].as_dictionary().unwrap();
        let installer = jobs["/System/Library/LaunchDaemons/com.androi.lsrebuild.plist"].as_dictionary().unwrap();
        assert_eq!(installer["RunAtLoad"].as_boolean(), Some(true));
        assert_eq!(installer["ProgramArguments"].as_array().unwrap()[0].as_string(), Some("/usr/libexec/peakpowermanagerd"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn each_boot_drops_the_kept_list_of_cameras() {
        let root = std::env::temp_dir().join(format!("androi-volatile-{}", std::process::id()));
        let prefs = root.join("private/var/mobile/Library/Preferences");
        std::fs::create_dir_all(&prefs).unwrap();
        for f in ["com.apple.cameracapture.volatile.plist", "com.apple.camera.plist"] { std::fs::write(prefs.join(f), "x").unwrap(); }
        super::first_boot_done(&root);
        let left = ["com.apple.cameracapture.volatile.plist", "com.apple.camera.plist"].map(|f| prefs.join(f).exists());
        let flags = plist::Value::from_file(root.join("private/var/preferences/FeatureFlags/Domain/ReplayKit.plist")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(left, [false, true]);
        assert_eq!(flags.as_dictionary().unwrap()["recordingHEVC"].as_dictionary().unwrap()["Enabled"].as_boolean(), Some(false));
    }

    #[test]
    fn timezone_utc_link_is_reset_each_boot() {
        let root = std::env::temp_dir().join(format!("androi-tz-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let tz = root.join("private/var/db/timezone");
        std::fs::create_dir_all(&tz).unwrap();
        let localtime = tz.join("localtime");
        std::fs::write(&localtime, "not the UTC link").unwrap();
        for _ in 0..2 { // On its second boot the guest already has a symlink.
            super::reset_timezone(&root).unwrap();
            assert_eq!(std::fs::read_link(&localtime).unwrap(), std::path::Path::new("/usr/share/zoneinfo/UTC"));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn another_screen_drops_what_ios_kept_of_the_last() {
        assert_eq!((super::fit(1, 0, (0, 0), 0), super::fit(1, 0, (1600, 2560), 0)), ((414, 896, 2), (414, 896, 2))); // the XR's own
        assert_eq!((super::fit(1, 0, (1080, 2400), 0), super::fit(2, 0, (1080, 2400), 0), super::fit(2, 0, (1220, 2712), 0)), ((414, 920, 2), (360, 800, 3), (390, 866, 3)));
        assert_eq!((super::fit(0, 320, (1080, 2400), 0), super::fit(1, 7, (720, 1600), 0)), ((320, 712, 2), (360, 800, 2)));
        assert_eq!(super::fit(3, 0, (1080, 2400), 0), (414, 920, 1));
        assert_eq!((super::gap(2400, 0), super::gap(2400, 72), super::gap(320, 72), super::gap(0, 72)), (66, 72, 20, 0));
        assert_eq!([0, 1, 32, 48].map(|n| super::gap_for(n, 2400)), [0, 66, 96, 144]);
        assert_eq!((super::fit(2, 0, (1080, 2400), 72), super::fit(1, 0, (1440, 3120), 87)), ((360, 780, 3), (414, 896, 2))); // the S25 Ultra keeps an iPhone's shape
        assert_eq!([(3, true), (3, false), (4, false), (2, false), (9, true)].map(|(q, i)| super::offered(q, i)), [3, 1, 0, 2, 1]);
        let root = std::env::temp_dir().join(format!("androi-screen-{}", std::process::id()));
        let kept = root.join("private/var/containers/Shared/SystemGroup/systemgroup.com.apple.mobilegestaltcache/Library/Caches/com.apple.MobileGestalt.plist");
        let prefs = root.join("private/var/mobile/Library/Preferences");
        for d in [kept.parent().unwrap(), &prefs] { std::fs::create_dir_all(d).unwrap(); }
        std::fs::write(&kept, "").unwrap();
        let blurs = || plist::Value::from_file(prefs.join("com.apple.Accessibility.plist")).ok().map(|v| !v.into_dictionary().unwrap()["EnhancedBackgroundContrastEnabled"].as_boolean().unwrap());
        super::screen_changed(&root, "828x1792@2", false).unwrap(); // a root as it is today
        assert!(kept.exists() && blurs().is_none());
        super::screen_changed(&root, "828x1792@2", true).unwrap();
        assert!(kept.exists() && blurs() == Some(false));
        super::screen_changed(&root, "786x1704@2 island", false).unwrap();
        assert!(!kept.exists() && blurs() == Some(true));
        std::fs::write(&kept, "").unwrap();
        super::screen_changed(&root, "786x1704@2 island", false).unwrap();
        assert!(kept.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_guess_comes_where_the_screen_has_a_refresh_for_it() {
        let hz120 = 8_333_333;
        assert_eq!([8_300_000, 12_000_000, 16_666_666, 25_000_000, 200_000_000, -5].map(|b| super::guess_after(b, hz120)), [None, None, Some(8_333_333), Some(12_500_000), None, None]);
        assert_eq!(super::guess_after(16_666_666, 16_666_666), None); // 60 pictures on a 60 Hz screen
    }

    #[test]
    fn a_look_is_written_once_and_leaves_the_rest() {
        let root = std::env::temp_dir().join(format!("androi-looks-{}", std::process::id()));
        let read = |f: &str| plist::Value::from_file(root.join("private/var/mobile/Library/Preferences").join(f)).ok().map(|v| v.into_dictionary().unwrap());
        let (a, d) = ("com.apple.Accessibility.plist", "com.apple.uikitservices.userInterfaceStyleMode.plist");
        super::looks(&root, [false; 4]).unwrap(); // nobody touched them
        assert!(read(a).is_none());
        super::looks(&root, [false, true, false, true]).unwrap();
        let t = read(a).unwrap();
        assert_eq!((t.len(), t["ReduceMotionEnabled"].as_boolean(), read(d).unwrap()["UserInterfaceStyleMode"].as_signed_integer()), (1, Some(true), Some(2)));
        std::fs::remove_file(root.join("private/var/mobile/Library/Preferences").join(a)).unwrap(); // changed in iOS
        super::looks(&root, [false, true, false, false]).unwrap();
        assert!(read(a).is_none() && read(d).unwrap()["UserInterfaceStyleMode"].as_signed_integer() == Some(1));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn kept_icons_go_once() {
        let root = std::env::temp_dir().join(format!("androi-icons-{}", std::process::id()));
        let kept = root.join("private/var/containers/Shared/SystemGroup/systemgroup.com.apple.lsd.iconscache/Library/Caches/com.apple.IconsCache");
        super::icons(&root).unwrap(); // an iOS that has drawn none
        std::fs::remove_dir_all(&root).unwrap();
        for left in [false, true] {
            std::fs::create_dir_all(kept.join("3C3B")).unwrap();
            super::icons(&root).unwrap();
            assert_eq!(kept.exists(), left);
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn dictation_status_is_filled_in_once() {
        let root = std::env::temp_dir().join(format!("androi-siri-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        super::first_boot_done(&root);
        let p = root.join("private/var/mobile/Library/Preferences/com.apple.assistant.support.plist");
        let read = || plist::Value::from_file(&p).unwrap().into_dictionary().unwrap();
        assert!(read()["Offline Dictation Status"].as_dictionary().unwrap().is_empty());
        // What iOS wrote since stays, with the rest of the file.
        let mut d = read();
        d["Offline Dictation Status"].as_dictionary_mut().unwrap().insert("en-US".into(), true.into());
        d.insert("Dictation Enabled".into(), true.into());
        plist::Value::Dictionary(d.clone()).to_file_binary(&p).unwrap();
        super::first_boot_done(&root);
        assert_eq!(read(), d);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn stages_a_system_app_into_a_bundle_container() {
        let root = std::env::temp_dir().join(format!("androi-stage-{}", std::process::id()));
        let app = root.join("private/var/staged_system_apps/Notes.app");
        std::fs::create_dir_all(&app).unwrap();
        let mut d = plist::Dictionary::new();
        d.insert("CFBundleIdentifier".into(), "com.apple.mobilenotes".into());
        plist::Value::Dictionary(d).to_file_binary(app.join("Info.plist")).unwrap();
        super::stage_system_apps(&root);
        let dirs: Vec<_> = std::fs::read_dir(root.join("private/var/containers/Bundle/Application")).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(dirs.len(), 1);
        assert!(dirs[0].join("Notes.app/Info.plist").is_file());
        let meta = std::fs::read_to_string(dirs[0].join(".com.apple.mobile_container_manager.metadata.plist")).unwrap();
        assert!(meta.contains("com.apple.mobilenotes") && meta.contains(dirs[0].file_name().unwrap().to_str().unwrap()));
        assert!(!app.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
