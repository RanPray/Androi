//! The passcode of iOS's Lock Screen. An iPhone keeps it in the Secure Enclave, behind AppleKeyStore; androk
//! has none, so it answers itself: a salted hash in STORE, the rest in the shared kernel. It guards the screen
//! only: nothing on the disk is encrypted with it, and Androi's Settings take a forgotten one away by removing
//! STORE. How iOS uses these calls: MobileKeyBag and keybagd of iOS 18.7.2 (22H124).
use sha2::{Digest, Sha256};

/// private/var/keybags/androi.passcode under the iOS root.
pub static STORE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
const MAGIC: &[u8; 4] = b"APC1";
const WRONG: i32 = 0xe00002ceu32 as i32; // kIOReturnNotReadable: MobileKeyBag says "invalid secret"
const WAIT: i32 = 0xe00002d8u32 as i32; // kIOReturnNotReady: too many wrong ones, not yet
const BAD_ARGUMENT: i32 = 0xe00002c2u32 as i32;
/// The bag aks_change_secret made: its passcode counts once aks_set_system takes it.
const COMING: u64 = 75;
const LOCK_CHANGED: u32 = 0xe3ff_d00d; // SpringBoard and keybagd read the state again

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Key { set: u32, salt: [u8; 16], hash: [u8; 32] }
/// `until`: when the next try is allowed (nanoseconds since the phone started).
#[repr(C)]
pub struct State { read: u32, locked: u32, failed: u32, key: Key, coming: Key, until: u64 }

impl Key {
    const NONE: Key = Key { set: 0, salt: [0; 16], hash: [0; 32] };
    fn new(code: &[u8]) -> Key {
        if code.is_empty() { return Key::NONE; }
        let mut salt = [0u8; 16];
        unsafe { libc::getrandom(salt.as_mut_ptr() as _, 16, 0) };
        Key { set: 1, salt, hash: hash(&salt, code) }
    }
    fn fits(&self, code: &[u8]) -> bool { self.set == 0 || !code.is_empty() && hash(&self.salt, code) == self.hash }
}

/// Slow on purpose: six digits are only a million tries.
fn hash(salt: &[u8; 16], code: &[u8]) -> [u8; 32] {
    let mut h: [u8; 32] = Sha256::new().chain_update(salt).chain_update(code).finalize().into();
    for _ in 0..100_000 { h = Sha256::new().chain_update(h).chain_update(salt).finalize().into(); }
    h
}

/// Seconds to wait after so many wrong ones in a row, as an iPhone.
fn pause(failed: u32) -> u64 { match failed { 0..=4 => 0, 5 => 60, 6 => 300, 7 | 8 => 900, _ => 3600 } }

fn now() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

fn load(b: &[u8]) -> Option<(Key, u32)> {
    if b.len() != 56 || &b[..4] != MAGIC { return None; }
    Some((Key { set: 1, salt: b[4..20].try_into().unwrap(), hash: b[20..52].try_into().unwrap() }, u32::from_le_bytes(b[52..].try_into().unwrap())))
}

/// `new`: the passcode itself changed. Else a missing file stays so: the app removed a forgotten passcode.
fn save(s: &State, new: bool) {
    let Some(path) = STORE.get() else { return };
    if s.key.set == 0 { let _ = std::fs::remove_file(path); return; }
    if !new && !path.exists() { return; }
    let new = path.with_extension("new");
    let bytes = [&MAGIC[..], &s.key.salt, &s.key.hash, &s.failed.to_le_bytes()].concat();
    let done = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&new, bytes)).and_then(|()| std::fs::rename(&new, path));
    if let Err(e) = done { crate::ipc::log(&format!("androk: the passcode was not kept: {e}")); }
}

/// The state, read from STORE the first time after a start: with a passcode the phone starts locked.
fn state() -> &'static mut State {
    let s = crate::ipc::passcode();
    if s.read == 0 {
        s.read = 1;
        let kept = STORE.get().and_then(|p| std::fs::read(p).ok()).and_then(|b| load(&b));
        let (key, failed) = kept.unwrap_or((Key::NONE, 0));
        (s.key, s.failed, s.locked) = (key, failed, key.set);
        s.until = now() + pause(failed) * 1_000_000_000;
    }
    s
}

fn tell() { crate::ipc::tell("AppleKeyStore", LOCK_CHANGED, 0); }

/// Whether `code` is the passcode. A wrong one counts, but for an empty one: iOS tries that itself.
fn check(code: &[u8]) -> Result<(), i32> {
    let s = state();
    if s.key.set == 0 { return Ok(()); }
    if code.is_empty() { return Err(WRONG); }
    if now() < s.until { return Err(WAIT); }
    let key = s.key;
    let right = crate::ipc::unlocked(|| key.fits(code));
    let s = state();
    if right && s.failed == 0 { return Ok(()); }
    s.failed = if right { 0 } else { s.failed + 1 };
    s.until = now() + pause(s.failed) * 1_000_000_000;
    save(s, false);
    tell();
    if right { Ok(()) } else { Err(WRONG) }
}

/// A passcode of the caller, whose memory this is.
fn code(at: u64, len: u64) -> Result<Vec<u8>, i32> {
    if at == 0 || len == 0 { return Ok(vec![]); }
    if len > 1024 { return Err(BAD_ARGUMENT); }
    Ok(unsafe { std::slice::from_raw_parts(at as *const u8, len as usize) }.to_vec())
}

/// aks_pack_data's items: the count, then each item's length and its bytes, up to a multiple of 4.
fn packed(b: &[u8], item: usize) -> &[u8] {
    let mut at = 4;
    for i in 0.. {
        let Some(n) = b.get(at..at + 4).map(|n| u32::from_le_bytes(n.try_into().unwrap()) as usize) else { break };
        if i == item { return b.get(at + 4..at + 4 + n).unwrap_or(&[]); }
        at += 4 + n.next_multiple_of(4);
    }
    &[]
}

/// A DER SET of (key, number), as the key store describes its state.
fn der(items: &[(&str, u64)]) -> Vec<u8> {
    let mut all: Vec<Vec<u8>> = items.iter().map(|(k, v)| {
        let v = v.to_be_bytes();
        let from = (0..7).find(|&i| v[i] != 0 || v[i + 1] >= 0x80).unwrap_or(7);
        let mut e = vec![0x30, (4 + k.len() + 8 - from) as u8, 0x0c, k.len() as u8];
        e.extend(k.as_bytes());
        e.extend([0x02, (8 - from) as u8]);
        e.extend(&v[from..]);
        e
    }).collect();
    all.sort();
    let all = all.concat();
    [&[0x31, all.len() as u8], &all[..]].concat()
}

/// A call of AppleKeyStore about the passcode, with the kernel lock held: its first scalar and its bytes.
pub fn call(selector: u32, args: &[u64]) -> Result<(u64, Vec<u8>), i32> {
    let a = |i: usize| args.get(i).copied().unwrap_or(0);
    let number = |n: u64| Ok((n, vec![]));
    match selector {
        // aks_save_bag: iOS writes it to a file and wants some bytes. Ours says nothing.
        3 => Ok((0, b"androi".to_vec())),
        // aks_set_system_with_passcode: the changed bag takes over, open.
        5 => {
            let s = state();
            if a(0) == COMING {
                (s.key, s.coming, s.locked, s.failed, s.until) = (s.coming, Key::NONE, 0, 0, 0);
                save(s, true);
                tell();
            }
            number(0)
        }
        // aks_get_lock_state: 1 locked, 2 no passcode, 4 opened since the start.
        // shortcut: opened since the start is always so; say no until then if data ever is encrypted.
        7 => { let s = state(); number(if s.key.set == 0 { 2 | 4 } else { s.locked as u64 | 4 }) }
        // aks_lock_device
        8 | 32 => {
            let s = state();
            if s.key.set != 0 && s.locked == 0 { s.locked = 1; tell(); }
            number(0)
        }
        // aks_unlock_device(bag, passcode, length)
        9 => {
            check(&code(a(1), a(2))?)?;
            let s = state();
            if s.locked != 0 { s.locked = 0; tell(); }
            number(0)
        }
        // aks_change_secret(bag, .., .., old, length, new, length, ..): a new bag beside the old one.
        15 => {
            let (old, new) = (code(a(3), a(4))?, code(a(5), a(6))?);
            check(&old)?;
            let key = crate::ipc::unlocked(|| Key::new(&new));
            state().coming = key;
            number(COMING)
        }
        // aks_get_device_state, aks_get_extended_device_state: "sls" 0 open, 1 locked, 3 no passcode; the
        // seconds to wait and the wrong ones so far, never as many as would make iOS ask to be erased.
        17 | 35 => {
            let s = state();
            if s.key.set == 0 { return Ok((0, der(&[("sls", 3)]))); }
            let wait = s.until.saturating_sub(now()).div_ceil(1_000_000_000);
            Ok((0, der(&[("ss", s.locked as u64 | 4), ("sls", s.locked as u64), ("sb", wait), ("sfa", s.failed.min(9) as u64)])))
        }
        // aks_verify_password(bag, flags, packed, length): the passcode, and the context that asks (acm.rs)
        42 => {
            let p = code(a(2), a(3))?;
            check(packed(&p, 0))?;
            if state().key.set != 0 { crate::acm::prove(packed(&p, 1)); }
            number(0)
        }
        _ => Err(BAD_ARGUMENT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_is_der() {
        assert_eq!(der(&[("sls", 3)]), [0x31, 10, 0x30, 8, 0x0c, 3, b's', b'l', b's', 0x02, 1, 3]);
        assert_eq!(der(&[("sls", 1), ("sb", 300)]), [0x31, 20, 0x30, 8, 0x0c, 2, b's', b'b', 0x02, 2, 1, 0x2c, 0x30, 8, 0x0c, 3, b's', b'l', b's', 0x02, 1, 1]);
        assert_eq!(der(&[("sb", 200)])[8..], [0x02, 2, 0, 200]);
        let two = [2, 0, 0, 0, 3, 0, 0, 0, b'a', b'b', b'c', 0, 1, 0, 0, 0, b'd', 0, 0, 0];
        assert_eq!([packed(&two, 0), packed(&two, 1), packed(&two, 2)], [&b"abc"[..], b"d", b""]);
        assert_eq!(packed(&[1, 0, 0, 0, 9, 0, 0, 0, b'a'], 0), b"");
    }

    #[test]
    fn a_passcode_fits_only_itself() {
        let k = Key::new(b"123456");
        assert!(k.fits(b"123456") && !k.fits(b"123457") && !k.fits(b""));
        assert!(k.salt != Key::new(b"123456").salt);
        assert!(Key::new(b"").set == 0 && Key::NONE.fits(b"anything"));
        let kept = [&MAGIC[..], &k.salt, &k.hash, &7u32.to_le_bytes()].concat();
        assert!(load(&kept) == Some((k, 7)) && load(&kept[1..]).is_none());
        assert_eq!([4, 5, 6, 8, 20].map(pause), [0, 60, 300, 900, 3600]);
    }
}
