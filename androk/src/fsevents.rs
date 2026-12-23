//! News of files for iOS's fseventsd, in the form XNU's /dev/fsevents has (bsd/vfs/vfs_fsevents.c). The Files
//! app shows a new folder only once such an event came. fseventsd holds a named pipe open; every process of
//! iOS that changes a file writes the event into it, whole.
//! shortcut: only the folders the Files app shows are told of (`shown`); add others when an app misses changes there.

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;

const PIPE: &str = "private/var/db/androi-fsevents";
pub const CREATED: u32 = 0;
pub const DELETED: u32 = 1;
pub const STAT: u32 = 2;
pub const RENAMED: u32 = 3;
pub const WRITTEN: u32 = 4;
pub const FOLDER: u32 = 7;
pub const XATTR: u32 = 9;
pub const XATTR_GONE: u32 = 10;

pub fn has(p: &[u8], s: &[u8]) -> Option<usize> { p.windows(s.len()).position(|w| w == s) }

/// Is this host path in a folder of "On My iPhone": an app's Documents, or the storage its group shares?
pub fn shown(p: &Path) -> bool {
    let (p, home) = (p.as_os_str().as_bytes(), b"/private/var/mobile/Containers/");
    has(p, home).is_some_and(|i| has(&p[i + home.len()..], b"/Documents").or(has(&p[i + home.len()..], b"/File Provider Storage")).is_some())
}

/// A file as an event names it: its path on the host, and its number, mode and document id.
pub struct File { path: PathBuf, ino: u64, mode: u32, document: u32 }

impl File {
    pub fn is_dir(&self) -> bool { self.mode & libc::S_IFMT == libc::S_IFDIR }
    /// The same file under another path.
    pub fn at(self, path: PathBuf) -> File { File { path, ..self } }
}

/// None: there is no such file.
pub fn file(root: &Path, path: &Path) -> Option<File> {
    let m = std::fs::symlink_metadata(path).ok()?;
    let document = if crate::attrlist::is_document(root, m.ino()) { m.ino() as u32 } else { 0 };
    Some(File { path: path.into(), ino: m.ino(), mode: m.mode(), document })
}

/// An event: its kind and the process, then for each file its path (2) and {number, device, mode, owner,
/// document id} (0xc), and the end mark. A renamed file's new path stands alone.
fn event(kind: u32, pid: u32, f: &File, guest: &[u8], to: Option<&[u8]>) -> Vec<u8> {
    fn arg(b: &mut Vec<u8>, kind: u16, d: &[u8]) {
        b.extend(kind.to_le_bytes());
        b.extend((d.len() as u16).to_le_bytes());
        b.extend(d);
    }
    let mut b = [kind.to_le_bytes(), pid.to_le_bytes()].concat();
    arg(&mut b, 2, &[guest, b"\0"].concat());
    let mut facts = f.ino.to_le_bytes().to_vec();
    for v in [0x0100_0001, f.mode, 501, f.document] { facts.extend(u32::to_le_bytes(v)); } // the device: attrlist.rs FSID
    arg(&mut b, 0xc, &facts);
    if let Some(to) = to { arg(&mut b, 2, &[to, b"\0"].concat()); }
    b.extend(0xb33f_u16.to_le_bytes());
    b
}

/// Tells fseventsd. Without one the event is lost, as on XNU. The pipe takes up to PIPE_BUF bytes whole or not
/// at all; opened for both ways, so that writing never raises SIGPIPE.
pub fn tell(fs: &crate::path::Fs, kind: u32, pid: u32, f: &File, to: Option<&Path>) {
    let e = event(kind, pid, f, &fs.guest(&f.path), to.map(|t| fs.guest(t)).as_deref());
    static TOLD: AtomicU64 = AtomicU64::new(0);
    let told = TOLD.fetch_add(1, Relaxed) + 1;
    if told % 256 == 0 { crate::ipc::log(&format!("androk: {told} file events, now {kind} of {}", f.path.display())); }
    let Ok(p) = std::ffi::CString::new(fs.root.join(PIPE).as_os_str().as_bytes()) else { return };
    unsafe {
        let fd = libc::open(p.as_ptr(), libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC);
        if fd < 0 { return; }
        libc::write(fd, e.as_ptr() as _, e.len());
        libc::close(fd);
    }
}

/// FSEVENTS_CLONE: the descriptor fseventsd reads its events from. Never at its end, as it is a writer too.
pub fn open(root: &Path) -> i32 {
    let p = root.join(PIPE);
    let _ = std::fs::remove_file(&p);
    let Ok(p) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return -1 };
    unsafe {
        if libc::mkfifo(p.as_ptr(), 0o600) != 0 { return -1; }
        let fd = libc::open(p.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        if fd >= 0 {
            libc::fcntl(fd, libc::F_SETPIPE_SZ, 1 << 20);
            READER.store(fd as u64 + 1, Relaxed);
        }
        fd
    }
}
static READER: AtomicU64 = AtomicU64::new(0); // the descriptor + 1
pub fn is_reader(fd: i32) -> bool { fd >= 0 && READER.load(Relaxed) == fd as u64 + 1 }

/// How many of these bytes are whole events.
fn whole(b: &[u8]) -> usize {
    let u16_at = |i: usize| b.get(i..i + 2).map(|v| u16::from_le_bytes([v[0], v[1]]));
    let (mut done, mut i) = (0, 8);
    while let Some(kind) = u16_at(i) {
        if kind == 0xb33f { done = i + 2; i = done + 8; continue; }
        let Some(n) = u16_at(i + 2) else { break };
        i += 4 + n as usize;
    }
    done
}

/// A read of the pipe hands out whole events only, as XNU does: fseventsd takes each buffer for complete.
/// `to` has room for two events at least (2 * PIPE_BUF).
pub fn read(fd: i32, to: &mut [u8]) -> isize {
    static REST: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    let mut rest = REST.lock().unwrap();
    let have = rest.len();
    let n = unsafe { libc::read(fd, to[have..].as_mut_ptr() as _, to.len() - have) };
    if n <= 0 { return n; }
    to[..have].copy_from_slice(&rest);
    let all = &to[..have + n as usize];
    let done = whole(all);
    *rest = all[done..].to_vec();
    done as isize
}

/// Descriptors opened for writing on a shown file: their close tells of new content.
/// shortcut: told whether or not something was written, and only of the first 1024 descriptors.
static OPEN: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
pub fn writes(fd: i32) { if let Some(w) = OPEN.get(fd as usize / 64) { w.fetch_or(1 << (fd % 64), Relaxed); } }
/// Was it one? From now on it is not.
pub fn wrote(fd: i32) -> bool {
    let bit = 1u64 << (fd as u32 % 64);
    OPEN.get(fd as usize / 64).is_some_and(|w| w.load(Relaxed) & bit != 0 && w.fetch_and(!bit, Relaxed) & bit != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_shows_documents_and_shared_storage() {
        for (p, yes) in [("/r/private/var/mobile/Containers/Data/Application/A/Documents/x", true),
            ("/r/private/var/mobile/Containers/Shared/AppGroup/B/File Provider Storage/untitled folder", true),
            ("/r/private/var/mobile/Containers/Data/Application/A/Library/x", false), ("/r/private/var/mobile/Documents/x", false)] {
            assert_eq!(shown(Path::new(p)), yes, "{p}");
        }
    }

    #[test]
    fn a_process_hears_of_a_new_folder_whole() {
        let root = std::env::temp_dir().join(format!("androk-fsevents-{}", std::process::id()));
        std::fs::create_dir_all(root.join("private/var/db")).unwrap();
        let fs = crate::path::Fs::new(root.clone());
        let new = root.join("untitled folder");
        std::fs::create_dir(&new).unwrap();
        let f = file(&root, &new).unwrap();
        tell(&fs, FOLDER, 7, &f, None); // nobody listens
        let fd = open(&root);
        assert!(is_reader(fd) && !is_reader(fd + 1));
        tell(&fs, FOLDER, 7, &f, None);
        tell(&fs, RENAMED, 7, &f, Some(&root.join("b")));
        let mut to = vec![0u8; 0x8000];
        let n = read(fd, &mut to) as usize;
        let first = event(FOLDER, 7, &f, b"/untitled folder", None);
        assert_eq!(first.len(), 8 + 4 + 17 + 4 + 24 + 2);
        assert_eq!(to[..n], [first.clone(), event(RENAMED, 7, &f, b"/untitled folder", Some(b"/b"))].concat());
        assert_eq!((whole(&to[..n]), whole(&to[..n - 1]), whole(&first[..20])), (n, first.len(), 0));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_close_tells_once() {
        writes(1000);
        assert!(wrote(1000) && !wrote(1000) && !wrote(-1) && !wrote(4000));
    }
}
