//! Guest paths: every absolute path the guest names lives under the firmware root. Symbolic links
//! are followed here, component by component, so a link to "/private/var" stays inside the root.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::mem::ManuallyDrop;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::sync::atomic::{AtomicU32, Ordering::*};

/// Host paths that stay host paths (character devices).
const HOST: [&str; 5] = ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom", "/dev/tty"];

pub struct Fs { pub root: PathBuf, cwd: RwLock<String>, known: RwLock<Known> }

/// Folders this process has looked up, by their guest path (no slash at its start), with the host's: the next path in one asks the host
/// about its new part only, not about every folder above it. lsd names 140,000 paths while it lists the apps. True while `moved` stays.
#[derive(Default)]
struct Known { moved: u32, dirs: HashMap<Vec<u8>, PathBuf> }

/// Counts the links that any process makes, and the folders and links that move: each may turn a known folder into another.
fn moved() -> &'static AtomicU32 {
    static ALONE: AtomicU32 = AtomicU32::new(0);
    if crate::ipc::task() < 0 { &ALONE } else { crate::ipc::folders_moved() }
}
pub fn folder_moved() { moved().fetch_add(1, Release); }

thread_local! {
    /// This thread's own folder (__pthread_chdir), in the place of the process's. Never dropped: guest threads end without it.
    static MINE: ManuallyDrop<RefCell<Option<String>>> = const { ManuallyDrop::new(RefCell::new(None)) };
}

/// Back to the process's folder; false when the thread had none of its own.
pub fn leave_own_folder() -> bool { MINE.with(|m| m.borrow_mut().take()).is_some() }

impl Fs {
    /// Starts in the folder that posix_spawn chose, else in "/".
    pub fn new(root: PathBuf) -> Fs {
        let fs = Fs { root, cwd: RwLock::new("/".into()), known: RwLock::default() };
        if let Some(d) = std::env::current_dir().ok().filter(|d| d.starts_with(&fs.root)) { fs.chdir(&d, false); }
        fs
    }

    /// Relative paths start at this host folder from now on: this thread's, or every other thread's too.
    pub fn chdir(&self, host: &Path, thread: bool) {
        let g = String::from_utf8_lossy(&self.guest(host)).into_owned();
        if thread { MINE.with(|m| *m.borrow_mut() = Some(g)); } else { *self.cwd.write().unwrap() = g; }
    }

    fn cwd(&self) -> String { MINE.with(|m| m.borrow().clone()).unwrap_or_else(|| self.cwd.read().unwrap().clone()) }

    /// The host path of a guest path. `follow`: follow a link in the last component too.
    pub fn host(&self, guest: &[u8], follow: bool) -> Result<PathBuf, i32> {
        if guest.is_empty() { return Err(crate::darwin::ENOENT); }
        let g = String::from_utf8_lossy(guest);
        if crate::ipc::TRACE.load(Relaxed) { unsafe { crate::ipc::LOG(&format!("path {g}")) }; }
        if HOST.contains(&g.as_ref()) { return Ok(PathBuf::from(g.as_ref())); }
        // iOS 27's "/.nofollow/…": the path after it, in which no part may be a link.
        let strict = g.starts_with("/.nofollow/");
        let g = if strict { g[10..].to_owned().into() } else { g };
        let full = if g.starts_with('/') { g.into_owned() } else { format!("{}/{g}", self.cwd()) };
        let parts: Vec<&[u8]> = full.as_bytes().split(|&b| b == b'/').filter(|c| !c.is_empty() && *c != b".").collect();
        let (n, plain) = (parts.len(), !parts.contains(&b"..".as_slice()));
        let whole = parts.join(&b'/');
        // Where the first `i` parts end in `whole`.
        let ends: Vec<usize> = std::iter::once(0).chain(parts.iter().scan(0, |e, p| { let end = *e + p.len(); *e = end + 1; Some(end) })).collect();
        let moved = moved().load(Acquire);
        let (mut at, mut best) = (self.root.clone(), 0);
        // try_: a signal handler of the guest may come here while its thread holds this lock.
        if let Some(k) = self.known.try_read().ok().filter(|k| plain && !strict && k.moved == moved) {
            if let Some((i, p)) = (1..n).rev().find_map(|i| Some((i, k.dirs.get(&whole[..ends[i]])?))) { at = p.clone(); best = i; }
        }
        // Each with the count of the guest path's parts that are done after it; 0 inside a link's target.
        let mut todo: Vec<(Vec<u8>, usize)> = parts.iter().enumerate().skip(best).rev().map(|(i, c)| (c.to_vec(), i + 1)).collect();
        let (mut links, mut gone, mut found) = (0, false, vec![]);
        while let Some((c, done)) = todo.pop() {
            let last = todo.is_empty();
            match c.as_slice() {
                b"." => {}
                b".." => { if at != self.root { at.pop(); } gone = false; }
                _ => {
                    at.push(OsStr::from_bytes(&c));
                    if gone || last && !follow { continue; } // nothing is under a folder that does not exist
                    match std::fs::read_link(&at) {
                        Ok(_) if strict => return Err(crate::darwin::ELOOP),
                        Ok(t) => {
                            links += 1;
                            if links > 32 { return Err(crate::darwin::ELOOP); }
                            if t.is_absolute() { at = self.root.clone(); } else { at.pop(); }
                            todo.extend(split(t.as_os_str().as_bytes()).into_iter().rev().enumerate().map(|(i, c)| (c, if i == 0 { done } else { 0 })));
                            continue;
                        }
                        Err(e) if e.raw_os_error() == Some(libc::EINVAL) => {} // not a link
                        Err(e) => { gone = matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)); continue; }
                    }
                }
            }
            if plain && done != 0 && done < n { found.push((whole[..ends[done]].to_vec(), at.clone())); }
        }
        if let Some(mut k) = (!found.is_empty()).then(|| self.known.try_write().ok()).flatten() {
            if k.moved != moved || k.dirs.len() > 4096 { k.dirs.clear(); k.moved = moved; }
            k.dirs.extend(found);
        }
        Ok(at)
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
        let fs = super::Fs::new(root.clone());
        assert_eq!(fs.host(b"/var/tmp", true).unwrap(), root.join("private/var/tmp"));
        assert_eq!(fs.host(b"/var/up/../../../etc", true).unwrap(), root.join("etc"));
        assert_eq!(fs.host(b"/var", false).unwrap(), root.join("var"));
        assert_eq!(fs.host(b"/.nofollow/private/var/tmp/new", true).unwrap(), root.join("private/var/tmp/new"));
        assert_eq!(fs.host(b"/.nofollow/var/tmp", true), Err(crate::darwin::ELOOP));
        assert_eq!(fs.host(b"/dev/null", true).unwrap(), std::path::PathBuf::from("/dev/null"));
        assert_eq!(fs.guest(&root.join("private/var")), b"/private/var");
        // Known folders: one that goes, comes back or becomes a link.
        std::fs::create_dir_all(root.join("private/var/tmp/a/b")).unwrap();
        for _ in 0..2 { assert_eq!(fs.host(b"/var//tmp/./a/b/c", true).unwrap(), root.join("private/var/tmp/a/b/c")); }
        assert_eq!(fs.known.read().unwrap().dirs[b"var/tmp/a/b".as_slice()], root.join("private/var/tmp/a/b"));
        assert_eq!(fs.host(b"/var/no/x/y", true).unwrap(), root.join("private/var/no/x/y"));
        assert!(!fs.known.read().unwrap().dirs.contains_key(b"var/no".as_slice()));
        std::fs::remove_dir_all(root.join("private/var/tmp/a")).unwrap();
        assert_eq!(fs.host(b"/var/tmp/a/b/c", true).unwrap(), root.join("private/var/tmp/a/b/c"));
        std::os::unix::fs::symlink("/private", root.join("private/var/tmp/a")).unwrap();
        super::folder_moved();
        assert_eq!(fs.host(b"/var/tmp/a/b/c", true).unwrap(), root.join("private/b/c"));
        // Links to themselves, and a link in the middle whose target has more parts than the path.
        std::os::unix::fs::symlink("loop", root.join("loop")).unwrap();
        assert_eq!(fs.host(b"/loop/x", true), Err(crate::darwin::ELOOP));
        std::fs::create_dir_all(root.join("private/var/d1/d2/d3")).unwrap();
        std::os::unix::fs::symlink("private/var/d1/d2", root.join("long")).unwrap();
        for _ in 0..2 { assert_eq!(fs.host(b"/long/d3/f", true).unwrap(), root.join("private/var/d1/d2/d3/f")); }
        assert_eq!(fs.known.read().unwrap().dirs[b"long".as_slice()], root.join("private/var/d1/d2"));
        // A link that ends in "..", then one more link: neither is taken for a part of the other's target.
        std::os::unix::fs::symlink("tmp/..", root.join("private/var/here")).unwrap();
        std::os::unix::fs::symlink("d1/d2", root.join("private/var/two")).unwrap();
        for _ in 0..2 { assert_eq!(fs.host(b"/var/here/two/d3/f", true).unwrap(), root.join("private/var/d1/d2/d3/f")); }
        for (g, h) in &fs.known.read().unwrap().dirs {
            assert_eq!(super::Fs::new(root.clone()).host(g, true), super::Fs::new(root.clone()).host(&[b"/", g.as_slice()].concat(), true));
            assert_eq!(&super::Fs::new(root.clone()).host(&[b"/", g.as_slice()].concat(), true).unwrap(), h);
        }
        // A thread's own folder is no other thread's.
        fs.chdir(&root.join("private"), false);
        fs.chdir(&root.join("private/var"), true);
        assert_eq!(fs.host(b"x", true).unwrap(), root.join("private/var/x"));
        std::thread::scope(|t| t.spawn(|| assert_eq!(fs.host(b"x", true).unwrap(), root.join("private/x"))).join().unwrap());
        assert!(super::leave_own_folder() && !super::leave_own_folder());
        assert_eq!(fs.host(b"x", true).unwrap(), root.join("private/x"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
