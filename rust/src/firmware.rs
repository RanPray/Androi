//! The first iOS firmware Androi runs: iOS 18.7.2 (22H124) for the iPhone XR (iPhone11,8), straight from
//! Apple's servers. The user downloads it in the app, or imports an .ipsw already on the phone.

pub const DEVICE: &str = "iPhone XR";
pub const IDENTIFIER: &str = "iPhone11,8";
pub const VERSION: &str = "18.7.2";
pub const BUILD: &str = "22H124";
pub const URL: &str = "https://updates.cdn-apple.com/2025FallFCS/fullrestores/089-20598/F931AA9E-D08B-48D9-BA00-E52F26A230D2/iPhone11,8_18.7.2_22H124_Restore.ipsw";
pub const SIZE: u64 = 8_683_872_901;
pub const SHA256: &str = "5c0d2aed5451fa1871a1b2822eeedcbc323a082d616b8453dfebb99edf5caecb";
pub const FILE_NAME: &str = "iPhone11,8_18.7.2_22H124_Restore.ipsw";

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    None,
    /// Bytes done; `paused` after Stop (Play goes on from there), `waiting` while the network is gone.
    Downloading { done: u64, paused: bool, waiting: bool },
    Failed,
    Downloaded,
    /// An .ipsw picked from the phone's storage; `ok` when its name and size match this build.
    Imported { name: String, size: u64, ok: bool },
}

impl State {
    pub fn ready(&self) -> bool { matches!(self, State::Downloaded | State::Imported { ok: true, .. }) }

    pub fn load() -> State {
        let s = std::fs::read_to_string(crate::data_dir().join("firmware")).unwrap_or_default();
        let mut it = s.trim().splitn(3, '\t');
        match it.next() {
            Some("downloading") => State::Downloading { done: 0, paused: false, waiting: true },
            Some("downloaded") => State::Downloaded,
            Some("imported") => {
                let size: u64 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                let name = it.next().unwrap_or("").to_string();
                State::Imported { ok: matches(&name, size), name, size }
            }
            _ => State::None,
        }
    }

    pub fn save(&self) {
        let s = match self {
            State::Downloading { .. } => "downloading".to_string(),
            State::Downloaded => "downloaded".to_string(),
            State::Imported { name, size, .. } => format!("imported\t{size}\t{name}"),
            State::None | State::Failed => String::new(),
        };
        let _ = std::fs::write(crate::data_dir().join("firmware"), s);
    }
}

/// An imported file is taken as this firmware when its name and exact size match.
/// shortcut: name + size only; the SHA-256 check over the whole file comes with unpacking (stage 2).
pub fn matches(name: &str, size: u64) -> bool { name.contains("iPhone11,8_18.7.2_22H124") && size == SIZE }

pub fn gb(bytes: u64) -> String { format!("{:.2} GB", bytes as f64 / 1e9) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_match() {
        assert!(matches(FILE_NAME, SIZE));
        assert!(!matches(FILE_NAME, SIZE - 1));
        assert!(!matches("iPhone11,8_18.7.8_22H352_Restore.ipsw", SIZE));
        assert_eq!(gb(SIZE), "8.68 GB");
    }
}
