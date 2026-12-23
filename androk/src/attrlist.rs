//! getattrlist, fgetattrlist, getattrlistat: a file's attributes packed as XNU packs them.
//! After iDroid's do_getattrlist (kernel/bsd_fs.cpp, GPL-3.0). Every file is on one APFS volume.

use std::os::unix::fs::MetadataExt;

const CMN_KNOWN: u32 = 0x7fff_ffff;
const DIR_KNOWN: u32 = 0x3f;
const FILE_KNOWN: u32 = 0x37ff & !0x800;
const VOL_KNOWN: u32 = 0x80ff_ffff | 0x7000_0000;
const FSID: i32 = 0x0100_0001;
/// f_flags: MNT_ROOTFS | MNT_LOCAL. Without MNT_LOCAL iOS refuses to keep caches there (ENODEV).
pub const MNT: u32 = 0x5000;

/// Fixed sizes by bit (0..31) of the common, volume, directory and file attributes.
const CMN: [u32; 32] = [8, 4, 8, 4, 4, 8, 8, 8, 4, 16, 16, 16, 16, 16, 32, 4, 4, 4, 4, 4, 4, 4, 8, 16, 16, 8, 8, 8, 16, 4, 4, 20];
const VOL: [u32; 31] = [4, 4, 8, 8, 8, 8, 8, 4, 4, 4, 4, 4, 8, 8, 4, 8, 8, 32, 16, 4, 8, 4, 4, 8, 0, 0, 0, 0, 8, 8, 40];
const DIR: [u32; 6] = [4, 4, 4, 8, 4, 8];
const FILE: [u32; 14] = [4, 8, 8, 4, 4, 4, 4, 4, 8, 8, 8, 0, 8, 8];

/// Fixed attributes from `fixed`, variable data (attrreference_t targets) from `var`.
struct Out<'a> { buf: &'a mut [u8], fixed: usize, var: usize, overflow: bool }
impl Out<'_> {
    fn put(&mut self, b: &[u8]) {
        if self.fixed + b.len() <= self.buf.len() { self.buf[self.fixed..self.fixed + b.len()].copy_from_slice(b) } else { self.overflow = true }
        self.fixed += (b.len() + 3) & !3;
    }
    fn u32(&mut self, v: u32) { self.put(&v.to_le_bytes()) }
    fn u64(&mut self, v: u64) { self.put(&v.to_le_bytes()) }
    fn ts(&mut self, s: i64, ns: i64) { self.u64(s as u64); self.u64(ns as u64) }
    fn reference(&mut self, data: &[u8]) {
        let off = (self.var as i64 - self.fixed as i64) as i32;
        let mut pair = off.to_le_bytes().to_vec();
        pair.extend((data.len() as u32).to_le_bytes());
        self.put(&pair);
        if self.var + data.len() <= self.buf.len() { self.buf[self.var..self.var + data.len()].copy_from_slice(data) } else { self.overflow = true }
        self.var += (data.len() + 3) & !3;
    }
}

fn vtype(mode: u32) -> u32 {
    match mode & libc::S_IFMT { libc::S_IFREG => 1, libc::S_IFDIR => 2, libc::S_IFBLK => 3, libc::S_IFCHR => 4, libc::S_IFLNK => 5, libc::S_IFSOCK => 6, libc::S_IFIFO => 7, _ => 0 }
}

/// Inode to guest path, for fsgetpath (LaunchServices names files by fsid + inode): what getattrlist saw, cleared at 100k.
static PATHS: std::sync::Mutex<Option<std::collections::HashMap<u64, Vec<u8>>>> = std::sync::Mutex::new(None);

pub fn remember(ino: u64, guest: &[u8]) {
    if guest.first() != Some(&b'/') { return; }
    let mut g = PATHS.lock().unwrap();
    let m = g.get_or_insert_with(Default::default);
    if m.len() > 100_000 { m.clear(); }
    let p = if guest.len() > 1 && guest.ends_with(b"/") { &guest[..guest.len() - 1] } else { guest };
    m.insert(ino, p.to_vec());
}

fn path_of(ino: u64) -> Option<Vec<u8>> { PATHS.lock().unwrap().as_ref()?.get(&ino).cloned() }

/// The guest path of a file number: where this process saw it, if the file is still there, else the
/// first one found below the user's folder and the shared containers. Seldom needed: a few times a boot.
pub fn find(fs: &crate::path::Fs, ino: u64) -> Option<Vec<u8>> {
    use std::os::unix::fs::DirEntryExt;
    if ino == 2 { return Some(b"/".to_vec()); }
    let there = |g: &[u8]| fs.host(g, false).and_then(|h| h.symlink_metadata().map_err(|_| 2)).is_ok_and(|m| m.ino() == ino);
    if let Some(p) = path_of(ino).filter(|p| there(p)) { return Some(p); }
    let mut todo: Vec<_> = ["private/var/mobile", "private/var/containers/Shared"].iter().map(|d| fs.root.join(d)).collect();
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if e.ino() == ino { let g = fs.guest(&e.path()); remember(ino, &g); return Some(g); }
            if e.file_type().is_ok_and(|t| t.is_dir()) { todo.push(e.path()); }
        }
    }
    None
}

/// The files that iOS gave a document id (UF_TRACKED), by their numbers, which are the ids too: a list on the disk, for
/// the Files app knows its documents by them the next time also.
/// shortcut: a file that replaces another in a safe save does not take over its id; do so if iOS loses sight of one.
const DOCUMENTS: &str = "private/var/db/androi-documents";
pub fn is_document(root: &std::path::Path, ino: u64) -> bool {
    std::fs::read(root.join(DOCUMENTS)).is_ok_and(|b| b.chunks_exact(4).any(|c| c == (ino as u32).to_le_bytes()))
}
pub fn make_document(root: &std::path::Path, ino: u64) -> std::io::Result<()> {
    use std::io::Write;
    if is_document(root, ino) { return Ok(()); }
    std::fs::OpenOptions::new().append(true).create(true).open(root.join(DOCUMENTS))?.write_all(&(ino as u32).to_le_bytes())
}

/// `host` is the file on the host, `guest` its path as the guest names it. Err is an errno.
pub fn getattrlist(root: &std::path::Path, host: &std::path::Path, guest: &[u8], alist: u64, buf: u64, size: u64, opts: u64, follow: bool) -> Result<u64, i32> {
    let al = unsafe { std::slice::from_raw_parts(alist as *const u32, 6) };
    let (common, vol, dir, file) = (al[1], al[2], al[3], al[4]);
    let dir_only = guest.last() == Some(&b'/');
    let md = if follow || dir_only { std::fs::metadata(host) } else { std::fs::symlink_metadata(host) }.map_err(|e| crate::darwin::errno(e.raw_os_error().unwrap_or(2)))?;
    if dir_only && !md.is_dir() { return Err(20); } // ENOTDIR
    remember(md.ino(), guest);
    let returned = common & 0x8000_0000 != 0;
    if !returned && (common & !CMN_KNOWN != 0 || dir & !DIR_KNOWN != 0 || file & !FILE_KNOWN != 0 || vol & !VOL_KNOWN != 0) { return Err(22); }
    let (rc, rv) = (common & CMN_KNOWN, vol & VOL_KNOWN);
    let document = rc & 0x10_0000 != 0 && is_document(root, md.ino());
    let (rd, rf) = if md.is_dir() { (dir & DIR_KNOWN, 0) } else { (0, file & FILE_KNOWN) };
    let mut fixed = 4 + if returned { 20 } else { 0 };
    let sum = |set: u32, sizes: &[u32]| sizes.iter().enumerate().filter(|(b, _)| set & (1 << b) != 0).map(|(_, s)| (s + 3) & !3).sum::<u32>();
    fixed += sum(rc, &CMN) + sum(rv, &VOL) + sum(rd, &DIR) + sum(rf, &FILE);
    let mut o = Out { buf: unsafe { std::slice::from_raw_parts_mut(buf as *mut u8, size as usize) }, fixed: 4, var: fixed as usize, overflow: false };
    // ATTR_CMN_ERROR: first, and only when the returned set cannot tell (as XNU).
    let error_packed = rc & 0x2000_0000 != 0 && (!returned || opts & 0x8 != 0);
    if returned {
        for v in [(if error_packed { rc } else { rc & !0x2000_0000 }) | 0x8000_0000, rv, rd, rf, 0] { o.u32(v) }
    }
    if error_packed { o.u32(0) }
    let trimmed = if guest.len() > 1 { guest.strip_suffix(b"/").unwrap_or(guest) } else { guest };
    let name = trimmed.rsplit(|&c| c == b'/').next().filter(|n| !n.is_empty()).unwrap_or(trimmed);
    let root = trimmed == b"/";
    let ino = if root { 2 } else { md.ino() };
    // The parent is asked for by its number next (fsgetpath): how a file URL finds its folder.
    let parent = || if root { 1 } else {
        let p = &trimmed[..trimmed.iter().rposition(|&c| c == b'/').unwrap_or(0)];
        if p.is_empty() { 2 } else { host.parent().and_then(|h| std::fs::metadata(h).ok()).map_or(2, |m| { remember(m.ino(), p); m.ino() }) }
    };
    let z = |n: &[u8]| { let mut v = n.to_vec(); v.push(0); v };
    for b in 0..31 {
        if rc & (1 << b) == 0 { continue }
        match 1u32 << b {
            0x1 => o.reference(&z(name)),
            0x2 => o.u32(FSID as u32),
            0x4 => { o.u32(FSID as u32); o.u32(0x1a) }
            0x8 => o.u32(vtype(md.mode())),
            0x10 => o.u32(29), // VT_APFS
            0x20 | 0x40 | 0x200_0000 => o.u64(ino),
            0x80 | 0x400_0000 => o.u64(parent()),
            0x100 => o.u32(0),
            0x200 | 0x800 | 0x1000_0000 => o.ts(md.ctime(), md.ctime_nsec()),
            0x400 => o.ts(md.mtime(), md.mtime_nsec()),
            0x1000 => o.ts(md.atime(), md.atime_nsec()),
            0x2000 => o.ts(0, 0),
            0x4000 => o.put(&[0; 32]),
            0x8000 => o.u32(md.uid()),
            0x10000 => o.u32(md.gid()),
            0x20000 => o.u32(crate::darwin::mode_flags(md.mode()).0 & 0o177777),
            // shortcut: UF_TRACKED only for who asks for the document id too, and not in stat's flags.
            0x40000 => o.u32(crate::darwin::mode_flags(md.mode()).1 | if document { crate::darwin::UF_TRACKED } else { 0 }),
            0x80000 => o.u32(0),
            0x100000 => o.u32(if document { md.ino() as u32 } else { 0 }),
            0x200000 => o.u32(7), // user access: R|W|X
            0x400000 => o.reference(&[]),
            0x800000 | 0x100_0000 => o.put(&[0; 16]),
            0x800_0000 => o.reference(&z(trimmed)),
            0x4000_0000 => o.u32(4), // data protection class D
            _ => {} // 0x2000_0000 (ERROR) went first
        }
    }
    if rv != 0 {
        let mut s: libc::statfs = unsafe { std::mem::zeroed() };
        let hp = std::ffi::CString::new(host.as_os_str().as_encoded_bytes()).map_err(|_| 22)?;
        unsafe { libc::statfs(hp.as_ptr(), &mut s) };
        let bs = s.f_bsize as u64;
        let (total, free, avail) = (s.f_blocks * bs, s.f_bfree * bs, s.f_bavail * bs);
        // XNU's order, not the bits'.
        for b in [0, 1, 2, 3, 4, 23, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 28, 29, 30, 20, 22, 21] {
            if rv & (1 << b) == 0 { continue }
            match 1u32 << b {
                0x1 => o.u32(0x1a),
                0x2 => o.u32(0x4244),
                0x4 => o.u64(total),
                0x8 => o.u64(free),
                0x10 => o.u64(avail),
                0x20 | 0x40 => o.u64(4096),
                0x80 => o.u32(1 << 20),
                0x4000 => o.u32(MNT), // libsystem_kernel makes statfs_ext of these attributes
                0x100 | 0x200 | 0x400 | 0x800 | 0x80000 | 0x200000 | 0x400000 => o.u32(0),
                0x1000 => o.reference(b"/\0"),
                0x2000 => o.reference(b"Data\0"),
                0x8000 => o.reference(b"/dev/disk0s1\0"),
                0x10000 | 0x1000_0000 | 0x2000_0000 => o.u64(0),
                0x20000 => {
                    // As APFS on iOS: format capabilities, interfaces, then the valid masks.
                    let caps = [0x1 | 0x2 | 0x4 | 0x40 | 0x80 | 0x100 | 0x200 | 0x400 | 0x800 | 0x2000 | 0x4000 | 0x10000 | 0x20000u32,
                        0x2 | 0x8 | 0x80 | 0x100 | 0x200 | 0x400 | 0x800 | 0x4000 | 0x10000 | 0x40000 | 0x80000, 0, 0, u32::MAX, u32::MAX, 0, 0];
                    o.put(&caps.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>());
                }
                0x40000 => { let mut u = [0u8; 16]; u[0] = FSID as u8; o.put(&u) }
                0x100000 => o.reference(b"apfs\0"),
                0x800000 => o.u64(total - free),
                0x4000_0000 => {
                    let sets = [CMN_KNOWN, VOL_KNOWN, DIR_KNOWN, FILE_KNOWN, 0, CMN_KNOWN, VOL_KNOWN, DIR_KNOWN, FILE_KNOWN, 0];
                    o.put(&sets.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>());
                }
                _ => {}
            }
        }
    }
    for b in 0..6 {
        if rd & (1 << b) == 0 { continue }
        match 1u32 << b {
            0x1 => o.u32(md.nlink() as u32),
            0x2 => o.u32(std::fs::read_dir(host).map_or(0, |d| d.count() as u32)),
            0x4 => o.u32(root as u32),
            0x8 => o.u64(md.blocks() * 512),
            0x10 => o.u32(4096),
            _ => o.u64(md.size()),
        }
    }
    for b in 0..14 {
        if rf & (1 << b) == 0 { continue }
        match 1u32 << b {
            0x1 => o.u32(md.nlink() as u32),
            0x2 | 0x200 => o.u64(md.size()),
            0x4 | 0x400 => o.u64(md.blocks() * 512),
            0x8 | 0x10 => o.u32(4096),
            0x20 => o.u32(md.rdev() as u32),
            0x40 => o.u32(0),
            0x80 => o.u32(1),
            0x100 => o.reference(&[]),
            0x1000 | 0x2000 => o.u64(0),
            _ => {}
        }
    }
    let mut total = o.var as u32;
    if o.overflow && opts & 0x4 == 0 { total = size as u32 } // without FSOPT_REPORT_FULLSIZE
    if size >= 4 { o.buf[..4].copy_from_slice(&total.to_le_bytes()) }
    Ok(0)
}

/// setattrlist(2) on `host` (after iDroid's do_setattrlist): the access and modification times and
/// the mode are kept; other common attributes are accepted and dropped.
/// shortcut: no owner or immutable-flag checks (the guest runs as root); port them if apps write files.
pub fn setattrlist(host: &std::path::Path, alist: u64, buf: u64, size: u64, follow: bool) -> Result<u64, i32> {
    let al = unsafe { *(alist as *const [u32; 6]) };
    if al[0] & 0xffff != 5 { return Err(crate::darwin::EINVAL); }
    let (common, vol) = (al[1], al[2]);
    if vol & 0x2000 != 0 { return Err(crate::darwin::ENOTSUP); } // ATTR_VOL_NAME: a volume's name is not kept
    let data = unsafe { std::slice::from_raw_parts(buf as *const u8, size.min(1 << 16) as usize) };
    let (mut off, mut ts, mut mode) = (0usize, [libc::timespec { tv_sec: 0, tv_nsec: libc::UTIME_OMIT }; 2], None);
    for b in 0..31 {
        if common & (1 << b) == 0 { continue; }
        let sz = ((CMN[b] + 3) & !3) as usize;
        let Some(p) = data.get(off..off + sz) else { return Err(crate::darwin::EINVAL) };
        off += sz;
        let time = || libc::timespec { tv_sec: i64::from_le_bytes(p[..8].try_into().unwrap()) as _, tv_nsec: (i64::from_le_bytes(p[8..16].try_into().unwrap()).rem_euclid(1_000_000_000)) as _ };
        match 1u32 << b {
            0x400 => ts[1] = time(),   // ATTR_CMN_MODTIME
            0x1000 => ts[0] = time(),  // ATTR_CMN_ACCTIME
            0x20000 => mode = Some(u32::from_le_bytes(p[..4].try_into().unwrap()) & 0o7777), // ATTR_CMN_ACCESSMASK
            _ => {}
        }
    }
    let c = std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(host.as_os_str())).map_err(|_| crate::darwin::EINVAL)?;
    let nofollow = if follow { 0 } else { libc::AT_SYMLINK_NOFOLLOW };
    if ts.iter().any(|t| t.tv_nsec != libc::UTIME_OMIT) && unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), ts.as_ptr(), nofollow) } < 0 {
        return Err(crate::darwin::errno(std::io::Error::last_os_error().raw_os_error().unwrap_or(0)));
    }
    if let Some(m) = mode {
        if unsafe { libc::fchmodat(libc::AT_FDCWD, c.as_ptr(), m, 0) } < 0 { return Err(crate::darwin::errno(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))); }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn set_mod_time_and_mode() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let f = std::env::temp_dir().join(format!("androk-setattr-test-{}", std::process::id()));
        std::fs::write(&f, b"x").unwrap();
        // common MODTIME (16 bytes) | ACCESSMASK (4)
        let al = [5u32, 0x400 | 0x20000, 0, 0, 0, 0];
        let mut buf = Vec::new();
        buf.extend(1_000_000i64.to_le_bytes());
        buf.extend(5i64.to_le_bytes());
        buf.extend(0o640u32.to_le_bytes());
        super::setattrlist(&f, al.as_ptr() as u64, buf.as_ptr() as u64, buf.len() as u64, true).unwrap();
        let md = std::fs::metadata(&f).unwrap();
        assert_eq!((md.mtime(), md.mtime_nsec(), md.permissions().mode() & 0o7777), (1_000_000, 5, 0o640));
    }

    #[test]
    fn a_file_is_found_by_its_number() {
        use std::os::unix::fs::MetadataExt;
        let root = std::env::temp_dir().join(format!("androk-find-test-{}", std::process::id()));
        let docs = root.join("private/var/mobile/Containers/Docs");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(docs.join("a"), b"x").unwrap();
        let fs = crate::path::Fs::new(root.clone());
        let ino = std::fs::metadata(docs.join("a")).unwrap().ino();
        assert_eq!(super::find(&fs, ino).unwrap(), b"/private/var/mobile/Containers/Docs/a");
        std::fs::rename(docs.join("a"), docs.join("b")).unwrap(); // the path it was seen at is old now
        assert_eq!(super::find(&fs, ino).unwrap(), b"/private/var/mobile/Containers/Docs/b");
        assert_eq!(super::find(&fs, u64::MAX), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_document_has_an_id_once_it_got_one() {
        use std::os::unix::fs::MetadataExt;
        let root = std::env::temp_dir().join(format!("androk-documents-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join("private/var/db")).unwrap();
        let ino = std::fs::metadata(&root).unwrap().ino();
        // FLAGS | DOCUMENT_ID, as GenerationalStorage asks
        let ask = || {
            let (al, mut buf) = ([5u32, 0x14_0000, 0, 0, 0, 0], [0u32; 3]);
            super::getattrlist(&root, &root, b"/", al.as_ptr() as u64, buf.as_mut_ptr() as u64, 12, 0x20, true).unwrap();
            buf
        };
        assert_eq!(ask(), [12, 0, 0]);
        for _ in 0..2 { super::make_document(&root, ino).unwrap(); }
        assert_eq!(ask(), [12, crate::darwin::UF_TRACKED, ino as u32]);
        assert_eq!(std::fs::read(root.join(super::DOCUMENTS)).unwrap().len(), 4);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_volume_is_a_local_one() {
        // volume INFO | MOUNTFLAGS, what statfs_ext reads f_flags from
        let al = [5u32, 0, 0x8000_0000 | 0x4000, 0, 0, 0];
        let mut buf = [0u8; 16];
        super::getattrlist("/".as_ref(), &std::env::temp_dir(), b"/tmp", al.as_ptr() as u64, buf.as_mut_ptr() as u64, 16, 0, true).unwrap();
        assert_eq!(u32::from_le_bytes(buf[4..8].try_into().unwrap()) & 0x1001, 0x1000); // MNT_LOCAL, not MNT_RDONLY
    }

    #[test]
    fn name_type_and_size() {
        let dir = std::env::temp_dir().join(format!("androk-attr-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("file.txt");
        std::fs::write(&f, b"hello").unwrap();
        // common NAME | OBJTYPE, file TOTALSIZE
        let al = [5u32, 0x1 | 0x8, 0, 0, 0x2, 0];
        let mut buf = [0u8; 64];
        super::getattrlist("/".as_ref(), &f, b"/x/file.txt", al.as_ptr() as u64, buf.as_mut_ptr() as u64, 64, 0, true).unwrap();
        let w = |i: usize| u32::from_le_bytes(buf[i..i + 4].try_into().unwrap());
        assert_eq!(w(0), 4 + 8 + 4 + 8 + 12); // length, then "file.txt\0" padded
        let (off, len) = (w(4) as usize, w(8));
        assert_eq!((&buf[4 + off..4 + off + 8], len), (&b"file.txt"[..], 9));
        assert_eq!(w(12), 1); // VREG
        assert_eq!(u64::from_le_bytes(buf[16..24].try_into().unwrap()), 5);
    }
}
