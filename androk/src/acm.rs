//! Apple's Credential Manager (the kext AppleCredentialManager). Its contexts hold what a person has proven:
//! LocalAuthentication, coreauthd and Settings' passcode page ask it. Without it iOS cannot even set a passcode,
//! since it asks for the state of Stolen Device Protection first. The commands and most answers are iDroid's
//! (GPL-3.0, kernel/iokit.cpp and kernel/acm.h), checked against the client library of iOS 18.7.2. Our part: a
//! context counts as proven once AppleKeyStore checked the right passcode for it (passcode.rs), never otherwise.

const UNSUPPORTED: i32 = 0xe00002c7u32 as i32;
const BAD_ARGUMENT: i32 = 0xe00002c2u32 as i32;
const NOT_FOUND: i32 = 0xe00002f0u32 as i32;
const NO_SPACE: i32 = 0xe00002dbu32 as i32;
/// The least important messages the client library writes to the log: its errors.
const LOG_LEVEL: u8 = 70;

type Id = [u8; 16];
/// The contexts that proved the passcode, the oldest forgotten first.
#[repr(C)]
pub struct State { next: u32, proven: [Id; 64] }

// Answers to "is this satisfied": the verdict, then a requirement: its kind (1 a passcode, 6 nothing), its state
// (1 open, 2 met), its priority, and the length of its data and the data.
const PASSCODE: [u32; 6] = [0, 1, 1, 1, 4, 0];
const MET: [u32; 5] = [1, 6, 2, 1, 0];
const NEVER: [u32; 5] = [0, 6, 1, 1, 0];

/// The passcode was right in this context (its external form).
pub fn prove(id: &[u8]) {
    let Ok(id) = Id::try_from(id) else { return };
    let s = crate::ipc::acm();
    if id == [0; 16] || s.proven.contains(&id) { return; }
    s.proven[s.next as usize % 64] = id;
    s.next = s.next.wrapping_add(1);
}

fn forget(id: &Id) { for p in crate::ipc::acm().proven.iter_mut().filter(|p| *p == id) { *p = [0; 16]; } }

/// Reads a request's fields; None where it ends too early.
struct Rd<'a>(&'a [u8]);
impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> { let (a, b) = (self.0.get(..n)?, &self.0[n..]); self.0 = b; Some(a) }
    fn u32(&mut self) -> Option<u32> { self.take(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())) }
    fn block(&mut self) -> Option<&'a [u8]> { let n = self.u32()?; self.take(n as usize) }
    /// A count, then so many kinds and blocks.
    fn parameters(&mut self) -> Option<()> { for _ in 0..self.u32()? { self.u32()?; self.block()?; } Some(()) }
}

/// A policy's verdict, by its name. None: one that nothing here can judge.
fn policy(r: &[u8], proven: bool) -> Option<&'static [u32]> {
    let name = &r[..r.iter().position(|&c| c == 0)?];
    match name {
        b"DeviceOwnerAuthentication" | b"DeviceOwner" if proven => Some(&MET),
        n if n.starts_with(b"DeviceOwner") => Some(&PASSCODE),
        _ => None,
    }
}

/// The verdict on an access control's constraint, in DER: true, false, or a set of demands. Only one for the
/// passcode alone (user passcode, or the device owner's policy) is met by a proven one.
fn constraint(mut r: Rd, operation: bool, proven: bool) -> Option<&'static [u32]> {
    let c = r.block()?;
    if operation { r.block()?; }
    r.take(5)?; // only asking, the oldest credential that counts
    r.parameters()?;
    let has = |k: &[u8]| c.windows(k.len()).any(|w| w == k);
    match c {
        _ if !r.0.is_empty() => None,
        [1, 1, 0] => Some(&NEVER),
        [1, 1, 1 | 0xff] => Some(&MET),
        [0x31, ..] if proven && (has(b"cup") || has(b"DeviceOwnerAuthentication")) && !has(b"bio") && !has(b"kofn") && !has(b"prp") => Some(&MET),
        [0x31, ..] => Some(&PASSCODE),
        _ => None,
    }
}

/// A command for the Secure Enclave: how many zeros it answers with. {1, 2, 0} asks for the state of Stolen
/// Device Protection's delay: all zero is one that was never started.
fn enclave(mut r: Rd) -> Option<u32> {
    r.parameters()?;
    let input = r.block()?;
    Some(if input.len() == 12 && input[..8] == [1, 0, 0, 0, 2, 0, 0, 0] { 0x200 } else { 0 })
}

/// A call of the driver's client, with the kernel lock held: `room` is the most the answer may have.
pub fn call(selector: u32, b: &[u8], room: usize) -> Result<(u64, Vec<u8>), i32> {
    if selector == 2 { return Ok((LOG_LEVEL as u64, vec![])); }
    // "DRCS", the command, two arguments nobody uses, 0; then what the command takes, mostly a context first.
    if selector != 0 || b.len() < 8 || &b[..4] != b"DRCS" { return Err(UNSUPPORTED); }
    let (command, mut r) = (b[4], Rd(&b[8..]));
    let id: Option<Id> = b.get(8..24).map(|i| i.try_into().unwrap());
    let mut context = || { r.take(16); id.ok_or(BAD_ARGUMENT) };
    let proven = |id: &Id| *id != [0; 16] && crate::ipc::acm().proven.contains(id);
    let words = |w: &[u32]| w.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
    let answer = match command {
        0x00 => vec![],
        // A new context, in the older call without the number it has in the log.
        0x01 | 0x24 => {
            let mut id: Id = [0; 16];
            if unsafe { libc::getrandom(id.as_mut_ptr() as _, 16, 0) } != 16 { return Err(NO_SPACE); }
            let mut a = [&id[..], &[LOG_LEVEL], &id[..4]].concat();
            if command == 0x01 { a.truncate(17); }
            a
        }
        0x02 => { forget(&context()?); vec![] }
        0x03 => { let id = context()?; words(policy(r.0, proven(&id)).ok_or(UNSUPPORTED)?) }
        0x0b | 0x20 => { let id = context()?; words(constraint(r, command == 0x20, proven(&id)).ok_or(BAD_ARGUMENT)?) }
        // Credentials come and go. shortcut: none is kept, so a context never has one to give back.
        0x05 | 0x06 | 0x09 | 0x13 => { context()?; vec![] }
        // The context of another process: is it one, the log level, its number.
        0x12 | 0x25 => {
            let id = context()?;
            let mut a = [&((id != [0; 16]) as u32).to_le_bytes()[..], &[LOG_LEVEL], &id[..4]].concat();
            if command == 0x12 { a.truncate(5); }
            a
        }
        // Variables: 16 and 20 are a Mac's, absent; the others are 0.
        0x19 => if matches!(r.u32(), Some(16 | 20) | None) { return Err(NOT_FOUND) } else { vec![0; 4] },
        0x29 => vec![0; 4],
        0x33 => { context()?; let n = enclave(r).ok_or(BAD_ARGUMENT)?; [&n.to_le_bytes()[..], &vec![0; n as usize]].concat() }
        _ => return Err(UNSUPPORTED),
    };
    if answer.len() > room { return Err(NO_SPACE); }
    Ok((0, answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_policy_needs_a_proven_passcode() {
        assert_eq!(policy(b"DeviceOwnerAuthentication\0\0\0\0\0\0\0\0\0\0", false), Some(&PASSCODE[..]));
        assert_eq!(policy(b"DeviceOwnerAuthentication\0\0\0\0\0\0\0\0\0\0", true), Some(&MET[..]));
        // A passcode is no face; a name without its end is no name.
        assert_eq!(policy(b"DeviceOwnerAuthenticationWithBiometrics\0", true), Some(&PASSCODE[..]));
        assert_eq!(policy(b"Prague\0", true), None);
        assert_eq!(policy(b"DeviceOwnerAuthentication", true), None);
    }

    #[test]
    fn a_constraint_is_judged_as_written() {
        let ask = |c: &[u8], proven| constraint(Rd(&[&(c.len() as u32).to_le_bytes()[..], c, &[0; 5], &[0; 4]].concat()), false, proven);
        assert_eq!(ask(&[1, 1, 0xff], false), Some(&MET[..]));
        assert_eq!(ask(&[1, 1, 0], true), Some(&NEVER[..]));
        let cup = [0x31, 10, 0x30, 8, 0x0c, 3, b'c', b'u', b'p', 1, 1, 0xff];
        assert_eq!(ask(&cup, false), Some(&PASSCODE[..]));
        assert_eq!(ask(&cup, true), Some(&MET[..]));
        assert_eq!(ask(&[0x31, 7, 0x30, 5, 0x0c, 3, b'b', b'i', b'o'], true), Some(&PASSCODE[..]));
        assert_eq!(constraint(Rd(&[9, 0, 0, 0, 1]), false, true), None);
        assert_eq!(constraint(Rd(&[&3u32.to_le_bytes()[..], &[1, 1, 1], &[0; 10]].concat()), false, true), None);
    }

    #[test]
    fn the_delay_was_never_started() {
        let ask = |i: &[u32]| enclave(Rd(&[&[0u8; 4][..], &(i.len() as u32 * 4).to_le_bytes(), &i.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>()].concat()));
        assert_eq!((ask(&[1, 2, 0]), ask(&[1, 1, 0])), (Some(0x200), Some(0)));
        assert_eq!(enclave(Rd(&[1, 0, 0, 0, 5])), None);
    }

    #[test]
    fn commands_answer_in_the_librarys_sizes() {
        let cmd = |c: u8, rest: &[u8]| [&b"DRCS"[..], &[c, 0, 0, 0], rest].concat();
        assert_eq!(call(0, &cmd(0x24, &[]), 64).map(|a| a.1.len()), Ok(21));
        assert_eq!(call(0, &cmd(0x01, &[]), 64).map(|a| a.1.len()), Ok(17));
        assert_eq!(call(0, &cmd(0x24, &[]), 20), Err(NO_SPACE));
        assert_eq!(call(0, &cmd(0x25, &[7; 16]), 64), Ok((0, vec![1, 0, 0, 0, LOG_LEVEL, 7, 7, 7, 7])));
        assert_eq!(call(0, &cmd(0x25, &[7; 15]), 64), Err(BAD_ARGUMENT));
        assert_eq!(call(0, &cmd(0x7f, &[7; 16]), 64), Err(UNSUPPORTED));
        assert_eq!(call(0, b"DRC", 64), Err(UNSUPPORTED));
        assert_eq!(call(2, &[], 0), Ok((LOG_LEVEL as u64, vec![])));
    }
}
