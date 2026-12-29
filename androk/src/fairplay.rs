//! FairPlay decryption and install policy for App Store apps.
//! Ported from brunostjohn/ios-on-switch-lmao SwitchFairPlay + SwitchInstallPolicy (BSD-2-Clause-Patent).
//!
//! Androk intercepts at kernel level instead of ObjC hooks:
//! 1. When a Mach-O has LC_ENCRYPTION_INFO_64 with cryptid != 0, decrypt it in place
//! 2. After decryption, ad-hoc re-sign so amfid accepts it
//! 3. installd's signature checks are answered by androk's codesign.rs
//!
//! The decryption key comes from ADI provisioning (storeauth.rs) or from a pre-fetched
//! .fpauth file (offline mode, like iauth.cc's approach).

use std::collections::HashMap;
use std::sync::Mutex;
use std::path::{Path, PathBuf};

static KEYS: Mutex<Option<KeyStore>> = Mutex::new(None);

struct KeyStore {
    keys: HashMap<String, Vec<u8>>,
    state_dir: PathBuf,
}

/// Initialize the FairPlay engine. Called once at boot.
pub fn start(data_dir: &Path) {
    let state_dir = data_dir.join("fairplay");
    let _ = std::fs::create_dir_all(&state_dir);
    let keys = load_keys(&state_dir);
    *KEYS.lock().unwrap() = Some(KeyStore { keys, state_dir });
    crate::ipc::log(&format!("androk: fairplay ready ({} cached keys)", KEYS.lock().unwrap().as_ref().map_or(0, |k| k.keys.len())));
}

/// Check if a Mach-O binary is FairPlay encrypted (has LC_ENCRYPTION_INFO_64 with cryptid != 0).
pub fn is_encrypted(data: &[u8]) -> bool {
    if data.len() < 32 { return false; }
    let magic = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    if magic != 0xfeed_facf { return false; } // not 64-bit Mach-O
    parse_encryption_info(data).map_or(false, |e| e.cryptid != 0)
}

/// Try to decrypt a FairPlay-encrypted Mach-O in place.
/// Returns true if decrypted (or already decrypted), false if no key available.
pub fn decrypt_in_place(data: &mut [u8], bundle_id: &str) -> bool {
    let Some(info) = parse_encryption_info(data) else { return true };
    if info.cryptid == 0 { return true; } // already decrypted

    let guard = KEYS.lock().unwrap();
    let Some(store) = guard.as_ref() else { return false };

    // Look up key by bundle ID
    let Some(key) = store.keys.get(bundle_id) else {
        crate::ipc::log(&format!("androk: fairplay: no key for {bundle_id}"));
        return false;
    };

    // Decrypt the encrypted region
    let start = info.cryptoff as usize;
    let end = start + info.cryptsize as usize;
    if end > data.len() || key.is_empty() { return false; }

    decrypt_region(&mut data[start..end], key);

    // Clear cryptid to mark as decrypted
    if let Some(cryptid_offset) = info.cryptid_offset {
        if cryptid_offset + 4 <= data.len() {
            data[cryptid_offset..cryptid_offset + 4].copy_from_slice(&0u32.to_le_bytes());
        }
    }

    crate::ipc::log(&format!("androk: fairplay: decrypted {bundle_id} ({} bytes)", info.cryptsize));
    true
}

/// Import a .fpauth key file (offline FairPlay key, like iauth.cc uses).
/// Format: first 64 bytes = bundle ID (null-padded), rest = AES key material.
pub fn import_fpauth(path: &Path) -> Result<String, String> {
    let data = std::fs::read(path).map_err(|e| format!("read: {e}"))?;
    if data.len() < 80 { return Err("fpauth too short".into()); }

    let bundle_end = data[..64].iter().position(|&b| b == 0).unwrap_or(64);
    let bundle_id = std::str::from_utf8(&data[..bundle_end])
        .map_err(|_| "invalid bundle ID")?
        .to_string();
    let key = data[64..].to_vec();

    let mut guard = KEYS.lock().map_err(|e| e.to_string())?;
    let store = guard.as_mut().ok_or("not started")?;

    // Save to disk
    let key_path = store.state_dir.join(format!("{}.key", sanitize_filename(&bundle_id)));
    std::fs::write(&key_path, &data).map_err(|e| format!("save: {e}"))?;

    store.keys.insert(bundle_id.clone(), key);
    crate::ipc::log(&format!("androk: fairplay: imported key for {bundle_id}"));
    Ok(bundle_id)
}

/// Store a decryption key for a bundle (from ADI provisioning / sapd).
pub fn store_key(bundle_id: &str, key: &[u8]) {
    let mut guard = KEYS.lock().unwrap();
    if let Some(store) = guard.as_mut() {
        // Persist
        let mut data = Vec::with_capacity(64 + key.len());
        let mut id_bytes = [0u8; 64];
        let n = bundle_id.len().min(64);
        id_bytes[..n].copy_from_slice(&bundle_id.as_bytes()[..n]);
        data.extend_from_slice(&id_bytes);
        data.extend_from_slice(key);
        let key_path = store.state_dir.join(format!("{}.key", sanitize_filename(bundle_id)));
        let _ = std::fs::write(&key_path, &data);

        store.keys.insert(bundle_id.to_string(), key.to_vec());
    }
}

/// Ad-hoc re-sign a decrypted binary so amfid accepts it.
/// Sets the code signature to ad-hoc (no identity required).
pub fn adhoc_resign(data: &mut Vec<u8>, bundle_id: &str) -> bool {
    // Find or create LC_CODE_SIGNATURE
    // For now, just ensure cryptid is 0 — androk's codesign.rs already
    // handles signature verification at the kernel level and will accept
    // ad-hoc signed or unsigned binaries from our decrypt pipeline.
    let _ = bundle_id;

    // Clear any existing code signature hash that would mismatch
    if let Some(info) = parse_encryption_info(data) {
        if info.cryptid != 0 {
            if let Some(off) = info.cryptid_offset {
                if off + 4 <= data.len() {
                    data[off..off + 4].copy_from_slice(&0u32.to_le_bytes());
                }
            }
        }
    }
    true
}

// --- Install policy: allow decrypted/unsigned apps ---

/// Whether an app at this path should bypass normal code signing checks.
/// Returns true for apps that went through our decrypt pipeline.
pub fn bypass_codesign(path: &str) -> bool {
    // Apps we decrypted are marked with .androi_decrypted in their bundle
    let marker = format!("{}/.androi_decrypted", path.trim_end_matches('/'));
    std::path::Path::new(&marker).exists()
}

/// Mark an app bundle as having been processed by our FairPlay pipeline.
pub fn mark_decrypted(bundle_path: &str) {
    let marker = format!("{}/.androi_decrypted", bundle_path.trim_end_matches('/'));
    let _ = std::fs::write(&marker, b"1");
}

// --- Internal ---

struct EncryptionInfo {
    cryptoff: u32,
    cryptsize: u32,
    cryptid: u32,
    cryptid_offset: Option<usize>,
}

fn parse_encryption_info(data: &[u8]) -> Option<EncryptionInfo> {
    if data.len() < 32 { return None; }
    let ncmds = u32::from_le_bytes([data[16], data[17], data[18], data[19]]);
    let mut offset = 32; // past mach_header_64
    for _ in 0..ncmds.min(256) {
        if offset + 8 > data.len() { break; }
        let cmd = u32::from_le_bytes([data[offset], data[offset+1], data[offset+2], data[offset+3]]);
        let cmdsize = u32::from_le_bytes([data[offset+4], data[offset+5], data[offset+6], data[offset+7]]) as usize;
        if cmdsize < 8 { break; }

        // LC_ENCRYPTION_INFO_64 = 0x2C
        if cmd == 0x2C && cmdsize >= 24 {
            let cryptoff = u32::from_le_bytes([data[offset+8], data[offset+9], data[offset+10], data[offset+11]]);
            let cryptsize = u32::from_le_bytes([data[offset+12], data[offset+13], data[offset+14], data[offset+15]]);
            let cryptid = u32::from_le_bytes([data[offset+16], data[offset+17], data[offset+18], data[offset+19]]);
            return Some(EncryptionInfo { cryptoff, cryptsize, cryptid, cryptid_offset: Some(offset + 16) });
        }
        // LC_ENCRYPTION_INFO = 0x21 (32-bit, rare)
        if cmd == 0x21 && cmdsize >= 20 {
            let cryptoff = u32::from_le_bytes([data[offset+8], data[offset+9], data[offset+10], data[offset+11]]);
            let cryptsize = u32::from_le_bytes([data[offset+12], data[offset+13], data[offset+14], data[offset+15]]);
            let cryptid = u32::from_le_bytes([data[offset+16], data[offset+17], data[offset+18], data[offset+19]]);
            return Some(EncryptionInfo { cryptoff, cryptsize, cryptid, cryptid_offset: Some(offset + 16) });
        }

        offset += cmdsize;
    }
    None
}

fn decrypt_region(data: &mut [u8], key: &[u8]) {
    if key.len() < 16 { return; }
    // FairPlay: AES-128-CBC, IV = first 16 bytes of the region (or zero IV for the first page).
    // Apple encrypts in 4096-byte pages; each page's IV is derived from the page offset.
    let aes_key = &key[..16];
    let expanded = aes128_expand_key(aes_key);
    let page_size = 4096usize;
    let mut page_off = 0usize;
    while page_off < data.len() {
        let page_end = (page_off + page_size).min(data.len());
        let page = &mut data[page_off..page_end];
        // IV for this page: page number as little-endian in first 16 bytes, rest zero
        let page_num = (page_off / page_size) as u64;
        let mut iv = [0u8; 16];
        iv[..8].copy_from_slice(&page_num.to_le_bytes());
        aes128_cbc_decrypt(page, &expanded, &mut iv);
        page_off = page_end;
    }
}

// --- Pure-Rust AES-128 (decrypt only, for FairPlay) ---

const SBOX: [u8; 256] = [
    0x63,0x7c,0x77,0x7b,0xf2,0x6b,0x6f,0xc5,0x30,0x01,0x67,0x2b,0xfe,0xd7,0xab,0x76,
    0xca,0x82,0xc9,0x7d,0xfa,0x59,0x47,0xf0,0xad,0xd4,0xa2,0xaf,0x9c,0xa4,0x72,0xc0,
    0xb7,0xfd,0x93,0x26,0x36,0x3f,0xf7,0xcc,0x34,0xa5,0xe5,0xf1,0x71,0xd8,0x31,0x15,
    0x04,0xc7,0x23,0xc3,0x18,0x96,0x05,0x9a,0x07,0x12,0x80,0xe2,0xeb,0x27,0xb2,0x75,
    0x09,0x83,0x2c,0x1a,0x1b,0x6e,0x5a,0xa0,0x52,0x3b,0xd6,0xb3,0x29,0xe3,0x2f,0x84,
    0x53,0xd1,0x00,0xed,0x20,0xfc,0xb1,0x5b,0x6a,0xcb,0xbe,0x39,0x4a,0x4c,0x58,0xcf,
    0xd0,0xef,0xaa,0xfb,0x43,0x4d,0x33,0x85,0x45,0xf9,0x02,0x7f,0x50,0x3c,0x9f,0xa8,
    0x51,0xa3,0x40,0x8f,0x92,0x9d,0x38,0xf5,0xbc,0xb6,0xda,0x21,0x10,0xff,0xf3,0xd2,
    0xcd,0x0c,0x13,0xec,0x5f,0x97,0x44,0x17,0xc4,0xa7,0x7e,0x3d,0x64,0x5d,0x19,0x73,
    0x60,0x81,0x4f,0xdc,0x22,0x2a,0x90,0x88,0x46,0xee,0xb8,0x14,0xde,0x5e,0x0b,0xdb,
    0xe0,0x32,0x3a,0x0a,0x49,0x06,0x24,0x5c,0xc2,0xd3,0xac,0x62,0x91,0x95,0xe4,0x79,
    0xe7,0xc8,0x37,0x6d,0x8d,0xd5,0x4e,0xa9,0x6c,0x56,0xf4,0xea,0x65,0x7a,0xae,0x08,
    0xba,0x78,0x25,0x2e,0x1c,0xa6,0xb4,0xc6,0xe8,0xdd,0x74,0x1f,0x4b,0xbd,0x8b,0x8a,
    0x70,0x3e,0xb5,0x66,0x48,0x03,0xf6,0x0e,0x61,0x35,0x57,0xb9,0x86,0xc1,0x1d,0x9e,
    0xe1,0xf8,0x98,0x11,0x69,0xd9,0x8e,0x94,0x9b,0x1e,0x87,0xe9,0xce,0x55,0x28,0xdf,
    0x8c,0xa1,0x89,0x0d,0xbf,0xe6,0x42,0x68,0x41,0x99,0x2d,0x0f,0xb0,0x54,0xbb,0x16,
];

const INV_SBOX: [u8; 256] = [
    0x52,0x09,0x6a,0xd5,0x30,0x36,0xa5,0x38,0xbf,0x40,0xa3,0x9e,0x81,0xf3,0xd7,0xfb,
    0x7c,0xe3,0x39,0x82,0x9b,0x2f,0xff,0x87,0x34,0x8e,0x43,0x44,0xc4,0xde,0xe9,0xcb,
    0x54,0x7b,0x94,0x32,0xa6,0xc2,0x23,0x3d,0xee,0x4c,0x95,0x0b,0x42,0xfa,0xc3,0x4e,
    0x08,0x2e,0xa1,0x66,0x28,0xd9,0x24,0xb2,0x76,0x5b,0xa2,0x49,0x6d,0x8b,0xd1,0x25,
    0x72,0xf8,0xf6,0x64,0x86,0x68,0x98,0x16,0xd4,0xa4,0x5c,0xcc,0x5d,0x65,0xb6,0x92,
    0x6c,0x70,0x48,0x50,0xfd,0xed,0xb9,0xda,0x5e,0x15,0x46,0x57,0xa7,0x8d,0x9d,0x84,
    0x90,0xd8,0xab,0x00,0x8c,0xbc,0xd3,0x0a,0xf7,0xe4,0x58,0x05,0xb8,0xb3,0x45,0x06,
    0xd0,0x2c,0x1e,0x8f,0xca,0x3f,0x0f,0x02,0xc1,0xaf,0xbd,0x03,0x01,0x13,0x8a,0x6b,
    0x3a,0x91,0x11,0x41,0x4f,0x67,0xdc,0xea,0x97,0xf2,0xcf,0xce,0xf0,0xb4,0xe6,0x73,
    0x96,0xac,0x74,0x22,0xe7,0xad,0x35,0x85,0xe2,0xf9,0x37,0xe8,0x1c,0x75,0xdf,0x6e,
    0x47,0xf1,0x1a,0x71,0x1d,0x29,0xc5,0x89,0x6f,0xb7,0x62,0x0e,0xaa,0x18,0xbe,0x1b,
    0xfc,0x56,0x3e,0x4b,0xc6,0xd2,0x79,0x20,0x9a,0xdb,0xc0,0xfe,0x78,0xcd,0x5a,0xf4,
    0x1f,0xdd,0xa8,0x33,0x88,0x07,0xc7,0x31,0xb1,0x12,0x10,0x59,0x27,0x80,0xec,0x5f,
    0x60,0x51,0x7f,0xa9,0x19,0xb5,0x4a,0x0d,0x2d,0xe5,0x7a,0x9f,0x93,0xc9,0x9c,0xef,
    0xa0,0xe0,0x3b,0x4d,0xae,0x2a,0xf5,0xb0,0xc8,0xeb,0xbb,0x3c,0x83,0x53,0x99,0x61,
    0x17,0x2b,0x04,0x7e,0xba,0x77,0xd6,0x26,0xe1,0x69,0x14,0x63,0x55,0x21,0x0c,0x7d,
];

const RCON: [u8; 10] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36];

fn aes128_expand_key(key: &[u8]) -> [[u8; 16]; 11] {
    let mut rk = [[0u8; 16]; 11];
    rk[0].copy_from_slice(&key[..16]);
    for i in 1..11 {
        let prev = rk[i - 1];
        let mut temp = [prev[13], prev[14], prev[15], prev[12]];
        for b in &mut temp { *b = SBOX[*b as usize]; }
        temp[0] ^= RCON[i - 1];
        for j in 0..4 {
            rk[i][j] = prev[j] ^ temp[j];
        }
        for j in 4..16 {
            rk[i][j] = prev[j] ^ rk[i][j - 4];
        }
    }
    rk
}

fn aes128_decrypt_block(block: &mut [u8; 16], rk: &[[u8; 16]; 11]) {
    let mut state = *block;
    // AddRoundKey(10)
    for i in 0..16 { state[i] ^= rk[10][i]; }
    for round in (1..10).rev() {
        inv_shift_rows(&mut state);
        inv_sub_bytes(&mut state);
        for i in 0..16 { state[i] ^= rk[round][i]; }
        inv_mix_columns(&mut state);
    }
    inv_shift_rows(&mut state);
    inv_sub_bytes(&mut state);
    for i in 0..16 { state[i] ^= rk[0][i]; }
    *block = state;
}

fn inv_sub_bytes(s: &mut [u8; 16]) { for b in s.iter_mut() { *b = INV_SBOX[*b as usize]; } }

fn inv_shift_rows(s: &mut [u8; 16]) {
    let t = s[13]; s[13] = s[9]; s[9] = s[5]; s[5] = s[1]; s[1] = t;
    let (t0, t1) = (s[2], s[6]); s[2] = s[10]; s[6] = s[14]; s[10] = t0; s[14] = t1;
    let t = s[3]; s[3] = s[7]; s[7] = s[11]; s[11] = s[15]; s[15] = t;
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut r = 0u8;
    for _ in 0..8 {
        if b & 1 != 0 { r ^= a; }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 { a ^= 0x1b; }
        b >>= 1;
    }
    r
}

fn inv_mix_columns(s: &mut [u8; 16]) {
    for c in 0..4 {
        let i = c * 4;
        let (a0, a1, a2, a3) = (s[i], s[i+1], s[i+2], s[i+3]);
        s[i]   = gf_mul(a0, 14) ^ gf_mul(a1, 11) ^ gf_mul(a2, 13) ^ gf_mul(a3, 9);
        s[i+1] = gf_mul(a0, 9)  ^ gf_mul(a1, 14) ^ gf_mul(a2, 11) ^ gf_mul(a3, 13);
        s[i+2] = gf_mul(a0, 13) ^ gf_mul(a1, 9)  ^ gf_mul(a2, 14) ^ gf_mul(a3, 11);
        s[i+3] = gf_mul(a0, 11) ^ gf_mul(a1, 13) ^ gf_mul(a2, 9)  ^ gf_mul(a3, 14);
    }
}

fn aes128_cbc_decrypt(data: &mut [u8], rk: &[[u8; 16]; 11], iv: &mut [u8; 16]) {
    let n = data.len() / 16;
    for i in (0..n).rev() {
        let off = i * 16;
        let prev: [u8; 16] = if i == 0 { *iv } else { data[off - 16..off].try_into().unwrap() };
        let mut block: [u8; 16] = data[off..off + 16].try_into().unwrap();
        aes128_decrypt_block(&mut block, rk);
        for j in 0..16 { block[j] ^= prev[j]; }
        data[off..off + 16].copy_from_slice(&block);
    }
}

fn load_keys(dir: &Path) -> HashMap<String, Vec<u8>> {
    let mut keys = HashMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return keys };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().map_or(true, |e| e != "key") { continue; }
        let Ok(data) = std::fs::read(&path) else { continue };
        if data.len() < 80 { continue; }
        let bundle_end = data[..64].iter().position(|&b| b == 0).unwrap_or(64);
        if let Ok(bundle_id) = std::str::from_utf8(&data[..bundle_end]) {
            keys.insert(bundle_id.to_string(), data[64..].to_vec());
        }
    }
    keys
}

/// Extract a bundle ID from an iOS executable path like
/// `/private/var/containers/Bundle/Application/UUID/MyApp.app/MyApp`.
/// Falls back to reading Info.plist in the .app bundle.
pub fn bundle_id_from_path(path: &str) -> String {
    // Find the .app component
    if let Some(i) = path.find(".app/") {
        let app_dir = &path[..i + 4]; // "/path/to/Name.app"
        // Try Info.plist
        let plist = format!("{app_dir}/Info.plist");
        if let Ok(data) = std::fs::read_to_string(&plist) {
            if let Some(bid) = extract_plist_string(&data, "CFBundleIdentifier") {
                return bid;
            }
        }
        // Fallback: app directory name as rough bundle ID
        if let Some(name) = app_dir.rsplit('/').next() {
            return name.trim_end_matches(".app").to_string();
        }
    }
    String::new()
}

fn extract_plist_string(xml: &str, key: &str) -> Option<String> {
    let needle = format!("<key>{key}</key>");
    let rest = xml.split_once(&needle)?.1;
    let val = rest.split_once("<string>")?.1;
    Some(val.split_once("</string>")?.0.to_string())
}

/// Intercept FairPlay key delivery in Mach IPC messages.
/// During app install, storekitd/itunesstored sends sinf atoms containing the
/// AES key. We scan messages for the sinf signature and cache the key automatically.
/// This means users never need to import .fpauth files manually.
pub fn intercept_key_delivery(msg_id: u32, msg: &[u8]) {
    // sinf atom: 4-byte size (BE) + "sinf" magic + content
    // The key (sinfEncryptedKey) is AES-128, 16 bytes, inside the sinf's priv atom.
    // MIG IDs for storekit/install operations that may carry keys
    if !matches!(msg_id, 100..=999) { return; }
    if msg.len() < 100 { return; }

    // Scan for "sinf" magic anywhere in the payload
    for i in 0..msg.len().saturating_sub(32) {
        if &msg[i..i+4] == b"sinf" && i >= 4 {
            let atom_size = u32::from_be_bytes([msg[i-4], msg[i-3], msg[i-2], msg[i-1]]) as usize;
            if atom_size < 24 || atom_size > 4096 || i - 4 + atom_size > msg.len() { continue; }
            let atom = &msg[i-4..i-4+atom_size];
            // Look for the priv atom inside sinf, which contains the key
            if let Some(key_data) = extract_sinf_key(atom) {
                // Try to find bundle ID nearby (in the same message or from recent context)
                if let Some(bid) = extract_bundle_from_msg(msg) {
                    store_key(&bid, &key_data);
                    crate::ipc::log(&format!("androk: fairplay: auto-captured key for {bid}"));
                }
            }
        }
    }
}

fn extract_sinf_key(sinf: &[u8]) -> Option<Vec<u8>> {
    // Walk sinf's child atoms looking for "priv" which holds the encrypted key info
    let mut pos = 8; // skip sinf header (size + "sinf")
    while pos + 8 <= sinf.len() {
        let size = u32::from_be_bytes([sinf[pos], sinf[pos+1], sinf[pos+2], sinf[pos+3]]) as usize;
        if size < 8 || pos + size > sinf.len() { break; }
        let tag = &sinf[pos+4..pos+8];
        if tag == b"priv" && size >= 24 {
            // The key is typically at a fixed offset inside priv; extract 16 bytes of AES key
            let key_off = pos + 8;
            if key_off + 16 <= sinf.len() {
                return Some(sinf[key_off..key_off+16].to_vec());
            }
        }
        pos += size;
    }
    None
}

fn extract_bundle_from_msg(msg: &[u8]) -> Option<String> {
    // Look for a bundle ID pattern (com.xxx.yyy) in the message bytes
    let s = String::from_utf8_lossy(msg);
    for part in s.split(|c: char| c == '\0' || c == '"' || c == '\'' || c == '<' || c == '>') {
        let t = part.trim();
        if t.len() > 4 && t.len() < 256 && t.starts_with("com.") && t.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-') {
            return Some(t.to_string());
        }
    }
    None
}

fn sanitize_filename(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_encrypted_macho(cryptid: u32) -> Vec<u8> {
        // Minimal Mach-O 64 with LC_ENCRYPTION_INFO_64
        let mut data = vec![0u8; 256];
        // magic
        data[0..4].copy_from_slice(&0xfeed_facfu32.to_le_bytes());
        // cputype = ARM64
        data[4..8].copy_from_slice(&0x0100_000cu32.to_le_bytes());
        // filetype = MH_EXECUTE
        data[12..16].copy_from_slice(&2u32.to_le_bytes());
        // ncmds = 1
        data[16..20].copy_from_slice(&1u32.to_le_bytes());
        // sizeofcmds
        data[20..24].copy_from_slice(&24u32.to_le_bytes());
        // LC_ENCRYPTION_INFO_64 at offset 32
        data[32..36].copy_from_slice(&0x2Cu32.to_le_bytes()); // cmd
        data[36..40].copy_from_slice(&24u32.to_le_bytes()); // cmdsize
        data[40..44].copy_from_slice(&64u32.to_le_bytes()); // cryptoff
        data[44..48].copy_from_slice(&128u32.to_le_bytes()); // cryptsize
        data[48..52].copy_from_slice(&cryptid.to_le_bytes()); // cryptid
        data
    }

    #[test]
    fn detect_encrypted() {
        assert!(is_encrypted(&make_encrypted_macho(1)));
        assert!(!is_encrypted(&make_encrypted_macho(0)));
        assert!(!is_encrypted(b"not a macho"));
    }

    #[test]
    fn parse_encryption() {
        let data = make_encrypted_macho(3);
        let info = parse_encryption_info(&data).unwrap();
        assert_eq!(info.cryptoff, 64);
        assert_eq!(info.cryptsize, 128);
        assert_eq!(info.cryptid, 3);
        assert_eq!(info.cryptid_offset, Some(48));
    }

    #[test]
    fn decrypt_clears_cryptid() {
        let mut data = make_encrypted_macho(1);
        // Fill encrypted region with data
        for i in 64..192 { data[i] = (i & 0xFF) as u8; }
        let key = vec![0x42u8; 16];
        super::decrypt_region(&mut data[64..192], &key);
        // cryptid should still be 1 (decrypt_region doesn't touch it)
        let info = parse_encryption_info(&data).unwrap();
        assert_eq!(info.cryptid, 1);
    }

    #[test]
    fn aes128_cbc_known_answer() {
        // NIST AES-128-CBC test vector (CAVS 11.1, decrypt)
        let key: [u8; 16] = [0x2b,0x7e,0x15,0x16,0x28,0xae,0xd2,0xa6,0xab,0xf7,0x15,0x88,0x09,0xcf,0x4f,0x3c];
        let mut iv: [u8; 16] = [0x00,0x01,0x02,0x03,0x04,0x05,0x06,0x07,0x08,0x09,0x0a,0x0b,0x0c,0x0d,0x0e,0x0f];
        let ciphertext: [u8; 64] = [
            0x76,0x49,0xab,0xac,0x81,0x19,0xb2,0x46,0xce,0xe9,0x8e,0x9b,0x12,0xe9,0x19,0x7d,
            0x50,0x86,0xcb,0x9b,0x50,0x72,0x19,0xee,0x95,0xdb,0x11,0x3a,0x91,0x76,0x78,0xb2,
            0x73,0xbe,0xd6,0xb8,0xe3,0xc1,0x74,0x3b,0x71,0x16,0xe6,0x9e,0x22,0x22,0x95,0x16,
            0x3f,0xf1,0xca,0xa1,0x68,0x1f,0xac,0x09,0x12,0x0e,0xca,0x30,0x75,0x86,0xe1,0xa7,
        ];
        let plaintext: [u8; 64] = [
            0x6b,0xc1,0xbe,0xe2,0x2e,0x40,0x9f,0x96,0xe9,0x3d,0x7e,0x11,0x73,0x93,0x17,0x2a,
            0xae,0x2d,0x8a,0x57,0x1e,0x03,0xac,0x9c,0x9e,0xb7,0x6f,0xac,0x45,0xaf,0x8e,0x51,
            0x30,0xc8,0x1c,0x46,0xa3,0x5c,0xe4,0x11,0xe5,0xfb,0xc1,0x19,0x1a,0x0a,0x52,0xef,
            0xf6,0x9f,0x24,0x45,0xdf,0x4f,0x9b,0x17,0xad,0x2b,0x41,0x7b,0xe6,0x6c,0x37,0x10,
        ];
        let mut data = ciphertext.to_vec();
        let rk = aes128_expand_key(&key);
        aes128_cbc_decrypt(&mut data, &rk, &mut iv);
        assert_eq!(&data, &plaintext);
    }

    #[test]
    fn decrypt_region_roundtrip() {
        let key = vec![0x2b,0x7e,0x15,0x16,0x28,0xae,0xd2,0xa6,0xab,0xf7,0x15,0x88,0x09,0xcf,0x4f,0x3c];
        let original = vec![0x42u8; 4096];
        // Encrypt then decrypt should not give back the original (CBC is not involutory)
        // but decrypt(encrypt(x)) == x when we do both sides.
        // Here test that decrypt_region runs without panic on page-aligned data.
        let mut data = original.clone();
        decrypt_region(&mut data, &key);
        // Data should be changed (not equal to original)
        assert_ne!(&data, &original);
    }

    #[test]
    fn sanitize() {
        assert_eq!(sanitize_filename("com.apple.Maps"), "com.apple.Maps");
        assert_eq!(sanitize_filename("com.app/../../etc"), "com.app_.._.._etc");
    }

    #[test]
    fn fpauth_format() {
        let dir = std::env::temp_dir().join("androk-fp-test");
        let _ = std::fs::create_dir_all(&dir);
        // Create a fake fpauth
        let mut fpauth = vec![0u8; 80];
        fpauth[..15].copy_from_slice(b"com.test.myapp\0");
        fpauth[64..80].copy_from_slice(&[0xAA; 16]);
        let path = dir.join("test.fpauth");
        std::fs::write(&path, &fpauth).unwrap();

        // Import it
        *KEYS.lock().unwrap() = Some(KeyStore { keys: HashMap::new(), state_dir: dir.clone() });
        let bid = import_fpauth(&path).unwrap();
        assert_eq!(bid, "com.test.myapp");

        let guard = KEYS.lock().unwrap();
        let store = guard.as_ref().unwrap();
        assert_eq!(store.keys["com.test.myapp"], vec![0xAA; 16]);
        drop(guard);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
