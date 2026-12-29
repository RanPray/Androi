//! Apple ID and App Store support: keychain downgrade (no SEP) and activation bypass.
//! Ported from brunostjohn/ios-on-switch-lmao (BSD-2-Clause-Patent), adapted to androk's
//! kernel-level intercept instead of ObjC hooks.

/// Keychain access control downgrade: when iOS stores Apple ID credentials with
/// kSecAttrAccessControl (SEP-bound), we rewrite to kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
/// so the keychain works without a Secure Enclave.
///
/// The rewriting happens in the XPC/securityd message bytes that ipc.rs forwards.
/// securityd encodes its attributes as a bplist inside the Mach message; we patch the
/// access-control key in place.

// bplist keys we look for (UTF-8 in securityd's XPC encoding)
const ACCC: &[u8] = b"accc"; // kSecAttrAccessControl
const PDMN: &[u8] = b"pdmn"; // kSecAttrAccessible
const PDMN_AK: &[u8] = b"ak"; // kSecAttrAccessibleWhenUnlocked
const PDMN_CK: &[u8] = b"ck"; // kSecAttrAccessibleAfterFirstUnlock
const PDMN_AKU: &[u8] = b"aku"; // kSecAttrAccessibleWhenUnlockedThisDeviceOnly
const PDMN_CKU: &[u8] = b"cku"; // kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
const PDMN_DK: &[u8] = b"dk"; // kSecAttrAccessibleAlways (deprecated)
const PDMN_AKPU: &[u8] = b"akpu"; // kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly

/// Try to downgrade a securityd request's keychain protection from SEP/passcode-bound
/// to software-only. Returns true if the message was modified.
///
/// Strategy (matches SwitchAppleID.mm):
/// 1. If `accc` (AccessControl) is present, remove it and ensure `pdmn` = "cku"
/// 2. If `pdmn` = "akpu" (WhenPasscodeSet), replace with "cku" (AfterFirstUnlockThisDevice)
pub fn downgrade_keychain(msg: &mut [u8]) -> bool {
    let mut changed = false;

    // Look for accc key in xpc-encoded dict. securityd uses NSKeyedArchiver/XPC encoding,
    // but the raw key bytes appear in the message as null-terminated or length-prefixed strings.
    // We scan for the pattern and zero out the accc value, replacing with pdmn=cku.
    if let Some(pos) = find_bytes(msg, ACCC) {
        // Zero out the accc entry by replacing the key with zeros
        // This effectively removes the access control requirement
        for b in &mut msg[pos..pos.saturating_add(ACCC.len())] {
            *b = 0;
        }
        // Ensure pdmn is set to cku (AfterFirstUnlockThisDeviceOnly)
        if let Some(pdmn_pos) = find_bytes(msg, PDMN) {
            set_pdmn_value(msg, pdmn_pos + PDMN.len(), PDMN_CKU);
        }
        changed = true;
    }

    // Replace akpu (WhenPasscodeSetThisDeviceOnly) with cku
    if let Some(pos) = find_bytes(msg, PDMN_AKPU) {
        // akpu is 4 bytes, cku is 3 bytes + null
        msg[pos] = b'c';
        msg[pos + 1] = b'k';
        msg[pos + 2] = b'u';
        msg[pos + 3] = 0;
        changed = true;
    }

    changed
}

/// MobileGestalt activation keys: return development-fuse values so mobileactivationd
/// short-circuits to "Activated" without SEP attestation.
pub fn gestalt_override(key: &str) -> Option<i32> {
    match key {
        "CertificateProductionStatus" | "EffectiveProductionStatusAp" => Some(0),
        "CertificateSecurityMode" | "EffectiveSecurityModeSEP" => Some(1),
        _ => None,
    }
}

/// Whether a process name is activation-related and should get gestalt overrides.
pub fn is_activation_process(name: &str) -> bool {
    name.contains("mobileactivationd") || name.contains("GestaltHlpr")
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn set_pdmn_value(msg: &mut [u8], after_key: usize, value: &[u8]) {
    // Find the value region after the pdmn key and overwrite
    let start = after_key;
    if start + value.len() <= msg.len() {
        // The value follows shortly after the key in XPC encoding
        // Look for an existing protection class value to replace
        for cls in &[PDMN_AK, PDMN_CK, PDMN_AKU, PDMN_CKU, PDMN_DK, PDMN_AKPU] {
            if let Some(vpos) = find_bytes(&msg[start..msg.len().min(start + 32)], cls) {
                let abs = start + vpos;
                let end = abs + cls.len();
                if end <= msg.len() {
                    // Write new value, pad with zeros if shorter
                    for (i, b) in value.iter().enumerate() {
                        if abs + i < msg.len() {
                            msg[abs + i] = *b;
                        }
                    }
                    for i in value.len()..cls.len() {
                        if abs + i < msg.len() {
                            msg[abs + i] = 0;
                        }
                    }
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn akpu_becomes_cku() {
        let mut msg = b"prefix\x00pdmn\x00akpu\x00suffix".to_vec();
        assert!(downgrade_keychain(&mut msg));
        assert!(find_bytes(&msg, b"cku").is_some());
        assert!(find_bytes(&msg, b"akpu").is_none());
    }

    #[test]
    fn accc_is_zeroed() {
        let mut msg = b"prefix\x00accc\x00valuevalue\x00pdmn\x00ak\x00suffix".to_vec();
        assert!(downgrade_keychain(&mut msg));
        // accc should be zeroed
        assert!(find_bytes(&msg, b"accc").is_none());
    }

    #[test]
    fn gestalt_activation_keys() {
        assert_eq!(gestalt_override("CertificateProductionStatus"), Some(0));
        assert_eq!(gestalt_override("EffectiveSecurityModeSEP"), Some(1));
        assert_eq!(gestalt_override("SomethingElse"), None);
    }

    #[test]
    fn unrelated_message_unchanged() {
        let mut msg = b"hello world no keychain here".to_vec();
        let orig = msg.clone();
        assert!(!downgrade_keychain(&mut msg));
        assert_eq!(msg, orig);
    }
}
