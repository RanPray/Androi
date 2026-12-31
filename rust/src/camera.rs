//! iOS's cameras are the phone's. iOS reads what a lens can do from Apple's capture profile, which is
//! rewritten here for the phone's lenses at each start (after iDroid's tools/fwprep/camera.go, GPL-3.0);
//! its capture plug-in (androcam/) then asks for frames over a Unix socket that androk connects.

use plist::{Dictionary, Value};
use std::path::Path;

/// One of the phone's lenses, in the sizes iOS is told: both even, 4:3 as an iPhone's.
#[derive(Clone, Debug, PartialEq)]
pub struct Lens {
    pub front: bool,
    /// The ultra wide one on the back, iOS's 0.5x.
    pub wide: bool,
    pub width: u32,
    pub height: u32,
    /// Micrometres a pixel, millimetres, f-number.
    pub pixel: Option<f32>,
    pub focal: Option<f32>,
    pub aperture: Option<f32>,
    pub autofocus: bool,
    /// The phone's LED is beside it.
    pub flash: bool,
}

/// The iPhone 18 Pro's, else the iPhone XR's.
fn folder(root: &Path) -> std::path::PathBuf {
    let all = root.join("System/Library/PrivateFrameworks/CMCapture.framework");
    let v63 = all.join("V63");
    if v63.join("AVCaptureSession.plist").exists() { v63 } else { all.join("N841") }
}

/// Whether iOS gets the lenses while the switch in Settings was never touched: with more than 4 GB.
pub fn by_default() -> bool { crate::device::ram_class(crate::device::ram_gib()) > 4 }

/// Writes the capture profile and the Camera app's first settings into iOS's root.
pub fn configure(root: &Path, lenses: &[Lens]) -> Result<(), String> {
    let (path, apple) = (folder(root).join("AVCaptureSession.plist"), folder(root).join("AVCaptureSession.apple.plist"));
    if !apple.exists() { std::fs::copy(&path, &apple).map_err(|e| e.to_string())?; }
    let source = Value::from_file(&apple).map_err(|e| e.to_string())?;
    let mut made = Vec::new();
    profile(source, lenses).ok_or("no profile for these lenses")?.to_writer_binary(&mut made).map_err(|e| e.to_string())?;
    if std::fs::read(&path).is_ok_and(|now| now == made) { return Ok(()); }
    std::fs::write(&path, made).map_err(|e| e.to_string())
}

/// JPEG and no panorama: there is no HEVC encoder, and a panorama needs the gyroscope's times.
pub fn first_settings(prefs: &Path) -> bool {
    let seed = |file: &str, key: &str, v: Value| {
        let p = prefs.join(file);
        let mut d = Value::from_file(&p).ok().and_then(Value::into_dictionary).unwrap_or_default();
        if d.contains_key(key) { return true; }
        d.insert(key.into(), v);
        Value::Dictionary(d).to_file_binary(&p).is_ok()
    };
    seed("com.apple.camera.plist", "CAMUserPreferenceCaptureEncodingBehavior", 1.into())
        && seed("com.apple.camera.plist", "CAMUserPreferenceDidPerformSpatialOverCaptureHighEfficiencyUpgrade", true.into())
        && seed("com.apple.act.plist", "robustPano.enable", false.into())
}

/// What the chip of an iPhone does for its cameras, where this part of the profile speaks of it: off. After iDroid's camera.go
/// (GPL-3.0). With smart styles or the relighting of who is in it iOS 27 wants masks of what is in the picture and does not start the camera without them.
fn plain(d: &mut Dictionary) {
    for k in ["BackgroundBlurSupported", "BackgroundReplacementSupported", "ReactionEffectsSupported", "StudioLightingSupported", "smartCameraSupported",
        "softISPSupported", "livePhotoVitalityScoringSupported", "objectDetectionSupported", "faceTrackingSupported", "visionDataDeliverySupported", "HEVCPreferred",
        "LensSmudgeDetectionSupported", "singleFrameHighlightRecoverySupported", "lowlightSingleFrameHighlightRecoverySupported",
        "CinematicVideoWithoutEmbeddedDepthSupported", "ProResSupported"] {
        if d.contains_key(k) { d.insert(k.into(), false.into()); }
    }
    for k in ["SemanticRenderingVersion", "SmartStyleRenderingVersion", "TextureStyleRenderingVersion", "SubjectRelightingPreviewVersion", "SWFRVersion", "DCProcessorVersion"] { if d.contains_key(k) { d.insert(k.into(), 0.into()); } }
}

fn dict<const N: usize>(d: [(&str, Value); N]) -> Value { Value::Dictionary(d.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()) }

/// Apple's profile for the iPhone XR with its microphone and only these lenses, each with one stream of its size, 15 to
/// 30 frames a second, and nothing the phone's chip would do for it.
fn profile(apple: Value, lenses: &[Lens]) -> Option<Value> {
    let mut all = apple.into_dictionary()?;
    let (mut devices, mut seen) = (Vec::new(), false);
    let apples = all.remove("AVCaptureDevices")?.into_array()?;
    let presets = |d: &Dictionary| d.get("MultiStream")?.as_dictionary()?.get("AVCaptureSessionPresets")?.as_dictionary().filter(|p| !p.is_empty()).cloned();
    // The ultra wide lens may have none of its own: it takes the back camera's, as in iDroid's camera.go.
    let backs = apples.iter().filter_map(Value::as_dictionary).find(|d| d.get("uniqueName").and_then(Value::as_string) == Some("Back Camera")).and_then(presets);
    for d in apples {
        let Some(mut d) = d.into_dictionary() else { continue };
        if d.get("mediaType").and_then(Value::as_string) == Some("soun") {
            // androaudio's microphone has one channel.
            d.insert("stereoAudioCaptureSupported".into(), false.into());
            devices.push(Value::Dictionary(d));
            continue;
        }
        // iOS 18 is an iPhone XR, which has no ultra wide lens.
        let (front, wide) = match d.get("uniqueName").and_then(Value::as_string) { Some("Back Camera") => (false, false), Some("Back Ultra Wide Camera") => (false, true), Some("Front Camera") => (true, false), _ => continue };
        let Some(lens) = lenses.iter().find(|l| l.front == front && l.wide == wide) else { continue };
        let Some(presets) = presets(&d).or_else(|| backs.clone().filter(|_| wide)) else { if wide { continue } else { return None } };
        seen = true;
        d.insert("MultiStream".into(), stream(lens, presets));
        // shortcut: no flash with a photo, whose metering iOS does with the lens itself; the torch only.
        for (k, v) in [("hasTorch", lens.flash), ("hasFlash", false)] { if d.contains_key(k) { d.insert(k.into(), v.into()); } }
        if d.contains_key("hasAutoFocus") {
            for k in ["hasAutoFocus", "smoothAutoFocusSupported"] { d.insert(k.into(), lens.autofocus.into()); }
        }
        plain(&mut d);
        d.insert("stillImageNoiseReductionAndFusionScheme".into(), 0.into());
        d.insert("AndroiPortType".into(), if front { "PortTypeFront" } else if wide { "PortTypeBackSuperWide" } else { "PortTypeBack" }.into());
        d.insert("AndroiLens".into(), Value::Dictionary([("PixelSize", lens.pixel), ("FocalLength", lens.focal), ("LensFNumber", lens.aperture), ("TorchLevel", lens.flash.then_some(0.0))]
            .into_iter().filter_map(|(k, v)| Some((k.to_owned(), Value::from(v?)))).collect()));
        devices.push(Value::Dictionary(d));
    }
    if !seen { return None; }
    all.insert("AVCaptureDevices".into(), Value::Array(devices));
    if let Some(common) = all.get_mut("AVCaptureDeviceCommonSettings").and_then(Value::as_dictionary_mut) { plain(common); }
    Some(Value::Dictionary(all))
}

fn stream(lens: &Lens, mut presets: Dictionary) -> Value {
    let (w, h) = (lens.width, lens.height);
    let whole = format!("{w}x{h}");
    let format = |w: u32, h: u32| dict([("Width", w.into()), ("Height", h.into()), ("CaptureStreamFormat", whole.clone().into()), ("MaxFrameRateOverride", 30.into())]);
    let mut photo = format(w, h);
    // Live Photos. Without its video stabilization: that wants the gyroscope's times.
    photo.as_dictionary_mut().unwrap().insert("IrisSupported".into(), true.into());
    let mut formats = Dictionary::from_iter([("Common".to_owned(), dict([])), (whole.clone(), photo)]);
    let video = if w >= 1280 && h >= 720 { formats.insert("720p30".into(), format(1280, 720)); "720p30" } else { &whole };
    for (name, p) in presets.iter_mut().filter(|(n, _)| *n != "Common") {
        let size = [(640, 480), (1920, 1080), (3840, 2160)].into_iter().find(|&(sw, sh)| w >= sw && h >= sh && name.ends_with(&format!("{sw}x{sh}")));
        let f = match size {
            _ if name.contains("Photo") => whole.clone(),
            Some((sw, sh)) => { let f = format!("{sw}x{sh}"); formats.insert(f.clone(), format(sw, sh)); f }
            None => video.to_owned(),
        };
        *p = dict([("DeviceFormat", f.into()), ("MinFrameRate", 15.into()), ("MaxFrameRate", 30.into())]);
    }
    let sensor = dict([("SensorWidth", w.into()), ("SensorHeight", h.into()), ("MaxFrameRate", 30.into())]);
    dict([("AVCaptureSessionPresets", presets.into()), ("AVCaptureDeviceFormats", formats.into()), ("FigCaptureStreamFormats", dict([(&whole, sensor)]))])
}

/// One plane of a camera picture: `row` bytes from a line to the next, `pixel` from a sample to the next.
pub struct Plane<'a> { pub bytes: &'a [u8], pub row: usize, pub pixel: usize }

impl Plane<'_> {
    /// Its w x h samples after `turns` quarter turns clockwise, each to every `step`th place of `out`.
    /// False: the plane is shorter than its size says.
    fn turn(&self, w: usize, h: usize, turns: u32, out: &mut [u8], step: usize) -> bool {
        let (row, pixel) = (self.row as isize, self.pixel as isize);
        let (right, down) = ((w - 1) * self.pixel, (h - 1) * self.row);
        if right + down >= self.bytes.len() { return false; }
        // Where the first sample is, and the way to the next one and to the next line.
        let (first, dx, dy, width) = match turns % 4 {
            0 => (0, pixel, row, w),
            1 => (down, -row, pixel, h),
            2 => (right + down, -pixel, -row, w),
            _ => (right, row, -pixel, h),
        };
        for (y, line) in out.chunks_mut(width * step).enumerate() {
            let mut at = first as isize + y as isize * dy;
            if dx == 1 && step == 1 { line.copy_from_slice(&self.bytes[at as usize..][..line.len()]); continue; }
            for o in line.iter_mut().step_by(step) { *o = self.bytes[at as usize]; at += dx; }
        }
        true
    }
}

/// A camera's Y, U and V as NV12, after `turns` quarter turns clockwise.
pub fn nv12(w: usize, h: usize, [y, u, v]: &[Plane; 3], turns: u32, out: &mut Vec<u8>) -> bool {
    out.resize(w * h * 3 / 2, 0);
    let (luma, chroma) = out.split_at_mut(w * h);
    y.turn(w, h, turns, luma, 1) && u.turn(w / 2, h / 2, turns, chroma, 2) && v.turn(w / 2, h / 2, turns, &mut chroma[1..], 2)
}

/// The size with the most of a 4:3 picture in it, up to `long` x `short`; the smallest such one.
pub fn best_size(sizes: &[(u32, u32)], long: u32, short: u32) -> Option<(u32, u32)> {
    sizes.iter().copied().filter(|&(w, h)| (w | h) & 1 == 0 && w.max(h) <= long && w.min(h) <= short)
        .max_by_key(|&(w, h)| { let (a, b) = four_by_three(w, h); (a * b, std::cmp::Reverse(w * h)) })
}

/// The largest even 4:3 picture within w x h.
pub fn four_by_three(w: u32, h: u32) -> (u32, u32) {
    let (w, h) = (w.max(h), w.min(h));
    if w * 3 > h * 4 { (h * 4 / 3 & !1, h) } else { (w, w * 3 / 4 & !1) }
}

/// The phone's lenses. On a desktop (and in the UI test) three of them, 1920x1440.
#[cfg(not(target_os = "android"))]
pub fn lenses() -> Vec<Lens> {
    [(false, false), (true, false), (false, true)].into_iter().map(|(front, wide)| Lens { front, wide, width: 1920, height: 1440, pixel: Some(1.4), focal: Some(if wide { 2.1 } else { 4.25 }), aperture: Some(1.8), autofocus: !front, flash: !front }).collect()
}

#[cfg(not(target_os = "android"))]
pub fn serve(_: &Path) {}

#[cfg(target_os = "android")]
pub use phone::{lenses, serve};
#[cfg(target_os = "android")]
#[path = "phone_camera.rs"]
mod phone;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_turns() {
        // 4x2 with rows of 5 bytes; U and V share one plane's rows, V first (NV21).
        let (y, vu) = ([1, 2, 3, 4, 0, 5, 6, 7, 8], [30, 20, 31, 21]);
        let planes = [Plane { bytes: &y, row: 5, pixel: 1 }, Plane { bytes: &vu[1..], row: 4, pixel: 2 }, Plane { bytes: &vu, row: 4, pixel: 2 }];
        for (turns, luma, chroma) in [(0, [1, 2, 3, 4, 5, 6, 7, 8], [20, 30, 21, 31]), (1, [5, 1, 6, 2, 7, 3, 8, 4], [20, 30, 21, 31]),
            (2, [8, 7, 6, 5, 4, 3, 2, 1], [21, 31, 20, 30]), (3, [4, 8, 3, 7, 2, 6, 1, 5], [21, 31, 20, 30])] {
            let mut out = Vec::new();
            assert!(nv12(4, 2, &planes, turns, &mut out));
            assert_eq!((&out[..8], &out[8..]), (&luma[..], &chroma[..]), "{turns} turns");
        }
        assert!(!nv12(4, 4, &planes, 0, &mut Vec::new()));
    }

    #[test]
    fn sizes_are_chosen_by_what_iphones_show() {
        let sizes = [(4000, 3000), (4608, 3456), (4000, 2250), (1920, 1080), (1440, 1080), (1280, 960), (1279, 960)];
        assert_eq!(best_size(&sizes, 4096, 3072), Some((4000, 3000)));
        assert_eq!(best_size(&sizes, 1920, 1080), Some((1440, 1080)));
        assert_eq!(best_size(&sizes, 100, 100), None);
        assert_eq!([four_by_three(1920, 1080), four_by_three(1080, 1920), four_by_three(4000, 3000)], [(1440, 1080), (1440, 1080), (4000, 3000)]);
    }

    #[test]
    fn the_profile_has_the_phones_lenses_and_the_microphone() {
        let device = |name: &str| dict([("uniqueName", name.into()), ("hasFlash", true.into()), ("hasAutoFocus", true.into()), ("MultiStream", dict([
            ("AVCaptureSessionPresets", dict([("Common", dict([("VideoCodec", "avc1".into())])), ("AVCaptureSessionPresetHigh", "AVCaptureSessionPreset1920x1080".into()),
                ("AVCaptureSessionPreset1920x1080", dict([("DeviceFormat", "1080p30".into())])), ("AVCaptureSessionPresetPhoto", dict([("DeviceFormat", "12MP".into())]))])),
            ("AVCaptureDeviceFormats", dict([("12MP", dict([]))]))]))]);
        let microphone = |stereo: bool| dict([("uniqueName", "Microphone".into()), ("mediaType", "soun".into()), ("stereoAudioCaptureSupported", stereo.into())]);
        let apple = dict([("AVCaptureDevices", Value::Array([device("Back Camera"), device("Front Camera"), microphone(true)].into())),
            ("AVCaptureDeviceCommonSettings", dict([("HEVCPreferred", true.into()), ("SmartStyleRenderingVersion", 2.into())]))]);
        let back = Lens { autofocus: false, ..lenses()[0].clone() };
        let p = profile(apple.clone(), &[back]).unwrap().into_dictionary().unwrap();
        assert_eq!(p["AVCaptureDeviceCommonSettings"], dict([("HEVCPreferred", false.into()), ("SmartStyleRenderingVersion", 0.into())]));
        let devices = p["AVCaptureDevices"].as_array().unwrap();
        assert_eq!((devices.len(), &devices[1]), (2, &microphone(false)));
        let d = devices[0].as_dictionary().unwrap();
        assert_eq!((d["hasFlash"].as_boolean(), d["hasAutoFocus"].as_boolean(), d["AndroiPortType"].as_string()), (Some(false), Some(false), Some("PortTypeBack")));
        let m = d["MultiStream"].as_dictionary().unwrap();
        let format_of = |p: &str| m["AVCaptureSessionPresets"].as_dictionary().unwrap()[p].as_dictionary().unwrap()["DeviceFormat"].as_string().unwrap();
        assert_eq!([format_of("AVCaptureSessionPresetPhoto"), format_of("AVCaptureSessionPresetHigh"), format_of("AVCaptureSessionPreset1920x1080")], ["1920x1440", "720p30", "1920x1080"]);
        for (_, p) in m["AVCaptureSessionPresets"].as_dictionary().unwrap().iter().filter(|(n, _)| *n != "Common") {
            assert!(m["AVCaptureDeviceFormats"].as_dictionary().unwrap().contains_key(p.as_dictionary().unwrap()["DeviceFormat"].as_string().unwrap()));
        }
        let live = |f: &str| m["AVCaptureDeviceFormats"].as_dictionary().unwrap()[f].as_dictionary().unwrap().contains_key("IrisSupported");
        assert_eq!([live("1920x1440"), live("720p30")], [true, false]);
        assert_eq!(m["FigCaptureStreamFormats"].as_dictionary().unwrap().len(), 1);
        let of = |apple: Value, k: &str| profile(apple, &lenses()).unwrap().into_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap().iter()
            .map(|d| d.as_dictionary().unwrap().get(k).and_then(Value::as_string).unwrap_or("").to_owned()).collect::<Vec<_>>();
        assert_eq!(of(apple.clone(), "uniqueName"), ["Back Camera", "Front Camera", "Microphone"]);
        let ios27 = dict([("AVCaptureDevices", Value::Array([device("Back Camera"), dict([("uniqueName", "Back Ultra Wide Camera".into())]), device("Front Camera"), microphone(true)].into()))]);
        assert_eq!(of(ios27.clone(), "uniqueName"), ["Back Camera", "Back Ultra Wide Camera", "Front Camera", "Microphone"]);
        assert_eq!(of(ios27, "AndroiPortType"), ["PortTypeBack", "PortTypeBackSuperWide", "PortTypeFront", ""]);
        assert_eq!(profile(apple, &[]), None);
    }

}
