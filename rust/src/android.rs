//! Android glue over JNI: everything Rust cannot do itself is a small method on MainActivity.
use jni::objects::{JObject, JValue};
use jni::{jni_sig, jni_str, Env};
use std::sync::atomic::{AtomicUsize, Ordering};

type JResult<T> = jni::errors::Result<T>;

static VM: AtomicUsize = AtomicUsize::new(0);
static ACT: AtomicUsize = AtomicUsize::new(0);

pub fn init(app: &winit::platform::android::activity::AndroidApp) {
    VM.store(app.vm_as_ptr() as usize, Ordering::Release);
    ACT.store(app.activity_as_ptr() as usize, Ordering::Release);
}

/// Runs `f` with a JNI env and the activity, in a local frame so references never pile up.
fn with_env<T>(f: impl FnOnce(&mut Env, &JObject) -> JResult<T>) -> Option<T> {
    let vm = VM.load(Ordering::Acquire);
    if vm == 0 { return None; }
    let vm = unsafe { jni::JavaVM::from_raw(vm as *mut jni::sys::JavaVM) };
    let r: JResult<T> = vm.attach_current_thread(|env| {
        env.with_local_frame(32, |env| {
            let act = unsafe { JObject::from_raw(env, ACT.load(Ordering::Acquire) as jni::sys::jobject) };
            f(env, &act)
        })
    });
    r.map_err(|e| log::warn!("jni: {e}")).ok()
}

fn jstr<'a>(env: &mut Env<'a>, s: &str) -> JResult<JObject<'a>> { Ok(env.new_string(s)?.into()) }

/// Calls a `void name(String)` method of MainActivity.
fn call_s(name: &'static jni::strings::JNIStr, arg: &str) -> bool {
    with_env(|env, act| {
        let a = jstr(env, arg)?;
        env.call_method(act, name, jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&a)])?;
        Ok(())
    }).is_some()
}

/// Calls a `String name()` method of MainActivity; None for null.
fn get_s(name: &'static jni::strings::JNIStr) -> Option<String> {
    with_env(|env, act| {
        let s = env.call_method(act, name, jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        if s.is_null() { return Ok(None); }
        Ok(Some(env.cast_local::<jni::objects::JString>(s)?.to_string()))
    }).flatten()
}

pub fn sdk() -> i32 {
    with_env(|env, _| env.get_static_field(jni_str!("android/os/Build$VERSION"), jni_str!("SDK_INT"), jni_sig!("I"))?.i()).unwrap_or(0)
}

/// Starts the firmware download, or goes on from where Stop left it (DownloadService, HTTP ranges).
pub fn start_download(url: &str) -> bool { call_s(jni_str!("startDownload"), url) }
/// Android lets the app go on behind other apps, and with the screen off.
pub fn preparing(on: bool) -> bool { call_s(jni_str!("preparing"), if on { "on" } else { "" }) }
/// "status done total" (status: 1 waiting for the network, 2 running, 4 stopped, 8 done, 16 failed), or None with no download.
pub fn download_state() -> Option<(i32, u64, u64)> {
    let s = get_s(jni_str!("downloadState"))?;
    let v: Vec<i64> = s.split_whitespace().filter_map(|p| p.parse().ok()).collect();
    (v.len() == 3).then(|| (v[0] as i32, v[1].max(0) as u64, v[2].max(0) as u64))
}
/// Back on Home: to the background like the Home button. Finishing the activity would leave the
/// process (download, preparation) running, and winit cannot make a second event loop in it.
/// System bars hidden while iOS starts (`keep_nav`: the navigation bar stays), or shown again.
pub fn immersive(on: bool, keep_nav: bool) {
    if !on && crate::ios_window::own() { return show_bars(); }
    call_s(jni_str!("immersive"), if !on { "" } else if keep_nav { "nav" } else { "all" });
    front(Some(on));
}
/// iOS is in front, or no longer (None: as it was). The phone's screen then stays on while iOS's is, and iOS's Lock
/// Screen stands before Android's: with a passcode in iOS, or no lock in Android to go around. Never when the phone's
/// screen went off and iOS did not lock with it, and never for this app's own pages, which can remove the passcode.
pub fn front(on: Option<bool>) {
    let mut n = FRONT.lock().unwrap();
    n.0 = on.unwrap_or(n.0);
    let how = match (n.0 && crate::ios::running(), crate::ios::awake()) {
        (false, _) => "",
        (_, true) if screen_off() => "",
        (_, awake) => match (crate::ios::has_passcode(), awake) { (true, true) => "on code", (true, false) => "code", (false, true) => "on open", (false, false) => "open" },
    };
    if how != n.1 { n.1 = how; call_s(jni_str!("front"), how); }
}
pub fn open_ios(keep_nav: bool) { call_s(jni_str!("openIos"), if keep_nav { "nav" } else { "" }); }
pub fn close_ios(show: bool) { call_s(jni_str!("closeIos"), if show { "show" } else { "" }); }
static FRONT: std::sync::Mutex<(bool, &str)> = std::sync::Mutex::new((false, ""));
/// The same for iOS's own window, which was told nothing yet.
pub fn front_anew() { FRONT.lock().unwrap().1 = "?"; front(Some(true)); }
/// The system bars of the app's own window are back; what iOS's own has stays.
pub fn show_bars() { call_s(jni_str!("immersive"), ""); }
pub fn screen_off() -> bool { get_s(jni_str!("screenOff")).is_some() }
pub fn to_back() { call_s(jni_str!("toBack"), ""); }
/// Opens Androi again in a new process and ends this one.
pub fn restart() { call_s(jni_str!("restart"), ""); }
pub fn cancel_download() { call_s(jni_str!("cancelDownload"), ""); }
/// Stop: keeps the downloaded part.
pub fn pause_download() { call_s(jni_str!("pauseDownload"), ""); }
/// Where the downloaded firmware is.
/// The newest release's version if it is newer than this app; empty if not, None without an answer.
pub fn newer_version() -> Option<String> { get_s(jni_str!("newerVersion")) }
pub fn firmware_path() -> Option<String> { get_s(jni_str!("firmwarePath")) }
/// Opens a picked document (content URI) as a file; the caller owns the descriptor.
pub fn open_uri(uri: &str) -> Option<std::fs::File> {
    use std::os::fd::FromRawFd;
    let fd = with_env(|env, act| {
        let a = jstr(env, uri)?;
        env.call_method(act, jni_str!("openFd"), jni_sig!("(Ljava/lang/String;)I"), &[JValue::Object(&a)])?.i()
    })?;
    (fd >= 0).then(|| unsafe { std::fs::File::from_raw_fd(fd) })
}
/// Opens the system file picker for an .ipsw; the answer arrives through `picked_ipsw`.
pub fn pick_ipsw() { call_s(jni_str!("pickIpsw"), ""); }
/// "name\tsize\turi" of the IPSW picked since the last call.
pub fn picked_ipsw() -> Option<(String, u64, String)> {
    let s = get_s(jni_str!("pickedIpsw"))?;
    let mut it = s.splitn(3, '\t');
    Some((it.next()?.to_string(), it.next()?.parse::<i64>().ok()?.max(0) as u64, it.next()?.to_string()))
}
/// The launcher shortcut asked for Settings since the last call.
pub fn open_settings() -> bool { get_s(jni_str!("openSettings")).is_some() }
pub fn pick_driver(dir: &str) { call_s(jni_str!("pickDriver"), dir); }
/// Opens the system file picker for an .ipa; its URI arrives through `picked_ipa`.
pub fn pick_ipa() { call_s(jni_str!("pickIpa"), ""); }
pub fn picked_ipa() -> Option<String> { get_s(jni_str!("pickedIpa")) }
/// The driver imported since the last call: its name, "" when the zip held none.
pub fn picked_driver() -> Option<String> { get_s(jni_str!("pickedDriver")) }
pub fn wifi_named() -> bool { get_s(jni_str!("wifiNamed")).is_some() }
pub fn ask_wifi_name() { call_s(jni_str!("askWifiName"), ""); }
/// Whether iOS may use the camera. `ask`: the user is asked when it may not.
pub fn camera_allowed(ask: bool) -> bool {
    let yes = get_s(jni_str!("cameraAllowed")).is_some();
    if !yes && ask { call_s(jni_str!("askCamera"), ""); }
    yes
}
/// How many quarters of a turn the screen is from the device's own upright, which its sensors go by.
pub fn screen_turns() -> u32 { get_s(jni_str!("screenTurns")).and_then(|s| s.parse().ok()).unwrap_or(0) }
/// Not on silent or vibrate.
pub fn rings() -> bool { get_s(jni_str!("rings")).is_some() }
/// Whether iOS may listen. `ask`: the user is asked when it may not.
pub fn mic_allowed(ask: bool) -> bool {
    let yes = get_s(jni_str!("micAllowed")).is_some();
    if !yes && ask { call_s(jni_str!("askMic"), ""); }
    yes
}
/// BatteryManager's reading: percent, status, plugged, present, 0.1 °C, mV, mA, mAh, cycles.
pub fn battery() -> Option<String> { get_s(jni_str!("battery")) }
/// "heat saving": how hot the phone is (0 to 6), and 1 while it saves power.
pub fn heat() -> Option<String> { get_s(jni_str!("heat")) }
/// The country the phone is in, as two letters.
pub fn country() -> Option<String> { get_s(jni_str!("country")) }
pub fn language() -> Option<String> { get_s(jni_str!("language")) }
/// The network the phone uses: "kind metered address/prefix router dBm MHz Mbit/s name".
pub fn network() -> Option<String> { get_s(jni_str!("network")) }
/// The phone's motor: "tap <strength> <Hz>", "hold <strength>" or "rest".
pub fn vibrate(what: &str) { call_s(jni_str!("vibrate"), what); }
/// The LED beside camera `id`, 0 (off) to 255, while no app has that camera open.
pub fn torch(id: &str, level: u8) { call_s(jni_str!("torch"), &format!("{level} {id}")); }
/// A small line over iOS's screen; "" takes it away.
pub fn overlay(text: &str) { call_s(jni_str!("overlay"), text); }
/// The phone's media volume: its step and the highest one.
pub fn media_volume() -> Option<(i32, i32)> {
    let s = get_s(jni_str!("mediaVolume"))?;
    let (step, max) = s.split_once(' ')?;
    Some((step.parse().ok()?, max.parse().ok()?))
}
pub fn set_media_volume(step: i32) { call_s(jni_str!("setMediaVolume"), &step.to_string()); }
/// 0..1, for iOS's window; Android's own setting stays.
pub fn brightness(level: f32) { call_s(jni_str!("brightness"), &level.to_string()); }
/// The phone's own volume, while iOS is not on screen.
pub fn volume(up: bool) { call_s(jni_str!("volume"), if up { "up" } else { "down" }); }
pub fn share_text(t: &str) { call_s(jni_str!("shareText"), t); }
/// A small HTTPS GET through Java (Rust has no HTTP client here): the firmware's key.
pub fn fetch(url: &str) -> std::io::Result<Vec<u8>> {
    with_env(|env, act| {
        let a = jstr(env, url)?;
        let s = env.call_method(act, jni_str!("fetchText"), jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"), &[JValue::Object(&a)])?.l()?;
        if s.is_null() { return Ok(None); }
        Ok(Some(env.cast_local::<jni::objects::JString>(s)?.to_string()))
    }).flatten().map(String::into_bytes).ok_or_else(|| std::io::Error::other(format!("download failed: {url}")))
}
/// A download into a file, through Java too.
pub fn fetch_file(url: &str, to: &std::path::Path) -> std::io::Result<()> {
    let failed = with_env(|env, act| {
        let a = jstr(env, &format!("{url}\n{}", to.display()))?;
        let s = env.call_method(act, jni_str!("fetchFile"), jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"), &[JValue::Object(&a)])?.l()?;
        Ok(env.cast_local::<jni::objects::JString>(s)?.to_string())
    }).unwrap_or_else(|| "no answer from Java".into());
    if failed.is_empty() { Ok(()) } else { Err(std::io::Error::other(format!("the download failed ({failed})"))) }
}
/// A small picture of the first frame of what is at `url`, as a PNG.
pub fn preview(url: &str, to: &std::path::Path) -> std::io::Result<()> {
    let (w, h) = crate::gallery::PIC;
    ask(jni_str!("preview"), &format!("{url}\n{}\n{w}\n{h}", to.display()))
}
/// All of these statements in a database, or none.
pub fn sqlite(db: &std::path::Path, statements: &[String]) -> std::io::Result<()> { ask(jni_str!("sqlite"), &format!("{}\n{}", db.display(), statements.join("\n"))) }
/// Calls a `String name(String)` method of MainActivity that answers what went wrong.
fn ask(name: &'static jni::strings::JNIStr, arg: &str) -> std::io::Result<()> {
    let failed = with_env(|env, act| {
        let a = jstr(env, arg)?;
        let s = env.call_method(act, name, jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"), &[JValue::Object(&a)])?.l()?;
        Ok(env.cast_local::<jni::objects::JString>(s)?.to_string())
    }).unwrap_or_else(|| "no answer from Java".into());
    if failed.is_empty() { Ok(()) } else { Err(std::io::Error::other(failed)) }
}
/// Asks for words to look for; the answer comes through `searched`.
pub fn search(now: &str) { call_s(jni_str!("search"), &format!("{}\n{now}", crate::i18n::tr("Search"))); }
pub fn searched() -> Option<String> { get_s(jni_str!("searched")) }
/// The folder of the app's native files (androk is `libandrok.so` there).
pub fn native_dir() -> Option<String> { get_s(jni_str!("nativeDir")) }
/// Share logs: Java zips the logs in `files/` with this device summary (LogShare).
pub fn share_logs(device: &str) { call_s(jni_str!("shareLogs"), device); }
pub fn open_url(u: &str) { call_s(jni_str!("openUrl"), u); }
/// Opens a page of Android's settings by its intent action.
pub fn settings_page(action: &str) { call_s(jni_str!("settingsPage"), action); }
/// Android's feature flag for its limit on an app's processes, when it is set.
pub fn process_monitor() -> Option<String> { get_s(jni_str!("processMonitor")) }

/// How high Android's own swipe up begins, in pixels.
pub fn gesture_bar() -> Option<u32> { get_s(jni_str!("gestureBar"))?.parse().ok() }

/// Top and bottom system bar insets in pixels, or None while the view is not attached yet.
pub fn system_bar_insets() -> Option<(i32, i32)> {
    with_env(|env, act| {
        let win = env.call_method(act, jni_str!("getWindow"), jni_sig!("()Landroid/view/Window;"), &[])?.l()?;
        let decor = env.call_method(&win, jni_str!("getDecorView"), jni_sig!("()Landroid/view/View;"), &[])?.l()?;
        let ins = env.call_method(&decor, jni_str!("getRootWindowInsets"), jni_sig!("()Landroid/view/WindowInsets;"), &[])?.l()?;
        if ins.is_null() { return Ok(None); }
        let sdk = env.get_static_field(jni_str!("android/os/Build$VERSION"), jni_str!("SDK_INT"), jni_sig!("I"))?.i()?;
        if sdk >= 30 {
            let bars = env.call_static_method(jni_str!("android/view/WindowInsets$Type"), jni_str!("systemBars"), jni_sig!("()I"), &[])?.i()?;
            let cut = env.call_static_method(jni_str!("android/view/WindowInsets$Type"), jni_str!("displayCutout"), jni_sig!("()I"), &[])?.i()?;
            let i = env.call_method(&ins, jni_str!("getInsets"), jni_sig!("(I)Landroid/graphics/Insets;"), &[JValue::Int(bars | cut)])?.l()?;
            let top = env.get_field(&i, jni_str!("top"), jni_sig!("I"))?.i()?;
            let bottom = env.get_field(&i, jni_str!("bottom"), jni_sig!("I"))?.i()?;
            Ok(Some((top, bottom)))
        } else {
            let top = env.call_method(&ins, jni_str!("getSystemWindowInsetTop"), jni_sig!("()I"), &[])?.i()?;
            let bottom = env.call_method(&ins, jni_str!("getSystemWindowInsetBottom"), jni_sig!("()I"), &[])?.i()?;
            Ok(Some((top, bottom)))
        }
    }).flatten()
}
