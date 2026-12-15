//! Device check: can this phone run iOS through androk? Reads /proc and statvfs only.
//! Limits: arm64 required; RAM 4 GB works (saver mode), 6-8 GB recommended, below 4 GB is out;
//! 50 GB free storage. CPUs without LSE atomics (ARMv8.0, e.g. Snapdragon 680) run in
//! compatibility mode: the iPhone XR firmware is built for the A12 and uses LSE and PAC instructions.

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
    pub chip: String,
    pub ram_gib: f32,
    pub free_gib: f32,
    pub gpu: String,
    pub vulkan: bool,
}

pub const NEED_FREE_GIB: f32 = 50.0;

pub fn read(gpu: &str, vulkan: bool) -> Info {
    // Fake phones for screenshots on the desktop: ANDROI_FAKE_DEVICE=sd680|sd8g2|old.
    if let Ok(f) = std::env::var("ANDROI_FAKE_DEVICE") { return fake(&f); }
    let cpu = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let features = cpu.lines().find(|l| l.starts_with("Features")).unwrap_or("");
    let has = |f: &str| features.split_whitespace().any(|w| w == f);
    let chip = cpu.lines().find(|l| l.starts_with("Hardware") || l.starts_with("model name"))
        .and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_string())
        .or_else(|| prop("ro.soc.model"))
        .unwrap_or_default();
    let mem = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kb: f32 = mem.lines().find(|l| l.starts_with("MemTotal")).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let rel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    Info {
        arm64: std::env::consts::ARCH == "aarch64",
        lse: has("atomics"),
        pac: has("paca") || has("pacg"),
        kernel: parse_kernel(&rel),
        chip,
        ram_gib: kb / 1048576.0,
        free_gib: free_gib(&crate::data_dir()),
        gpu: gpu.to_string(),
        vulkan,
    }
}

fn fake(kind: &str) -> Info {
    match kind {
        "old" => Info { arm64: true, lse: false, pac: false, kernel: (4, 9), chip: "Snapdragon 450".into(), ram_gib: 2.7, free_gib: 21.0, gpu: "Adreno 506".into(), vulkan: false },
        "sd8g2" => Info { arm64: true, lse: true, pac: true, kernel: (5, 15), chip: "Snapdragon 8 Gen 2".into(), ram_gib: 11.2, free_gib: 182.0, gpu: "Adreno 740".into(), vulkan: true },
        _ => Info { arm64: true, lse: false, pac: false, kernel: (5, 4), chip: "Snapdragon 680".into(), ram_gib: 5.6, free_gib: 74.0, gpu: "Adreno 610".into(), vulkan: true },
    }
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
            Row { icon: "cpu", title: "Processor", value: chip, note: "ARMv8.0, no LSE: compatibility mode.", level: Level::Warn }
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
        let k = format!("Linux {ma}.{mi}");
        let at_least = |a: u32, b: u32| (ma, mi) >= (a, b);
        v.push(if !at_least(4, 19) {
            Row { icon: "terminal", title: "Kernel", value: k, note: "Needs Linux 4.19 or newer.", level: Level::Fail }
        } else if self.pac && !at_least(5, 13) {
            Row { icon: "terminal", title: "Kernel", value: k, note: "CPU with PAC: needs 5.13+, or 5.10 GKI.", level: if at_least(5, 10) { Level::Warn } else { Level::Fail } }
        } else {
            Row { icon: "terminal", title: "Kernel", value: k, note: "Compatible.", level: Level::Ok }
        });
        let gpu = if self.gpu.is_empty() { "-".to_string() } else { self.gpu.clone() };
        v.push(if self.vulkan {
            Row { icon: "monitor-smartphone", title: "GPU", value: gpu, note: "Vulkan available (Metal through Vulkan later).", level: Level::Ok }
        } else {
            Row { icon: "monitor-smartphone", title: "GPU", value: gpu, note: "No Vulkan: the screen is drawn by the CPU.", level: Level::Warn }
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
        assert_eq!(fake("sd680").verdict(), Level::Warn);
        assert_eq!(fake("sd8g2").verdict(), Level::Ok);
    }
}
