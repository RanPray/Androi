//! Guest paths: every absolute path the guest names lives under the firmware root. Symbolic links
//! are followed here, component by component, so a link to "/private/var" stays inside the root.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Host paths that stay host paths (character devices).
const HOST: [&str; 5] = ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom", "/dev/tty"];

pub struct Fs { pub root: PathBuf, pub cwd: String }

impl Fs {
    /// The host path of a guest path. `follow`: follow a link in the last component too.
    pub fn host(&self, guest: &[u8], follow: bool) -> Result<PathBuf, i32> {
        if guest.is_empty() { return Err(crate::darwin::ENOENT); }
        let g = String::from_utf8_lossy(guest);
        if crate::ipc::TRACE.load(std::sync::atomic::Ordering::Relaxed) { unsafe { crate::ipc::LOG(&format!("path {g}")) }; }
        if HOST.contains(&g.as_ref()) { return Ok(PathBuf::from(g.as_ref())); }
        let full = if g.starts_with('/') { g.into_owned() } else { format!("{}/{g}", self.cwd) };
        let mut todo: Vec<Vec<u8>> = split(full.as_bytes());
        todo.reverse();
        let mut done: Vec<Vec<u8>> = Vec::new();
        let mut links = 0;
        while let Some(c) = todo.pop() {
            match c.as_slice() {
                b"." => continue,
                b".." => { done.pop(); continue; }
                _ => {}
            }
            let last = todo.is_empty();
            let here = self.join(&done).join(OsStr::from_bytes(&c));
            if !last || follow {
                if let Ok(t) = std::fs::read_link(&here) {
                    links += 1;
                    if links > 32 { return Err(40); }
                    let t = t.as_os_str().as_bytes().to_vec();
                    if t.starts_with(b"/") { done.clear(); }
                    let mut more = split(&t);
                    more.reverse();
                    todo.extend(more);
                    continue;
                }
            }
            done.push(c);
        }
        Ok(self.join(&done))
    }

    fn join(&self, parts: &[Vec<u8>]) -> PathBuf {
        let mut p = self.root.clone();
        for c in parts { p.push(OsStr::from_bytes(c)); }
        p
    }

    /// The guest path of a host path under the root (F_GETPATH, getcwd).
    pub fn guest(&self, host: &Path) -> Vec<u8> {
        match host.strip_prefix(&self.root) {
            Ok(r) => { let mut v = b"/".to_vec(); v.extend_from_slice(r.as_os_str().as_bytes()); v }
            Err(_) => host.as_os_str().as_bytes().to_vec(),
        }
    }
}

fn split(p: &[u8]) -> Vec<Vec<u8>> { p.split(|&b| b == b'/').filter(|c| !c.is_empty()).map(|c| c.to_vec()).collect() }

#[cfg(test)]
mod tests {
    #[test]
    fn stays_in_root() {
        let root = std::env::temp_dir().join(format!("androk-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("private/var/tmp")).unwrap();
        std::os::unix::fs::symlink("/private/var", root.join("var")).unwrap();
        std::os::unix::fs::symlink("../..", root.join("private/var/up")).unwrap();
        let fs = super::Fs { root: root.clone(), cwd: "/".into() };
        assert_eq!(fs.host(b"/var/tmp", true).unwrap(), root.join("private/var/tmp"));
        assert_eq!(fs.host(b"/var/up/../../../etc", true).unwrap(), root.join("etc"));
        assert_eq!(fs.host(b"/var", false).unwrap(), root.join("var"));
        assert_eq!(fs.host(b"/dev/null", true).unwrap(), std::path::PathBuf::from("/dev/null"));
        assert_eq!(fs.guest(&root.join("private/var")), b"/private/var");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
