//! The iPhone and the iOS that androk says it is: the ones of the firmware that it runs.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub struct Phone { pub ios: &'static str, pub build: &'static str, pub darwin: &'static str, pub kernel: &'static str, pub model: &'static str, pub board: &'static str, pub target: &'static str, pub chip: u32, pub board_id: u32 }

const XR: Phone = Phone { ios: "18.7.2", build: "22H124", darwin: "24.6.0", kernel: "Darwin Kernel Version 24.6.0: root:xnu-11417.140.69/RELEASE_ARM64_T8020",
    model: "iPhone11,8", board: "N841AP", target: "N841", chip: 0x8020, board_id: 0x0C };
const PRO_18: Phone = Phone { ios: "27.3", build: "24C69", darwin: "27.3.0", kernel: "Darwin Kernel Version 27.3.0: Sat Nov 14 17:38:01 PST 2026; root:xnu-13432.62.1~10/RELEASE_ARM64_T8160",
    model: "iPhone19,2", board: "V63AP", target: "V63", chip: 0x8160, board_id: 0x0A };
const IPAD_7: Phone = Phone { ios: "18.7.13", build: "22H401", darwin: "24.6.0", kernel: "Darwin Kernel Version 24.6.0: Tue Jul 21 20:48:55 PDT 2026; root:xnu-11417.140.69.706.66~1/RELEASE_ARM64_T8010",
    model: "iPad7,11", board: "J171AP", target: "J171", chip: 0x8010, board_id: 0x1C };

/// Whether the shared cache is the one for the A20 (run/cache.rs): iOS 27 on an iPhone 18 Pro.
pub static A20: AtomicBool = AtomicBool::new(false);
pub static IPAD: AtomicBool = AtomicBool::new(false);
pub static DUO: AtomicBool = AtomicBool::new(false);

const DUO_27: Phone = Phone { ios: PRO_18.ios, build: PRO_18.build, darwin: PRO_18.darwin, kernel: PRO_18.kernel,
    model: "iPhone19,4", board: "V68AP", target: "V68", chip: 0x8160, board_id: 0x0E };

/// The CPU's subtype, as programs name it: arm64e_x1 on the A20, arm64e before.
pub fn cpu_subtype() -> u32 { if A20.load(Relaxed) { 12 } else if IPAD.load(Relaxed) { 0 } else { 2 } }
/// How well the CPU runs a program of the subtype (kern.grade_cputype), 0 not at all: its own first, then arm64e, then arm64.
pub fn grade(subtype: u32) -> i32 { match subtype { 12 if A20.load(Relaxed) => 4, 2 if !IPAD.load(Relaxed) => 3, 0 | 1 => 2, _ => 0 } }

pub fn phone() -> &'static Phone { if DUO.load(Relaxed) { &DUO_27 } else if A20.load(Relaxed) { &PRO_18 } else if IPAD.load(Relaxed) { &IPAD_7 } else { &XR } }
