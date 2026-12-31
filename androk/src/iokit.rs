//! IOKit: the registry the system looks things up in, and the user clients it opens. The
//! IODeviceTree plane is the phone's own DeviceTree (from the firmware, with what iBoot fills in);
//! the IOService plane holds the services androk answers for (key store, power, storage, the
//! display). After iDroid's kernel/iokit.cpp and tools/fwprep/registry.go (GPL-3.0), much reduced.

use crate::identity::phone;
use std::sync::{Mutex, OnceLock};

// ---- values (OSObject trees) ----

#[derive(Clone, Debug, PartialEq)]
pub enum V { Dict(Vec<(String, V)>), Arr(Vec<V>), Set(Vec<V>), Num(u64, u32), Str(String), Data(Vec<u8>), Bool(bool) }

impl V {
    pub fn get(&self, k: &str) -> Option<&V> { if let V::Dict(d) = self { d.iter().find(|(n, _)| n == k).map(|(_, v)| v) } else { None } }
    pub fn set(&mut self, k: &str, v: V) {
        if let V::Dict(d) = self {
            match d.iter_mut().find(|(n, _)| n == k) { Some(e) => e.1 = v, None => d.push((k.into(), v)) }
        }
    }
    fn del(&mut self, k: &str) { if let V::Dict(d) = self { d.retain(|(n, _)| n != k); } }
    fn s(&self) -> &str { match self { V::Str(s) => s, _ => "" } }
    fn n(&self) -> u64 { if let V::Num(n, _) = self { *n } else { 0 } }
}
fn st(s: &str) -> V { V::Str(s.into()) }
fn num(n: u64) -> V { V::Num(n, 64) }
fn data(b: &[u8]) -> V { V::Data(b.to_vec()) }
fn u32d(v: u32) -> V { V::Data(v.to_le_bytes().to_vec()) }
fn dict(kv: &[(&str, V)]) -> V { V::Dict(kv.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()) }

/// Equal as IOKit's matching compares: a string and data with the same bytes are equal.
fn equal(a: &V, b: &V) -> bool {
    let bytes = |v: &V| match v { V::Str(s) => Some(s.as_bytes().to_vec()), V::Data(d) => Some(d.strip_suffix(&[0]).unwrap_or(d).to_vec()), _ => None };
    match (a, b) {
        (V::Num(x, _), V::Num(y, _)) => x == y,
        (V::Dict(x), V::Dict(_)) => x.len() == b_len(b) && x.iter().all(|(k, v)| b.get(k).is_some_and(|o| equal(v, o))),
        (V::Arr(x) | V::Set(x), V::Arr(y) | V::Set(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| equal(p, q)),
        (V::Bool(x), V::Bool(y)) => x == y,
        _ => matches!((bytes(a), bytes(b)), (Some(x), Some(y)) if x == y),
    }
}
fn b_len(v: &V) -> usize { if let V::Dict(d) = v { d.len() } else { 0 } }

/// OSUnserializeBinary.
pub fn unserialize(b: &[u8]) -> Option<V> {
    if b.len() < 4 || b[0] != 0xd3 { return None; }
    let mut pos = 4;
    let mut objs = Vec::new();
    one(b, &mut pos, &mut objs).map(|(v, _)| v)
}
fn one(b: &[u8], pos: &mut usize, objs: &mut Vec<V>) -> Option<(V, bool)> {
    let word = |pos: &mut usize| -> Option<u32> { let w = u32::from_le_bytes(b.get(*pos..*pos + 4)?.try_into().ok()?); *pos += 4; Some(w) };
    let key = word(pos)?;
    let (ty, len, end) = (key & 0x7F00_0000, (key & 0xFF_FFFF) as usize, key & 0x8000_0000 != 0);
    let padded = (len + 3) & !3;
    let take = |pos: &mut usize, n: usize| -> Option<Vec<u8>> { let v = b.get(*pos..*pos + n)?.to_vec(); *pos += (n + 3) & !3; Some(v) };
    let me = objs.len();
    objs.push(V::Bool(false));
    let v = match ty {
        0x0100_0000 => {
            let mut d = Vec::new();
            let mut e = len == 0;
            while !e {
                let (k, _) = one(b, pos, objs)?;
                let (v, ve) = one(b, pos, objs)?;
                e = ve;
                d.push((k.s().trim_end_matches('\0').to_string(), v));
            }
            V::Dict(d)
        }
        0x0200_0000 | 0x0300_0000 => {
            let mut a = Vec::new();
            let mut e = len == 0;
            while !e { let (v, ve) = one(b, pos, objs)?; e = ve; a.push(v); }
            if ty == 0x0200_0000 { V::Arr(a) } else { V::Set(a) }
        }
        0x0400_0000 => { let n = u64::from_le_bytes(b.get(*pos..*pos + 8)?.try_into().ok()?); *pos += 8; V::Num(n, len as u32) }
        0x0800_0000 => { let s = take(pos, len)?; V::Str(String::from_utf8_lossy(&s[..len.saturating_sub(1)]).into_owned()) }
        0x0900_0000 => V::Str(String::from_utf8_lossy(&take(pos, len)?).into_owned()),
        0x0A00_0000 => V::Data(take(pos, len)?),
        0x0B00_0000 => V::Bool(len != 0),
        0x0C00_0000 => { objs.pop(); return Some((objs.get(len)?.clone(), end)); }
        _ => return None,
    };
    let _ = padded;
    objs[me] = v.clone();
    Some((v, end))
}

/// OSSerializeBinary.
pub fn serialize(v: &V) -> Vec<u8> { let mut o = vec![0xd3, 0, 0, 0]; ser(&mut o, v, true); o }
fn ser(o: &mut Vec<u8>, v: &V, last: bool) {
    let e = if last { 0x8000_0000u32 } else { 0 };
    let word = |o: &mut Vec<u8>, w: u32| o.extend_from_slice(&w.to_le_bytes());
    let bytes = |o: &mut Vec<u8>, b: &[u8]| { o.extend_from_slice(b); while o.len() % 4 != 0 { o.push(0); } };
    match v {
        V::Dict(d) => {
            word(o, 0x0100_0000 | e | d.len() as u32);
            for (i, (k, x)) in d.iter().enumerate() {
                word(o, 0x0800_0000 | (k.len() as u32 + 1));
                let mut kb = k.as_bytes().to_vec(); kb.push(0);
                bytes(o, &kb);
                ser(o, x, i + 1 == d.len());
            }
        }
        V::Arr(a) | V::Set(a) => {
            word(o, if matches!(v, V::Arr(_)) { 0x0200_0000 } else { 0x0300_0000 } | e | a.len() as u32);
            for (i, x) in a.iter().enumerate() { ser(o, x, i + 1 == a.len()); }
        }
        V::Num(n, bits) => { word(o, 0x0400_0000 | e | bits); o.extend_from_slice(&n.to_le_bytes()); }
        V::Str(s) => { word(o, 0x0900_0000 | e | s.len() as u32); bytes(o, s.as_bytes()); }
        V::Data(d) => { word(o, 0x0A00_0000 | e | d.len() as u32); bytes(o, d); }
        V::Bool(b) => word(o, 0x0B00_0000 | e | *b as u32),
    }
}

/// The XML form (IOCFSerialize) of a value.
fn xml(o: &mut String, v: &V) {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    match v {
        V::Dict(d) => { o.push_str("<dict>"); for (k, x) in d { o.push_str(&format!("<key>{}</key>", esc(k))); xml(o, x); } o.push_str("</dict>"); }
        V::Arr(a) | V::Set(a) => { o.push_str("<array>"); for x in a { xml(o, x); } o.push_str("</array>"); }
        V::Num(n, bits) => o.push_str(&format!("<integer size=\"{bits}\">0x{n:x}</integer>")),
        V::Str(s) => o.push_str(&format!("<string>{}</string>", esc(s))),
        V::Data(d) => o.push_str(&format!("<data>{}</data>", base64(d))),
        V::Bool(b) => o.push_str(if *b { "<true/>" } else { "<false/>" }),
    }
}
fn base64(d: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 { s.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' }); }
    }
    s
}

// ---- the registry ----

pub struct Node { pub name: String, pub cls: String, chain: Vec<String>, pub id: u64, planes: u8, pub props: V, parent: Option<usize>, children: Vec<usize> }

const BASE: [&str; 3] = ["IOService", "IORegistryEntry", "OSObject"];

/// Values iBoot fills in from the phone's syscfg; other placeholders are left out. Made up for
/// this phone, not any real one's.
const FILLS: [(&str, &[u8]); 7] = [
    ("serial-number", b"F2LZA0N0KXKN\0"), ("mlb-serial-number", b"C07Z20000000000AB\0"), ("region-info", b"LL/A\0"),
    ("model-number", b"MRY42\0"), ("regulatory-model-number", b"A1984\0"), ("unique-chip-id", &0x0012_3456_789A_BCDEu64.to_le_bytes()),
    ("config-number", &[0; 16]),
];

/// The network card's address, a locally administered one; Bluetooth and Ethernet have the next two.
pub const MAC: [u8; 6] = [0x02, 0x41, 0x4e, 0x44, 0x52, 0x4f];

struct Builder { nodes: Vec<Node>, next_id: u64 }
impl Builder {
    fn add(&mut self, name: &str, cls: &str, chain: &[&str], planes: u8, props: V, parent: Option<usize>) -> usize {
        let i = self.nodes.len();
        self.nodes.push(Node { name: name.into(), cls: cls.into(), chain: chain.iter().map(|s| s.to_string()).collect(), id: self.next_id, planes, props, parent, children: vec![] });
        self.next_id += 1;
        if let Some(p) = parent { self.nodes[p].children.push(i); }
        i
    }
    fn service(&mut self, name: &str, cls: &str, extra: &[(&str, V)], parent: usize) -> usize {
        let mut p = dict(&[("IOClass", st(cls)), ("IOProviderClass", st("IOResources")), ("IOMatchCategory", st(cls)), ("IOUserClientClass", st(&format!("{cls}UserClient")))]);
        for (k, v) in extra { p.set(k, v.clone()); }
        let chain: Vec<&str> = std::iter::once(cls).chain(BASE).collect();
        self.add(name, cls, &chain, 1, p, Some(parent))
    }
    /// A flattened DeviceTree node (XNU's pexpert layout) and its children; returns the end offset.
    fn devicetree(&mut self, b: &[u8], mut off: usize, parent: usize) -> Option<usize> {
        let w = |o: usize| -> Option<u32> { Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?)) };
        let (np, nc) = (w(off)?, w(off + 4)?);
        off += 8;
        let mut props = V::Dict(vec![]);
        for _ in 0..np {
            let name = String::from_utf8_lossy(b.get(off..off + 32)?.split(|&c| c == 0).next()?).into_owned();
            let len = w(off + 32)?;
            let (placeholder, len) = (len & 0x8000_0000 != 0, (len & 0x7FFF_FFFF) as usize);
            let val = b.get(off + 36..off + 36 + len)?;
            off += 36 + ((len + 3) & !3);
            if placeholder {
                if let Some((_, n)) = [("chip-id", phone().chip), ("board-id", phone().board_id)].iter().find(|(k, _)| *k == name) { props.set(&name, data(&n.to_le_bytes())); }
                if let Some((_, f)) = FILLS.iter().find(|(k, _)| *k == name) { props.set(&name, data(f)); }
            } else {
                props.set(&name, data(val));
            }
        }
        let cname = |v: &V| match v { V::Data(d) => String::from_utf8_lossy(d.split(|&c| c == 0).next().unwrap_or(&[])).into_owned(), _ => String::new() };
        let name = props.get("name").map(cname).filter(|n| !n.is_empty()).unwrap_or_else(|| "device-tree".into());
        // Hardware no one drives here: without the node launchd loads no baseband jobs that would wait
        // forever (iDroid's reason).
        // (and xART: without it there is no gigalocker to make, which needs the SEP).
        // And the pipe of an external display (iPhone 18 Pro, not the XR): iOS 27 counts it, and every program that asks for the
        // screen's size waited up to 30 s for its framebuffer. iDroid leaves it out of its Mac and Apple TV as well.
        let skip = matches!(name.as_str(), "baseband" | "xART" | "dispext0");
        match name.as_str() {
            "sep" => props.set("sepfw-loaded", u32d(1)),
            "chosen" => {
                props.set("display-scale", u32d(crate::display::screen().scale));
                // iBoot puts them here. Without them libMobileGestalt waits without end for a card that has the address: mediaremoted
                // hung so, and SpringBoard with it once Control Center or the volume asked it something.
                for (i, k) in ["mac-address-wifi0", "mac-address-bluetooth0", "mac-address-ethernet0"].into_iter().enumerate() {
                    let mut mac = MAC;
                    mac[5] += i as u8;
                    props.set(k, data(&mac));
                }
                // A demoted production device: the state in which the firmware skips activation.
                for (k, v) in [("certificate-production-status", 1), ("certificate-security-mode", 1), ("effective-production-status-ap", 0),
                    ("effective-production-status-sep", 1), ("effective-security-mode-ap", 1), ("effective-security-mode-sep", 1)] { props.set(k, u32d(v)); }
            }
            "product" => for (k, v) in crate::display::screen().product() { props.set(k, data(&v.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>())); },
            // The iPhone 18 Pro's display is brighter than white for HDR pictures, Androi's is not: iOS darkened all else beside them.
            // After iDroid's registry.go. The XR's tree has neither of the two.
            "backlight" => for k in ["EDRPotentialHeadroom", "EDRReferenceHeadroom"] {
                if matches!(props.get(k), Some(V::Data(d)) if d.len() == 4 && u32::from_le_bytes(d[..].try_into().unwrap()) > 1 << 16) { props.set(k, u32d(1 << 16)); }
            },
            // One Data volume holds everything: no separate User volume to announce.
            "filesystems" => props.del("e-apfs"),
            // The always-on display: iOS 27 draws its pictures into the panel's own memory (CAFlipBook), which nothing shows here. With it
            // SpringBoard stayed in that mode after its start, on a black screen.
            "disp0" => props.del("always-on-time"),
            _ => {}
        }
        let me = if skip { None } else { Some(self.add(&name, "IOService", &BASE, 2, props, Some(parent))) };
        for _ in 0..nc {
            // Children of a skipped node are walked (to find the end) but go nowhere.
            let p = me.unwrap_or(usize::MAX);
            if p == usize::MAX {
                let mut scratch = Builder { nodes: vec![], next_id: 0 };
                scratch.nodes.push(Node { name: String::new(), cls: String::new(), chain: vec![], id: 0, planes: 0, props: V::Dict(vec![]), parent: None, children: vec![] });
                off = scratch.devicetree(b, off, 0)?;
            } else {
                off = self.devicetree(b, off, p)?;
            }
        }
        Some(off)
    }
}

/// Builds the registry from the DeviceTree bytes (empty: services only).
pub fn build(dt: &[u8]) -> Vec<Node> {
    let mut b = Builder { nodes: vec![], next_id: 0x1_0000_0100 };
    let planes = dict(&[("IOService", st("IOService")), ("IODeviceTree", st("IODeviceTree"))]);
    let root = b.add("Root", "IORegistryEntry", &["IORegistryEntry", "OSObject"], 3,
        dict(&[("IOKitBuildVersion", V::Str(format!("Darwin Kernel Version {}", phone().darwin))), ("OSKernelCPUType", V::Num(0x0100_000C, 32)), ("OSKernelCPUSubtype", V::Num(crate::identity::cpu_subtype() as u64, 32)), ("IORegistryPlanes", planes)]), None);
    // IOPlatformExpertDevice in its chain: libMobileGestalt and WiFi match that class for the serial and model (iDroid's configure_platform).
    let pf = b.add(phone().board, "AppleARMPE", &["AppleARMPE", "IODTPlatformExpert", "IOPlatformExpert", "IOPlatformExpertDevice", "IOService", "IORegistryEntry", "OSObject"], 1,
        dict(&[("IOPlatformSerialNumber", st("F2LZA0N0KXKN")), ("IOPlatformUUID", st("6B0E3C9A-0841-4F2A-9C11-A1984A000001")),
            ("model", data(format!("{}\0", phone().model).as_bytes())), ("compatible", data(format!("{}\0{}\0AppleARM\0", phone().board, phone().model).as_bytes())), ("IOPolledInterface", st(""))]), Some(root));
    b.service("IOResources", "IOResources", &[("IOKit", V::Bool(true)), ("IOBSD", V::Bool(true)), ("IOConsoleUsers", V::Bool(true))], pf);
    b.service("AppleMobileFileIntegrity", "AppleMobileFileIntegrity", &[], pf);
    b.service("IOPMrootDomain", "IOPMrootDomain", &[("SleepSupported", V::Bool(false)), ("System Capabilities", num(0x1f))], pf);
    b.service("IOCoreSurfaceRoot", "IOSurfaceRoot", &[], pf);
    // What it can do, as iDroid's registry.go tells it: scaler.rs.
    let can = [("FilterHorizontalTapsCount", 2), ("FilterVerticalTapsCount", 2), ("FilterHorizontalPhasesCount", 256), ("FilterVerticalPhasesCount", 256),
        ("FilterCoefficientsPrePointBits", 2), ("FilterCoefficientsPostPointBits", 8), ("CapabilitiesMaxHUpscale", 4), ("CapabilitiesMaxVUpscale", 4),
        ("CapabilitiesMaxHDownscale", 4), ("CapabilitiesMaxVDownscale", 4), ("CapabilitiesMinSourceWidth", 2), ("CapabilitiesMinSourceHeight", 2),
        ("CapabilitiesMinDestWidth", 2), ("CapabilitiesMinDestHeight", 2)].map(|(k, v)| (format!("IOSurfaceAccelerator{k}"), num(v)));
    let mut can: Vec<(&str, V)> = can.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    can.push(("IOSurfaceAcceleratorCapabilitiesSymmetricScaling", V::Bool(false)));
    b.service("AppleM2ScalerCSCDriver", "AppleM2ScalerCSCDriver", &[("IOSurfaceAcceleratorCapabilitiesDict", dict(&can))], pf);
    b.service("AppleSEPManager", "AppleSEPManager", &[], pf);
    b.service("AppleKeyStore", "AppleKeyStore", &[], pf);
    b.service("IOKitDiagnostics", "IOKitDiagnostics", &[], pf);
    b.service("IOUserServer", "IOUserServer", &[], pf);
    // configd names no interface before this one is there, or 300 s have gone by; Settings and
    // everything that lists the interfaces wait with it (iDroid's finding).
    b.service("IONetworkStack", "IONetworkStack", &[], pf);
    storage(&mut b, pf);
    // The touch screen (fed by the app over the panel socket, hid.rs), the buttons, the ring switch and the motion
    // sensors, whose usages the phone's device tree gives, as iDroid's registry.go.
    for (name, product, page, usage) in [("touchscreen", "Touchscreen", 0x0D, 0x04), ("buttons", "Buttons", 0x0C, 0x01), ("ringer", "Ringer", 0x0B, 0x01),
        ("accel", "Accelerometer", 0xFF00, 0x03), ("gyro", "Gyro", 0xFF00, 0x09), ("orientation", "Device Orientation", 0x20, 0x8A)] {
        b.add(name, "IOHIDEventDriver", &["IOHIDEventDriver", "IOHIDEventService", "IOService", "IORegistryEntry", "OSObject"], 1,
            dict(&[("IOClass", st("IOHIDEventDriver")), ("IOProviderClass", st("IOHIDInterface")), ("IOUserClientClass", st("IOHIDEventServiceUserClient")),
                ("HIDServiceSupport", V::Bool(true)), ("Built-In", V::Bool(true)), ("Transport", st("SPI")), ("Product", st(product)),
                ("Manufacturer", st("Apple Inc.")), ("VendorID", num(0x05AC)), ("ProductID", num(0)), ("LocationID", num(0)),
                ("PrimaryUsagePage", num(page)), ("PrimaryUsage", num(usage)), ("DisplayIntegrated", V::Bool(page == 0x0D)),
                ("DeviceUsagePairs", V::Arr(vec![dict(&[("DeviceUsagePage", num(page)), ("DeviceUsage", num(usage))])])), ("ReportInterval", num(8333))]), Some(pf));
    }
    // Where a program makes a HID device of its own: AssistiveTouch's Home button (hid.rs).
    b.service("IOHIDResource", "IOHIDResource", &[], pf);
    // What the motion coprocessor makes of the sensors, which iOS 27's wallpapers follow (hid.rs, after iDroid's registry.go).
    if crate::identity::A20.load(std::sync::atomic::Ordering::Relaxed) {
        b.add("devicemotion", "IOHIDEventDriver", &["IOHIDEventDriver", "IOHIDEventService", "IOService", "IORegistryEntry", "OSObject"], 1,
            dict(&[("IOClass", st("IOHIDEventDriver")), ("IOProviderClass", st("IOHIDInterface")), ("IOUserClientClass", st("IOHIDEventServiceUserClient")),
                ("HIDServiceSupport", V::Bool(true)), ("Built-In", V::Bool(true)), ("Transport", st("SPI")), ("Product", st("Device Motion")),
                ("Manufacturer", st("Apple Inc.")), ("VendorID", num(0x05AC)), ("ProductID", num(0)), ("LocationID", num(0)),
                ("PrimaryUsagePage", num(0xFF0C)), ("PrimaryUsage", num(5)),
                ("DeviceUsagePairs", V::Arr(vec![dict(&[("DeviceUsagePage", num(0xFF0C)), ("DeviceUsage", num(5))])])), ("ReportInterval", num(8333)),
                ("QueueSize", num(65496)), ("IOCFPlugInTypes", dict(&[("0B842ADD-C395-4352-95F6-6585EB515623", st("IOHIDFamily.kext/PlugIns/IOHIDLib.plugin"))]))]), Some(pf));
    }
    // The battery: battery.rs puts the phone's reading over these.
    b.add("AppleSmartBattery", "AppleSmartBattery", &["AppleSmartBattery", "IOPMPowerSource", "IOService", "IORegistryEntry", "OSObject"], 1,
        dict(&[("IOClass", st("AppleSmartBattery")), ("IOUserClientClass", st("AppleSmartBatteryManagerUserClient")), ("BatteryInstalled", V::Bool(false)),
            ("ExternalConnected", V::Bool(false)), ("IsCharging", V::Bool(false)), ("FullyCharged", V::Bool(false)), ("CurrentCapacity", num(0)),
            ("MaxCapacity", num(100)), ("DesignCapacity", num(3279)), ("CycleCount", num(0)), ("Serial", st("ANDROIBATTERY001"))]), Some(pf));
    // The camera's image processor, the first class CMCapture looks for: it then loads
    // H16ISP.mediacapture (androcam/) for the lenses. iOS 27 has one class for all, and ISP.mediacapture (after iDroid).
    if crate::camera::on() {
        let class = if crate::identity::A20.load(std::sync::atomic::Ordering::Relaxed) { "AppleCamera" } else { "AppleH16CamIn" };
        b.service(class, class, &[("FirmwareLoaded", V::Bool(true))], pf);
    }
    // The Wi-Fi card (wifi.rs). libMobileGestalt waits without end for an IONetworkController when it wants
    // the MAC address, which it reads off a parent of it, and /chosen has none.
    let bus = b.add("wlan", "AppleARMIODevice", &["AppleARMIODevice", "IOService", "IORegistryEntry", "OSObject"], 1,
        dict(&[("name", st("wlan")), ("IOClass", st("AppleARMIODevice")), ("local-mac-address", data(&MAC))]), Some(pf));
    let ctl = b.add("AndroiWLAN", "IO80211Controller", &["IO80211Controller", "IOEthernetController", "IONetworkController", "IOService", "IORegistryEntry", "OSObject"], 1,
        dict(&[("IOClass", st("IO80211Controller")), ("IOProviderClass", st("AppleARMIODevice")), ("IOMACAddress", data(&MAC)), ("IOBuiltin", V::Bool(true))]), Some(bus));
    b.add("en0", "IO80211Interface", &["IO80211Interface", "IOEthernetInterface", "IONetworkInterface", "IOService", "IORegistryEntry", "OSObject"], 1,
        dict(&[("IOClass", st("IO80211Interface")), ("IOProviderClass", st("IO80211Controller")), ("BSD Name", st("en0")), ("IOInterfaceName", st("en0")),
            ("IOInterfaceNamePrefix", st("en")), ("IOInterfaceUnit", num(0)), ("IOInterfaceType", num(6)), ("IOBuiltin", V::Bool(true)), ("IOPrimaryInterface", V::Bool(true)),
            ("IO80211InterfaceRole", st("Infrastructure")), ("IOMACAddress", data(&MAC))]), Some(ctl));
    if !dt.is_empty() {
        let dt_root = b.nodes.len();
        if b.devicetree(dt, 0, root).is_none() { b.nodes.truncate(dt_root); b.nodes[root].children.retain(|&c| c < dt_root); }
    }
    // Without its driver CoreBrightness keeps the brightness slider to itself. After iDroid's registry.go (backlightService, GPL-3.0): the range is
    // the product's own from the tree, in nits (16.16), and only where the node has its table, without which backboardd ends.
    // Not on iOS 18: its backboardd aborts once the slider is moved (docs/handoff.md, "Brightness"). ANDROK_BACKLIGHT is for the CI tests that look for why.
    let slider = phone().ios != "18.7.2" || std::env::var_os("ANDROK_BACKLIGHT").is_some();
    if let Some(l) = b.nodes.iter().position(|n| slider && n.name == "backlight" && n.planes & 2 != 0 && n.props.get("backlight-marketing-table").is_some()) {
        let of = |k: &str| match b.nodes[l].props.get(k) { Some(V::Data(d)) if d.len() == 4 => u32::from_le_bytes(d[..].try_into().unwrap()) as u64, _ => 0 };
        let (most, mid, least, amps, amp) = (of("LmaxProduct"), of("LmidProduct"), of("LminProduct"), of("calibratedMaxCurrent"), of("calibratedMidCurrent"));
        let level = |min, max, v| dict(&[("min", num(min)), ("max", num(max)), ("value", num(v))]);
        let milli = |f: u64| f * 1000 >> 16;
        let props = dict(&[("IOClass", st("AppleARMBacklight")), ("IOProviderClass", st("AppleARMIODevice")), ("backlight-control", V::Bool(true)),
            ("IODisplayParameters", dict(&[("brightness", level(0, 0x10000, 0x8000)), ("BrightnessMilliNits", level(milli(least), milli(most), milli(mid))),
                ("BrightnessMicroAmps", level(0, milli(amps), milli(amp)))])),
            ("backlight-calibration-parameters", dict(&[("lMaxProduct", num(most)), ("lMidProduct", num(mid)), ("lMinProduct", num(least)),
                ("lMaxPanel", num(most)), ("lMidPanel", num(mid)), ("lMinPanel", num(least)), ("milliAmps2NitsScaleFactor", num(1 << 16)),
                // iOS 18 asks an LCD for these without a look whether they are there: backboardd ended at each start.
                ("current-for-max-backlight", num(amps)), ("current-for-mid-backlight", num(amp)), ("hardware-max-current-limit", num(amps))]))]);
        b.add("AppleARMBacklight", "AppleARMBacklight", &["AppleARMBacklight", "IOService", "IORegistryEntry", "OSObject"], 1, props, Some(l));
    }
    // The framebuffer service sits on the display pipe, where IOMobileFramebuffer looks for it.
    if let Some(d) = b.nodes.iter().position(|n| n.name == "disp0" && n.planes & 2 != 0) {
        b.add("disp0", "IOMobileFramebufferShim", &["IOMobileFramebufferShim", "IOMobileFramebuffer", "IOService", "IORegistryEntry", "OSObject"], 1,
            dict(&[("IOClass", st("IOMobileFramebufferShim")), ("IOProviderClass", st("AppleARMIODevice")), ("IOUserClientClass", st("IOMobileFramebufferUserClient")),
                ("IOMFBDisplayExternal", V::Bool(false)), ("IOMFBNumLayers", num(1)),
                // The refresh CoreAnimation keeps, after iDroid's sync_display_timing: one fixed
                // rate, in 32.32 seconds and in mach ticks.
                ("IOMFBDisplayRefresh", { let hz = crate::display::hz(); dict(&[
                    ("displayMinRefreshInterval", num((1 << 32) / hz)), ("displayMaxRefreshInterval", num((1 << 32) / hz)),
                    ("displayMinRefreshIntervalMachTime", num(24_000_000 / hz)), ("displayMaxRefreshIntervalMachTime", num(24_000_000 / hz)),
                    ("displayRefreshStep", num(0)), ("displayRefreshStepMachTime", num(0))]) })]), Some(d));
    }
    // The GPU: Metal finds its driver bundle (androgpu) by these keys on an IOAcceleratorES service.
    // shortcut: no user client yet; the trace shows what Metal asks of it next.
    let res = b.nodes.iter().position(|n| n.cls == "IOResources");
    // With the app's GPU host (ANDROI_GPU), iDroid's path: reims-vgpu's bundle on RgfxAccelerator (gpu.rs).
    // Without it, no accelerator at all: Metal finds no device and CoreAnimation draws with its
    // CPU renderer (SWContext), as on Bergamota. AndroiGPU comes back here once it draws.
    if !crate::gpu::present() { return b.nodes; }
    let (cls, plugin, class) = ("RgfxAccelerator", "reims-graphics", "RgfxMetalDevice");
    b.add(cls, cls, &[cls, "IOGPU", "IOAcceleratorES", "IOGraphicsAccelerator2", "IOAccelerator", "IOService", "IORegistryEntry", "OSObject"], 1,
        dict(&[("IOClass", st(cls)), ("IOProviderClass", st("IOResources")), ("IOMatchCategory", st("IOAcceleratorES")),
            ("MetalPluginName", st(plugin)), ("MetalPluginClassName", st(class)),
            // Apple's OpenGL ES over Metal: without these no EAGLContext is made (PPSSPP ended there). As iDroid's.
            ("IOGLESBundleName", st("AppleMetalGLRenderer")), ("IOGLESMetalBundleName", st("AppleMetalGLRenderer")), ("IOGLESDefaultUseMetal", V::Bool(true))]), res);
    b.nodes
}

/// The flash, its APFS container and volumes, as the boot sees them.
fn storage(b: &mut Builder, pf: usize) {
    let media = ["IOMedia", "IOStorage", "IOService", "IORegistryEntry", "OSObject"];
    let apfs = "41504653-0000-11AA-AA11-00306543ECAC";
    let ssd = b.add("APPLE SSD", "IOMedia", &media, 1, dict(&[("BSD Name", st("disk0")), ("Whole", V::Bool(true)), ("Size", num(64 << 30)),
        ("BSD Major", num(1)), ("BSD Minor", num(0)), ("Preferred Block Size", num(4096)), ("Content", st("GUID_partition_scheme"))]), Some(pf));
    let part = b.add("Container", "IOMedia", &media, 1, dict(&[("BSD Name", st("disk0s1")), ("Content", st("7C3457EF-0000-11AA-AA11-00306543ECAC")),
        ("BSD Major", num(1)), ("BSD Minor", num(1)), ("Preferred Block Size", num(4096)), ("Whole", V::Bool(false)), ("Size", num(64 << 30))]), Some(ssd));
    let c = b.add("AppleAPFSContainer", "AppleAPFSContainer", &["AppleAPFSContainer", "IOStorage", "IOService", "IORegistryEntry", "OSObject"], 1,
        dict(&[("BSD Name", st("disk0s1")), ("Content", st("EF57347C-0000-11AA-AA11-00306543ECAC")), ("UUID", st("D27A0000-0000-4000-8000-0000000000C0"))]), Some(part));
    let vol_chain = ["AppleAPFSVolume", "IOMedia", "IOStorage", "IOService", "IORegistryEntry", "OSObject"];
    for (i, (role, rv, writable)) in [("System", 1u64, false), ("Data", 0x40, true), ("Preboot", 0x10, true), ("VM", 8, true), ("Update", 0xC0, true), ("xART", 0x100, true), ("Hardware", 0x140, true)].into_iter().enumerate() {
        let bsd = format!("disk0s1s{}", i + 1);
        let props = dict(&[("BSD Name", st(&bsd)), ("RoleValue", num(rv)), ("BSD Major", num(1)), ("BSD Minor", num(i as u64 + 4)), ("Role", V::Arr(vec![st(role)])),
            ("FullName", st(role)), ("UUID", st(&format!("D27A0000-0000-4000-8000-{:012X}", i + 1))), ("Content", st(apfs)), ("Writable", V::Bool(writable)),
            ("Sealed", st(if role == "System" { "Yes" } else { "No" })), ("Whole", V::Bool(false)), ("Leaf", V::Bool(true)), ("Removable", V::Bool(false)),
            ("Ejectable", V::Bool(false)), ("Encrypted", V::Bool(role != "System")), ("Size", num(4 << 30)), ("Preferred Block Size", num(4096)),
            ("Open", V::Bool(true)), ("Status", st("Online"))]);
        let v = b.add(role, "AppleAPFSVolume", &vol_chain, 1, props, Some(c));
        if role == "System" {
            let snap_chain = ["AppleAPFSSnapshot", "IOMedia", "IOStorage", "IOService", "IORegistryEntry", "OSObject"];
            b.add("com.apple.os.update-0000000000000000", "AppleAPFSSnapshot", &snap_chain, 1,
                dict(&[("BSD Name", st(&format!("{bsd}s1"))), ("Role", V::Arr(vec![st(role)])), ("Content", st(apfs)), ("Writable", V::Bool(false))]), Some(v));
        }
    }
}

static REG: OnceLock<Vec<Node>> = OnceLock::new();
/// Where the DeviceTree is on the host (set at start), read on first use.
pub static DEVICETREE: OnceLock<std::path::PathBuf> = OnceLock::new();
pub fn reg() -> &'static [Node] { REG.get_or_init(|| build(&DEVICETREE.get().and_then(|p| std::fs::read(p).ok()).unwrap_or_default())) }

fn conforms(n: &Node, cls: &str) -> bool { n.cls == cls || n.chain.iter().any(|c| c == cls) }
fn bit(plane: &str) -> u8 { if plane == "IODeviceTree" { 2 } else { 1 } }
fn children_in(i: usize, b: u8) -> Vec<usize> { reg()[i].children.iter().copied().filter(|&c| reg()[c].planes & b != 0).collect() }
fn dt_root() -> Option<usize> { reg().iter().position(|n| n.name == "device-tree" && n.planes & 2 != 0) }

fn name_matches(n: &Node, want: &str) -> bool {
    if n.name == want || want.split('@').next() == Some(n.name.as_str()) { return true; }
    let list = |k: &str| match n.props.get(k) { Some(V::Data(d)) => d.split(|&c| c == 0).any(|s| s == want.as_bytes()), _ => false };
    list("compatible") || list("name")
}

/// "IODeviceTree:/chosen", "IOService:/N841AP/AppleKeyStore", "IODeviceTree:chosen".
pub fn from_path(path: &str) -> Option<usize> {
    let (plane, rest) = path.split_once(':').unwrap_or(("IOService", path));
    if plane == "IOPower" {
        let last = rest.rsplit('/').next().unwrap_or("");
        return reg().iter().position(|n| n.planes & 1 != 0 && (n.name == last || n.cls == last));
    }
    let b = bit(plane);
    let mut cur = if b == 2 { dt_root()? } else { 0 };
    for comp in rest.split('/').filter(|c| !c.is_empty()) {
        cur = children_in(cur, b).into_iter().find(|&c| name_matches(&reg()[c], comp) || reg()[c].cls == comp)?;
    }
    Some(cur)
}

fn path_of(i: usize, plane: &str) -> String {
    let b = bit(plane);
    let stop = if b == 2 { dt_root() } else { Some(0) };
    let mut comps = vec![];
    let mut c = Some(i);
    while let Some(x) = c { if Some(x) == stop { break; } comps.push(reg()[x].name.clone()); c = reg()[x].parent; }
    comps.reverse();
    format!("{plane}:/{}", comps.join("/"))
}

/// Logs how fast frames came while they came without a pause, and this thread's CPU time for one.
fn frame_stats() {
    use std::time::{Duration, Instant};
    static S: Mutex<Option<(Instant, Instant, u32, Duration)>> = Mutex::new(None); // since, last, frames, CPU then
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    let (now, cpu) = (Instant::now(), Duration::new(t.tv_sec as u64, t.tv_nsec as u32));
    let mut s = S.lock().unwrap();
    if let Some((since, last, n, was)) = s.as_mut() {
        if last.elapsed() < Duration::from_millis(150) {
            (*last, *n) = (now, *n + 1);
            if since.elapsed() < Duration::from_secs(1) { return; }
        }
        let time = *last - *since;
        if *n >= 5 { crate::ipc::log(&format!("androk: {n} frames in {} ms, {} fps, {} us of CPU each", time.as_millis(), (*n as f64 / time.as_secs_f64()) as u32, cpu.saturating_sub(*was).as_micros() / *n as u128)); }
    }
    *s = Some((now, now, 0, cpu));
}

/// This process gets no GPU (run/mod.rs): the accelerator does not match for it.
pub static mut NO_GPU: bool = false;

pub fn matches(i: usize, m: &V) -> bool {
    let n = &reg()[i];
    if n.cls == "RgfxAccelerator" && unsafe { NO_GPU } { return false; }
    if let Some(v) = m.get("IOProviderClass") { if !conforms(n, v.s()) { return false; } }
    if let Some(v) = m.get("IOClass") { if !conforms(n, v.s()) { return false; } }
    if let Some(v) = m.get("IONameMatch") {
        let any = match v { V::Str(s) => name_matches(n, s), V::Arr(a) => a.iter().any(|x| name_matches(n, x.s())), _ => false };
        if !any { return false; }
    }
    let pm = |want: &V| if let V::Dict(d) = want { d.iter().all(|(k, x)| n.props.get(k).is_some_and(|h| equal(h, x))) } else { false };
    if let Some(v) = m.get("IOPropertyMatch") {
        let ok = match v { V::Dict(_) => pm(v), V::Arr(a) => a.iter().any(pm), _ => true };
        if !ok { return false; }
    }
    if let Some(v) = m.get("IOPropertyExistsMatch") { if n.props.get(v.s()).is_none() { return false; } }
    if let Some(v) = m.get("IOPathMatch") { if from_path(v.s()) != Some(i) { return false; } }
    if let Some(v) = m.get("IORegistryEntryID") { if v.n() != n.id { return false; } }
    if let Some(v) = m.get("IOParentMatch") { if !n.parent.is_some_and(|p| matches(p, v)) { return false; } }
    if let Some(v) = m.get("IOResourceMatch") {
        if !reg().iter().any(|r| r.cls == "IOResources" && r.props.get(v.s()).is_some()) { return false; }
    }
    const SPECIAL: [&str; 17] = ["IOProviderClass", "IOClass", "IONameMatch", "IOPropertyMatch", "IOPropertyExistsMatch", "IOPathMatch", "IORegistryEntryID",
        "IOParentMatch", "IOResourceMatch", "IOMatchCategory", "IOProbeScore", "IOKitDebug", "IOUserClientClass", "IOMatchedPersonality", "IONameMatched", "IOMatchedAtBoot", "IOServiceMatchDeferred"];
    if let V::Dict(d) = m {
        for (k, want) in d {
            if SPECIAL.contains(&k.as_str()) { continue; }
            if k == "IOLocationMatch" { return false; }
            let key = if k == "IOBSDName" { "BSD Name" } else { k };
            if !n.props.get(key).is_some_and(|h| equal(h, want)) { return false; }
        }
    }
    true
}
pub fn match_all(m: &V) -> Vec<usize> { (0..reg().len()).filter(|&i| matches(i, m)).collect() }

// ---- MIG ----

/// What a request on an IOKit port asks the IPC layer to send back.
pub struct Out { pub ret: i32, pub ports: Vec<Obj>, pub ool: Option<Vec<u8>>, pub data: Vec<u8> }
/// An object a reply hands out: a registry entry, an iterator over entries, a user client.
pub enum Obj { Null, Entry(usize), Iter(Vec<usize>), Connect(usize, u32), Event(u64) }
impl Out {
    fn ok() -> Out { Out { ret: 0, ports: vec![], ool: None, data: vec![] } }
    fn err(r: i32) -> Out { Out { ret: r, ..Out::ok() } }
    fn port(o: Obj) -> Out { Out { ports: vec![o], ..Out::ok() } }
    fn u32(mut self, v: u32) -> Out { self.data.extend(v.to_le_bytes()); self }
    fn u64(mut self, v: u64) -> Out { self.data.extend(v.to_le_bytes()); self }
    /// c_string[*:N]: offset 0, count (with the NUL), the bytes padded to 4.
    fn cstr(mut self, s: &str) -> Out { self.data.extend(0u32.to_le_bytes()); self.data.extend((s.len() as u32 + 1).to_le_bytes()); self.data.extend(s.as_bytes()); self.data.push(0); self.pad() }
    fn inband(mut self, b: &[u8]) -> Out { self.data.extend((b.len() as u32).to_le_bytes()); self.data.extend(b); self.pad() }
    fn pad(mut self) -> Out { while self.data.len() % 4 != 0 { self.data.push(0); } self }
}

const NOT_FOUND: i32 = 0xe00002f0u32 as i32;
pub const BAD_ARGUMENT: i32 = 0xe00002c2u32 as i32;
const NO_RESOURCES: i32 = 0xe00002beu32 as i32;
const IPC_ERROR: i32 = 0xe00002bfu32 as i32;
const NO_SPACE: i32 = 0xe00002dbu32 as i32;
const NO_EVENT: i32 = 0xe00002bcu32 as i32; // kIOReturnError
const UNSUPPORTED: i32 = 0xe00002c7u32 as i32;

/// Reads a request's data (after the header, descriptors and NDR).
struct Rd<'a> { d: &'a [u8], p: usize }
impl Rd<'_> {
    fn u32(&mut self) -> u32 { let v = self.d.get(self.p..self.p + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap())); self.p += 4; v }
    fn u64(&mut self) -> u64 { let v = self.d.get(self.p..self.p + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap())); self.p += 8; v }
    fn bytes(&mut self, n: usize) -> Vec<u8> { let v = self.d.get(self.p..(self.p + n).min(self.d.len())).unwrap_or(&[]).to_vec(); self.p += (n + 3) & !3; v }
    fn cstr(&mut self) -> String { self.u32(); let n = self.u32() as usize; String::from_utf8_lossy(&self.bytes(n)).trim_end_matches('\0').to_string() }
    fn inband(&mut self) -> Vec<u8> { let n = self.u32() as usize; self.bytes(n) }
    fn scalars(&mut self) -> Vec<u64> { let n = self.u32().min(16); (0..n).map(|_| self.u64()).collect() }
}

fn matching(raw: &[u8]) -> Option<V> {
    if raw.first() == Some(&0xd3) { return unserialize(raw); }
    // XML matching (the old calls): the class and the name are what anyone asks this way.
    let s = String::from_utf8_lossy(raw);
    let get = |k: &str| s.split(&format!("<key>{k}</key>")).nth(1).and_then(|r| r.split("<string>").nth(1)).and_then(|r| r.split("</string>").next()).map(str::to_string);
    let mut m = V::Dict(vec![]);
    for k in ["IOProviderClass", "IONameMatch", "IOBSDName"] { if let Some(v) = get(k) { m.set(k, st(&v)); } }
    Some(m)
}

fn describe(m: &V) -> String { let mut s = String::new(); xml(&mut s, m); s.chars().take(240).collect() }

/// A node's properties as they are now: the battery's take the phone's last reading.
fn props(n: usize) -> std::borrow::Cow<'static, V> {
    use std::borrow::Cow;
    if reg()[n].cls == "AppleSmartBattery" {
        if let Some(r) = crate::ipc::battery() { let mut p = reg()[n].props.clone(); crate::battery::overlay(&mut p, &r); return Cow::Owned(p); }
    }
    if let Some(us) = crate::hid::wanted(&reg()[n].name) { let mut p = reg()[n].props.clone(); p.set("ReportInterval", V::Num(us as u64, 64)); return Cow::Owned(p); }
    Cow::Borrowed(&reg()[n].props)
}

/// A request on the IOKit main port (kind 0), an entry (1), an iterator (2) or a user client (3).
/// `items`/`pos` belong to the iterator. `log` takes the notes.
pub fn serve(kind: u8, node: Option<usize>, conn_type: u32, items: &mut (Vec<usize>, usize), id: u32, d: &[u8], log: &dyn Fn(&str)) -> Out {
    let mut rd = Rd { d, p: 0 };
    let need = |f: &dyn Fn(usize) -> Out| node.filter(|&n| n < reg().len()).map_or(Out::err(BAD_ARGUMENT), f);
    match id {
        2877 => Out::ok().u64(0x0000_0000_1348_0000), // io_server_version
        2800 => match kind { 2 => Out::ok().cstr("IOUserIterator"), 3 => Out::ok().cstr("IOUserClient"), _ => need(&|n| Out::ok().cstr(&reg()[n].cls)) },
        2801 => { let c = rd.cstr(); Out::ok().u32(node.is_some_and(|n| conforms(&reg()[n], &c)) as u32) }
        2860 => {
            let c = rd.cstr();
            let sup = reg().iter().find_map(|n| n.chain.windows(2).find(|w| w[0] == c).map(|w| w[1].clone()));
            sup.map_or(Out::err(NOT_FOUND), |s| Out::ok().cstr(&s))
        }
        2802 => { let o = items.0.get(items.1).map_or(Obj::Null, |&i| Obj::Entry(i)); items.1 += 1; Out::port(o) } // io_iterator_next
        2803 => { items.1 = 0; Out::ok() }
        2834 => Out::ok().u32(1),
        2844 | 2882 => need(&|n| {
            let mut rd = Rd { d, p: 0 };
            let raw = if id == 2844 { rd.cstr().into_bytes() } else { rd.inband() };
            matching(&raw).map_or(Out::err(BAD_ARGUMENT), |m| Out::ok().u32(matches(n, &m) as u32))
        }),
        2873 | 2804 | 2880 | 2881 => {
            let raw = if id == 2873 || id == 2804 { rd.cstr().into_bytes() } else { rd.inband() };
            let Some(m) = matching(&raw) else { return Out::err(BAD_ARGUMENT) };
            let found = match_all(&m);
            log(&format!("androk: IOKit match {} -> {}", describe(&m), found.len()));
            if id == 2873 || id == 2880 { Out::port(found.first().map_or(Obj::Null, |&i| Obj::Entry(i))) } else { Out::port(Obj::Iter(found)) }
        }
        // io_service_add_notification(_bin, _64): an iterator over what matches now; nothing
        // is published later.
        2883 | 2884 | 2849 | 2868 => {
            let ty = rd.cstr();
            let raw = if id == 2849 || id == 2868 { rd.cstr().into_bytes() } else { rd.inband() };
            let m = matching(&raw).unwrap_or(V::Dict(vec![]));
            let found = if matches!(ty.as_str(), "IOServiceFirstPublish" | "IOServicePublish" | "IOServiceFirstMatch" | "IOServiceMatched") { match_all(&m) } else { vec![] };
            log(&format!("androk: IOKit notification {ty} {} -> {}", describe(&m), found.len()));
            Out::port(Obj::Iter(found))
        }
        2850 | 2869 => Out::port(Obj::Iter(vec![])), // io_service_add_interest_notification: nothing changes
        2809 => { let p = rd.cstr(); let f = from_path(&p); log(&format!("androk: IOKit path {p} -> {f:?}")); Out::port(f.map_or(Obj::Null, Obj::Entry)) }
        2827 => Out::port(Obj::Entry(0)),
        2887 => { let nm = rd.cstr(); Out::ok().u32(reg().iter().any(|n| n.planes & 2 != 0 && n.name == nm) as u32) }
        2810 | 2843 => need(&|n| Out::ok().cstr(&reg()[n].name)),
        2854 => need(&|n| {
            let mut rd = Rd { d, p: 0 };
            let plane = rd.cstr();
            let Some(p) = reg()[n].parent else { return Out::err(NOT_FOUND) };
            let k = children_in(p, bit(&plane)).iter().position(|&c| c == n).unwrap_or(0);
            Out::ok().cstr(&(k + 1).to_string())
        }),
        2826 => need(&|n| { let mut rd = Rd { d, p: 0 }; Out::ok().cstr(&path_of(n, &rd.cstr())) }),
        2829 => { let pl = rd.cstr(); Out::ok().u32(node.is_some_and(|n| reg()[n].planes & bit(&pl) != 0) as u32) }
        2871 => Out::ok().u64(node.map_or(0, |n| reg()[n].id)),
        2813 | 2814 | 2833 | 2806 => {
            let plane = rd.cstr();
            let b = bit(&plane);
            let mut v = vec![];
            if id == 2813 { if let Some(n) = node { v = children_in(n, b); } }
            if id == 2814 { if let Some(p) = node.and_then(|n| reg()[n].parent) { v.push(p); } }
            if id == 2833 || id == 2806 {
                let opts = rd.u32();
                let start = if id == 2806 { if b == 2 { dt_root() } else { Some(0) } } else { node };
                if let (Some(s), true) = (start, opts & 2 != 0) { // kIORegistryIterateParents
                    let mut up = reg()[s].parent;
                    while let Some(p) = up {
                        if reg()[p].planes & b != 0 { v.push(p); }
                        up = reg()[p].parent.filter(|_| opts & 1 != 0);
                    }
                } else if let Some(s) = start {
                    let mut q: std::collections::VecDeque<usize> = children_in(s, b).into();
                    while let Some(c) = q.pop_front() { v.push(c); if opts & 1 != 0 { q.extend(children_in(c, b)); } }
                }
            }
            Out::port(Obj::Iter(v))
        }
        2812 => need(&|n| {
            let mut rd = Rd { d, p: 0 };
            let (nm, cap) = (rd.cstr(), rd.u32());
            let p = props(n);
            let Some(v) = p.get(&nm) else { return Out::err(NO_RESOURCES) };
            let b = match v { V::Data(d) => d.clone(), V::Str(s) => { let mut b = s.as_bytes().to_vec(); b.push(0); b } V::Num(x, bits) => x.to_le_bytes()[..if *bits <= 32 { 4 } else { 8 }].to_vec(),
                V::Bool(t) => if *t { b"Yes\0".to_vec() } else { b"No\0".to_vec() }, _ => return Out::err(BAD_ARGUMENT) };
            if b.len() > cap as usize { return Out::err(IPC_ERROR); }
            Out::ok().inband(&b)
        }),
        2805 | 2879 | 2889 | 2855 => need(&|n| {
            let mut rd = Rd { d, p: 0 };
            let (nm, opts) = if id == 2805 { (rd.cstr(), 0) } else { let _plane = rd.cstr(); let nm = rd.cstr(); (nm, rd.u32()) };
            let p = props(n);
            // XNU makes this one up: the names of all the others. libMobileGestalt knows the names it wants only by
            // their hashes and looks for them in this list: without it the phone had no haptics.
            let names = match &*p { V::Dict(d) if nm == "IORegistryEntryPropertyKeys" => Some(V::Arr(d.iter().map(|(k, _)| st(k)).collect())), _ => None };
            let mut v = names.as_ref().or_else(|| p.get(&nm));
            if v.is_none() && opts & 2 != 0 { let mut c = reg()[n].parent; while let (None, Some(x)) = (v, c) { v = reg()[x].props.get(&nm); c = reg()[x].parent; } }
            let Some(v) = v else { return Out::err(NOT_FOUND) };
            let bytes = if id == 2805 || id == 2855 { let mut s = String::new(); xml(&mut s, v); let mut b = s.into_bytes(); b.push(0); b } else { serialize(v) };
            prop_reply(id == 2889, bytes, &mut rd)
        }),
        2811 | 2878 | 2888 => need(&|n| {
            let mut rd = Rd { d, p: 0 };
            let all = &*props(n);
            let bytes = if id == 2811 { let mut s = String::new(); xml(&mut s, all); let mut b = s.into_bytes(); b.push(0); b } else { serialize(all) };
            prop_reply(id == 2888, bytes, &mut rd)
        }),
        2816 | 2832 | 2890 | 2851 | 2818 | 2867 | 2864 => Out::ok(), // registration, notifications, close: nothing to keep
        2828 | 2821 => Out::ok().u32(0), // properties set: ipc.rs hands them on (set_properties)
        2831 => Out::ok().u32(0), // io_service_get_busy_state
        2856 => Out::ok().u64(0).u32(0).u64(0), // io_service_get_state
        2862 => need(&|n| {
            // io_service_open_extended(task, type, ndr, properties): the user client, and its result
            let t = data_of_open(d);
            log(&format!("androk: IOKit open {} type {t}", reg()[n].cls));
            if reg()[n].cls.starts_with("IO80211") { return Out::err(UNSUPPORTED); } // the Wi-Fi card has its ioctls (wifi.rs)
            if t == crate::hid::FAST && conforms(&reg()[n], "IOHIDEventService") && reg()[n].name != "devicemotion" { return Out::err(UNSUPPORTED); }
            if reg()[n].cls == "RgfxAccelerator" && t == crate::gpu::RGSE {
                let Some(e) = crate::ipc::unlocked(crate::gpu::event_open) else { return Out::err(UNSUPPORTED) };
                return Out::port(Obj::Event(e)).u32(0);
            }
            if reg()[n].cls == "RgfxAccelerator" { let r = crate::ipc::unlocked(|| crate::gpu::open(t)); if r != 0 { return Out::err(r); } }
            Out { ret: 0, ports: vec![Obj::Connect(n, t)], ool: None, data: 0u32.to_le_bytes().to_vec() }
        }),
        2817 => need(&|n| Out::port(Obj::Entry(n))), // io_connect_get_service
        // io_connect_map_memory_into_task(type, ...): a HID service's event queue, or the display's frame info
        2863 => need(&|n| {
            let mem = if reg()[n].cls == "IOMobileFramebufferShim" { if data_of_open(d) == crate::display::INFO_TYPE { crate::display::info_queue() } else { None } }
                else if conforms(&reg()[n], "IOHIDEventService") { if conn_type == crate::hid::FAST { crate::hid::fast_page() } else { crate::hid::queue(n) } }
                // Where a program's own HID device would hear of reports to it: none come, but its library ends the program without the queue.
                else if reg()[n].cls == "IOHIDResource" { crate::hid::queue(n) } else { None };
            match mem { Some((at, size)) => Out::ok().u64(at).u64(size), None => Out::err(UNSUPPORTED) }
        }),
        2865 | 2866 => need(&|n| connect_method(n, conn_type, id == 2866, d, log)),
        _ => { log(&format!("androk: IOKit MIG {id} ({}) missing", crate::names::mig(id))); Out::err(UNSUPPORTED) }
    }
}

/// io_connect_set_properties, io_registry_entry_set_properties: how often iOS wants a motion sensor's samples, and where its
/// brightness slider is (16.16; after iDroid's service_properties).
pub fn set_properties(n: usize, raw: &[u8]) {
    if reg()[n].cls == "AppleARMBacklight" {
        if let Some(&V::Num(v @ 0..=65536, _)) = matching(raw).as_ref().and_then(|p| p.get("DisplayBrightnessSliderPosition")) { crate::hid::brightness(v as u32); }
        return;
    }
    if !conforms(&reg()[n], "IOHIDEventService") { return; }
    if let Some(us) = matching(raw).as_ref().and_then(|p| p.get("ReportInterval")) { crate::hid::rate(&reg()[n].name, us.n() as u32); }
}

/// io_service_open_extended's data: connect_type, then the NDR record and the properties count.
fn data_of_open(d: &[u8]) -> u32 { d.get(0..4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap())) }

/// A property reply: out of line, or for the _buf calls into the caller's buffer when it fits.
fn prop_reply(buf_call: bool, bytes: Vec<u8>, rd: &mut Rd) -> Out {
    if buf_call {
        let (buf, size) = (rd.u64(), rd.u64());
        if buf != 0 && size >= bytes.len() as u64 {
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf as *mut u8, bytes.len()) };
            return Out { ool: Some(vec![]), ..Out::ok() }.u64(bytes.len() as u64).u32(0);
        }
        let n = bytes.len() as u32;
        return Out { ool: Some(bytes), ..Out::ok() }.u64(0).u32(n);
    }
    let n = bytes.len() as u32;
    Out { ool: Some(bytes), ..Out::ok() }.u32(n)
}

/// io_connect_method on a shared event's port (gpu.rs).
pub fn event_call(name: u64, d: &[u8]) -> Out {
    let mut rd = Rd { d, p: 0 };
    let (sel, scalars, _) = (rd.u32(), rd.scalars(), rd.inband());
    let _ool_in = (rd.u64(), rd.u64());
    let (_, n) = (rd.u32(), rd.u32().min(16));
    let mut out = vec![0u64; n as usize];
    let r = crate::ipc::unlocked(|| crate::gpu::event_method(name, sel, &scalars, &mut out));
    if r != 0 { crate::ipc::log(&format!("androk: GPU event {name} method {sel}: {r:#x}")); return Out::err(r); }
    out.into_iter().fold(Out::ok().inband(&[]).u32(n), Out::u64).u64(0)
}

fn render_server() -> bool {
    static IS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS.get_or_init(|| crate::ipc::exe_of(std::process::id() as i32).is_some_and(|e| e.ends_with("/backboardd")))
}
/// io_connect_method(selector, scalars, inband, ool in, out counts, ool out) of a user client.
fn connect_method(n: usize, conn_type: u32, async_call: bool, d: &[u8], log: &dyn Fn(&str)) -> Out {
    let mut rd = Rd { d, p: 0 };
    if async_call { let nref = rd.u32(); for _ in 0..nref.min(8) { rd.u64(); } }
    let sel = rd.u32();
    crate::jetsam::method(n, sel);
    let scalars = rd.scalars();
    let mut inband = rd.inband();
    let (ool_in, ool_in_size) = (rd.u64(), rd.u64());
    if ool_in != 0 && ool_in_size != 0 && ool_in_size <= 64 << 20 { inband = unsafe { std::slice::from_raw_parts(ool_in as *const u8, ool_in_size as usize) }.to_vec(); }
    let (inband_out, scalar_out) = (rd.u32(), rd.u32().min(16));
    let (ool_out, ool_out_size) = (rd.u64(), rd.u64());
    let cls = reg()[n].cls.as_str();
    let mut oscal = vec![0u64; scalar_out as usize];
    let mut obytes: Vec<u8> = vec![];
    // IOSurfaceRoot: create (0) from the properties dictionary, the rest in iosurface; a lock
    // result larger than the inband room goes to the caller's out-of-line buffer.
    if cls == "IOSurfaceRoot" {
        if async_call { return Out::ok().inband(&[]).u32(scalar_out).u64(0); } // notifications: accepted, never fired
        use crate::iosurface as ios;
        // A surface's ports (34, 35) are the kernel's; the rest has a lock of its own, and can ask the GPU's host.
        let r = if matches!(sel, 34 | 35) { ios::method(sel, &scalars, &inband, &mut oscal) } else { crate::ipc::unlocked(|| {
            if sel != 0 { return ios::method(sel, &scalars, &inband, &mut oscal); }
            let mut p = ios::props(&unserialize(&inband).ok_or(ios::BAD_ARGUMENT)?);
            if ios::layout(&mut p) { ios::create(p) } else { Err(if p.fmt >> 24 == b'&' as u32 { ios::UNSUPPORTED } else { ios::BAD_ARGUMENT }) }
        }) };
        let b = match r { Ok(b) => b, Err(e) => { log(&format!("androk: IOSurface method {sel} {scalars:x?}: {e:#x}")); return Out::err(e); } };
        let mut ool_written = 0u64;
        if b.len() > inband_out as usize {
            if ool_out == 0 || (b.len() as u64) > ool_out_size { return Out::err(NO_SPACE); }
            unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), ool_out as *mut u8, b.len()) };
            ool_written = b.len() as u64;
        } else { obytes = b; }
        let mut o = Out::ok().inband(&obytes).u32(scalar_out);
        for s in oscal { o = o.u64(s); }
        return o.u64(ool_written);
    }
    if cls == "RgfxAccelerator" {
        // reims-vgpu's clients: the GPU host answers (gpu.rs); a struct larger than the inband room goes out of line.
        let room = if ool_out != 0 { ool_out_size } else { inband_out as u64 };
        // The host's answer can take long (a wait for the GPU): every task waits on the kernel lock meanwhile.
        let t0 = std::time::Instant::now();
        let r = crate::ipc::unlocked(|| crate::gpu::method(conn_type, sel, &scalars, &inband, room, &mut oscal));
        if t0.elapsed() > std::time::Duration::from_millis(200) { log(&format!("androk: GPU client {conn_type:#x} method {sel:#x} took {} ms", t0.elapsed().as_millis())); }
        let b = match r { Ok(b) => b, Err(e) => { log(&format!("androk: GPU client {conn_type:#x} method {sel:#x} -> {e:#x}")); return Out::err(e) } };
        let mut ool_written = 0u64;
        if ool_out != 0 {
            unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), ool_out as *mut u8, b.len()) };
            ool_written = b.len() as u64;
        } else { obytes = b; }
        let mut o = Out::ok().inband(&obytes).u32(scalar_out);
        for s in oscal { o = o.u64(s); }
        return o.u64(ool_written);
    }
    if cls == "IOMobileFramebufferShim" && !matches!(sel, 4 | 5 | 6) { log(&format!("androk: IOMFB method {sel} (in {}/{}, out {scalar_out}/{inband_out})", scalars.len(), inband.len())); }
    if cls == "AppleM2ScalerCSCDriver" {
        // A request with a shared event (a port among its words from 0x70 on) waits for one or is waited for, which a copy
        // here does neither of: refused, the caller takes the GPU's way too (iDroid's finding).
        let events = || (0x70..inband.len().saturating_sub(3)).step_by(4).any(|o| crate::ipc::event_of_port(u32::from_le_bytes(inband[o..o + 4].try_into().unwrap())).is_some());
        let no = async_call || sel == 1 && (inband.len() != crate::scaler::REQUEST || events());
        // The render server copies the screen for a recording with it, and makes no picture of the recording without.
        if sel == 1 && render_server() {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| log(&format!("androk: the render server's first use of the scaler: {} bytes, async {async_call}, events {}, refused {no}", inband.len(), events())));
        }
        if no { return Out::err(UNSUPPORTED); }
        // The rest (settings, filters, histograms) changes nothing a copy here does.
        if sel == 1 { if let Err(e) = crate::ipc::unlocked(|| crate::scaler::transfer(&inband, log)) { return Out::err(e); } }
        obytes.resize(inband_out as usize, 0);
        let mut o = Out::ok().inband(&obytes).u32(scalar_out);
        for s in oscal { o = o.u64(s); }
        return o.u64(0);
    }
    match (cls, sel) {
        // IOHIDLib's FastPath: open, close, the latest event into its memory.
        ("IOHIDEventDriver", 0..=2) if conn_type == crate::hid::FAST => if sel == 2 { crate::hid::fast_copy() },
        // A program's own HID device: create, terminate, a report, register.
        ("IOHIDResource", 0) => {
            let device = unserialize(&inband);
            let descriptor = device.as_ref().and_then(|p| p.get("ReportDescriptor")).map(|d| if let V::Data(d) = d { d.as_slice() } else { &[] });
            if !crate::hid::is_home(descriptor, &inband) {
                log(&format!("androk: a HID device not known: {}", device.as_ref().map_or_else(|| String::from_utf8_lossy(&inband).chars().take(600).collect(), describe)));
                return Out::err(UNSUPPORTED);
            }
        }
        ("IOHIDResource", 1) => crate::hid::user_home(false),
        ("IOHIDResource", 2) if inband.len() == 1 => crate::hid::user_home(inband[0] & 1 != 0),
        ("IOHIDResource", 4) => {}
        ("IOHIDResource", _) => return Out::err(UNSUPPORTED),
        // copyEvent(type, options; an event that names the key): where the ring switch is, or which way up the phone.
        // An error without one, as XNU: backboardd takes an empty answer for the last one it got.
        ("IOHIDEventDriver", 2) => {
            obytes = crate::hid::now_at(&reg()[n].name, scalars.first().copied().unwrap_or(0), &inband);
            if obytes.is_empty() { return Out::err(NO_EVENT); }
            obytes.truncate(inband_out as usize);
        }
        ("AppleKeyStore", 3 | 5 | 7 | 8 | 9 | 15 | 17 | 32 | 35 | 42) => match crate::passcode::call(sel, &scalars) {
            Ok((n, b)) => { if let Some(s) = oscal.first_mut() { *s = n; } obytes = b; }
            Err(e) => return Out::err(e),
        },
        // aks_wrap_key: no SEP keeps the class keys here; a wrapped key is the key in an
        // envelope (magic 'IDKW', class) that only unwraps as that class (iDroid's way).
        ("AppleKeyStore", 10) if !inband.is_empty() && inband.len() <= 64 => {
            let class = scalars.get(1).copied().unwrap_or(0) as u32;
            if (inband_out as usize) < inband.len() + 8 { return Out::err(NO_SPACE); }
            obytes.extend(0x574b_4449u32.to_le_bytes());
            obytes.extend(class.to_le_bytes());
            obytes.extend(&inband);
            if let Some(s) = oscal.first_mut() { *s = class as u64; }
        }
        ("AppleKeyStore", 11) => {
            let class = scalars.get(1).copied().unwrap_or(0) as u32;
            let ok = inband.len() > 8 && inband[..4] == 0x574b_4449u32.to_le_bytes() && inband[4..8] == class.to_le_bytes();
            if !ok || (inband_out as usize) < inband.len() - 8 { return Out::err(BAD_ARGUMENT); }
            obytes = inband[8..].to_vec();
        }
        // The panel, as iBoot leaves it: its pixels, pixels an inch and inches, on, the main display.
        ("IOMobileFramebufferShim", 8 | 28 | 29) => {
            let s = crate::display::screen();
            match sel {
                8 => if oscal.len() >= 2 { oscal[0] = s.w as u64; oscal[1] = s.h as u64; },
                28 => if let Some(o) = oscal.first_mut() { *o = s.ppi() as u64; },
                _ => for n in [s.h, s.w] { obytes.extend((n as f32 / s.ppi() as f32).to_le_bytes()); },
            }
        }
        // RequestPowerChange(on)
        ("IOMobileFramebufferShim", 12) if !scalars.is_empty() => crate::panel::power(scalars[0] != 0),
        ("IOMobileFramebufferShim", 18 | 25) => { if let Some(s) = oscal.first_mut() { *s = 1; } }
        ("IOMobileFramebufferShim", 4) => {
            thread_local!(static HINTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
            if !HINTED.with(|h| h.replace(true)) { crate::ipc::unlocked(|| crate::gpu::frame_thread(true)); }
            frame_stats();
            static SWAP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0); if let Some(s) = oscal.first_mut() { *s = SWAP.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1; } }
        // SwapEnd: the presentation time asked for at 0, the swap id at 0x98, then each of 4 layers' surface id. 27.3's longer
        // state has the ids 0x40 further on (after iDroid, GPL-3.0).
        // shortcut: one layer is shown. QuartzCore gives no picture a layer of its own (run/cache.rs); blend them if anything does
        ("IOMobileFramebufferShim", 5 | 6) => {
            let w = |o: usize| inband.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
            let ids = if inband.len() >= 0x830 { 0xd8 } else { 0x98 };
            static STATE: std::sync::Once = std::sync::Once::new();
            if !inband.is_empty() { STATE.call_once(|| log(&format!("androk: the first swap's state, {} bytes:{}", inband.len(),
                (0..inband.len() / 4).filter(|i| w(4 * i) != 0).take(60).map(|i| format!(" {:x}:{:x}", 4 * i, w(4 * i))).collect::<String>()))); }
            crate::panel::SWAPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            crate::panel::serve(); // touches come over it, also when no frame does
            let mut layers = (1..=4).map(|l| w(ids + 4 * l)).filter(|&id| id != 0);
            // Its 5 slots of events: the values to wait for and to signal, and the events' ports (after iDroid).
            let v = |o: usize| w(o) as u64 | (w(o + 4) as u64) << 32;
            let events = |ports: usize, values: usize| (0..5).filter_map(|i| Some((crate::ipc::event_of_port(w(ports + ids - 0x98 + 4 * i))?, v(values + 8 * i)))).collect::<Vec<_>>();
            let (waits, signals) = (events(0x2a8, 0x50), events(0x2bc, 0x78));
            let first = layers.next();
            if first.is_some() || !waits.is_empty() || !signals.is_empty() {
                if layers.next().is_some() {
                    static SAID: std::sync::Once = std::sync::Once::new();
                    SAID.call_once(|| log("androk: a swap of several layers: only the first is shown"));
                }
                crate::ipc::unlocked(|| crate::display::swap_end(w(ids), first.unwrap_or(0), v(0), waits, signals));
            }
        }
        // The frame info (display.rs): a value's name, the values wanted, on or off. No names without the GPU's
        // host: nothing tells when a swap was on the glass then, and the compositor's timer runs free.
        ("IOMobileFramebufferShim", 74) if oscal.len() >= 2 && !scalars.is_empty() => {
            use crate::display::INFO_NAMES as N;
            let told = N.get(scalars[0] as usize).filter(|_| crate::gpu::here());
            if told.is_none() && scalars[0] != 0 { return Out::err(BAD_ARGUMENT); }
            if let Some(name) = told { oscal[..2].copy_from_slice(&[N.len() as u64, 1]); obytes = name.as_bytes().to_vec(); } // 1: by a data queue
            obytes.resize(inband_out as usize, 0);
        }
        ("IOMobileFramebufferShim", 73) if scalars.len() >= 2 && scalars[0] == crate::display::INFO_TYPE as u64 => crate::display::want(scalars[1]),
        ("IOMobileFramebufferShim", 72) if scalars.len() >= 3 && scalars[2] == crate::display::INFO_TYPE as u64 => crate::display::enable(scalars[0] != 0),
        // The volume role (APFS_VOL_ROLE_*, u16) by index, in the order of storage().
        ("AppleAPFSContainer", 9) if inband.len() >= 4 => {
            const ROLES: [u16; 7] = [0x1, 0x40, 0x10, 0x8, 0xC0, 0x100, 0x140];
            let i = u32::from_le_bytes(inband[..4].try_into().unwrap()) as usize;
            let Some(r) = ROLES.get(i) else { return Out::err(NOT_FOUND) };
            obytes.extend(r.to_le_bytes());
        }
        // kPMRequestIdleSleepRevert: awake.
        ("IOPMrootDomain", 17) => { if let Some(s) = oscal.first_mut() { *s = 1; } }
        _ => log(&format!("androk: IOKit {cls} method {sel} (in {}/{}, out {scalar_out}/{inband_out}): zeroes", scalars.len(), inband.len())),
    }
    if obytes.len() > inband_out as usize { obytes.truncate(inband_out as usize); }
    let mut o = Out::ok().inband(&obytes).u32(scalar_out);
    for s in oscal { o = o.u64(s); }
    o.u64(0) // ool_output_size
}

/// Iterators of this process (an iterator port's data is its index here).
pub static ITERS: Mutex<Vec<(Vec<usize>, usize)>> = Mutex::new(Vec::new());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_round_trip() {
        let v = dict(&[("IOProviderClass", st("AppleKeyStore")), ("n", num(7)), ("a", V::Arr(vec![V::Bool(true), data(b"x")]))]);
        assert_eq!(unserialize(&serialize(&v)), Some(v));
    }

    #[test]
    fn services_match_and_paths_resolve() {
        let m = dict(&[("IOProviderClass", st("AppleKeyStore"))]);
        let found = match_all(&m);
        assert_eq!(found.len(), 1);
        assert_eq!(reg()[found[0]].name, "AppleKeyStore");
        assert_eq!(from_path("IOService:/N841AP/AppleKeyStore"), Some(found[0]));
        assert_eq!(path_of(found[0], "IOService"), "IOService:/N841AP/AppleKeyStore");
        let bsd = match_all(&dict(&[("IOProviderClass", st("IOMedia")), ("BSD Name", st("disk0s1s2"))]));
        assert_eq!(bsd.len(), 1);
        for (class, name) in [("IONetworkController", "AndroiWLAN"), ("IOPMPowerSource", "AppleSmartBattery"), ("IONetworkStack", "IONetworkStack")] {
            let found = match_all(&dict(&[("IOProviderClass", st(class))]));
            assert_eq!(found.iter().map(|&i| reg()[i].name.as_str()).collect::<Vec<_>>(), [name]);
        }
        // libMobileGestalt walks up from the card (create_iterator, recursively, parents) to its address.
        let card = match_all(&dict(&[("IOProviderClass", st("IONetworkController"))]))[0];
        let ask = Out::ok().cstr("IOService").u32(3).data;
        let Obj::Iter(up) = &serve(1, Some(card), 0, &mut (vec![], 0), 2833, &ask, &|_| ()).ports[0] else { panic!("no iterator") };
        assert_eq!(up.iter().find_map(|&i| reg()[i].props.get("local-mac-address")), Some(&data(&MAC)));
        assert_eq!(up.last(), Some(&0));
        // The names of a node's properties, which libMobileGestalt compares by hash.
        let ask = Out::ok().cstr("IOService").cstr("IORegistryEntryPropertyKeys").u32(0).data;
        let names = serve(1, Some(found[0]), 0, &mut (vec![], 0), 2879, &ask, &|_| ()).ool.unwrap();
        let V::Dict(d) = &reg()[found[0]].props else { panic!("no table") };
        assert_eq!(unserialize(&names), Some(V::Arr(d.iter().map(|(k, _)| st(k)).collect())));
    }

    #[test]
    fn only_displays_that_are_there_are_in_the_devicetree() {
        fn node(name: &str, children: &[Vec<u8>]) -> Vec<u8> {
            let mut b = [1u32.to_le_bytes(), (children.len() as u32).to_le_bytes()].concat();
            let mut key = [0u8; 32];
            key[..4].copy_from_slice(b"name");
            let mut value = name.as_bytes().to_vec();
            value.push(0);
            b.extend(key);
            b.extend((value.len() as u32).to_le_bytes());
            value.resize(value.len().next_multiple_of(4), 0);
            b.extend(value);
            children.iter().for_each(|c| b.extend(c));
            b
        }
        let r = build(&node("device-tree", &[node("arm-io", &[node("disp0", &[]), node("dispext0", &[node("inside", &[])]), node("after", &[])])]));
        let has = |n: &str| r.iter().any(|x| x.planes & 2 != 0 && x.name == n);
        assert!(has("disp0") && has("after") && !has("dispext0") && !has("inside"));
    }

    #[test]
    fn devicetree_of_the_phone() {
        // The XR's DeviceTree, when this machine has it (ANDROK_DT=path): chosen, disp0, the shim.
        let Some(b) = std::env::var_os("ANDROK_DT").and_then(|p| std::fs::read(p).ok()) else { return };
        let r = build(&b);
        let names: Vec<&str> = r.iter().map(|n| n.name.as_str()).collect();
        for want in ["device-tree", "chosen", "arm-io", "disp0"] { assert!(names.contains(&want), "{want}"); }
        assert!(r.iter().any(|n| n.cls == "IOMobileFramebufferShim"));
        assert!(names.contains(&"wlan") && !names.contains(&"baseband"));
    }
}
