//! Device check: can this phone run iOS through androk? uname, getauxval, /proc/meminfo, statvfs.
//! The kernel and PAC rules follow iDroid's Setup.java (GPL-3.0): Android does not let apps read
//! /proc/sys/kernel/osrelease, so the release comes from uname(), and PAC key control is probed
//! with prctl(PR_PAC_SET_ENABLED_KEYS) instead of trusting the version number.
//! Limits: arm64 required; RAM 4 GB works (saver mode), 6-8 GB recommended, below 4 GB is out;
//! 50 GB free storage. CPUs without LSE atomics (ARMv8.0, e.g. Snapdragon 680) cannot run iOS yet:
//! the iPhone XR firmware is built for the A12 and uses LSE and PAC instructions; androk rewrites only the latter.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level { Ok, Warn, Fail }

#[derive(Clone, Debug)]
pub struct Row { pub icon: &'static str, pub title: &'static str, pub value: String, pub note: &'static str, pub level: Level }

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub arm64: bool,
    pub lse: bool,
    pub pac: bool,
    pub kernel: (u32, u32),
    /// PR_PAC_SET_ENABLED_KEYS works (Linux 5.13+, or a backport such as Android 5.10 GKI).
    pub pac_keys: bool,
    pub chip: String,
    pub ram_gib: f32,
    pub free_gib: f32,
    pub gpu: String,
    pub vulkan: bool,
    /// Android ends the app's processes beyond 32. iOS runs more than 100.
    pub limit: bool,
}

pub const NEED_FREE_GIB: f32 = 50.0;

pub fn read(gpu: &str, vulkan: bool) -> Info {
    // Fake phones for screenshots on the desktop: ANDROI_FAKE_DEVICE=sd680|sd8g2|old.
    if let Ok(f) = std::env::var("ANDROI_FAKE_DEVICE") { return fake(&f); }
    let cpu = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let features = cpu.lines().find(|l| l.starts_with("Features")).unwrap_or("");
    let has = |f: &str| features.split_whitespace().any(|w| w == f);
    let (lse, pac) = hwcap().unwrap_or((has("atomics"), has("paca")));
    let soc = prop("ro.soc.model").or_else(|| cpu.lines().find(|l| l.starts_with("Hardware") || l.starts_with("model name"))
        .and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_string()))
        .unwrap_or_default();
    let chip = chip_name(&soc).map(str::to_string).unwrap_or(soc);
    let rel = uname_release();
    Info {
        arm64: std::env::consts::ARCH == "aarch64",
        lse,
        pac,
        kernel: parse_kernel(&rel),
        pac_keys: pac_keys_ok(),
        chip,
        ram_gib: ram_gib(),
        free_gib: free_gib(&crate::data_dir()),
        gpu: gpu.to_string(),
        vulkan,
        limit: process_limit(),
    }
}

/// Android 12 and newer end an app's processes beyond 32 while a feature flag is on. As Android reads it (and iDroid's
/// Setup.phantom, GPL-3.0): the setting, else the property, which Developer options' switch may write, else on.
#[cfg(any(target_os = "android", test))]
fn limited(sdk: i32, flag: Option<String>) -> bool { sdk >= 31 && flag.map_or(true, |v| v.eq_ignore_ascii_case("true")) }

#[cfg(target_os = "android")]
pub fn process_limit() -> bool {
    let set = crate::android::process_monitor().filter(|v| !v.is_empty());
    limited(crate::android::sdk(), set.or_else(|| prop("persist.sys.fflag.override.settings_enable_monitor_phantom_procs")))
}
#[cfg(not(target_os = "android"))]
pub fn process_limit() -> bool { false }

fn fake(kind: &str) -> Info {
    match kind {
        "old" => Info { arm64: true, lse: false, pac: false, kernel: (4, 9), pac_keys: false, chip: "Snapdragon 450".into(), ram_gib: 2.7, free_gib: 21.0, gpu: "Adreno 506".into(), vulkan: false, limit: false },
        "sd8g2" => Info { arm64: true, lse: true, pac: true, kernel: (5, 15), pac_keys: true, chip: "Snapdragon 8 Gen 2".into(), ram_gib: 11.2, free_gib: 182.0, gpu: "Adreno 740".into(), vulkan: true, limit: false },
        _ => Info { arm64: true, lse: false, pac: false, kernel: (5, 4), pac_keys: false, chip: "Snapdragon 680".into(), ram_gib: 5.6, free_gib: 74.0, gpu: "Adreno 610".into(), vulkan: true, limit: true },
    }
}

fn uname_release() -> String {
    let mut u: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&mut u) } != 0 { return String::new(); }
    unsafe { std::ffi::CStr::from_ptr(u.release.as_ptr()) }.to_string_lossy().into_owned()
}

/// (LSE atomics, PAC) from the kernel's hardware capability bits; None off arm64.
fn hwcap() -> Option<(bool, bool)> {
    #[cfg(target_arch = "aarch64")]
    {
        let h = unsafe { libc::getauxval(libc::AT_HWCAP) };
        return Some((h & libc::HWCAP_ATOMICS != 0, h & libc::HWCAP_PACA != 0));
    }
    #[allow(unreachable_code)]
    None
}

/// Whether PAC keys can be switched off: selects no key, so nothing changes for this process.
fn pac_keys_ok() -> bool {
    #[cfg(any(target_os = "android", target_os = "linux"))]
    { return unsafe { libc::prctl(60 /* PR_PAC_SET_ENABLED_KEYS */, 0, 0, 0, 0) } == 0; }
    #[allow(unreachable_code)]
    false
}

/// Marketing name of common chips from `ro.soc.model`.
pub fn chip_name(model: &str) -> Option<&'static str> {
    const NAMES: &[(&str, &str)] = &[
        ("SM8750", "Snapdragon 8 Elite"), ("SM8735", "Snapdragon 8s Gen 4"), ("SM8650", "Snapdragon 8 Gen 3"),
        ("SM8635", "Snapdragon 8s Gen 3"), ("SM8550", "Snapdragon 8 Gen 2"), ("SM8475", "Snapdragon 8+ Gen 1"),
        ("SM8450", "Snapdragon 8 Gen 1"), ("SM8350", "Snapdragon 888"), ("SM8250", "Snapdragon 865"),
        ("SM8150", "Snapdragon 855"), ("SDM845", "Snapdragon 845"), ("SM7675", "Snapdragon 7+ Gen 3"),
        ("SM7475", "Snapdragon 7+ Gen 2"), ("SM7550", "Snapdragon 7 Gen 3"), ("SM7450", "Snapdragon 7 Gen 1"),
        ("SM7435", "Snapdragon 7s Gen 2"), ("SM7325", "Snapdragon 778G"), ("SM7225", "Snapdragon 750G"),
        ("SM7150", "Snapdragon 730"), ("SM7125", "Snapdragon 720G"), ("SM6475", "Snapdragon 6 Gen 3"), ("SM6450", "Snapdragon 6 Gen 1"), ("SM6375", "Snapdragon 695"),
        ("SM6225", "Snapdragon 680"), ("SM6125", "Snapdragon 665"), ("SM6115", "Snapdragon 662"),
        ("SM4350", "Snapdragon 480"), ("SM4250", "Snapdragon 460"),
        ("MT6789", "Helio G99"), ("MT6855", "Dimensity 7020"), ("MT6785", "Helio G90T"),
        // One family from G70 to G92, told apart by the letters behind the number. A bare number stays as it is.
        ("MT6769V/CB", "Helio G70"), ("MT6769V/CU", "Helio G80"), ("MT6769V/CZ", "Helio G85"), ("MT6769T", "Helio G80"),
        ("MT6769Z", "Helio G85"), ("MT6769H", "Helio G88"), ("MT6769G", "Helio G91"), ("MT6769K", "Helio G91"), ("MT6769I", "Helio G92"),
        ("MT6765", "Helio G35"), ("MT6833", "Dimensity 700"), ("MT6877", "Dimensity 1080"),
        ("MT6895", "Dimensity 8100"), ("MT6983", "Dimensity 9000"), ("MT6985", "Dimensity 9200"),
    ];
    let m = model.trim().to_ascii_uppercase();
    NAMES.iter().find(|(k, _)| m.starts_with(k)).map(|(_, v)| *v)
}

/// Whether `/proc/cpuinfo` names a Samsung Mongoose-M5 core (MIDR implementer 0x53, part 0x004):
/// the Galaxy S20/S20+/Note20 Exynos 990 cluster. Its cores fault iOS guests and panic the stock
/// kernel; iDroid keeps its kernel on cores 0-5 (Pin.java, tiann/iDroid#1961).
pub fn mongoose_m5() -> bool {
    std::fs::read_to_string("/proc/cpuinfo").is_ok_and(|cpu| has_mongoose_m5(&cpu))
}

fn has_mongoose_m5(cpu: &str) -> bool {
    let hex = |l: &str| l.split_once(':').and_then(|(_, v)| {
        let v = v.trim().trim_start_matches("0x").trim_start_matches("0X");
        u64::from_str_radix(v, 16).ok()
    });
    let mut implementer = None;
    for l in cpu.lines() {
        let l = l.trim();
        if l.is_empty() || l.starts_with("processor") { implementer = None; }
        else if l.starts_with("CPU implementer") { implementer = hex(l); }
        else if implementer == Some(0x53) && l.starts_with("CPU part") && hex(l) == Some(0x004) { return true; }
    }
    false
}

/// "5.10.198-android12-9-..." -> (5, 10)
pub fn parse_kernel(s: &str) -> (u32, u32) {
    let mut it = s.trim().split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0))
}

fn free_gib(p: &std::path::Path) -> f32 {
    let _ = std::fs::create_dir_all(p);
    let Ok(c) = std::ffi::CString::new(p.to_string_lossy().as_bytes()) else { return 0.0 };
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 { return 0.0; }
    (st.f_bavail as f64 * st.f_frsize as f64 / 1073741824.0) as f32
}

#[cfg(target_os = "android")]
fn prop(name: &str) -> Option<String> {
    let n = std::ffi::CString::new(name).ok()?;
    let mut buf = [0u8; 92]; // PROP_VALUE_MAX
    let len = unsafe { libc::__system_property_get(n.as_ptr(), buf.as_mut_ptr() as *mut libc::c_char) };
    (len > 0).then(|| String::from_utf8_lossy(&buf[..len as usize]).into_owned())
}
#[cfg(not(target_os = "android"))]
fn prop(_: &str) -> Option<String> { None }

/// The memory Linux has, which is less than what the phone is sold with.
pub fn ram_gib() -> f32 {
    let mem = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    mem.lines().find(|l| l.starts_with("MemTotal")).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0) / 1048576.0
}

/// RAM as the phone's marketing size: 3.6 GiB usable on a "4 GB" phone.
pub fn ram_class(gib: f32) -> u32 {
    [2, 3, 4, 6, 8, 12, 16, 24].into_iter().find(|&c| gib <= c as f32 * 0.97).unwrap_or(24)
}

impl Info {
    pub fn rows(&self) -> Vec<Row> {
        let mut v = Vec::new();
        let chip = if self.chip.is_empty() { "arm64".to_string() } else { self.chip.clone() };
        v.push(if !self.arm64 {
            Row { icon: "cpu", title: "Processor", value: std::env::consts::ARCH.into(), note: "Needs an arm64 CPU. This device cannot run iOS.", level: Level::Fail }
        } else if self.lse {
            Row { icon: "cpu", title: "Processor", value: chip, note: "arm64 with LSE atomics: runs natively.", level: Level::Ok }
        } else {
            Row { icon: "cpu", title: "Processor", value: chip, note: "ARMv8.0, no LSE: iOS cannot run yet.", level: Level::Fail }
        });
        let ram = ram_class(self.ram_gib);
        let ram_s = format!("{ram} GB");
        v.push(match ram {
            0..=3 => Row { icon: "memory-stick", title: "RAM", value: ram_s, note: "At least 4 GB is needed. This device cannot run iOS.", level: Level::Fail },
            4 => Row { icon: "memory-stick", title: "RAM", value: ram_s, note: "Works in saver mode. 6-8 GB is recommended.", level: Level::Warn },
            _ => Row { icon: "memory-stick", title: "RAM", value: ram_s, note: "Enough.", level: Level::Ok },
        });
        let free = format!("{:.0} GB", self.free_gib);
        v.push(if self.free_gib >= NEED_FREE_GIB {
            Row { icon: "hard-drive", title: "Storage", value: free, note: "Enough for the firmware and the system.", level: Level::Ok }
        } else {
            Row { icon: "hard-drive", title: "Storage", value: free, note: "Needs 50 GB free. Free some space first.", level: Level::Fail }
        });
        let (ma, mi) = self.kernel;
        let k = if (ma, mi) == (0, 0) { "Linux".to_string() } else { format!("Linux {ma}.{mi}") };
        // An unreadable version is not held against the phone (as in iDroid).
        let at_least = |a: u32, b: u32| (ma, mi) == (0, 0) || (ma, mi) >= (a, b);
        v.push(if !self.pac && !at_least(4, 19) {
            Row { icon: "terminal", title: "Kernel", value: k, note: "Needs Linux 4.19 or newer.", level: Level::Fail }
        } else if self.pac && !self.pac_keys {
            Row { icon: "terminal", title: "Kernel", value: k, note: "PAC keys cannot be turned off (needs 5.13+).", level: Level::Fail }
        } else {
            Row { icon: "terminal", title: "Kernel", value: k, note: "Compatible.", level: Level::Ok }
        });
        let gpu = if self.gpu.is_empty() { "-".to_string() } else { self.gpu.clone() };
        v.push(if self.vulkan {
            Row { icon: "monitor-smartphone", title: "GPU", value: gpu, note: "Vulkan available: iOS draws with the GPU.", level: Level::Ok }
        } else {
            Row { icon: "monitor-smartphone", title: "GPU", value: gpu, note: "No Vulkan: the screen is drawn by the CPU.", level: Level::Warn }
        });
        v.push(if self.limit {
            Row { icon: "layers", title: "Processes", value: "32 at most".into(), note: "Android would stop iOS. Lift this in the setup.", level: Level::Warn }
        } else {
            Row { icon: "layers", title: "Processes", value: "No limit".into(), note: "Android lets iOS run.", level: Level::Ok }
        });
        v
    }

    pub fn verdict(&self) -> Level {
        let r = self.rows();
        if r.iter().any(|r| r.level == Level::Fail) { Level::Fail } else if r.iter().any(|r| r.level == Level::Warn) { Level::Warn } else { Level::Ok }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits() {
        assert_eq!(parse_kernel("5.10.198-android12-9-g1"), (5, 10));
        assert_eq!(ram_class(3.6), 4);
        assert_eq!(ram_class(5.6), 6);
        assert_eq!(ram_class(2.7), 3);
        assert_eq!(fake("old").verdict(), Level::Fail);
        assert_eq!(fake("sd680").verdict(), Level::Fail);
        assert_eq!(fake("sd8g2").verdict(), Level::Ok);
        assert_eq!(chip_name("SM8735"), Some("Snapdragon 8s Gen 4"));
        assert_eq!((chip_name("MT6769G"), chip_name("MT6769V/CZ"), chip_name("MT6769")), (Some("Helio G91"), Some("Helio G85"), None));
        let mut i = fake("sd8g2");
        i.kernel = (0, 0);
        assert_eq!(i.verdict(), Level::Ok);
        i.limit = true;
        assert_eq!(i.verdict(), Level::Warn);
        i.pac_keys = false;
        assert_eq!(i.verdict(), Level::Fail);
        assert!(!limited(30, None), "Android 11 has no limit");
        assert!(limited(36, None) && limited(34, Some("true".into())));
        assert!(!limited(34, Some("false".into())), "Developer options or ADB lifted it");
    }

    #[test]
    fn exynos_990_m5() {
        // Galaxy S20+ (Exynos 990): A55 0-3, A76 4-5, Mongoose-M5 6-7.
        let exynos = "processor\t: 0\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\n\
                      processor\t: 6\nCPU implementer\t: 0x53\nCPU part\t: 0x004\n";
        assert!(has_mongoose_m5(exynos));
        let sd = "processor\t: 0\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\n\
                  processor\t: 7\nCPU implementer\t: 0x51\nCPU part\t: 0x805\n";
        assert!(!has_mongoose_m5(sd));
        let m4 = "processor\t: 0\nCPU implementer\t: 0x53\nCPU part\t: 0x003\n";
        assert!(!has_mongoose_m5(m4), "only the M5 has the Exynos 990 fault");
        // An implementer from the previous block must not pair with a part in the next one.
        let split = "CPU implementer\t: 0x53\n\nCPU part\t: 0x004\n";
        assert!(!has_mongoose_m5(split));
    }
}
