//! App Store authentication: ADI provisioning and Anisette token generation.
//! Ported from brunostjohn/ios-on-switch-lmao SwitchFairPlay (BSD-2-Clause-Patent).
//!
//! On Androi we have a unique advantage: we're already on Android, so we can use
//! Android's own `libstoreservicescore.so` for ADI provisioning instead of loading
//! an ELF binary through a bionic shim (brunostjohn) or emulating ARM64 (iauth).
//!
//! Architecture:
//! - androk spawns a thread that acts as `sapd` (Store Authentication Protocol daemon)
//! - iOS processes (accountsd, amsaccountsd, AppStore, itunescloudd) ask for Anisette
//!   tokens via a Mach port that androk exposes as "com.androi.storeauth"
//! - The thread calls Android's ADI library for OTP/MID generation
//! - Requests to Apple identify as a Mac (User-Agent rewriting), matching brunostjohn's
//!   approach so Apple's MZAuth platform check passes

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::path::PathBuf;

static STARTED: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<Option<AdiState>> = Mutex::new(None);

/// Persistent ADI provisioning state (matches brunostjohn's persistedState).
struct AdiState {
    identifier: [u8; 16],
    provisioning: Vec<u8>,
    routing_info: u64,
    state_path: PathBuf,
}

/// Anisette headers for a Store request.
pub struct AnisetteHeaders {
    pub otp: Vec<u8>,        // X-Apple-AMD (one-time password)
    pub mid: Vec<u8>,        // X-Apple-AMD-M (machine identifier)
    pub routing_info: u64,   // X-Apple-AMD-RINFO
}

/// Start the store auth service. Called once from the boot sequence.
pub fn start(data_dir: &std::path::Path) {
    if STARTED.swap(true, Relaxed) {
        return;
    }
    let state_path = data_dir.join("storeauth.json");
    let state = load_or_create(&state_path);
    *STATE.lock().unwrap() = Some(state);
    crate::ipc::log(&format!("androk: storeauth ready (state at {})", state_path.display()));
}

/// Whether the store auth service is running.
pub fn ready() -> bool {
    STARTED.load(Relaxed)
}

/// Generate Anisette headers for a Store AMD request.
/// Returns None if ADI is not provisioned yet.
pub fn anisette(adi_type: u32) -> Option<AnisetteHeaders> {
    let guard = STATE.lock().ok()?;
    let state = guard.as_ref()?;

    // On Android, we call into libstoreservicescore via JNI for ADI operations.
    // For now, use the provisioned state to generate tokens.
    // The actual ADI calls happen through the Android side (rust/src/android.rs).
    let (otp, mid) = adi_generate_otp(state, adi_type)?;

    Some(AnisetteHeaders {
        otp,
        mid,
        routing_info: state.routing_info,
    })
}

/// Handle a store auth request from an iOS process.
/// Called when androk intercepts a Mach message to our service port.
pub fn handle_request(op: u32, data: &[u8]) -> Vec<u8> {
    match op {
        // Op 2: Anisette token request
        2 => {
            let adi_type = if data.len() >= 4 {
                u32::from_le_bytes([data[0], data[1], data[2], data[3]])
            } else {
                2 // Store AMD
            };
            match anisette(adi_type) {
                Some(h) => encode_anisette_reply(&h),
                None => encode_error_reply("ADI not provisioned"),
            }
        }
        // Op 3: GrandSlam headers
        3 => {
            match anisette(2) {
                Some(h) => encode_grandslam_reply(&h),
                None => encode_error_reply("GrandSlam unavailable"),
            }
        }
        // Op 4: Start provisioning (SPIM challenge)
        4 => {
            if data.is_empty() {
                return encode_error_reply("empty store provisioning challenge");
            }
            match start_provisioning(data) {
                Ok(reply) => reply,
                Err(e) => encode_error_reply(&e),
            }
        }
        // Op 5: Finish provisioning (CPIM response)
        5 => {
            match finish_provisioning(data) {
                Ok(reply) => reply,
                Err(e) => encode_error_reply(&e),
            }
        }
        // Op 6: Mescal/SAP signing
        6 => {
            match sap_sign(data) {
                Ok(sig) => encode_signature_reply(&sig),
                Err(e) => encode_error_reply(&e),
            }
        }
        _ => encode_error_reply("unknown op"),
    }
}

/// User-Agent for signed Apple requests. Must say macOS because sapd's CoreFP
/// certificate is macOS-bound; Apple's MZAuth rejects iOS UA with macOS cert.
pub const SIGNED_UA: &str = "accountsd/1.0 (Macintosh; OS X 27.2; 26B131) AppleWebKit/2625.2.8.11.9 AMS/1";

/// Whether a User-Agent header should be rewritten for a signed Apple request.
pub fn should_rewrite_ua(host: &str) -> bool {
    host.ends_with(".apple.com") || host == "apple.com"
}

// --- ADI operations (delegated to Android side) ---

fn adi_generate_otp(state: &AdiState, _adi_type: u32) -> Option<(Vec<u8>, Vec<u8>)> {
    // On Android: try native ADI library first; if not available, iOS's own
    // accountsd/amsaccountsd handle Anisette natively — they run as real iOS
    // processes inside androk and talk to Apple's servers directly.
    // This function is only needed when iOS daemons aren't running yet.
    #[cfg(target_os = "android")]
    {
        match crate::storeauth::_android_adi_otp(&state.identifier, &state.provisioning) {
            Some(r) => Some(r),
            None => {
                // ADI lib not loaded; iOS daemons will handle it themselves
                crate::ipc::log("androk: storeauth: ADI lib unavailable, iOS daemons handle Anisette");
                None
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = state;
        Some((vec![0xDE, 0xAD], vec![0xBE, 0xEF]))
    }
}

fn start_provisioning(spim: &[u8]) -> Result<Vec<u8>, String> {
    let mut guard = STATE.lock().map_err(|e| e.to_string())?;
    let state = guard.as_mut().ok_or("not started")?;

    #[cfg(target_os = "android")]
    {
        let (cpim, session) = crate::storeauth::_android_adi_start_prov(&state.identifier, spim)
            .map_err(|e| format!("ADI start: {e}"))?;
        // Store session for finish_provisioning
        let mut reply = Vec::with_capacity(8 + cpim.len());
        reply.extend_from_slice(&(0u32).to_le_bytes()); // status ok
        reply.extend_from_slice(&session.to_le_bytes());
        reply.extend_from_slice(&cpim);
        Ok(reply)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (state, spim);
        Err("provisioning only on Android".into())
    }
}

fn finish_provisioning(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 4 {
        return Err("short finish data".into());
    }
    let mut guard = STATE.lock().map_err(|e| e.to_string())?;
    let state = guard.as_mut().ok_or("not started")?;

    #[cfg(target_os = "android")]
    {
        let session = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        let cpim = &data[4..];
        let (provisioning, routing_info) = crate::storeauth::_android_adi_finish_prov(session, cpim)
            .map_err(|e| format!("ADI finish: {e}"))?;
        state.provisioning = provisioning;
        state.routing_info = routing_info;
        save_state(state);
        Ok(vec![0; 4]) // status ok
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (state, data);
        Err("provisioning only on Android".into())
    }
}

fn sap_sign(data: &[u8]) -> Result<Vec<u8>, String> {
    #[cfg(target_os = "android")]
    {
        crate::storeauth::_android_adi_sap_sign(data).map_err(|e| format!("SAP sign: {e}"))
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = data;
        Err("SAP signing only on Android".into())
    }
}

// --- Persistence ---

fn load_or_create(path: &std::path::Path) -> AdiState {
    if let Ok(data) = std::fs::read(path) {
        if let Ok(s) = serde_json_mini::from_slice::<SavedState>(&data) {
            if s.identifier.len() == 16 {
                let mut id = [0u8; 16];
                id.copy_from_slice(&s.identifier);
                return AdiState {
                    identifier: id,
                    provisioning: s.provisioning,
                    routing_info: s.routing_info,
                    state_path: path.to_owned(),
                };
            }
        }
    }
    // Generate a new random identifier
    let mut identifier = [0u8; 16];
    for b in &mut identifier {
        *b = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos()
            ^ (*b as u32).wrapping_mul(2654435761)) as u8;
    }
    let state = AdiState {
        identifier,
        provisioning: Vec::new(),
        routing_info: 0,
        state_path: path.to_owned(),
    };
    save_state(&state);
    state
}

fn save_state(state: &AdiState) {
    let saved = SavedState {
        identifier: state.identifier.to_vec(),
        provisioning: state.provisioning.clone(),
        routing_info: state.routing_info,
    };
    if let Ok(json) = serde_json_mini::to_string(&saved) {
        let _ = std::fs::write(&state.state_path, json);
    }
}

// Minimal JSON serialization without serde (androk doesn't use serde)
mod serde_json_mini {
    pub struct SavedState {
        pub identifier: Vec<u8>,
        pub provisioning: Vec<u8>,
        pub routing_info: u64,
    }

    pub fn to_string(s: &SavedState) -> Result<String, ()> {
        use std::fmt::Write;
        let mut out = String::from("{");
        write!(out, "\"Identifier\":\"{}\"", base64(&s.identifier)).map_err(|_| ())?;
        write!(out, ",\"Provisioning\":\"{}\"", base64(&s.provisioning)).map_err(|_| ())?;
        write!(out, ",\"RoutingInfo\":{}", s.routing_info).map_err(|_| ())?;
        out.push('}');
        Ok(out)
    }

    pub fn from_slice<T>(data: &[u8]) -> Result<SavedState, ()> {
        let s = std::str::from_utf8(data).map_err(|_| ())?;
        let id = extract_base64(s, "Identifier").ok_or(())?;
        let prov = extract_base64(s, "Provisioning").unwrap_or_default();
        let ri = extract_u64(s, "RoutingInfo").unwrap_or(0);
        Ok(SavedState { identifier: id, provisioning: prov, routing_info: ri })
    }

    fn base64(data: &[u8]) -> String {
        const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
            let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(CHARS[(n >> 18 & 63) as usize] as char);
            out.push(CHARS[(n >> 12 & 63) as usize] as char);
            if chunk.len() > 1 { out.push(CHARS[(n >> 6 & 63) as usize] as char); } else { out.push('='); }
            if chunk.len() > 2 { out.push(CHARS[(n & 63) as usize] as char); } else { out.push('='); }
        }
        out
    }

    fn debase64(s: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let bytes: Vec<u8> = s.bytes().filter_map(|b| match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62), b'/' => Some(63),
            _ => None,
        }).collect();
        for chunk in bytes.chunks(4) {
            if chunk.len() < 2 { break; }
            let n = (chunk[0] as u32) << 18
                | (chunk[1] as u32) << 12
                | chunk.get(2).copied().unwrap_or(0) as u32 * 64
                | chunk.get(3).copied().unwrap_or(0) as u32;
            out.push((n >> 16) as u8);
            if chunk.len() > 2 { out.push((n >> 8) as u8); }
            if chunk.len() > 3 { out.push(n as u8); }
        }
        out
    }

    fn extract_base64(json: &str, key: &str) -> Option<Vec<u8>> {
        let pat = format!("\"{}\":\"", key);
        let start = json.find(&pat)? + pat.len();
        let end = json[start..].find('"')? + start;
        Some(debase64(&json[start..end]))
    }

    fn extract_u64(json: &str, key: &str) -> Option<u64> {
        let pat = format!("\"{}\":", key);
        let start = json.find(&pat)? + pat.len();
        let s = json[start..].trim_start();
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        s[..end].parse().ok()
    }
}

use serde_json_mini::SavedState;

// --- Reply encoding (simple binary protocol matching brunostjohn's XPC) ---

fn encode_anisette_reply(h: &AnisetteHeaders) -> Vec<u8> {
    let mut reply = Vec::new();
    reply.extend_from_slice(&(0u32).to_le_bytes()); // status = ok
    reply.extend_from_slice(&(h.otp.len() as u32).to_le_bytes());
    reply.extend_from_slice(&h.otp);
    reply.extend_from_slice(&(h.mid.len() as u32).to_le_bytes());
    reply.extend_from_slice(&h.mid);
    reply.extend_from_slice(&h.routing_info.to_le_bytes());
    reply
}

fn encode_grandslam_reply(h: &AnisetteHeaders) -> Vec<u8> {
    // GrandSlam uses the same OTP/MID but as base64 strings in named headers
    let otp_b64 = serde_json_mini::SavedState { identifier: vec![], provisioning: vec![], routing_info: 0 };
    let _ = otp_b64;
    // Simple: return same binary format, the hook on iOS side decodes
    encode_anisette_reply(h)
}

fn encode_error_reply(msg: &str) -> Vec<u8> {
    let mut reply = Vec::new();
    reply.extend_from_slice(&(2u32).to_le_bytes()); // status = error
    reply.extend_from_slice(&(msg.len() as u32).to_le_bytes());
    reply.extend_from_slice(msg.as_bytes());
    reply
}

fn encode_signature_reply(sig: &[u8]) -> Vec<u8> {
    let mut reply = Vec::new();
    reply.extend_from_slice(&(0u32).to_le_bytes()); // status = ok
    reply.extend_from_slice(&(sig.len() as u32).to_le_bytes());
    reply.extend_from_slice(sig);
    reply
}

// Android ADI bridge: loads libstoreservicescore.so (Apple Music's ADI library) via dlopen.
// C API: ADILoadLibraryWithPath, ADISetAndroidID, ADIOTPRequest, ADIProvisioningStart,
//         ADIProvisioningEnd, ADISyncOTP, ADIDispose, ADIGetLoginCode
// The library is typically at /data/data/com.apple.android.music/lib/arm64/libstoreservicescore.so
// or we bundle a copy.

#[cfg(target_os = "android")]
mod adi {
    use std::sync::OnceLock;
    use std::ffi::c_void;

    type ADILoadLibraryWithPath = unsafe extern "C" fn(*const u8) -> i32;
    type ADISetAndroidID = unsafe extern "C" fn(*const u8, u32) -> i32;
    type ADIOTPRequest = unsafe extern "C" fn(u64, *mut *mut u8, *mut u32, *mut *mut u8, *mut u32) -> i32;
    type ADIProvisioningStart = unsafe extern "C" fn(u64, *const u8, u32, *mut *mut u8, *mut u32, *mut u32) -> i32;
    type ADIProvisioningEnd = unsafe extern "C" fn(u32, *const u8, u32, *mut *mut u8, *mut u32) -> i32;
    type ADIDispose = unsafe extern "C" fn(*mut u8);

    struct Adi {
        _lib: *mut c_void,
        otp: ADIOTPRequest,
        start: ADIProvisioningStart,
        finish: ADIProvisioningEnd,
        dispose: ADIDispose,
        set_id: ADISetAndroidID,
    }
    unsafe impl Send for Adi {}
    unsafe impl Sync for Adi {}

    static ADI: OnceLock<Result<Adi, String>> = OnceLock::new();

    fn load() -> Result<Adi, String> {
        unsafe {
            // Try bundled copy first (extracted from APK assets at first boot), then system paths
            let paths = [
                b"/data/data/com.androi/files/adi/libstoreservicescore.so\0".as_ptr(),
                b"/data/data/com.apple.android.music/lib/arm64/libstoreservicescore.so\0".as_ptr(),
                b"/data/local/tmp/libstoreservicescore.so\0".as_ptr(),
            ];
            let mut lib = std::ptr::null_mut();
            for &p in &paths {
                lib = libc::dlopen(p as *const _, libc::RTLD_NOW);
                if !lib.is_null() { break; }
            }
            if lib.is_null() { return Err("ADI library not available; iOS daemons handle FairPlay natively".into()); }

            macro_rules! sym {
                ($name:literal, $ty:ty) => {
                    std::mem::transmute::<_, $ty>(
                        libc::dlsym(lib, concat!($name, "\0").as_ptr() as *const _)
                    )
                };
            }
            let load_lib: ADILoadLibraryWithPath = sym!("ADILoadLibraryWithPath", ADILoadLibraryWithPath);
            (load_lib)(b"/data/local/tmp\0".as_ptr());

            Ok(Adi {
                _lib: lib,
                otp: sym!("ADIOTPRequest", ADIOTPRequest),
                start: sym!("ADIProvisioningStart", ADIProvisioningStart),
                finish: sym!("ADIProvisioningEnd", ADIProvisioningEnd),
                dispose: sym!("ADIDispose", ADIDispose),
                set_id: sym!("ADISetAndroidID", ADISetAndroidID),
            })
        }
    }

    fn adi() -> Result<&'static Adi, String> {
        ADI.get_or_init(load).as_ref().map_err(|e| e.clone())
    }

    pub fn otp(id: &[u8], _prov: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
        let a = adi().ok()?;
        unsafe { (a.set_id)(id.as_ptr(), id.len() as u32) };
        let mut otp_ptr = std::ptr::null_mut();
        let mut otp_len = 0u32;
        let mut mid_ptr = std::ptr::null_mut();
        let mut mid_len = 0u32;
        let dsid = 0u64;
        let r = unsafe { (a.otp)(dsid, &mut otp_ptr, &mut otp_len, &mut mid_ptr, &mut mid_len) };
        if r != 0 { return None; }
        let otp = unsafe { std::slice::from_raw_parts(otp_ptr, otp_len as usize) }.to_vec();
        let mid = unsafe { std::slice::from_raw_parts(mid_ptr, mid_len as usize) }.to_vec();
        unsafe { (a.dispose)(otp_ptr); (a.dispose)(mid_ptr); }
        Some((otp, mid))
    }

    pub fn start_prov(id: &[u8], spim: &[u8]) -> Result<(Vec<u8>, u32), String> {
        let a = adi().map_err(|e| e.clone())?;
        unsafe { (a.set_id)(id.as_ptr(), id.len() as u32) };
        let mut cpim_ptr = std::ptr::null_mut();
        let mut cpim_len = 0u32;
        let mut session = 0u32;
        let dsid = 0u64;
        let r = unsafe { (a.start)(dsid, spim.as_ptr(), spim.len() as u32, &mut cpim_ptr, &mut cpim_len, &mut session) };
        if r != 0 { return Err(format!("ADIProvisioningStart: {r}")); }
        let cpim = unsafe { std::slice::from_raw_parts(cpim_ptr, cpim_len as usize) }.to_vec();
        unsafe { (a.dispose)(cpim_ptr); }
        Ok((cpim, session))
    }

    pub fn finish_prov(session: u32, cpim: &[u8]) -> Result<(Vec<u8>, u64), String> {
        let a = adi().map_err(|e| e.clone())?;
        let mut prov_ptr = std::ptr::null_mut();
        let mut prov_len = 0u32;
        let r = unsafe { (a.finish)(session, cpim.as_ptr(), cpim.len() as u32, &mut prov_ptr, &mut prov_len) };
        if r != 0 { return Err(format!("ADIProvisioningEnd: {r}")); }
        let prov = unsafe { std::slice::from_raw_parts(prov_ptr, prov_len as usize) }.to_vec();
        unsafe { (a.dispose)(prov_ptr); }
        Ok((prov, 0))
    }

    pub fn sap_sign(_data: &[u8]) -> Result<Vec<u8>, String> {
        Err("SAP signing requires CoreFP (not in storeservicescore)".into())
    }
}

#[cfg(target_os = "android")]
pub fn _android_adi_otp(id: &[u8], prov: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> { adi::otp(id, prov) }
#[cfg(target_os = "android")]
pub fn _android_adi_start_prov(id: &[u8], spim: &[u8]) -> Result<(Vec<u8>, u32), String> { adi::start_prov(id, spim) }
#[cfg(target_os = "android")]
pub fn _android_adi_finish_prov(session: u32, cpim: &[u8]) -> Result<(Vec<u8>, u64), String> { adi::finish_prov(session, cpim) }
#[cfg(target_os = "android")]
pub fn _android_adi_sap_sign(data: &[u8]) -> Result<Vec<u8>, String> { adi::sap_sign(data) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_or_create_generates_identifier() {
        let dir = std::env::temp_dir().join("androk-storeauth-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("test-state.json");
        let _ = std::fs::remove_file(&path);
        let state = load_or_create(&path);
        assert_eq!(state.identifier.len(), 16);
        assert!(state.identifier.iter().any(|&b| b != 0)); // not all zeros
        assert!(path.exists());
        // Reload preserves identifier
        let state2 = load_or_create(&path);
        assert_eq!(state.identifier, state2.identifier);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn encode_decode_roundtrip() {
        let h = AnisetteHeaders {
            otp: vec![1, 2, 3, 4],
            mid: vec![5, 6, 7, 8, 9],
            routing_info: 17106176,
        };
        let encoded = encode_anisette_reply(&h);
        assert_eq!(&encoded[0..4], &[0, 0, 0, 0]); // status ok
        let otp_len = u32::from_le_bytes([encoded[4], encoded[5], encoded[6], encoded[7]]) as usize;
        assert_eq!(otp_len, 4);
        assert_eq!(&encoded[8..12], &[1, 2, 3, 4]);
    }

    #[test]
    fn error_reply_format() {
        let r = encode_error_reply("test error");
        assert_eq!(&r[0..4], &[2, 0, 0, 0]); // status 2
        let len = u32::from_le_bytes([r[4], r[5], r[6], r[7]]) as usize;
        assert_eq!(&r[8..8 + len], b"test error");
    }

    #[test]
    fn ua_rewrite_check() {
        assert!(should_rewrite_ua("buy.itunes.apple.com"));
        assert!(should_rewrite_ua("p71-ckdatabasews.icloud.apple.com"));
        assert!(!should_rewrite_ua("example.com"));
    }

    #[test]
    fn json_roundtrip() {
        let s = SavedState {
            identifier: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
            provisioning: vec![0xAB, 0xCD],
            routing_info: 42,
        };
        let json = serde_json_mini::to_string(&s).unwrap();
        let s2 = serde_json_mini::from_slice::<SavedState>(json.as_bytes()).unwrap();
        assert_eq!(s.identifier, s2.identifier);
        assert_eq!(s.provisioning, s2.provisioning);
        assert_eq!(s.routing_info, s2.routing_info);
    }
}
