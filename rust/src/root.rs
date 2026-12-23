//! For phones with root (Magisk, KernelSU, APatch): takes back the speed Android withholds from iOS.
//! One `su` shell does the writing. It keeps what it found, and puts it back when iOS stops, when the
//! phone gets hot, and when this app ends (its input closes then). Android's own heat services and the
//! kernel's and the chip's own limits stay as they are. From 41 °C on the clock steps down by itself: held at
//! the full 3.2 GHz a Poco F7 came to 45 °C, where Android leaves 1.1 GHz and iOS crawls.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// `$R` is "" on a phone, and a folder with a copy of the files in the test. The caps go to every place
/// that can hold one: the governor's file, Xiaomi's (cpu_limits) and Qualcomm's (msm_performance). A
/// place the phone lacks, or that reads another form, refuses the write; `limit_now` tells what came of it.
const TOOLS: &str = r#"
C=$R/sys/devices/system/cpu/cpufreq; K=$R/sys/class/kgsl/kgsl-3d0; saved=
put() { [ -w "$1" ] && read -r o < "$1" && [ "$o" != "$2" ] || return 0
 case "$saved " in *" $1="*) ;; *) saved="$saved $1=$o";; esac; echo "$2" > "$1"; }
undo() { for s in $saved; do echo "${s#*=}" > "${s%%=*}"; done; saved=
 for p in "$C"/policy*; do n=${p##*policy}; eval "s=\$set_$n; set_$n="; [ -n "$s" ] && read -r top < "$p/cpuinfo_max_freq" && [ "$s" != "$top" ] && limit "$p" "$top"; done; }
limit() { n=${1##*policy}; echo "$2" > "$1/scaling_max_freq"; echo "cpu$n $2" > "$R/sys/class/thermal/thermal_message/cpu_limits"
 for m in kernel module; do echo "$n:$2" > "$R/sys/$m/msm_performance/parameters/cpu_max_freq"; done; }
cpu() { for p in "$C"/policy*; do read -r top < "$p/cpuinfo_max_freq" && read -r now < "$p/scaling_max_freq" || continue
 n=${p##*policy}; eval "s=\$set_$n; a=\$ask_$n"; want=$((top * $2 / 100))
 [ "$now" = "${s:-$top}" ] || eval "cap_$n=$now"
 [ "$now" = "${s:-$top}" ] && [ "$want" = "${a:-$top}" ] || { limit "$p" "$want"; read -r now < "$p/scaling_max_freq"
  [ "$now" -ge $((want * 85 / 100)) ] && eval "set_$n=$now; ask_$n=$want"; }
 [ "$1" = 2 ] && [ "$2" = 100 ] && put "$p/scaling_min_freq" "$top"; [ "$1" = 2 ] && [ "$2" != 100 ] && put "$p/scaling_min_freq" "$now"; done; }
gpu() { if [ -d "$K" ]; then put "$K/max_pwrlevel" 0; [ "$1" = 2 ] && put "$K/min_pwrlevel" 0; return; fi
 for d in "$R"/sys/class/devfreq/*mali*; do top=0; read -r l < "$d/available_frequencies" || continue
 for f in $l; do [ "$f" -gt "$top" ] && top=$f; done
 put "$d/max_freq" "$top"; [ "$1" = 2 ] && put "$d/min_freq" "$top"; done; }
cool() { undo; for p in "$C"/policy*; do eval "c=\$cap_${p##*policy}"; [ -n "$c" ] && limit "$p" "$c"; done; }
front() { for i in "$@"; do for g in cpuset cpuctl; do echo "$i" > "$R/dev/$g/top-app/cgroup.procs"; done; done; }
trap undo EXIT; trap exit HUP PIPE TERM
"#;

struct Shell { child: Child, to: Option<ChildStdin>, from: BufReader<ChildStdout> }
impl Shell {
    fn open(program: &str, base: &str) -> Option<Shell> {
        let mut child = Command::new(program).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let (to, from) = (child.stdin.take(), BufReader::new(child.stdout.take()?));
        let mut s = Shell { child, to, from };
        s.ask(&format!("R='{base}'{TOOLS}")).map(|_| s)
    }

    /// Runs `what` and gives what it printed; None once the shell has ended (root refused, or taken away).
    fn ask(&mut self, what: &str) -> Option<String> {
        self.to.as_mut()?.write_all(format!("{what}\necho .\n").as_bytes()).ok()?;
        let mut out = String::new();
        loop {
            let at = out.len();
            if self.from.read_line(&mut out).ok()? == 0 { return None; }
            if out[at..].trim_end() == "." { out.truncate(at); return Some(out); }
        }
    }

    /// Closes its input, on which it puts everything back and ends.
    fn end(&mut self) { self.to = None; let _ = self.child.wait(); }
}
impl Drop for Shell {
    fn drop(&mut self) { self.end(); }
}

/// What the page shows of the access. `Yes` has the root manager's name.
#[derive(Clone, PartialEq, Debug)]
pub enum Access { Unknown, Asking, No, Yes(String) }
static ACCESS: Mutex<Access> = Mutex::new(Access::Unknown);
static SHELL: Mutex<Option<Shell>> = Mutex::new(None);
static NEWS: Mutex<Option<String>> = Mutex::new(None);
pub fn take_news() -> Option<String> { NEWS.lock().unwrap().take() }
pub fn access() -> Access { ACCESS.lock().unwrap().clone() }
fn tell(s: String) { log::info!("root: {s}"); *NEWS.lock().unwrap() = Some(s); }

/// Where the phone's files are: a folder of the app's data on a computer, which must not be changed.
fn base() -> String { if cfg!(target_os = "android") { String::new() } else { crate::data_dir().join("phone").display().to_string() } }

/// "28.1:MAGISKSU" is Magisk.
fn manager(version: &str) -> String {
    let v = version.trim();
    match v.rsplit(':').next().unwrap_or_default() { "" => "Given".into(), "MAGISKSU" => "Magisk".into(), n => n.chars().take(16).collect() }
}

/// Asks for root, unless it is there: the manager shows its question then. Waits for the answer.
pub fn check_now() -> bool {
    let mut shell = SHELL.lock().unwrap();
    let mut look = |s: &mut Shell| s.ask("id -u; su -v").and_then(|o| o.trim_start().strip_prefix("0\n").map(manager));
    let mut name = shell.as_mut().and_then(&mut look);
    if name.is_none() {
        *ACCESS.lock().unwrap() = Access::Asking;
        *shell = Shell::open(if cfg!(target_os = "android") { "su" } else { "sh" }, &base());
        name = shell.as_mut().and_then(&mut look);
        log::info!("root: {name:?}");
    }
    if name.is_none() { *shell = None; }
    let yes = name.is_some();
    *ACCESS.lock().unwrap() = name.map_or(Access::No, Access::Yes);
    yes
}
pub fn check() { std::thread::spawn(check_now); }

fn ask(what: &str) -> Option<String> {
    let mut shell = SHELL.lock().unwrap();
    let out = shell.as_mut()?.ask(what);
    if out.is_none() { *shell = None; *ACCESS.lock().unwrap() = Access::No; }
    out
}

/// Android 12 and newer end iOS's programs beyond 32: lifts that, as the setup's ADB commands do.
pub fn lift_limit() {
    std::thread::spawn(|| {
        ask(&crate::ui::ADB.replace("adb shell ", ""));
        tell(if crate::device::process_limit() { "Android kept its limit on processes" } else { "Android lets iOS run all its programs" }.into());
    });
}

/// Ends the apps Android only keeps in memory, as its own memory cleaner does.
pub fn close_apps() {
    std::thread::spawn(|| {
        let was = available_mb();
        if ask("am kill-all").is_none() { return; }
        std::thread::sleep(Duration::from_secs(2));
        let more = available_mb() - was;
        tell(if more > 0 { format!("Background apps closed: {more} MB more memory") } else { "Android had no background apps to close".into() });
    });
}
fn available_mb() -> i64 {
    let mem = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    mem.lines().find_map(|l| l.strip_prefix("MemAvailable:")?.split_whitespace().next()?.parse::<i64>().ok()).unwrap_or(0) / 1024
}

/// Of the fastest cores: the clock Android allows now, and the most they have (kHz).
fn limit_now(base: &str) -> Option<(u32, u32)> {
    let num = |p: std::path::PathBuf| std::fs::read_to_string(p).ok()?.trim().parse::<u32>().ok();
    std::fs::read_dir(format!("{base}/sys/devices/system/cpu/cpufreq")).ok()?.flatten()
        .filter_map(|e| Some((num(e.path().join("scaling_max_freq"))?, num(e.path().join("cpuinfo_max_freq"))?))).max_by_key(|l| l.1)
}

/// The battery's temperature in tenths of a degree, and Android's word for the heat (0 to 6).
fn heat() -> (i32, i32) {
    #[cfg(target_os = "android")]
    return (crate::android::battery().and_then(|b| b.split(' ').nth(4)?.parse().ok()).unwrap_or(0),
        crate::android::heat().and_then(|h| h.split(' ').next()?.parse().ok()).unwrap_or(0));
    #[cfg(not(target_os = "android"))]
    (382, 0)
}

/// For the page, read once a second: the CPU's limit and the battery.
pub fn readings() -> (String, String) {
    static LAST: Mutex<Option<(Instant, (String, String))>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    if let Some((t, r)) = &*last { if t.elapsed() < Duration::from_secs(1) { return r.clone(); } }
    let cpu = limit_now(&base()).map_or("Hidden".into(), |(now, top)| format!("{:.1} of {:.1} GHz", now as f32 / 1e6, top as f32 / 1e6));
    let r = (cpu, format!("{:.1} °C", heat().0 as f32 / 10.0));
    *last = Some((Instant::now(), r.clone()));
    r
}

/// What Settings asks for: the CPU's and the GPU's clock (0 as Android has it, 1 no cap, 2 held at the top)
/// and iOS on every core.
type Want = (usize, usize, bool);
const OFF: Want = (0, 0, false);
pub const BEST: Want = (1, 1, true);
pub fn wanted() -> Want { (crate::ios::choice("root_cpu", 0).min(2), crate::ios::choice("root_gpu", 0).min(2), crate::ios::setting("fast_cores", false)) }

/// Hot from 45 °C, or once Android calls it severe, until it is clearly cooler.
fn too_hot(was: bool, tenths: i32, heat: i32) -> bool { if was { tenths >= 420 || heat >= 2 } else { tenths >= 450 || heat >= 3 } }

/// How much of the full clock iOS gets, in percent: 100 to 41 °C, 60 just below 45.
fn share(tenths: i32) -> i32 { 100 - (tenths - 410).clamp(0, 40) }

/// Android put this process in a group with fewer cores than the app in front has.
fn held_back(cgroup: &str) -> bool { cgroup.lines().any(|l| l.contains(":cpuset:") && !l.ends_with(":/top-app")) }

/// While iOS runs: keeps what Settings asks for. Android cuts the clock again and again, so once a second.
pub fn keep() {
    let (mut on, mut hot, mut cuts, mut n) = (OFF, false, 0, 0u32);
    while crate::ios::busy() {
        let (tenths, level) = heat();
        let was_hot = hot;
        hot = too_hot(hot, tenths, level);
        let mut want = if hot { OFF } else { wanted() };
        if want != OFF && !matches!(access(), Access::Yes(_)) && !(access() == Access::Unknown && check_now()) { want = OFF; }
        if want != on {
            // From one setting to the next through the phone's own.
            if on != OFF { ask(if hot { "cool" } else { "undo" }); }
            log::info!("root: CPU, GPU, cores {want:?}, before {on:?}; battery {:.1} °C, heat {level} of 6; the CPU's limit {:?}", tenths as f32 / 10.0, limit_now(&base()));
            on = want;
        }
        if hot != was_hot && wanted() != OFF { tell(if hot { "The phone is hot: Android's own clocks are back" } else { "Cooler again: full clocks" }.into()); }
        if on != OFF {
            let share = share(tenths);
            if on.0 != 0 && n % 60 != 0 && limit_now(&base()).is_some_and(|(now, top)| (now as i64) < top as i64 * share as i64 * 85 / 10_000) { cuts += 1; }
            let mut line = String::new();
            if on.0 != 0 { line += &format!("cpu {} {share}\n", on.0); }
            if on.1 != 0 { line += &format!("gpu {}\n", on.1); }
            if on.2 && n % 10 == 0 && crate::ios::IN_FRONT.load(std::sync::atomic::Ordering::Relaxed) {
                let pids: Vec<String> = crate::ios::processes(&["androk", "libandrok.so", "libgpuhost.so"]).into_iter()
                    .filter(|p| std::fs::read_to_string(format!("/proc/{p}/cgroup")).is_ok_and(|g| held_back(&g))).map(|p| p.to_string()).collect();
                if !pids.is_empty() { log::info!("root: {} programs of iOS were kept off some cores", pids.len()); line += &format!("front {}\n", pids.join(" ")); }
            }
            if ask(&line).is_none() { tell("Root was taken away".into()); on = OFF; }
            if n % 60 == 59 { log::info!("root: battery {:.1} °C, {share} % of the clock; Android cut it {} times in a minute; the limit is {:?}", tenths as f32 / 10.0, std::mem::take(&mut cuts), limit_now(&base())); }
        }
        n += 1;
        std::thread::sleep(Duration::from_secs(1));
    }
    if on != OFF { ask("undo"); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clocks_go_up_and_come_back() {
        let dir = std::env::temp_dir().join(format!("androi-root-{}", std::process::id()));
        let file = |p: &str, v: &str| { let p = dir.join(p); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, format!("{v}\n")).unwrap(); };
        let read = |p: &str| std::fs::read_to_string(dir.join(p)).unwrap().trim().to_string();
        const P0: &str = "sys/devices/system/cpu/cpufreq/policy0/";
        const P7: &str = "sys/devices/system/cpu/cpufreq/policy7/";
        const GPU: &str = "sys/class/kgsl/kgsl-3d0/";
        const XIAOMI: &str = "sys/class/thermal/thermal_message/cpu_limits";
        let fresh = || {
            for (p, top, cap, min) in [(P0, "2016000", "2016000", "307200"), (P7, "3187200", "1401600", "595200")] {
                file(&format!("{p}cpuinfo_max_freq"), top); file(&format!("{p}scaling_max_freq"), cap); file(&format!("{p}scaling_min_freq"), min);
            }
            file(&format!("{GPU}max_pwrlevel"), "3"); file(&format!("{GPU}min_pwrlevel"), "9"); file(XIAOMI, "");
        };
        let base = dir.display().to_string();
        fresh();
        let mut s = Shell::open("sh", &base).unwrap();
        assert_eq!(limit_now(&base), Some((1401600, 3187200)));
        s.ask("cpu 1 100\ngpu 1").unwrap();
        assert_eq!((limit_now(&base), read(XIAOMI)), (Some((3187200, 3187200)), "cpu7 3187200".into()));
        assert_eq!((read(&format!("{P7}scaling_min_freq")), read(&format!("{GPU}max_pwrlevel")), read(&format!("{GPU}min_pwrlevel"))), ("595200".into(), "0".into(), "9".into()));
        // Held at the top, then hot: the least clocks come back, and with them Android's own cap.
        s.ask("cpu 2 100\ngpu 2\ncpu 2 100").unwrap();
        assert_eq!((read(&format!("{P0}scaling_min_freq")), read(&format!("{GPU}min_pwrlevel"))), ("2016000".into(), "0".into()));
        s.ask("cool").unwrap();
        assert_eq!((limit_now(&base), read(&format!("{P0}scaling_min_freq")), read(&format!("{GPU}max_pwrlevel"))), (Some((1401600, 3187200)), "307200".into(), "3".into()));
        // Warm: a lower clock of ours, which is not taken for Android's cap; then full again, and back.
        s.ask("cpu 1 100").unwrap();
        s.ask("cpu 1 75\ncpu 1 75").unwrap();
        assert_eq!((limit_now(&base), read(XIAOMI)), (Some((2390400, 3187200)), "cpu7 2390400".into()));
        s.ask("cpu 1 100").unwrap();
        assert_eq!(limit_now(&base), Some((3187200, 3187200)));
        s.ask("cpu 1 75").unwrap();
        s.ask("undo").unwrap();
        assert_eq!((limit_now(&base), read(&format!("{P0}scaling_max_freq"))), (Some((3187200, 3187200)), "2016000".into()));
        s.ask("cpu 1 75\ncool").unwrap();
        assert_eq!(limit_now(&base), Some((1401600, 3187200)));
        // The app ends without a word: the shell sees its input close and still puts everything back.
        s.ask("cpu 2 100\ngpu 2").unwrap();
        s.end();
        assert_eq!((read(&format!("{P7}scaling_min_freq")), read(&format!("{GPU}min_pwrlevel")), read(&format!("{GPU}max_pwrlevel"))), ("595200".into(), "9".into(), "3".into()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_root_is_no_shell() {
        assert!(Shell::open("/no/such/su", "").is_none());
        assert!(Shell::open("false", "").is_none(), "refused: su ends at once");
    }

    #[test]
    fn the_clock_steps_down_as_the_phone_warms() {
        assert_eq!([380, 410, 420, 433, 449, 460].map(share), [100, 100, 90, 77, 61, 60]);
    }

    #[test]
    fn hot_until_clearly_cooler() {
        assert!(!too_hot(false, 449, 2) && too_hot(false, 450, 0) && too_hot(false, 380, 3));
        assert!(too_hot(true, 430, 0) && too_hot(true, 380, 2) && !too_hot(true, 419, 1));
    }

    #[test]
    fn names() {
        assert_eq!((manager("28.1:MAGISKSU\n"), manager("3.0.1:KernelSU"), manager("")), ("Magisk".into(), "KernelSU".into(), "Given".into()));
        assert!(held_back("5:cpuset:/background\n0::/uid_1\n") && !held_back("5:cpuset:/top-app\n0::/uid_1\n") && !held_back("0::/uid_1\n"));
    }
}
