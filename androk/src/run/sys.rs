//! The guest's system calls: x16 holds the number (BSD above 0, Mach traps below, 0x80000000 the
//! platform call), x0.. the arguments; the answer goes to x0/x1 with the carry flag set on error.
//! Behaviour follows iDroid's ikernel (bsd.cpp, mach.cpp; GPL-3.0); what is missing is logged.

use super::{commpage, host_err, log, vm, TRACE};
use crate::darwin::{self, EBADF, EFAULT, EINVAL, ENOENT, ENOSYS, ENOTSUP, ENOTTY};
use crate::fsevents;
use crate::jetsam;
use crate::path::Fs;
use std::ffi::CStr;
use std::os::unix::ffi::OsStrExt;

const CARRY: u64 = 1 << 29;
static mut FS: Option<Fs> = None;
static mut EXE: String = String::new();

pub fn init(fs: Fs, exe: String) { unsafe { FS = Some(fs); EXE = exe; } }
#[allow(static_mut_refs)]
fn fs() -> &'static Fs { unsafe { FS.as_ref().unwrap() } }
/// launchd refuses to run unless it is pid 1 (with no parent), so androk gives it that pid.
#[allow(static_mut_refs)]
/// csops(pid, ops, addr, size): status of a valid platform binary; identity, team and
/// entitlements from the executable's signature. Adapted from iDroid's codesign.cpp (GPL-3.0).
fn csops(a: [u64; 8]) -> R {
    let pid = a[0] as i32;
    let hp = if pid == 0 || pid == self::pid() as i32 { unsafe { libc::getpid() } } else if pid == 1 { crate::ipc::init_pid() } else { pid };
    let exe = if hp == unsafe { libc::getpid() } { Some(unsafe { EXE.clone() }) } else { crate::ipc::exe_of(hp) };
    if exe.is_none() && !matches!(a[1], 0 | 17) { return Err(3); }
    let sig = || crate::codesign::of(&fs().host(exe.as_deref().unwrap_or("").as_bytes(), true).unwrap_or_default());
    let (addr, size) = (a[2], a[3]);
    // A blob as XNU copies it: whole, or its 8-byte header with the length when it does not fit.
    let token = |b: &[u8]| -> R {
        if size < 8 { return Err(34); }
        if b.is_empty() { bytes(addr, 8).fill(0); return ok(0); }
        if (size as usize) < b.len() { bytes(addr, 8).fill(0); bytes(addr + 4, 4).copy_from_slice(&(b.len() as u32).to_be_bytes()); return Err(34); }
        bytes(addr, b.len() as u64).copy_from_slice(b);
        ok(0)
    };
    match a[1] {
        // STATUS: valid, hardened, platform binary with validated entitlements
        0 => { put(addr, 0x1u32 | 0x100 | 0x200 | 0x800 | 0x1000 | 0x2000 | 0x4000 | 0x200_0000 | 0x400_0000 | 0x2000_0000)?; ok(0) }
        // shortcut: CDHASH is zeros, compute it when something compares hashes
        5 => { if size < 20 { return Err(34); } bytes(addr, 20).fill(0); ok(0) }
        6 => { put(addr, 0u64)?; ok(0) } // PIDOFFSET: thin binaries
        10 => { let s = sig(); if s.blob.is_empty() { return Err(2); } token(&s.blob) }
        7 => token(&sig().ents),
        16 => token(&sig().der),
        11 | 14 => {
            let s = sig();
            let id = if a[1] == 11 { &s.ident } else { &s.team };
            if id.is_empty() { return Err(2); }
            if size < 8 { return Err(34); }
            let len = id.len() as u32 + 9;
            bytes(addr, 8).fill(0);
            bytes(addr + 4, 4).copy_from_slice(&len.to_be_bytes());
            if size < len as u64 { return Err(34); }
            bytes(addr + 8, id.len() as u64).copy_from_slice(&id);
            bytes(addr + 8 + id.len() as u64, 1)[0] = 0;
            ok(0)
        }
        17 => { put(addr, 1u32)?; ok(0) } // VALIDATION_CATEGORY: platform
        1 | 2 | 3 | 8 | 9 | 12 | 13 | 15 => ok(0),
        op => { log(&format!("androk: csops op {op} missing")); Err(22) }
    }
}

/// The Sandbox policy's calls with an answer. Nothing is ever denied; kept are whether this process is in a
/// sandbox, which some programs insist on, and the data containers. After iDroid's bsd.cpp.
#[allow(static_mut_refs)]
fn sandbox(call: u64, args: u64) -> R {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    static ENTERED: AtomicBool = AtomicBool::new(false);
    const CONTAINER: &str = "com.apple.sandbox.container;";
    if args == 0 { return Err(EFAULT); }
    let a = |i: u64| unsafe { *((args + i * 8) as *const u64) };
    match call {
        // sandbox_check(result*, pid, operation): with no operation it asks whether the process is in a sandbox.
        // shortcut: true only for a process asking about itself, lsd would refuse its database to the others
        2 if a(2) == 0 && a(1) as u32 == pid() => {
            let sig = || crate::codesign::of(&fs().host(unsafe { EXE.as_bytes() }, true).unwrap_or_default());
            put(a(0), (ENTERED.load(Relaxed) || sig().sandboxed()) as u64)?;
        }
        2 => {}
        // sandbox_container_path_for_pid(pid, version, buffer, size)
        4 => {
            let c = ipc::container_of(host_pid(a(0) as i32)).ok_or(ENOTSUP)?;
            if a(3) as usize <= c.len() { return Err(12); } // ENOMEM
            bytes(a(2), c.len() as u64).copy_from_slice(c.as_bytes());
            put(a(2) + c.len() as u64, 0u8)?;
        }
        // sandbox_extension_issue(class, type, subject, flags, out[0x800], pid, version): the token names both.
        5 => {
            let text = |p: u64| if p == 0 { Ok("".into()) } else { cstr(p).map(String::from_utf8_lossy) };
            let token = format!("{};{}\0", text(a(0))?, text(a(2))?);
            if token.len() > 0x800 { return Err(63); } // ENAMETOOLONG
            if a(4) == 0 { return Err(EFAULT); }
            bytes(a(4), token.len() as u64).copy_from_slice(token.as_bytes());
        }
        // sandbox_extension_consume(token, length, handle*): a container's makes it this process's, if it has none.
        6 => if let Some(c) = cstr(a(0))?.strip_prefix(CONTAINER.as_bytes()) {
            if ipc::container_of(unsafe { libc::getpid() }).is_none() { ipc::set_container(ipc::task(), c); }
        },
        // sandbox_set_container_path_for_audit_token(pid, version, path)
        0x42 => ipc::set_container(ipc::task_of(host_pid(a(0) as i32)).ok_or(3)?, cstr(a(2))?),
        _ => ENTERED.store(true, Relaxed), // sandbox_init and its kin
    }
    ok(0)
}

fn init_proc() -> bool { unsafe { EXE == "/sbin/launchd" } }
pub fn pid() -> u32 { if init_proc() { 1 } else { std::process::id() } }
fn ppid() -> u32 {
    if init_proc() { return 0; }
    let p = unsafe { libc::getppid() };
    if p == ipc::init_pid() { 1 } else { p as u32 }
}
/// A guest pid as the host knows it (1 is launchd).
fn host_pid(p: i32) -> i32 { if p == 1 && ipc::init_pid() > 0 { ipc::init_pid() } else { p } }

type R = Result<(u64, u64), i32>;
fn ok(v: u64) -> R { Ok((v, 0)) }
fn host(r: i64) -> R { if r < 0 { Err(host_err()) } else { ok(r as u64) } }

/// A path call as root: iOS daemons run as root and ignore permission bits, androk runs as the
/// app's user. On EACCES every folder above gets the owner's rwx, and the file its rw, then one retry.
fn as_root(paths: &[&std::ffi::CStr], f: impl Fn() -> i64) -> R {
    let r = f();
    if r >= 0 || host_err() != 13 { return host(r); }
    for p in paths { unlock(std::path::Path::new(std::ffi::OsStr::from_bytes(p.to_bytes()))); }
    let r = f();
    if r < 0 { let e = host_err(); log(&format!("androk: error {e} on {paths:?}")); return Err(e); }
    ok(r as u64)
}
/// A link was made: folders that a process knows may lead elsewhere now (path.rs).
fn linked(r: R) -> R { if r.is_ok() { crate::path::folder_moved(); } r }
/// The same after a rename, unless it was a plain file's. Both ends: a swap leaves one at each.
fn moved(from: &std::ffi::CStr, to: &std::ffi::CStr, r: R) -> R {
    let file = |p: &std::ffi::CStr| std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(p.to_bytes())).map_or(true, |m| m.is_file());
    if r.is_ok() && !(file(from) && file(to)) { linked(r) } else { r }
}
/// A new file `to` with the content of `from`.
fn copy(from: &std::ffi::CStr, to: &std::ffi::CStr) -> R {
    let (from, to) = (std::path::Path::new(std::ffi::OsStr::from_bytes(from.to_bytes())), std::path::Path::new(std::ffi::OsStr::from_bytes(to.to_bytes())));
    if to.symlink_metadata().is_ok() { return Err(17); } // EEXIST
    std::fs::copy(from, to).map_err(|e| darwin::errno(e.raw_os_error().unwrap_or(5)))?;
    ok(0)
}
fn unlock(p: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    // From the top: a folder without x hides the ones below it.
    let mut all: Vec<_> = p.ancestors().collect();
    all.reverse();
    for q in all {
        let Ok(m) = std::fs::symlink_metadata(q) else { continue };
        let want = if m.is_dir() { 0o700 } else if m.is_file() { 0o600 } else { continue };
        let mode = m.permissions().mode() & 0o7777;
        if mode & want != want { let _ = std::fs::set_permissions(q, std::fs::Permissions::from_mode(mode | want)); }
    }
}

fn cstr<'a>(a: u64) -> Result<&'a [u8], i32> {
    if a == 0 { return Err(EFAULT); }
    Ok(unsafe { CStr::from_ptr(a as *const libc::c_char) }.to_bytes())
}
fn bytes<'a>(a: u64, n: u64) -> &'a mut [u8] { unsafe { std::slice::from_raw_parts_mut(a as *mut u8, n as usize) } }
fn put<T: Copy>(a: u64, v: T) -> Result<(), i32> {
    if a == 0 { return Err(EFAULT); }
    unsafe { (a as *mut T).write_unaligned(v) };
    Ok(())
}
fn path(a: u64, follow: bool) -> Result<std::ffi::CString, i32> {
    let g = cstr(a)?;
    // Our video encoder ends no session it refused, and Andarium tries sizes until one is refused: it sees none.
    if unsafe { super::ANDARIUM } && g.windows(19).any(|w| w == b"/VideoEncoders/Slim") { return Err(darwin::ENOENT); }
    let p = fs().host(g, follow)?;
    std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| EINVAL)
}
use crate::ipc;

/// A path relative to a directory descriptor (AT_FDCWD is -2 on XNU), as a host path.
fn at(dirfd: u64, a: u64, follow: bool) -> Result<std::ffi::CString, i32> {
    let g = cstr(a)?;
    if dirfd as i32 == -2 || g.first() == Some(&b'/') { return path(a, follow); }
    let dir = std::fs::read_link(format!("/proc/self/fd/{}", dirfd as i32)).map_err(|_| EBADF)?;
    let mut full = fs().guest(&dir);
    full.push(b'/');
    full.extend_from_slice(g);
    let p = fs().host(&full, follow)?;
    std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| EINVAL)
}

/// Extended attributes live beside the tree (prep writes them, as an Android file system keeps
/// only small ones): `<root>/.androk-xattr/<path under root>/<name, '/' as %2F>`.
fn xattrs_of(p: &std::path::Path) -> Option<std::path::PathBuf> {
    p.ancestors().skip(1).find_map(|up| {
        let d = up.join(".androk-xattr");
        d.is_dir().then(|| d.join(p.strip_prefix(up).unwrap()))
    })
}
/// Where a file's xattrs go: beside an existing tree, or a new one at the root.
fn xattr_dir(p: &std::path::Path) -> Option<std::path::PathBuf> {
    xattrs_of(p).or_else(|| { let root = &fs().root; p.strip_prefix(root).ok().map(|r| root.join(".androk-xattr").join(r)) })
}
fn fd_path(fd: i32) -> Result<std::path::PathBuf, i32> { std::fs::read_link(format!("/proc/self/fd/{fd}")).map_err(|_| EBADF) }

/// Gives a file (a path, or an open one) another mode, made from the one it has.
fn remode(p: Result<&CStr, i32>, to: impl FnOnce(u32) -> u32) -> R {
    let mut s: libc::stat = unsafe { std::mem::zeroed() };
    host(unsafe { match p { Ok(p) => libc::stat(p.as_ptr(), &mut s), Err(fd) => libc::fstat(fd, &mut s) } } as i64)?;
    let mode = to(s.st_mode) & 0o7777;
    host(unsafe { match p { Ok(p) => libc::chmod(p.as_ptr(), mode), Err(fd) => libc::fchmod(fd, mode) } } as i64)
}
/// chmod: a data vault stays one (darwin::VAULT).
fn chmod(p: Result<&CStr, i32>, mode: u64) -> R {
    remode(p, |was| if darwin::mode_flags(was).1 != 0 { mode as u32 | darwin::VAULT } else { mode as u32 })
}
fn chflags(p: Result<&CStr, i32>, flags: u64) -> R {
    if flags as u32 & darwin::UF_TRACKED != 0 {
        let at = match p { Ok(p) => std::path::PathBuf::from(std::ffi::OsStr::from_bytes(p.to_bytes())), Err(fd) => format!("/proc/self/fd/{fd}").into() };
        let m = std::fs::metadata(at).map_err(|e| darwin::errno(e.raw_os_error().unwrap_or(2)))?;
        crate::attrlist::make_document(&fs().root, std::os::unix::fs::MetadataExt::ino(&m)).map_err(|_| 5)?; // EIO
    }
    remode(p, |was| if was & libc::S_IFMT != libc::S_IFDIR { was } else if flags as u32 & darwin::UF_DATAVAULT != 0 { was | darwin::VAULT } else { was & !darwin::VAULT })
}

/// getxattr: the value from `position`, or its size when `value` is null.
fn getxattr(p: &std::path::Path, name: u64, value: u64, size: u64, position: u64) -> R {
    let name = String::from_utf8_lossy(cstr(name)?).replace('/', "%2F");
    let v = xattrs_of(p).and_then(|d| std::fs::read(d.join(name)).ok()).ok_or(93)?; // ENOATTR
    let v = v.get(position as usize..).unwrap_or(&[]);
    if value == 0 { return ok(v.len() as u64); }
    if (size as usize) < v.len() { return Err(34); } // ERANGE
    bytes(value, v.len() as u64).copy_from_slice(v);
    ok(v.len() as u64)
}

/// listxattr: the names, each ending in NUL, or their size when `buf` is null.
fn listxattr(p: &std::path::Path, buf: u64, size: u64) -> R {
    let mut out = Vec::new();
    if let Some(Ok(rd)) = xattrs_of(p).map(std::fs::read_dir) {
        for e in rd.flatten() {
            if !e.path().is_file() { continue; }
            out.extend_from_slice(e.file_name().to_string_lossy().replace("%2F", "/").as_bytes());
            out.push(0);
        }
    }
    if buf == 0 { return ok(out.len() as u64); }
    if (size as usize) < out.len() { return Err(34); }
    bytes(buf, out.len() as u64).copy_from_slice(&out);
    ok(out.len() as u64)
}

/// getdirentries64(fd, buf, size, basep): Linux getdents64 entries rewritten as XNU's direntry
/// (ino, seekoff, reclen, namlen, type, name, 8-byte aligned).
fn getdirentries(fd: i32, buf: u64, size: u64, basep: u64) -> R {
    let start = unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) };
    let mut tmp = vec![0u8; size as usize];
    let n = unsafe { libc::syscall(libc::SYS_getdents64, fd, tmp.as_mut_ptr(), tmp.len()) };
    if n < 0 { return Err(host_err()); }
    let out = bytes(buf, size);
    let (mut i, mut o, mut last) = (0usize, 0usize, start);
    while i < n as usize {
        let ino = u64::from_le_bytes(tmp[i..i + 8].try_into().unwrap());
        let off = u64::from_le_bytes(tmp[i + 8..i + 16].try_into().unwrap());
        let reclen = u16::from_le_bytes(tmp[i + 16..i + 18].try_into().unwrap()) as usize;
        let kind = tmp[i + 18];
        let name = &tmp[i + 19..i + reclen];
        let name = &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())];
        let len = (21 + name.len() + 1 + 7) & !7;
        if o + len > out.len() {
            // No room: the next read starts at this entry (after the last one given).
            if o == 0 { return Err(EINVAL); }
            unsafe { libc::lseek(fd, last, libc::SEEK_SET) };
            break;
        }
        out[o..o + len].fill(0);
        out[o..o + 8].copy_from_slice(&ino.to_le_bytes());
        out[o + 8..o + 16].copy_from_slice(&off.to_le_bytes());
        out[o + 16..o + 18].copy_from_slice(&(len as u16).to_le_bytes());
        out[o + 18..o + 20].copy_from_slice(&(name.len() as u16).to_le_bytes());
        out[o + 20] = kind; // DT_* values match
        out[o + 21..o + 21 + name.len()].copy_from_slice(name);
        o += len;
        i += reclen;
        last = off as i64;
    }
    if basep != 0 { put(basep, start as i64)?; }
    ok(o as u64)
}

/// XNU's struct statfs (64-bit inodes, 2168 bytes): sizes from Linux, the names of an iPhone's APFS root.
fn statfs_out(st: &libc::statfs, out: u64) -> R {
    let mut b = vec![0u8; 2168];
    let w4 = |b: &mut [u8], at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    let w8 = |b: &mut [u8], at: usize, v: u64| b[at..at + 8].copy_from_slice(&v.to_le_bytes());
    w4(&mut b, 0, st.f_bsize as u32);
    w4(&mut b, 4, 1 << 20);
    for (at, v) in [(8, st.f_blocks), (16, st.f_bfree), (24, st.f_bavail), (32, st.f_files), (40, st.f_ffree)] { w8(&mut b, at, v as u64); }
    w4(&mut b, 48, 0x0100_0001); w4(&mut b, 52, 0x1a); // f_fsid: getattrlist's ATTR_CMN_FSID (attrlist.rs)
    w4(&mut b, 60, 0x1a); // f_type: apfs
    w4(&mut b, 64, crate::attrlist::MNT);
    b[72..76].copy_from_slice(b"apfs");
    b[88] = b'/';
    b[1112..1126].copy_from_slice(b"/dev/disk0s1s1");
    bytes(out, b.len() as u64).copy_from_slice(&b);
    ok(0)
}

/// A socket address from XNU (len, family as bytes) to Linux (family as u16); unix paths go under the root.
fn sockaddr(a: u64, len: u64) -> Result<Vec<u8>, i32> {
    let d = bytes(a, len.max(2)).to_vec();
    let fam = if d[1] == 30 { 10 } else { d[1] as u16 }; // AF_INET6
    if fam == 1 {
        let end = d[2..].iter().position(|&c| c == 0).map_or(d.len(), |p| p + 2);
        let p = fs().host(&d[2..end], true)?;
        let mut v = fam.to_le_bytes().to_vec();
        v.extend_from_slice(p.as_os_str().as_bytes());
        v.push(0);
        return Ok(v);
    }
    let mut v = fam.to_le_bytes().to_vec();
    v.extend_from_slice(&d[2..]);
    Ok(v)
}
/// A Linux socket address back to XNU's (length and family as bytes); unix paths lose the root.
fn sockaddr_out(s: &[u8], out: u64, lenp: u64) -> Result<(), i32> {
    if out == 0 || lenp == 0 { return Ok(()); }
    let mut s = s.to_vec();
    crate::net::to_guest(&mut s);
    let fam = u16::from_le_bytes([s[0], s[1]]);
    let mut v = vec![0u8, if fam == 10 { 30 } else { fam as u8 }]; // AF_INET6
    if fam == 1 {
        let p = &s[2..s[2..].iter().position(|&c| c == 0).map_or(s.len(), |p| p + 2)];
        let root = fs().root.as_os_str().as_bytes();
        v.extend_from_slice(p.strip_prefix(root).unwrap_or(p));
        v.push(0);
    } else {
        v.extend_from_slice(&s[2..]);
    }
    v[0] = v.len().min(255) as u8;
    let cap = unsafe { *(lenp as *const u32) } as usize;
    let n = v.len().min(cap);
    bytes(out, n as u64).copy_from_slice(&v[..n]);
    put(lenp, v.len() as u32)
}

/// XNU's MSG_* flags as Linux numbers them; writes never raise SIGPIPE (XNU sockets set SO_NOSIGPIPE often).
fn msg_flags(f: u64) -> i32 {
    let mut r = (f & 0xf) as i32; // OOB, PEEK, DONTROUTE, EOR
    if f & 0x40 != 0 { r |= libc::MSG_WAITALL; }
    if f & 0x80 != 0 { r |= libc::MSG_DONTWAIT; }
    r | libc::MSG_NOSIGNAL
}

/// An address to send or connect to.
fn destination(fd: i32, a: u64, len: u64) -> Result<Vec<u8>, i32> {
    let mut s = sockaddr(a, len)?;
    crate::net::to_host(fd, &mut s);
    Ok(s)
}

#[allow(static_mut_refs)]
fn connect(fd: i32, a: u64, len: u64) -> R {
    if crate::net::is_system(fd) { return ok(0); } // to a kernel control
    let s = destination(fd, a, len)?;
    if crate::net::refused(fd, &s, unsafe { &EXE }) { return Err(51); } // ENETUNREACH
    let r = host(unsafe { libc::connect(fd, s.as_ptr() as _, s.len() as u32) } as i64);
    // From now on its knotes have something to tell.
    if crate::net::idle(fd) { crate::net::started(fd); super::kevent::wake(); }
    r
}

/// sendmsg/recvmsg: XNU's msghdr as Linux's.
fn msg(fd: i32, m: u64, flags: u64, send: bool) -> R {
    let w = |o: u64| unsafe { *((m + o) as *const u64) };
    let (name, namelen, iov, iovlen) = (w(0), w(8) as u32, w(16), w(24) as u32 as i32);
    let (control, room) = (w(32), if w(32) == 0 { 0 } else { w(40) as u32 as usize });
    let mut sa = if send && name != 0 { destination(fd, name, namelen as u64)? } else { vec![0u8; 128] };
    let mut h: libc::msghdr = unsafe { std::mem::zeroed() };
    let mut own = if room == 0 { vec![] } else if send { crate::net::control_to_host(fd, bytes(control, room as u64))? } else { vec![0u8; room + 256] };
    if !own.is_empty() { h.msg_control = own.as_mut_ptr() as _; h.msg_controllen = own.len() as _; }
    if name != 0 { h.msg_name = sa.as_mut_ptr() as _; h.msg_namelen = sa.len() as u32; }
    h.msg_iov = iov as _; // struct iovec is the same on both
    h.msg_iovlen = iovlen.max(0) as _;
    let r = unsafe { if send { libc::sendmsg(fd, &h, msg_flags(flags)) } else { libc::recvmsg(fd, &mut h, msg_flags(flags)) } };
    if r < 0 { return Err(host_err()); }
    crate::net::datagram(fd, r as u64, send);
    if !send {
        if name != 0 && h.msg_namelen >= 2 { sockaddr_out(&sa[..h.msg_namelen as usize], name, m + 8)?; } else { put(m + 8, 0u32)?; }
        let (got, cut) = crate::net::control_to_guest(fd, &h, room);
        if !got.is_empty() { bytes(control, got.len() as u64).copy_from_slice(&got); }
        let f = h.msg_flags;
        let flags = f & 1 | (f & libc::MSG_EOR != 0) as i32 * 8 | (f & libc::MSG_TRUNC != 0) as i32 * 0x10 | cut as i32 * 0x20;
        put(m + 40, [got.len() as u32, flags as u32])?;
    }
    ok(r as u64)
}

fn new_port() -> u64 { ipc::new_port() as u64 }

#[derive(Clone, Copy)]
pub enum WaitDetails {
    Workloop { kq: i64, ident: u64 },
    Ulock { op: u64, addr: u64, expected: u64, timeout_ns: u64 },
    Mach { port: u64, options: u64 },
}

impl std::fmt::Display for WaitDetails {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::Workloop { kq, ident } => write!(f, "workloop {kq:#x} waiter {ident:#x}"),
            Self::Ulock { op, addr, expected, timeout_ns } => {
                write!(f, "ulock op {op:#x} addr {addr:#x} expected {expected:#x} timeout_ns {timeout_ns}")
            }
            Self::Mach { port, options } => write!(f, "Mach receive name {port:#x} options {options:#x}"),
        }
    }
}

thread_local! {
    /// The guest's pc, lr, frame pointer and x16 at its last system call (for the dump).
    pub static LAST: std::cell::Cell<(u64, u64, u64, u64)> = const { std::cell::Cell::new((0, 0, 0, 0)) };
    pub static WAIT: std::cell::Cell<Option<WaitDetails>> = const { std::cell::Cell::new(None) };
    static BUSY: std::cell::RefCell<Busy> = const { std::cell::RefCell::new(Busy { n: 0, since: 0.0, told: 0, calls: [0; 768], messages: [(0, 0); 32] }) };
}

/// The calls of a thread since `since`: Mach's from 640, and by the id of the message the most frequent ones.
struct Busy { n: u32, since: f64, told: u8, calls: [u32; 768], messages: [(u32, u32); 32] }

/// A thread that does little but call: what it calls goes into the log, the first times.
fn count(x: &[u64; 31]) {
    const MANY: u32 = 1 << 16;
    let line = BUSY.with(|b| {
        let mut b = b.borrow_mut();
        if b.told == 3 { return None; }
        let call = x[16] as i64;
        b.calls[jetsam::kind(call, x[0], None).0] += 1;
        if call == -47 && x[1] & 1 != 0 {
            let id = (x[4] >> 32) as u32;
            let m = &mut b.messages[id as usize % 32];
            // One that comes more often takes the place of one that shares it.
            if m.0 == id { m.1 += 1 } else if m.1 == 0 { *m = (id, 1) } else { m.1 -= 1 }
        }
        b.n += 1;
        if b.n % MANY != 0 { return None; }
        let now = crate::ipc::monotonic().as_secs_f64();
        let took = now - std::mem::replace(&mut b.since, now);
        let mut all: Vec<(u32, String)> = b.calls.iter().enumerate().map(|(i, &c)| (c, if i < 640 { crate::names::bsd(i as u64).into() } else { crate::names::mach(i as u64 - 640).to_string() })).collect();
        all.extend(b.messages.iter().map(|m| (m.1, format!("message {} ({})", m.0, crate::names::mig(m.0)))));
        all.sort_by(|a, b| b.0.cmp(&a.0));
        (b.calls, b.messages) = ([0; 768], [(0, 0); 32]);
        if took > 10.0 { return None; }
        b.told += 1;
        let most: Vec<String> = all.iter().take(8).filter(|c| c.0 > 0).map(|c| format!("{} {}", c.1, c.0)).collect();
        Some(format!("androk: thread {} made {MANY} calls in {took:.1} s: {}", unsafe { libc::gettid() }, most.join(", ")))
    });
    if let Some(l) = line { log(&(l + &super::frames(x[29]))); }
}

thread_local! {
    /// Which call of a thread is measured (jetsam::costs): from its id on, so that short lives count as much.
    static MEASURE: std::cell::Cell<u32> = std::cell::Cell::new(unsafe { libc::gettid() } as u32);
}
const LATE: usize = 40;
thread_local! {
    /// A thread's last calls: x16, x0 to x4, and the answer.
    static LATEST: std::cell::RefCell<(usize, [([u64; 6], u64); LATE])> = const { std::cell::RefCell::new((0, [([0; 6], 0); LATE])) };
}
/// Those, the oldest first, for a crash: one may have written more than the program had room for.
pub fn latest() -> String {
    let Some((n, calls)) = LATEST.with(|l| l.try_borrow().ok().map(|l| *l)) else { return String::new() };
    let mut s = String::from("\ncalls before:");
    for (x, r) in (n.saturating_sub(LATE)..n).map(|i| calls[i % LATE]) {
        let (num, a) = (x[0] as i64, &x[1..]);
        let name = if num < 0 { crate::names::mach(num.unsigned_abs()) } else { crate::names::bsd(if num == 0 { a[0] } else { num as u64 }) };
        s += &format!("\n  {name}({}{}) = {r:#x}", a.iter().map(|v| format!("{v:#x}")).collect::<Vec<_>>().join(", "), if num == -47 { format!(", id {}", a[4] >> 32) } else { super::text(a[0], 96) });
    }
    s
}
fn cpu_ns() -> u64 {
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

pub fn call(m: &mut super::fast::Regs) {
    super::thread::enter_call(m);
    let hook = if unsafe { super::HOOKS } { super::fast::hooked(m, super::cache::kernel_text) } else { None };
    let pc = m.pc;
    let measured = MEASURE.with(|n| { n.set(n.get().wrapping_add(1)); n.get() % jetsam::EVERY == 0 }).then(|| {
        let x = &m.regs;
        let message = (x[16] as i64 == -47 && x[1] & 1 != 0).then_some((x[4] >> 32) as u32);
        (jetsam::kind(x[16] as i64, x[0], message), cpu_ns())
    });
    let given = [m.regs[16], m.regs[0], m.regs[1], m.regs[2], m.regs[3], m.regs[4]];
    dispatch(m);
    LATEST.with(|l| { let Ok(mut l) = l.try_borrow_mut() else { return }; let n = l.0; l.1[n % LATE] = (given, m.regs[0]); l.0 = n + 1; });
    if let Some((kind, was)) = measured {
        // Reading this clock is a call itself, dearer than many of the measured ones.
        let now = cpu_ns();
        jetsam::cost(kind, (now - was).saturating_sub(cpu_ns() - now));
    }
    if let Some(was) = hook.filter(|_| m.pc == pc) { super::fast::past_hook(m, was); }
    super::thread::leave_call(m);
}

fn dispatch(m: &mut super::fast::Regs) {
    commpage::tick();
    WAIT.with(|c| c.set(None));
    LAST.with(|c| c.set((m.pc, m.regs[30], m.regs[29], m.regs[16])));
    count(&m.regs);
    let x = &mut m.regs;
    let num = x[16];
    if num as u32 as i32 == -3 || num as u32 as i32 == -4 {
        x[0] = commpage::absolute_time(); // mach_absolute_time, mach_continuous_time
        return;
    }
    if num == 0x8000_0000 {
        // Platform call: 2 sets the thread pointer (TPIDRRO_EL0, kept in x18 here), 3 reads it.
        match x[3] { 2 => x[18] = x[0], 3 => x[0] = x[18], n => log(&format!("androk: platform call {n} missing")) }
        return;
    }
    if (num as i64) < 0 {
        let n = (num as i64).unsigned_abs();
        // The trace shows a call that may wait before it does, so a hang names its call.
        if matches!(n, 31 | 32 | 47) && x[1] & 2 != 0 {
            let port = if n == 47 { x[5] >> 32 } else { x[4] };
            WAIT.with(|c| c.set(Some(WaitDetails::Mach { port, options: x[1] })));
            if unsafe { TRACE } {
                let tid = unsafe { libc::gettid() };
                log(&format!("mach {} receive on {port:#x} tid {tid} options {:#x}: may wait", crate::names::mach(n), x[1]));
            }
        }
        let kr = mach(n, [x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7]]);
        if unsafe { TRACE } { log(&format!("mach {}({:#x}, {:#x}, {:#x}) = {kr:#x}", crate::names::mach(n), x[0], x[1], x[2])); }
        x[0] = kr;
        return;
    }
    if num == 184 { return super::signal::back(m); }
    let x = &mut m.regs;
    let (n, a) = if num == 0 { (x[0], [x[1], x[2], x[3], x[4], x[5], x[6], x[7], 0]) } else { (num, [x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7]]) };
    if n == 521 || n == 520 || (n == 328 && x[1] == 6) { log(&format!("androk: abort from pc {:#x} lr {:#x}{}", m.pc, x[30], super::frames(x[29]) + &super::aborted(x[29]) + &latest())); }
    if unsafe { TRACE } && matches!(n, 111 | 410 | 363 | 369 | 374 | 375 | 515 | 544 | 334 | 423) { log(&format!("{}({:#x}, {:#x}, {:#x}): may wait", crate::names::bsd(n), a[0], a[1], a[2])); }
    if unsafe { TRACE } && n == 375 {
        let tid = unsafe { libc::gettid() };
        log(&format!("androk: kevent_id args id={:#x} changes={:#x} nchanges={} events={:#x} nevents={} data_out={:#x} data_avail={:#x} flags={:#x} tid={tid}", a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]));
    }
    let r = bsd(n, a);
    if let Err(e) = r { failed(n, e); }
    if unsafe { TRACE } {
        let res = match r { Ok((v, _)) => format!("{v:#x}"), Err(e) => format!("errno {e}") };
        log(&format!("{}({:#x}, {:#x}, {:#x}, {:#x}) = {res}", crate::names::bsd(n), a[0], a[1], a[2], a[3]));
    }
    // EEXIST from a path call, even untraced: a boot task that dies of it (tzinit's exit 17) is named.
    else if r == Err(17) {
        let s = |p: u64| cstr(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let (x0, x1) = match n { 57 | 9 | 128 => (s(a[0]), s(a[1])), 5 | 136 => (s(a[0]), String::new()), 465 => (s(a[0]), s(a[2])), 463 | 475 => (s(a[1]), String::new()), 444 => (s(a[1]), s(a[3])), _ => (String::new(), String::new()) };
        log(&format!("androk: {} = EEXIST {x0} {x1}", crate::names::bsd(n)));
    }
    match r {
        Ok((v0, v1)) => { x[0] = v0; x[1] = v1; m.pstate &= !CARRY; }
        Err(e) => { x[0] = e as u64; m.pstate |= CARRY; }
    }
}

/// Whether this program is one of an imported app.
#[allow(static_mut_refs)]
pub fn is_app() -> bool {
    static APP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *APP.get_or_init(|| unsafe { EXE.contains("/Containers/Bundle/Application/") || EXE.contains("/containers/Bundle/Application/") })
}

/// What fails in an app, told every 10 s: one that only shows its loading circle says nothing itself (YouTube).
#[allow(static_mut_refs)]
pub fn failed(n: u64, e: i32) {
    type Failures = std::collections::BTreeMap<(u64, i32), u32>;
    static SEEN: std::sync::Mutex<(Option<std::time::Instant>, Failures)> = std::sync::Mutex::new((None, Failures::new()));
    if matches!(e, 4 | 60) || !is_app() { return; }
    let Ok(mut g) = SEEN.try_lock() else { return };
    *g.1.entry((n, e)).or_default() += 1;
    if g.0.get_or_insert_with(std::time::Instant::now).elapsed().as_secs() < 10 { return; }
    let mut v: Vec<_> = std::mem::take(&mut g.1).into_iter().collect();
    g.0 = None;
    drop(g);
    v.sort_by_key(|f| std::cmp::Reverse(f.1));
    // What is asked for and not there, or not yet, or there already, is every program's day.
    let usual: u32 = v.iter().filter(|f| matches!(f.0.1, 2 | 17 | 35)).map(|f| f.1).sum();
    v.retain(|f| !matches!(f.0.1, 2 | 17 | 35));
    log(&format!("androk: connections: {}", crate::net::connections()));
    log(&format!("androk: calls that failed in 10 s: {usual} as usual, {}", v.iter().take(20).map(|((n, e), c)| format!("{} errno {e} {c}x", crate::names::bsd(*n))).collect::<Vec<_>>().join(", ")));
}

/// The armed mk_timers, port name to deadline, and the process whose thread waits for them (a
/// forked child has no such thread and no timers yet).
static TIMERS: std::sync::Mutex<(i32, std::collections::BTreeMap<u32, u64>)> = std::sync::Mutex::new((0, std::collections::BTreeMap::new()));
static TIMER_SET: std::sync::Condvar = std::sync::Condvar::new();

pub fn still() -> Option<impl Sized> { Some((TIMERS.try_lock().ok()?, AIO.try_lock().ok()?, ULOCK_WAITERS.try_lock().ok()?)) }
/// In a fork's child: no timer runs, nothing waits.
pub fn alone() {
    *TIMERS.lock().unwrap() = (0, Default::default());
    AIO.lock().unwrap().clear();
    ULOCK_WAITERS.lock().unwrap().clear();
}

/// Arms a timer, again when it was. One thread serves them all: run loops arm on every pass.
fn timer_arm(name: u32, deadline: u64) {
    let mut t = TIMERS.lock().unwrap();
    let pid = unsafe { libc::getpid() };
    if t.0 != pid { *t = (pid, Default::default()); std::thread::spawn(timer_thread); }
    let sooner = t.1.values().all(|&d| deadline < d);
    t.1.insert(name, deadline);
    if sooner { TIMER_SET.notify_one(); }
}
/// The descriptors in an fd_set (`n`: the highest and one).
fn read_set(n: u64, set: u64) -> impl Iterator<Item = i32> {
    (0..if set == 0 { 0 } else { n.min(1024) }).filter(move |i| unsafe { *((set + i / 8) as *const u8) } >> (i % 8) & 1 != 0).map(|i| i as i32)
}

fn timer_cancel(name: u32) { TIMERS.lock().unwrap().1.remove(&name); }

fn timer_thread() {
    super::thread::helper();
    let mut t = TIMERS.lock().unwrap();
    loop {
        let now = super::commpage::absolute_time();
        let Some((name, at)) = t.1.iter().min_by_key(|(_, &d)| d).map(|(&n, &d)| (n, d)) else { t = TIMER_SET.wait(t).unwrap(); continue };
        if at > now {
            let ns = ((at - now) as u128 * 125 / 3).min(3_600_000_000_000) as u64; // an hour at most, then again
            t = TIMER_SET.wait_timeout(t, std::time::Duration::from_nanos(ns)).unwrap().0;
            continue;
        }
        t.1.remove(&name);
        drop(t);
        ipc::timer_fire(name);
        t = TIMERS.lock().unwrap();
    }
}

/// iokit_user_client_trap(connection, index, p1..p6): only IOSurfaceRoot has traps here.
fn iokit_trap(a: [u64; 8]) -> u64 {
    match crate::ipc::connection(a[0] as u32) {
        Some((node, _)) if crate::iokit::reg()[node].cls == "IOSurfaceRoot" => crate::iosurface::trap(a[1] as u32, &a[2..8]) as u32 as u64,
        _ => crate::iosurface::UNSUPPORTED as u32 as u64,
    }
}

fn mach(n: u64, a: [u64; 8]) -> u64 {
    const OK: u64 = 0;
    match n {
        26 => new_port(), // mach_reply_port
        50 => u64::from(crate::ipc::new_special_reply_port()), // thread_get_special_reply_port
        100 => iokit_trap(a),
        27 => { let p = super::thread::port(); ipc::add_send_refs(p, 1, false); p as u64 } // a ref each time: callers deallocate it
        28 => ipc::TASK as u64,
        29 => ipc::HOST as u64,
        // _kernelrpc_mach_vm_allocate_trap(task, *addr, size, flags), _map_trap(task, *addr, size, mask, flags, protection)
        10 | 15 => {
            let size = vm::round(a[2]);
            let (mask, flags) = if n == 15 { (a[3], a[4]) } else { (0, a[3]) };
            let Some(at) = vm::place(unsafe { *(a[1] as *const u64) }, size, mask.wrapping_add(1), flags as u32) else { return 3 };
            let r = unsafe { libc::mmap(at as _, size as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) };
            if r == libc::MAP_FAILED { return 3; } // KERN_NO_SPACE
            vm::touched(b'a', at, size);
            unsafe { *(a[1] as *mut u64) = at };
            OK
        }
        // purgable_control(task, addr, control, *state): memory is never purged, so every region stays nonvolatile (0)
        11 => { if a[3] != 0 { unsafe { *(a[3] as *mut i32) = 0 } }; OK }
        12 => { vm::release(a[1] & !(vm::PAGE - 1), vm::round(a[2])); OK } // vm_deallocate
        // vm_protect(task, addr, size, set_maximum, protection) takes whole pages: ElleKit names the function it writes to.
        14 => {
            let from = a[1] & !(vm::PAGE - 1);
            if vm::mprotect(from, vm::round(a[1] + a[2] - from), (a[4] & 7) as i32) == 0 { return OK; }
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOMEM) { 1 } else { 2 } // KERN_INVALID_ADDRESS, KERN_PROTECTION_FAILURE
        }
        16 | 24 => { // port allocate(task, right, *name), construct(task, options, context, *name)
            let p = if n == 24 { ipc::new_port_ctx(a[2]) } else if a[1] == 3 { ipc::new_set() } else { ipc::new_port() };
            unsafe { *((if n == 16 { a[2] } else { a[3] }) as *mut u32) = p };
            if n == 24 && a[1] != 0 {
                let [flags, limit] = unsafe { *(a[1] as *const [u32; 2]) };
                if flags & 0x10 != 0 { ipc::add_send_refs(p, 1, true); } // MPO_INSERT_SEND_RIGHT
                if flags & 2 != 0 { ipc::set_limit(p, limit); } // MPO_QLIMIT
            }
            OK
        }
        19 => { // mod_refs(task, name, right, delta): drop or add send rights, destroy receive right
            let delta = a[3] as i32;
            match (a[2], delta) {
                (0, d) if d < 0 => { for _ in 0..(-(d as i64)).min(0x10000) { ipc::release_send(a[1] as u32); } }
                (0, d) if d > 0 => ipc::add_send_refs(a[1] as u32, d as u32, false),
                (1, d) if d < 0 => ipc::destroy_receive(a[1] as u32),
                (2, -1) => ipc::drop_send_once(a[1] as u32),
                (3, d) if d < 0 => ipc::destroy_set(a[1] as u32),
                (4, d) if d < 0 => { for _ in 0..(-(d as i64)).min(0x10000) { ipc::release_send(a[1] as u32); } } // dead name
                _ => {}
            }
            OK
        }
        25 => { // mach_port_destruct(task, name, srdelta, guard): the receive right and -srdelta send rights
            for _ in 0..(-(a[2] as i32 as i64)).clamp(0, 0x10000) { ipc::release_send(a[1] as u32); }
            ipc::destroy_receive(a[1] as u32);
            OK
        }
        41 => { ipc::set_ctx(a[1] as u32, a[2]); OK } // mach_port_guard(task, name, guard, strict)
        42 => { ipc::set_ctx(a[1] as u32, 0); OK }    // mach_port_unguard
        18 => { // deallocate a send right, send-once or iterator
            ipc::drop_send_once(a[1] as u32);
            ipc::release_iterator(a[1] as u32);
            ipc::release_send(a[1] as u32);
            OK
        }
        21 => { if a[1] == a[2] && matches!(a[3], 19 | 20) { ipc::add_send_refs(a[1] as u32, 1, a[3] == 20); } OK } // insert_right(task, name, right, disposition): copy, make send
        // Mach semaphores: signal, signal_all, signal_thread, wait, wait_signal, timedwait, timedwait_signal.
        33 | 35 => ipc::sem_signal(a[0] as u32, false),
        34 => ipc::sem_signal(a[0] as u32, true),
        36 => ipc::sem_wait(a[0] as u32, None),
        37 => { ipc::sem_signal(a[1] as u32, false); ipc::sem_wait(a[0] as u32, None) }
        38 | 39 => {
            let (sec, ns) = if n == 38 { (a[1], a[2]) } else { ipc::sem_signal(a[1] as u32, false); (a[2], a[3]) };
            ipc::sem_wait(a[0] as u32, Some(std::time::Duration::new(sec as u32 as u64, ns as u32)))
        }
        // swtch_pri, swtch (sched_yield), thread_switch(port, option, time): a yield. The options that wait, WAIT (2) and
        // OSLOCK_WAIT (5), stand still for that many ms, DISPATCH_CONTENTION (3) for that many microseconds: whoever
        // holds the lock may be on this very core.
        59 | 60 => { unsafe { libc::sched_yield() }; 0 }
        61 => {
            let ns = a[2] as u32 as u64 * match a[1] as u32 { 2 | 5 => 1_000_000, 3 => 1000, _ => 0 };
            // A signal may end it early: the caller tries its lock again either way.
            unsafe { if ns == 0 { libc::sched_yield(); } else { libc::nanosleep(&libc::timespec { tv_sec: (ns / 1_000_000_000) as _, tv_nsec: (ns % 1_000_000_000) as _ }, std::ptr::null_mut()); } }
            OK
        }
        46 => match ipc::pid_of_task(a[0] as u32) { // pid_for_task(task, *pid)
            Some(p) => { unsafe { *(a[1] as *mut i32) = guest_pid(p) as i32 }; OK }
            None => 5,
        },
        44 | 45 => { // task_name_for_pid, task_for_pid(task, pid, *name): launchd watches its jobs (after iDroid)
            let name = ipc::task_port_of_pid(host_pid(a[1] as i32));
            unsafe { *(a[2] as *mut u32) = name };
            if name != 0 { OK } else { 5 } // KERN_FAILURE
        }
        // mk_timer: a port that gets a message at the armed time.
        91 => new_port(),
        92 | 94 => { timer_cancel(a[0] as u32); if n == 92 { ipc::destroy_receive(a[0] as u32); } OK } // destroy, cancel
        93 | 95 => { // mk_timer_arm(name, deadline), mk_timer_arm_leeway(name, flags, deadline, leeway): leeway ignored
            timer_arm(a[0] as u32, if n == 95 { a[2] } else { a[1] });
            OK
        }
        22 | 23 => ipc::set_member(a[1] as u32, a[2] as u32, n == 22, false), // insert_member, extract_member
        20 => { // move_member(task, member, after): 0 = out of every set
            let r = ipc::set_member(a[1] as u32, a[2] as u32, true, true);
            // launchd is not syscall-traced; without this, a failed move_member is invisible.
            if r != 0 { log(&format!("androk: move_member member {:#x} after {:#x} -> {r}", a[1], a[2])); }
            r
        }
        76 => match ipc::port_type(a[1] as u32) { // mach_port_type(task, name, *type)
            Some(t) => { unsafe { *(a[2] as *mut u32) = t }; OK }
            None => 15, // KERN_INVALID_NAME
        },
        90 => loop { // mach_wait_until(deadline): KERN_ABORTED when a signal ends it
            let left = a[0].saturating_sub(super::commpage::absolute_time());
            if left == 0 { break OK; }
            if super::signal::waiting() { break 14; }
            let ns = (left as u128 * 125 / 3).min(3_600_000_000_000) as i64;
            unsafe { libc::nanosleep(&libc::timespec { tv_sec: ns / 1_000_000_000, tv_nsec: ns % 1_000_000_000 }, std::ptr::null_mut()) };
        },
        89 => { unsafe { *(a[0] as *mut [u32; 2]) = [125, 3] }; OK } // mach_timebase_info: 24 MHz
        88 => 46, // exclaves_ctl: KERN_NOT_SUPPORTED, as on a device without exclaves (the XR's A12)
        40 => { // mach_port_get_attributes(task, name, flavor, info, *count)
            let v = ipc::attributes(a[1] as u32, a[2] as u32, unsafe { *(a[4] as *const u32) }.min(32));
            unsafe { std::ptr::copy_nonoverlapping(v.as_ptr(), a[3] as *mut u32, v.len()); *(a[4] as *mut u32) = v.len() as u32 };
            OK
        }
        77 => { // mach_port_request_notification(task, name, id, sync, notify, poly, *previous)
            if a[6] != 0 { unsafe { *(a[6] as *mut u32) = 0 } };
            ipc::request_notification(a[1] as u32, a[2] as u32, a[3] as u32, a[4] as u32, a[5] as u32)
        }
        43 => { // mach_generate_activity_id(task, count, *id)
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let n = (a[1] as u32).max(1) as u64;
            let id = NEXT.fetch_add(n, std::sync::atomic::Ordering::Relaxed) | (std::process::id() as u64) << 32;
            unsafe { *(a[2] as *mut u64) = id };
            OK
        }
        31 | 32 => ipc::mach_msg(a), // mach_msg_trap, mach_msg_overwrite_trap
        47 => ipc::mach_msg2(a),
        70 => { // host_create_mach_voucher(host, recipes, size, voucher*)
            if a[2] > 5120 { return 4; }
            match ipc::create_voucher(unsafe { std::slice::from_raw_parts(a[1] as *const u8, a[2] as usize) }) {
                Ok(v) => { unsafe { (a[3] as *mut u32).write_unaligned(v) }; 0 }
                Err(e) => e as u64,
            }
        }
        _ => { log(&format!("androk: mach trap {} ({n}) missing", crate::names::mach(n))); 0x5 } // KERN_FAILURE
    }
}


/// Names name2oid can hand out; their oid is [0x7fff, index].
fn st(v: &str) -> Vec<u8> { let mut b = v.as_bytes().to_vec(); b.push(0); b }
fn i32v(v: i32) -> Vec<u8> { v.to_le_bytes().to_vec() }
fn i64v(v: i64) -> Vec<u8> { v.to_le_bytes().to_vec() }
fn ncpu() -> i32 { unsafe { libc::sysconf(libc::_SC_NPROCESSORS_CONF) as i32 } }
fn memsize() -> i64 { unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) as i64 * libc::sysconf(libc::_SC_PAGESIZE) as i64 } }
/// The host's boot time as a Darwin timeval (seconds, microseconds).
fn boottime() -> Vec<u8> { since_boot(0) }
fn since_boot(later: i64) -> Vec<u8> {
    let t = |c| { let mut ts: libc::timespec = unsafe { std::mem::zeroed() }; unsafe { libc::clock_gettime(c, &mut ts) }; ts.tv_sec as i64 * 1_000_000 + ts.tv_nsec as i64 / 1000 };
    let us = t(libc::CLOCK_REALTIME) - t(libc::CLOCK_BOOTTIME) + later;
    [us / 1_000_000, us % 1_000_000].iter().flat_map(|v| v.to_le_bytes()).collect()
}
/// When a process (the host's pid) started, as a timeval. Without it YouTube takes itself for as old as 1970.
fn start_time(host: i32) -> Option<Vec<u8>> {
    let stat = std::fs::read_to_string(format!("/proc/{host}/stat")).ok()?;
    let ticks: i64 = stat.rsplit(')').next()?.split_whitespace().nth(19)?.parse().ok()?;
    Some(since_boot(ticks * 1_000_000 / unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as i64))
}
fn hwcap(bit: u64) -> i32 { (unsafe { libc::getauxval(libc::AT_HWCAP) } & bit != 0) as i32 }
fn hwcap2(bit: u64) -> i32 { (unsafe { libc::getauxval(libc::AT_HWCAP2) } & bit != 0) as i32 }

use crate::identity::phone;
/// Named sysctls; name2oid gives each the oid [0x7fff, index]. Values for an iPhone XR on iOS 18.7.2;
/// the list after iDroid's kernel/bsd_sysctl.cpp (GPL-3.0).
const SYSCTLS: &[(&str, fn() -> Vec<u8>)] = &[
    ("kern.ostype", || st("Darwin")), ("kern.osrelease", || st(phone().darwin)), ("kern.osrevision", || i32v(199506)),
    ("kern.version", || st(phone().kernel)),
    ("kern.osversion", || st(phone().build)), ("kern.osproductversion", || st(phone().ios)), ("kern.osproductversioncompat", || st(phone().ios)),
    // Without a controller bluetoothd exits at chip boot and launchd restarts it for ever; in a VM it
    // stays up, idle (after iDroid's bsd_sysctl.cpp).
    ("kern.hv_vmm_present", || i32v(ipc::exe_of(std::process::id() as i32).is_some_and(|p| format!("{p:?}").contains("bluetoothd")) as i32)),
    ("kern.osreleasetype", || st("User")), ("kern.osbuildconfig", || st("user")), ("kern.hostname", || st("iPhone")),
    ("kern.hostid", || i32v(0)), ("kern.maxvnodes", || i32v(150000)), ("kern.maxproc", || i32v(2000)), ("kern.maxfiles", || i32v(150000)),
    ("kern.maxfilesperproc", || i32v(10240)), ("kern.maxprocperuid", || i32v(1000)), ("kern.argmax", || i32v(1048576)),
    ("kern.securelevel", || i32v(0)), ("kern.usrstack64", || i64v(0x1_7000_0000)), ("kern.secure_kernel", || i32v(1)),
    ("kern.development", || i32v(0)), ("kern.num_tasks", || i32v(4096)), ("kern.num_threads", || i32v(20480)),
    ("kern.wq_max_threads", || i32v(512)), ("kern.uuid", || st("2E2AB47B-9C29-3D5B-9F11-2F6E6C2C1A27")),
    ("kern.bootsessionuuid", || st("6F1B2B7C-34A4-4E0C-9B0A-1D4D8E2A9C10")), ("kern.osvariant_status", || i64v(0)),
    ("kern.dyld_system_flags", || i64v(0)), ("kern.dyld_flags", || i64v(0)), ("kern.monotonicclock", || i32v(1)),
    ("kern.monotonicclock_rate_usecs", || i32v(1)), ("kern.tcsm_available", || i32v(0)),
    ("kern.exclaves_status", || i32v(0xFF)), // EXCLAVES_STATUS_NOT_SUPPORTED
    ("kern.exclaves_relaxed_requirements", || i32v(1)), ("kern.initproc_spawned", || i32v(1)),
    ("kern.minimalboot", || i32v(0)), ("kern.willshutdown", || i32v(0)), ("kern.willuserspacereboot", || i32v(0)),
    ("kern.darkboot", || i32v(0)), ("kern.roots_installed", || i32v(0)), ("kern.bootargs", || st("")),
    ("kern.bootobjectspath", || st("")), ("kern.prng.user_reseed_count", || i64v(0)), ("kern.memorystatus_level", || i32v(80)),
    ("kern.waketime", || vec![0; 16]), ("kern.boottime", boottime),
    ("kern.clockrate", || [100, 10000, 0, 100, 100].into_iter().flat_map(i32::to_le_bytes).collect()), ("kern.memorystatus_vm_pressure_level", || i32v(1)),
    ("kern.monotonicclock_usecs", || i64v(std::time::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_micros() as i64))),
    ("hw.osenvironment", || st("")), ("hw.target", || st(phone().board)), ("hw.targettype", || st(phone().target)),
    ("hw.jetsam_properties_product_type", || st(phone().target)), ("hw.ephemeral_storage", || i32v(0)),
    ("hw.features.allows_security_research", || i32v(0)), ("hw.machine", || st(phone().model)), ("hw.model", || st(phone().board)),
    // shortcut: launchd of iOS 27 sets it and ends if it cannot; what it sets is not kept, until something reads it.
    ("hw.mempath", || st("")),
    ("hw.product", || st(phone().model)), ("hw.ncpu", || i32v(ncpu())), ("hw.availcpu", || i32v(ncpu())), ("hw.activecpu", || i32v(ncpu())),
    ("hw.physicalcpu", || i32v(ncpu())), ("hw.physicalcpu_max", || i32v(ncpu())), ("hw.logicalcpu", || i32v(ncpu())),
    ("hw.logicalcpu_max", || i32v(ncpu())), ("hw.byteorder", || i32v(1234)), ("hw.pagesize", || i64v(16384)),
    ("hw.pagesize32", || i64v(16384)), ("vm.pagesize", || i32v(16384)), ("hw.memsize", || i64v(memsize())),
    ("hw.physmem", || i32v(memsize().min(0x7fff_ffff) as i32)), ("hw.usermem", || i32v(memsize().min(0x7fff_ffff) as i32)),
    ("kern.grade_cputype", Vec::new), ("hw.cputype", || i32v(0x0100_000c)), ("hw.cpusubtype", || i32v(crate::identity::cpu_subtype() as i32)), ("hw.cpu64bit_capable", || i32v(1)),
    ("hw.cpufamily", || i32v(0x07d3_4b9f)), ("hw.cpusubfamily", || i32v(2)), ("hw.cachelinesize", || i64v(128)),
    ("hw.l1icachesize", || i64v(131072)), ("hw.l1dcachesize", || i64v(131072)), ("hw.l2cachesize", || i64v(8388608)),
    ("hw.tbfrequency", || i64v(24_000_000)), ("hw.nperflevels", || i32v(1)), ("hw.perflevel0.name", || st("Performance")),
    ("hw.perflevel0.physicalcpu", || i32v(ncpu())), ("hw.perflevel0.logicalcpu", || i32v(ncpu())),
    ("hw.perflevel0.cpusperl2", || i32v(ncpu())), ("hw.perflevel0.l2cachesize", || i32v(8388608)),
    ("hw.perflevel0.physicalcpu_max", || i32v(ncpu())), ("hw.perflevel0.logicalcpu_max", || i32v(ncpu())),
    ("hw.optional.arm64", || i32v(1)), ("hw.optional.neon", || i32v(1)), ("hw.optional.floatingpoint", || i32v(1)),
    ("hw.optional.armv8_crc32", || i32v(hwcap(libc::HWCAP_CRC32))), ("hw.optional.armv8_1_atomics", || i32v(hwcap(libc::HWCAP_ATOMICS))),
    ("hw.optional.armv8_2_fhm", || i32v(hwcap(libc::HWCAP_ASIMDFHM))), ("hw.optional.armv8_2_sha3", || i32v(hwcap(libc::HWCAP_SHA3))),
    ("hw.optional.armv8_2_sha512", || i32v(hwcap(libc::HWCAP_SHA512))),
    ("hw.optional.armv8_3_compnum", || i32v(hwcap(libc::HWCAP_FCMA))), ("hw.optional.amx_version", || i32v(0)),
    ("hw.optional.arm.FEAT_LSE", || i32v(hwcap(libc::HWCAP_ATOMICS))), ("hw.optional.arm.FEAT_LSE2", || i32v(hwcap(libc::HWCAP_USCAT))),
    ("hw.optional.arm.FEAT_FP16", || i32v(hwcap(libc::HWCAP_FPHP))), ("hw.optional.arm.FEAT_FHM", || i32v(hwcap(libc::HWCAP_ASIMDFHM))),
    ("hw.optional.arm.FEAT_DotProd", || i32v(hwcap(libc::HWCAP_ASIMDDP))), ("hw.optional.arm.FEAT_FCMA", || i32v(hwcap(libc::HWCAP_FCMA))),
    ("hw.optional.arm.FEAT_JSCVT", || i32v(hwcap(libc::HWCAP_JSCVT))), ("hw.optional.arm.FEAT_LRCPC", || i32v(hwcap(libc::HWCAP_LRCPC))),
    ("hw.optional.arm.FEAT_LRCPC2", || i32v(hwcap(libc::HWCAP_ILRCPC))), ("hw.optional.arm.FEAT_SHA3", || i32v(hwcap(libc::HWCAP_SHA3))),
    ("hw.optional.arm.FEAT_SHA512", || i32v(hwcap(libc::HWCAP_SHA512))), ("hw.optional.arm.FEAT_FlagM", || i32v(hwcap(libc::HWCAP_FLAGM))),
    ("hw.optional.arm.FEAT_FlagM2", || i32v(hwcap2(commpage::HWCAP2_FLAGM2))), ("hw.optional.arm.FEAT_FRINTTS", || i32v(hwcap2(commpage::HWCAP2_FRINT))),
    ("hw.optional.arm.FEAT_I8MM", || i32v(hwcap2(commpage::HWCAP2_I8MM))), ("hw.optional.arm.FEAT_BF16", || i32v(hwcap2(commpage::HWCAP2_BF16))),
    ("hw.optional.arm.FEAT_DIT", || i32v(hwcap(libc::HWCAP_DIT))), ("hw.optional.arm.FEAT_DPB", || i32v(hwcap(libc::HWCAP_DCPOP))),
    ("hw.optional.arm.FEAT_DPB2", || i32v(hwcap2(commpage::HWCAP2_DCPODP))), ("hw.optional.arm.FEAT_SB", || i32v(hwcap(libc::HWCAP_SB))),
    ("hw.optional.arm.FEAT_BTI", || i32v(hwcap2(commpage::HWCAP2_BTI))), ("hw.optional.arm.FEAT_SME", || i32v(0)),
    ("hw.optional.arm.FEAT_SME2", || i32v(0)),
    // Apps' picture and cipher libraries ask for these; every arm64 iPhone has AdvSIMD.
    ("hw.optional.AdvSIMD", || i32v(1)), ("hw.optional.arm.AdvSIMD", || i32v(1)),
    ("hw.optional.AdvSIMD_HPFPCvt", || i32v(1)), ("hw.optional.arm.AdvSIMD_HPFPCvt", || i32v(1)), ("hw.optional.neon_hpfp", || i32v(1)),
    ("hw.optional.neon_fp16", || i32v(hwcap(libc::HWCAP_ASIMDHP))), ("hw.optional.arm.FEAT_RDM", || i32v(hwcap(libc::HWCAP_ASIMDRDM))),
    ("hw.optional.arm.FEAT_AES", || i32v(hwcap(libc::HWCAP_AES))), ("hw.optional.arm.FEAT_PMULL", || i32v(hwcap(libc::HWCAP_PMULL))),
    ("hw.optional.arm.FEAT_SHA1", || i32v(hwcap(libc::HWCAP_SHA1))), ("hw.optional.arm.FEAT_SHA256", || i32v(hwcap(libc::HWCAP_SHA2))),
    ("hw.optional.arm.FEAT_CRC32", || i32v(hwcap(libc::HWCAP_CRC32))),
    ("vm.memory_pressure", || i32v(0)), ("vm.page_free_count", || i32v(100000)), ("vm.vm_page_free_target", || i32v(4000)),
    ("vm.shared_region_pager_reclaimed", || i32v(0)), ("vm.ecc.enabled", || i32v(0)),
    ("machdep.ptrauth_enabled", || i32v(hwcap(1 << 30))), // HWCAP_PACA
    ("machdep.virtual_address_size", || i32v(39)), // 64 - T0SZ_BOOT, on an iPhone
    ("machdep.wake_abstime", || i64v(0)), ("machdep.wake_conttime", || i64v(0)),
    ("security.mac.lockdown_mode_state", || i32v(0)), ("security.mac.lockdown_mode_state_public", || i32v(0)),
    ("security.codesigning.config", || i32v(0)),
    ("security.mac.asp.willshutdown", || i32v(0)), ("security.mac.amfi.developer_mode_status", || i32v(1)),
    ("security.mac.sandbox.sentinel", || st(".sb-00000000")),
];

/// kern.grade_cputype: new = (cputype, cpusubtype); old = how well this CPU runs it, 0 = not at all.
fn grade_cputype(new: u64, len: u64) -> Result<Vec<u8>, i32> {
    if new == 0 || len < 8 { return Err(22); }
    let (ty, sub) = unsafe { (*(new as *const u32), *((new + 4) as *const u32) & 0xff) };
    Ok(i32v(if ty != 0x0100_000c { 0 } else { crate::identity::grade(sub) }))
}

fn sysctl_name(name: &[u8]) -> Option<Vec<u8>> { SYSCTLS.iter().find(|(n, _)| n.as_bytes() == name).map(|(_, f)| f()) }

fn sysctl_mib(mib: &[i32]) -> Option<Vec<u8>> {
    let name: &[u8] = match mib {
        [1, 2] => b"kern.osrelease",
        [1, 1] => b"kern.ostype",
        [1, 10] => b"kern.hostname",
        [1, 65] => b"kern.osversion",
        [1, 6] => b"kern.maxproc",
        [1, 7] => b"kern.maxfiles",
        [1, 29] => b"kern.maxfilesperproc",
        [1, 30] => b"kern.maxprocperuid",
        [6, 1] => b"hw.machine",
        [6, 2] => b"hw.model",
        [6, 3] => b"hw.ncpu",
        [6, 7] => b"hw.pagesize",
        [6, 16] => b"hw.cachelinesize",
        [6, 17] => b"hw.l1icachesize",
        [6, 18] => b"hw.l1dcachesize",
        [6, 20] => b"hw.l2cachesize",
        [6, 24] => b"hw.memsize",
        [6, 25] => b"hw.availcpu",
        [6, 4] => b"hw.byteorder",
        [6, 5] => b"hw.physmem",
        [6, 6] => b"hw.usermem",
        [1, 3] => b"kern.osrevision",
        [1, 5] => b"kern.maxvnodes",
        [1, 8] => b"kern.argmax",
        [1, 9] => b"kern.securelevel",
        [1, 11] => b"kern.hostid",
        [1, 59] => b"kern.usrstack64",
        [1, 21] => b"kern.boottime",
        [1, 4] => b"kern.version",
        [1, 12] => b"kern.clockrate",
        _ => return None,
    };
    sysctl_name(name)
}

fn answer(v: Option<Vec<u8>>, old: u64, oldlen: u64) -> R {
    let mut v = v.ok_or(ENOENT)?;
    if oldlen != 0 {
        let cap = unsafe { *(oldlen as *const u64) };
        // XNU hands a 64-bit number to a 4-byte buffer when it fits (sysctl_io_number):
        // without it notifyd sizes its shared memory from garbage and maps 4 GB.
        if old != 0 && cap == 4 && v.len() == 8 && u64::from_le_bytes(v[..].try_into().unwrap()) <= u32::MAX as u64 { v.truncate(4); }
        if old != 0 {
            if cap < v.len() as u64 { return Err(12); } // ENOMEM
            bytes(old, v.len() as u64).copy_from_slice(&v);
        }
        put(oldlen, v.len() as u64)?;
    }
    ok(0)
}

fn mmap(a: [u64; 8]) -> R {
    let (addr, len, prot, flags, fd, off) = (a[0], a[1], a[2] as i32 & 7, a[3], a[4] as i32, a[5] as i64);
    if len == 0 { return Err(EINVAL); }
    let len = vm::round(len);
    let fixed = flags & 0x10 != 0;
    if fixed && !vm::inside(addr, len) { return Err(EINVAL); }
    let at = if fixed { vm::place(addr, len, vm::PAGE, 0x4000) } else { vm::at_hint(addr, len) }.ok_or(12)?;
    let anon = flags & 0x1000 != 0;
    // MAP_JIT (0x800) is shared memory: JavaScriptCore writes its code at a second address (vm::share), and
    // of private memory that can execute it got a copy, so Safari's pages ran into empty code.
    let shared = flags & 1 != 0 || anon && flags & 0x800 != 0;
    let mut lf = libc::MAP_FIXED | if shared { libc::MAP_SHARED } else { libc::MAP_PRIVATE };
    if anon { lf |= libc::MAP_ANONYMOUS; }
    // WebKit's 32 GiB cage: more than Linux promises to back.
    if anon && len >= 256 << 20 { lf |= libc::MAP_NORESERVE; }
    let r = unsafe { libc::mmap(at as _, len as usize, prot, lf, if anon { -1 } else { fd }, if anon { 0 } else { off }) };
    if r == libc::MAP_FAILED { return Err(host_err()); }
    vm::touched(b'a', at, len);
    vm::changed();
    if len >= 16 << 20 { log(&format!("androk: big mmap {len:#x} flags {flags:#x} fd {fd}")); }
    // What follows a file's end in its last page is zeroes; of a 16 KiB page Linux gives only its own 4 KiB
    // one so, and SIGBUS after it (after iDroid's do_mmap).
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if !anon && !shared && unsafe { libc::fstat(fd, &mut st) } == 0 && st.st_size > off {
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
        let (end, last) = (((st.st_size - off) as u64).next_multiple_of(page), vm::round((st.st_size - off) as u64).min(len));
        if last > end { unsafe { libc::mmap((at + end) as _, (last - end) as usize, prot, libc::MAP_FIXED | libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) }; }
    }
    if !anon && prot & 4 != 0 {
        // Executable file pages: the thread-pointer reads become reads of x18 (see rewrite).
        use std::os::fd::FromRawFd;
        let f = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(fd) });
        let pac = crate::rewrite::pac();
        if !crate::rewrite::done(&f, pac) {
            // The file's code sections in this mapping; all of it where they are not known.
            let img = crate::codesign::Mapped::new(&f, false).and_then(|m| crate::macho::parse_at(&m, Some(off as u64)));
            let x1 = img.as_ref().is_ok_and(|i| i.x1);
            let code: Vec<_> = img.map_or(vec![(off as u64, len)], |i| i.code.iter().filter_map(|&c| i.in_file(c)).map(|(o, n)| (o + i.base, n)).collect());
            vm::mprotect(at, len, prot | libc::PROT_WRITE);
            let end = len.min((st.st_size - off).max(0) as u64);
            let code: Vec<_> = code.iter().map(|&(o, n)| (o.saturating_sub(off as u64), (o + n).saturating_sub(off as u64).min(end))).filter(|(from, to)| from < to)
                .map(|(from, to)| (at + from, to - from)).collect();
            let a20 = if x1 { super::x1_library(&code) } else { Ok(()) };
            let n: usize = code.iter().map(|&(a, n)| super::rewrite(a, n, pac)).sum();
            vm::mprotect(at, len, prot);
            if unsafe { TRACE } { log(&format!("androk: {n} code words rewritten at {at:#x}")); }
            if let Err(e) = a20 { log(&format!("androk: a library at {at:#x}: {e}")); return Err(12); } // ENOMEM
        }
    }
    ok(at)
}

/// iconservicesagent throws its kept icons away at each start unless their folder is its own: _iconservices, 276.
fn icon_store(p: &CStr, st: &mut libc::stat) {
    if p.to_bytes().windows(22).any(|w| w == b"/com.apple.IconsCache/") { (st.st_uid, st.st_gid) = (276, 276) }
}

fn stat_out(r: i32, st: &libc::stat, out: u64) -> R {
    if r != 0 { return Err(host_err()); }
    bytes(out, 144).copy_from_slice(&darwin::stat64(st));
    ok(0)
}

static AIO: std::sync::Mutex<std::collections::BTreeMap<u64, Result<u64, i32>>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// One request, by the call that does its work now. struct aiocb: descriptor 0, offset 8, buffer 16, size 24, sigev_notify 40.
fn aio(cb: u64, call: u64) -> R {
    let at = |i: u64| u64::from_le_bytes(bytes(cb + i, 8).try_into().unwrap());
    if at(40) as u32 != 0 { log(&format!("androk: aio notify {} missing", at(40) as u32)); }
    let r = bsd(call, [at(0) as u32 as u64, at(16), at(24), at(8), 0, 0, 0, 0]);
    AIO.lock().unwrap().insert(cb, r.map(|r| r.0));
    ok(0)
}

/// What a call is about to change in the folders the Files app shows (fsevents.rs): the event's kind, the file,
/// its facts before the call (a removed file has none afterwards), and its new path.
type News = (u32, std::path::PathBuf, Option<fsevents::File>, Option<std::path::PathBuf>);
fn news(n: u64, a: &[u64; 8]) -> Option<News> {
    use fsevents::*;
    const CWD: u64 = -2i64 as u64;
    // A whole path without "Containers" leads to none of those folders.
    let near = |p: u64| cstr(p).is_ok_and(|g| g.first() != Some(&b'/') || has(g, b"/Containers/").is_some());
    let any = |dir: u64, p: u64, follow: bool| {
        at(dir, p, follow).ok().map(|p| std::path::PathBuf::from(std::ffi::OsStr::from_bytes(p.as_bytes())))
    };
    let at = |dir: u64, p: u64, follow: bool| if near(p) { any(dir, p, follow) } else { None };
    // Moved in or out: the Files app makes a new folder elsewhere and moves it to its place.
    let moved = |d: u64, p: u64, e: u64, q: u64| {
        if near(p) || near(q) { (RENAMED, any(d, p, false), any(e, q, false)) } else { (RENAMED, None, None) }
    };
    let open = |dir: u64, p: u64, flags: u64| if flags & 0x203 != 0 { at(dir, p, flags & 0x100 == 0) } else { None }; // to write or to create
    let of = || fd_path(a[0] as i32).ok();
    let (kind, path, to) = match n {
        5 | 398 | 216 => (CREATED, open(CWD, a[0], a[1]), None),
        218 | 463 | 464 => (CREATED, open(a[0], a[1], a[2]), None),
        6 | 399 => (WRITTEN, if wrote(a[0] as i32) { of() } else { None }, None),
        136 => (CREATED, at(CWD, a[0], false), None),
        475 => (CREATED, at(a[0], a[1], false), None),
        9 | 57 => (CREATED, at(CWD, a[1], false), None),
        474 | 517 => (CREATED, at(a[1], a[2], false), None),
        462 | 471 => (CREATED, at(a[2], a[3], false), None),
        10 | 137 => (DELETED, at(CWD, a[0], false), None),
        472 => (DELETED, at(a[0], a[1], false), None),
        128 => moved(CWD, a[0], CWD, a[1]),
        465 | 488 => moved(a[0], a[1], a[2], a[3]),
        200 => (WRITTEN, at(CWD, a[0], true), None),
        15 | 34 | 282 => (STAT, at(CWD, a[0], true), None),
        221 => (STAT, at(CWD, a[0], a[4] & 1 == 0), None),
        467 => (STAT, at(a[0], a[1], a[3] & 0x20 == 0), None),
        524 => (STAT, at(a[0], a[1], a[5] & 1 == 0), None),
        35 | 124 | 229 | 283 => (STAT, of(), None),
        236 => (XATTR, at(CWD, a[0], a[5] & 1 == 0), None),
        237 => (XATTR, of(), None),
        238 => (XATTR_GONE, at(CWD, a[0], a[2] & 1 == 0), None),
        239 => (XATTR_GONE, of(), None),
        _ => return None,
    };
    let path = path?;
    if !shown(&path) && !to.as_ref().is_some_and(|t| shown(t)) { return None; }
    let was = if matches!(kind, CREATED | DELETED | RENAMED) { file(&fs().root, &path) } else { None };
    Some((kind, path, was, to))
}

fn bsd(n: u64, a: [u64; 8]) -> R {
    let Some((kind, path, was, to)) = news(n, &a) else { return bsd_call(n, a) };
    let r = bsd_call(n, a)?;
    use fsevents::*;
    let now = || file(&fs().root, &path);
    match kind {
        CREATED => {
            let opened = match n { 5 | 398 | 216 => a[1], 218 | 463 | 464 => a[2], _ => 0 };
            if opened & 3 != 0 { writes(r.0 as i32); }
            if let (None, Some(f)) = (was, now()) { tell(fs(), if f.is_dir() { FOLDER } else { CREATED }, pid(), &f, None); }
        }
        RENAMED => {
            if let Some(f) = was { tell(fs(), kind, pid(), &f, to.as_deref()); }
            if n == 488 && a[4] & 2 != 0 { // RENAME_SWAP: the other one moved too
                if let Some(f) = to.and_then(|t| Some(now()?.at(t))) { tell(fs(), kind, pid(), &f, Some(&path)); }
            }
        }
        _ => if let Some(f) = was.or_else(now) { tell(fs(), kind, pid(), &f, None); }
    }
    Ok(r)
}

fn bsd_call(n: u64, a: [u64; 8]) -> R {
    let fd = a[0] as i32;
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    match n {
        1 => { log(&format!("exit({})", a[0] as i32)); crate::ipc::task_end(); unsafe { libc::_exit(a[0] as i32) } }
        38 => Err(ENOTSUP), // crossarch_trap: no Rosetta
        // __pthread_kill(thread port, signal): one thread, so the signal is for the process (abort).
        328 => super::signal::send(Some(a[0] as u32), a[1]), // __pthread_kill
        // __semwait_signal(_nocancel): only a signal ends it before its time.
        334 | 423 => {
            let ns = a[4] as i64 * 1_000_000_000 + a[5] as i64;
            // (cond, mutex, timeout?, relative?, sec, nsec)
            let end = std::time::Instant::now() + std::time::Duration::from_nanos(ns.max(0) as u64);
            while a[2] != 0 {
                let left = end.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() { break; }
                unsafe { libc::nanosleep(&libc::timespec { tv_sec: left.as_secs() as _, tv_nsec: left.subsec_nanos() as _ }, std::ptr::null_mut()) };
                if super::signal::waiting() { return Err(4); }
            }
            Err(60) // ETIMEDOUT
        }
        478 => match a[0] { // bsdthread_ctl
            0x100 => { super::thread::set_self(a[1], a[3]); ok(0) } // SET_SELF(priority, voucher, flags)
            0x800 => ok(ncpu() as u64), // QOS_MAX_PARALLELISM: 0 made every dispatch_apply serial
            _ => ok(0), // QoS overrides: nothing to do
        },
        // setpriority(PRIO_DARWIN_THREAD, 0, PRIO_DARWIN_BG or 0)
        96 if a[0] == 3 && a[1] == 0 => { super::thread::background(a[2] & 0x1000 != 0); ok(0) }
        336 => proc_info(a),
        433 | 434 => if ipc::suspend(a[0] as i32, n == 433) { ok(0) } else { Err(3) }, // pid_suspend, pid_resume: ESRCH
        // memorystatus_control(SET_PRIORITY_PROPERTIES, pid, flags, {priority, user data}, size)
        440 if a[0] == 2 && a[4] >= 4 && a[3] != 0 => { ipc::set_band(a[1] as i32, unsafe { *(a[3] as *const i32) }); ok(0) }
        // fileport_makeport(fd, *name), fileport_makefd(name): a descriptor carried by a Mach right (xpc_fd_create).
        // The sender keeps a duplicate open (any number: F_DUPFD past RLIMIT_NOFILE is EINVAL); the receiver takes it with pidfd_getfd, or reopens /proc/pid/fd/N.
        // shortcut: the duplicate stays open until the sender exits (no port-gone hook yet).
        430 => {
            let d = unsafe { libc::fcntl(a[0] as i32, libc::F_DUPFD_CLOEXEC, 0) };
            if d < 0 { return Err(super::host_err()); }
            let name = ipc::fileport((std::process::id() as u64) << 32 | d as u64);
            unsafe { *(a[1] as *mut u32) = name };
            ok(0)
        }
        431 => {
            let v = ipc::fileport_of(a[0] as u32).ok_or(EINVAL)?;
            let (pid, fd) = ((v >> 32) as i32, v as u32 as i32);
            if pid == std::process::id() as i32 { return host(unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) } as i64); }
            let pfd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
            if pfd >= 0 {
                let got = unsafe { libc::syscall(libc::SYS_pidfd_getfd, pfd, fd, 0) } as i32;
                unsafe { libc::close(pfd) };
                if got >= 0 { return ok(got as u64); }
            }
            let path = std::ffi::CString::new(format!("/proc/{pid}/fd/{fd}")).unwrap();
            let mut got = unsafe { libc::open(path.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
            if got < 0 { got = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) }; }
            host(got as i64)
        }
        // proc_info_extended_id(call, pid, flavor, flags, ext_id, arg, buffer, size): proc_info once the id matches. shortcut: the id is not checked against the pid
        545 => proc_info([a[0], a[1], a[2], a[5], a[6], a[7], 0, 0]),
        10 => { let p = path(a[0], false)?; as_root(&[&p], || unsafe { libc::unlink(p.as_ptr()) } as i64) }
        // unlinkat: AT_REMOVEDIR 0x80, AT_REMOVEDIR_DATALESS 0x100 (what rm uses).
        472 => { let p = at(a[0], a[1], false)?; as_root(&[&p], || unsafe { libc::unlinkat(libc::AT_FDCWD, p.as_ptr(), if a[2] & 0x180 != 0 { libc::AT_REMOVEDIR } else { 0 }) } as i64) }
        12 | 348 => { // chdir, __pthread_chdir
            let p = fs().host(cstr(a[0])?, true)?;
            if !p.is_dir() { return Err(ENOENT); }
            fs().chdir(&p, n == 348);
            ok(0)
        }
        349 if fd == -1 => if crate::path::leave_own_folder() { ok(0) } else { Err(EBADF) },
        13 | 349 => { // fchdir, __pthread_fchdir
            fs().chdir(&std::fs::read_link(format!("/proc/self/fd/{fd}")).map_err(|_| EBADF)?, n == 349);
            ok(0)
        }
        128 => { let (f, t) = (path(a[0], false)?, path(a[1], false)?); moved(&f, &t, as_root(&[&f, &t], || unsafe { libc::rename(f.as_ptr(), t.as_ptr()) } as i64)) }
        465 => { let (f, t) = (at(a[0], a[1], false)?, at(a[2], a[3], false)?); moved(&f, &t, as_root(&[&f, &t], || unsafe { libc::rename(f.as_ptr(), t.as_ptr()) } as i64)) }
        136 => { let p = path(a[0], false)?; as_root(&[&p], || unsafe { libc::mkdir(p.as_ptr(), a[1] as u32) } as i64) }
        475 => { let p = at(a[0], a[1], false)?; as_root(&[&p], || unsafe { libc::mkdir(p.as_ptr(), a[2] as u32) } as i64) }
        137 => { let p = path(a[0], false)?; as_root(&[&p], || unsafe { libc::rmdir(p.as_ptr()) } as i64) }
        // symlink(target, path): the target is kept as the guest wrote it (resolved under the root on use).
        57 => { let t = std::ffi::CString::new(cstr(a[0])?).map_err(|_| EINVAL)?; let p = path(a[1], false)?; linked(as_root(&[&p], || unsafe { libc::symlink(t.as_ptr(), p.as_ptr()) } as i64)) }
        473 => {
            let p = at(a[0], a[1], false)?;
            let t = std::fs::read_link(std::ffi::OsStr::from_bytes(p.as_bytes())).map_err(|e| darwin::errno(e.raw_os_error().unwrap_or(22)))?;
            let t = t.as_os_str().as_bytes();
            let n = t.len().min(a[3] as usize);
            bytes(a[2], n as u64).copy_from_slice(&t[..n]);
            ok(n as u64)
        }
        474 => { let t = std::ffi::CString::new(cstr(a[0])?).map_err(|_| EINVAL)?; let p = at(a[1], a[2], false)?; linked(as_root(&[&p], || unsafe { libc::symlink(t.as_ptr(), p.as_ptr()) } as i64)) }
        282 => { if a[3] as i32 == -1 { return ok(0) } chmod(Ok(&path(a[0], true)?), a[3]) } // chmod_extended(path, uid, gid, mode, acl): the ACL is not kept
        15 => chmod(Ok(&path(a[0], true)?), a[1]),
        283 => { if a[3] as i32 == -1 { return ok(0) } chmod(Err(fd), a[3]) } // fchmod_extended(fd, uid, gid, mode, acl): likewise
        124 => chmod(Err(fd), a[1]),
        16 | 123 | 254 | 138 | 139 => ok(0), // chown, fchown, lchown, utimes, futimes: kept as they are
        41 => host(unsafe { libc::dup(fd) } as i64),
        90 => { if a[1] as i32 != fd { super::kevent::closed(a[1] as i32); } host(unsafe { libc::dup2(fd, a[1] as i32) } as i64) }
        42 => { let mut p = [0i32; 2]; if unsafe { libc::pipe(p.as_mut_ptr()) } < 0 { return Err(host_err()); } Ok((p[0] as u64, p[1] as u64)) }
        95 => host(unsafe { libc::fsync(fd) } as i64),
        200 => { let p = path(a[0], true)?; host(unsafe { libc::truncate(p.as_ptr(), a[1] as i64) } as i64) }
        201 => host(unsafe { libc::ftruncate(fd, a[1] as i64) } as i64),
        344 => getdirentries(fd, a[1], a[2], a[3]),
        // getattrlist(path, list, buf, size, opts), fgetattrlist(fd, ...), getattrlistat(dirfd, path, ...).
        // FSOPT_NOFOLLOW (1) and FSOPT_NOFOLLOW_ANY (0x800) keep a final link.
        220 | 476 => {
            let i = if n == 476 { 1 } else { 0 };
            let follow = a[i + 4] & 0x801 == 0;
            let h = if n == 476 { at(a[0], a[1], follow)? } else { path(a[0], follow)? };
            let hp = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(h.as_bytes()));
            let g = fs().guest(&hp);
            crate::attrlist::getattrlist(&fs().root, &hp, &g, a[i + 1], a[i + 2], a[i + 3], a[i + 4], follow).map(|v| (v, 0))
        }
        228 => { let hp = fd_path(fd)?; let g = fs().guest(&hp); crate::attrlist::getattrlist(&fs().root, &hp, &g, a[1], a[2], a[3], a[4], true).map(|v| (v, 0)) }
        221 | 524 => { // setattrlist(path, alist, buf, size, opts), setattrlistat(fd, path, ...)
            let i = if n == 524 { 1 } else { 0 };
            let follow = a[i + 4] & 0x1 == 0; // FSOPT_NOFOLLOW
            let h = if n == 524 { at(a[0], a[1], follow)? } else { path(a[0], follow)? };
            crate::attrlist::setattrlist(std::path::Path::new(std::ffi::OsStr::from_bytes(h.as_bytes())), a[i + 1], a[i + 2], a[i + 3], follow).map(|v| (v, 0))
        }
        229 => { let hp = fd_path(fd)?; crate::attrlist::setattrlist(&hp, a[1], a[2], a[3], true).map(|v| (v, 0)) } // fsetattrlist
        // getattrlistbulk(dirfd, alist, buf, size, options): one record per entry, each starting with
        // its u32 length (8-byte aligned, padding included); the directory offset moves past the
        // entries returned. lsd lists /Applications this way. After iDroid's bsd_fs.cpp (GPL-3.0).
        // access_extended(entries, size, results, uid): accessx_descriptor {u32 name offset (0: the
        // name before), i32 flags, i32 pad[2]}, names after them; an errno per entry. As root sees
        // it: every right on a path that exists.
        284 => {
            let (base, size) = (a[0], a[1].min(64 << 10));
            let d = bytes(base, size).to_vec();
            let mut name: Vec<u8> = Vec::new();
            let mut i = 0usize;
            while i + 16 <= d.len() {
                let off = u32::from_le_bytes(d[i..i + 4].try_into().unwrap()) as usize;
                // The descriptors end where the first name begins.
                if i > 0 && i >= u32::from_le_bytes(d[0..4].try_into().unwrap()) as usize { break; }
                if off != 0 && off < d.len() { name = d[off..].split(|&c| c == 0).next().unwrap_or(&[]).to_vec(); }
                let r: i32 = match fs().host(&name, true) { Ok(h) if h.exists() => 0, Ok(_) => 2, Err(e) => e };
                bytes(a[2] + (i / 16 * 4) as u64, 4).copy_from_slice(&r.to_le_bytes());
                i += 16;
            }
            ok(0)
        }
        461 => {
            if a[4] & 0x40 != 0 { return ok(0); } // FSOPT_LIST_SNAPSHOT: no snapshots here
            let hp = fd_path(fd)?;
            let g = fs().guest(&hp);
            let (mut used, mut count) = (0u64, 0u64);
            let mut d = [0u8; 4096];
            let mut rec = vec![0u8; 8192];
            loop {
                let mut pos = unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) };
                let nb = unsafe { libc::syscall(libc::SYS_getdents64, fd, d.as_mut_ptr(), d.len()) };
                if nb <= 0 { break; }
                let (mut i, mut full) = (0usize, false);
                while i < nb as usize {
                    let off = i64::from_le_bytes(d[i + 8..i + 16].try_into().unwrap());
                    let reclen = u16::from_le_bytes([d[i + 16], d[i + 17]]) as usize;
                    let name = &d[i + 19..i + reclen];
                    let name = &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())];
                    i += reclen;
                    if name == b"." || name == b".." { pos = off; continue; }
                    let ch = hp.join(std::ffi::OsStr::from_bytes(name));
                    let mut cg = if g == b"/" { Vec::new() } else { g.to_vec() };
                    cg.push(b'/'); cg.extend_from_slice(name);
                    // Built aside: an entry goes in whole or not at all.
                    let r = crate::attrlist::getattrlist(&fs().root, &ch, &cg, a[1], rec.as_mut_ptr() as u64, rec.len() as u64 - 8, 1 | (a[4] & 8), false);
                    let len = u32::from_le_bytes(rec[..4].try_into().unwrap()) as u64;
                    if r.is_err() || len < 4 || len > rec.len() as u64 - 8 { pos = off; continue; } // gone meanwhile
                    let adv = (len + 7) & !7;
                    if adv > a[3] - used { full = true; break; }
                    rec[len as usize..adv as usize].fill(0);
                    rec[..4].copy_from_slice(&(adv as u32).to_le_bytes());
                    bytes(a[2] + used, adv).copy_from_slice(&rec[..adv as usize]);
                    (used, count, pos) = (used + adv, count + 1, off);
                }
                unsafe { libc::lseek(fd, pos, libc::SEEK_SET) };
                if full { break; }
            }
            ok(count)
        }
        345 => { let p = path(a[0], true)?; let mut st: libc::statfs = unsafe { std::mem::zeroed() }; if unsafe { libc::statfs(p.as_ptr(), &mut st) } < 0 { return Err(host_err()); } statfs_out(&st, a[1]) }
        346 => { let mut st: libc::statfs = unsafe { std::mem::zeroed() }; if unsafe { libc::fstatfs(fd, &mut st) } < 0 { return Err(host_err()); } statfs_out(&st, a[1]) }
        133 | 413 => { // sendto
            // A datagram nobody reads yet (the syslog socket before syslogd runs) is dropped, not
            // waited on: a full buffer would hold the sender, launchd's own threads among them.
            let (mut ty, mut l) = (0i32, 4u32);
            let dgram = unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_TYPE, &mut ty as *mut i32 as _, &mut l) } == 0 && ty == libc::SOCK_DGRAM;
            let fl = msg_flags(a[3]) | if dgram { libc::MSG_DONTWAIT } else { 0 };
            if unsafe { TRACE } && dgram { log(&format!("  datagram: {}", String::from_utf8_lossy(bytes(a[1], a[2].min(600))).replace('\n', " "))); }
            let r = if a[4] != 0 { let sa = destination(fd, a[4], a[5])?; unsafe { libc::sendto(fd, a[1] as _, a[2] as usize, fl, sa.as_ptr() as _, sa.len() as u32) } }
                    else { unsafe { libc::sendto(fd, a[1] as _, a[2] as usize, fl, std::ptr::null(), 0) } };
            if dgram && r > 0 { crate::net::datagram(fd, r as u64, true); }
            if r < 0 && dgram && std::io::Error::last_os_error().raw_os_error() == Some(libc::EAGAIN) && a[3] & 0x80 == 0 { return ok(a[2]); }
            host(r as i64)
        }
        29 | 403 => { // recvfrom
            let mut sa = [0u8; 128];
            let mut sl = sa.len() as u32;
            let r = unsafe { libc::recvfrom(fd, a[1] as _, a[2] as usize, msg_flags(a[3]), sa.as_mut_ptr() as _, &mut sl) };
            if r < 0 { return Err(host_err()); }
            crate::net::datagram(fd, r as u64, false);
            if sl > 0 { sockaddr_out(&sa[..sl as usize], a[4], a[5])?; } else if a[5] != 0 { put(a[5], 0u32)?; }
            ok(r as u64)
        }
        27 | 401 => msg(fd, a[1], a[2], false), // recvmsg
        28 | 402 => msg(fd, a[1], a[2], true),  // sendmsg
        98 => connect(fd, a[1], a[2]),
        447 => { // connectx(fd, {u32 interface, source, its length, destination, its length}, id, flags, iov, iovcnt, *sent, *connection)
            let w = |o: u64| u64::from_le_bytes(bytes(a[1] + o, 8).try_into().unwrap());
            if a[1] == 0 { return Err(EINVAL); }
            if !matches!(w(0) as u32, 0 | 1 | crate::net::EN0) || a[5] != 0 { return Err(ENOTSUP); } // data with the connect
            if w(8) != 0 && w(16) as u32 != 0 { bsd(104, [a[0], w(8), w(16) as u32 as u64, 0, 0, 0, 0, 0])?; }
            let r = connect(fd, w(24), w(32) as u32 as u64);
            if matches!(r, Ok(_) | Err(36)) { // EINPROGRESS
                if a[6] != 0 { put(a[6], 0u64)?; }
                if a[7] != 0 { put(a[7], 1u32)?; }
            }
            r
        }
        448 => host(unsafe { libc::shutdown(fd, libc::SHUT_RDWR) } as i64), // disconnectx
        480 | 481 => { // recvmsg_x, sendmsg_x: many messages, each a msghdr and the u64 that says how much of it went
            let mut n_done = 0;
            while n_done < a[2].min(256) {
                let at = a[1] + n_done * 56;
                match msg(fd, at, a[3] | if n_done > 0 { 0x80 } else { 0 }, n == 481) {
                    Ok((v, _)) => put(at + 48, v)?,
                    Err(e) if n_done == 0 => return Err(e),
                    Err(_) => break,
                }
                n_done += 1;
            }
            ok(n_done)
        }
        30 | 404 => { // accept, accept_nocancel: the peer's address in XNU's form
            let mut ss: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
            let mut len = std::mem::size_of_val(&ss) as u32;
            // Non-blocking like the listening one, as on XNU.
            let nonblock = unsafe { libc::fcntl(fd, libc::F_GETFL) }.max(0) & libc::O_NONBLOCK;
            let r = unsafe { libc::accept4(fd, &mut ss as *mut _ as _, &mut len, libc::SOCK_CLOEXEC | nonblock) };
            if r < 0 { return Err(host_err()); }
            let s = unsafe { std::slice::from_raw_parts(&ss as *const _ as *const u8, len as usize) };
            if len >= 2 { sockaddr_out(s, a[1], a[2])?; }
            ok(r as u64)
        }
        31 | 32 => { // getpeername, getsockname
            let mut ss: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
            let mut len = std::mem::size_of_val(&ss) as u32;
            let r = unsafe { if n == 31 { libc::getpeername(fd, &mut ss as *mut _ as _, &mut len) } else { libc::getsockname(fd, &mut ss as *mut _ as _, &mut len) } };
            if r < 0 { return Err(host_err()); }
            let s = unsafe { std::slice::from_raw_parts(&ss as *const _ as *const u8, len as usize) };
            if len >= 2 { sockaddr_out(s, a[1], a[2])?; }
            ok(0)
        }
        104 => { let s = sockaddr(a[1], a[2])?; host(unsafe { libc::bind(fd, s.as_ptr() as _, s.len() as u32) } as i64) }
        116 => {
            // gettimeofday(tv, tz, mach_time): 64-bit seconds and microseconds.
            let mut t: libc::timespec = unsafe { std::mem::zeroed() };
            unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut t) };
            let ticks = commpage::absolute_time();
            commpage::set_time_of_day(ticks, &t);
            if a[0] != 0 { put(a[0], [t.tv_sec as i64, t.tv_nsec as i64 / 1000])?; }
            if a[2] != 0 { put(a[2], ticks)?; }
            Ok((0, 0))
        }
        97 => ok(crate::net::socket(a[0] as i32, a[1] as i32, a[2] as i32)?),
        // getfsstat64(buf, size, flags): the one volume, "/" (NSFileManager's atomic replace looks
        // up the volume of its file here: lsd could not save its database without it).
        347 => {
            if a[0] == 0 || a[1] < 2168 { return ok(1); }
            let p = fs().host(b"/", true)?;
            let c = std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| 22)?;
            let mut st: libc::statfs = unsafe { std::mem::zeroed() };
            if unsafe { libc::statfs(c.as_ptr(), &mut st) } < 0 { return Err(host_err()); }
            statfs_out(&st, a[0])?;
            ok(1)
        }
        3 | 396 if fsevents::is_reader(fd) => if a[2] < 2 * libc::PIPE_BUF as u64 { Err(EINVAL) } else { host(fsevents::read(fd, bytes(a[1], a[2])) as i64) },
        3 | 396 => host(unsafe { libc::read(fd, a[1] as _, a[2] as usize) } as i64),
        4 | 397 if crate::net::is_route(fd) => ok(crate::net::route_write(fd, bytes(a[1], a[2]))?),
        4 | 397 => {
            // Logged, and not also written: a chatty daemon would fill the app's pipe and wait on it. Always what Androi's own
            // job says of an imported app (rust/guest/lsrebuild.c).
            let ours = fd == 2 && (11..600).contains(&a[2]) && bytes(a[1], 11) == b"lsrebuild: ";
            if (unsafe { super::OSLOG } || ours) && fd == 2 {
                let text = String::from_utf8_lossy(bytes(a[1], a[2].min(600)));
                if ours || super::told(&text) { log(&format!("  stderr: {}", text.replace('\n', " "))); }
                return ok(a[2]);
            }
            if fd < 3 && unsafe { super::ANDARIUM } { printed(fd, bytes(a[1], a[2])); }
            host(unsafe { libc::write(fd, a[1] as _, a[2] as usize) } as i64)
        }
        216 => { let p = path(a[0], true)?; as_root(&[&p], || unsafe { libc::open(p.as_ptr(), darwin::open_flags(a[1]) | libc::O_CLOEXEC, a[4] as u32) } as i64) } // open_dprotected_np: no protection classes
        5 | 398 if matches!(cstr(a[0])?, crate::audio::DEVICE | crate::audio::VOLUME) => host(crate::audio::open(cstr(a[0])? == crate::audio::VOLUME)? as i64),
        5 | 398 if cstr(a[0])? == crate::audio::HAPTIC => host(crate::audio::open_haptic()? as i64),
        5 | 398 if let Some(m) = crate::audio::mic(cstr(a[0])?) => host(crate::audio::open_mic(m)? as i64),
        5 | 398 if let Some(d) = crate::camera::device(cstr(a[0])?) => {
            let r = crate::camera::open(d);
            log(&format!("androk: opens {}: {r:?}", String::from_utf8_lossy(cstr(a[0])?)));
            host(r? as i64)
        }
        // The file system's event log. Without it fseventsd sleeps for good, and every process that asks
        // it to watch a folder (cfprefsd, configd, UserEventAgent) waits 10 s, one after the other.
        5 | 398 if cstr(a[0])? == b"/dev/fsevents" => host(unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) } as i64),
        5 | 398 => { let p = path(a[0], a[1] & 0x100 == 0)?; as_root(&[&p], || unsafe { libc::open(p.as_ptr(), darwin::open_flags(a[1]), a[2] as u32) } as i64) }
        463 | 464 if matches!(cstr(a[1])?, crate::audio::DEVICE | crate::audio::VOLUME) => host(crate::audio::open(cstr(a[1])? == crate::audio::VOLUME)? as i64),
        // openat_dprotected_np(fd, path, flags, class, dpflags, mode): openat, no protection classes (usermanagerd's keybags)
        522 => Err(ENOTSUP), // necp_session_open: no network policy sessions, as without the entitlement
        479 => { // openbyid_np(fsid, objid, flags): a file by its number (the Files app's folders). It exists: nothing is created.
            if a[1] == 0 { return Err(EFAULT); }
            let p = fs().host(&crate::attrlist::find(fs(), unsafe { (a[1] as *const u64).read_unaligned() }).ok_or(2)?, a[2] & 0x100 == 0)?;
            let p = std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| EINVAL)?;
            as_root(&[&p], || unsafe { libc::open(p.as_ptr(), darwin::open_flags(a[2]) & !libc::O_CREAT) } as i64)
        }
        218 => { let p = at(a[0], a[1], a[2] & 0x100 == 0)?; as_root(&[&p], || unsafe { libc::open(p.as_ptr(), darwin::open_flags(a[2]), a[5] as u32) } as i64) }
        463 | 464 => { // openat: from the guest cwd (AT_FDCWD is -2 on XNU) or from a directory
            let p = at(a[0], a[1], a[2] & 0x100 == 0)?;
            as_root(&[&p], || unsafe { libc::open(p.as_ptr(), darwin::open_flags(a[2]), a[3] as u32) } as i64)
        }
        6 | 399 => { if is_app() { crate::net::cut_short(fd); } super::kevent::closed(fd); host(unsafe { libc::close(fd) } as i64) }
        20 => ok(pid() as u64),
        39 => ok(ppid() as u64),
        // The number of the file with a document id, as APFS answers {id, 1, the number}: the same one here (attrlist.rs).
        242 | 245 if a[1] as u32 == 0xc010_4a5d => {
            let b = bytes(a[2], 16);
            let id = u32::from_le_bytes(b[..4].try_into().unwrap()) as u64;
            if !crate::attrlist::is_document(&fs().root, id) { return Err(2); }
            b[8..].copy_from_slice(&id.to_le_bytes());
            ok(0)
        }
        // FSIOC_CAS_BSDFLAGS {the flags expected, the new ones, those found}: chflags, unless someone else was faster.
        242 | 245 if a[1] as u32 == 0xc00c_4114 => {
            let (named, b) = (if n == 242 { Some(path(a[0], true)?) } else { None }, bytes(a[2], 12));
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            host(unsafe { match &named { Some(p) => libc::stat(p.as_ptr(), &mut st), None => libc::fstat(fd, &mut st) } } as i64)?;
            let found = darwin::mode_flags(st.st_mode).1.to_le_bytes();
            if b[..4] == found { chflags(named.as_deref().ok_or(fd), u32::from_le_bytes(b[4..8].try_into().unwrap()) as u64)?; }
            b[8..].copy_from_slice(&found);
            ok(0)
        }
        242 | 245 => { // fsctl/ffsctl: reads answer zeroes (no snapshot or device status), after iDroid
            let len = (a[1] >> 16) & 0x1FFF;
            if a[1] & 0x4000_0000 != 0 && a[2] != 0 && len != 0 { bytes(a[2], len).fill(0); }
            ok(0)
        }
        322 => { // iopolicysys(cmd, {scope, type, policy}): SET is remembered per type, GET answers it (default 0)
            // MATERIALIZE_DATALESS_FILES (3) reads OFF (1) until set, as in XNU.
            static POL: std::sync::Mutex<Vec<(u32, u32)>> = std::sync::Mutex::new(Vec::new());
            if a[1] == 0 { return Err(EFAULT); }
            let ty = u32::from_le_bytes(bytes(a[1] + 4, 4).try_into().unwrap());
            let mut p = POL.lock().unwrap();
            match a[0] {
                0 => { let v = u32::from_le_bytes(bytes(a[1] + 8, 4).try_into().unwrap()); p.retain(|e| e.0 != ty); p.push((ty, v)); }
                1 => { let v = p.iter().find(|e| e.0 == ty).map_or(if ty == 3 { 1 } else { 0 }, |e| e.1); bytes(a[1] + 8, 4).copy_from_slice(&v.to_le_bytes()); }
                _ => {}
            }
            ok(0)
        }
        268..=273 | 420 => posix_sem(n, a),
        266 | 267 => { // shm_open / shm_unlink: files in one shared directory (after iDroid)
            let name: Vec<u8> = cstr(a[0])?.iter().map(|&c| if c == b'/' { b'_' } else { c }).collect();
            let dir = fs().root.join("private/var/run/shm");
            let _ = std::fs::create_dir_all(&dir);
            let p = std::ffi::CString::new(dir.join(std::ffi::OsStr::from_bytes(&name)).as_os_str().as_bytes()).map_err(|_| EINVAL)?;
            if n == 267 { return as_root(&[&p], || unsafe { libc::unlink(p.as_ptr()) } as i64); }
            as_root(&[&p], || unsafe { libc::open(p.as_ptr(), darwin::open_flags(a[1]) | libc::O_CLOEXEC, a[2] as u32) } as i64)
        }
        24 | 25 => ok(crate::ipc::creds().0 as u64), // getuid, geteuid
        43 | 47 => ok(crate::ipc::creds().1 as u64), // getegid, getgid
        33 => { let p = path(a[0], true)?; host(unsafe { libc::access(p.as_ptr(), a[1] as i32) } as i64) }
        54 if (a[1] >> 8) & 0xff == b'e' as u64 => ok(crate::net::event_filter(fd, a[1] as u32, a[2])?),
        // FIONBIO, FIONREAD: the same requests on the host; FIOASYNC, FIOCLEX, FIONCLEX: accepted.
        54 if a[1] == 0x8004_667e || a[1] == 0x4004_667f => host(unsafe { libc::ioctl(a[0] as i32, if a[1] == 0x8004_667e { libc::FIONBIO } else { libc::FIONREAD } as _, a[2] as *mut i32) } as i64),
        54 if a[1] == 0x8004_667d || a[1] == 0x2000_6601 || a[1] == 0x2000_6602 => ok(0),
        // /dev/fsevents: FSEVENTS_CLONE {events, count, depth, int *fd} hands out the descriptor events are
        // read from, WANT_COMPACT_EVENTS, WANT_EXTENDED_INFO and GET_CURRENT_ID are asked of that one. Events
        // come to fseventsd alone (fsevents.rs); another program's descriptor stays silent.
        54 if a[1] == 0x8018_7301 => {
            let to: [u8; 8] = bytes(a[2], 24)[16..].try_into().unwrap();
            let fseventsd = unsafe { EXE == "/usr/libexec/fseventsd" };
            let fd = if fseventsd { fsevents::open(&fs().root) } else { unsafe { libc::eventfd(0, libc::EFD_CLOEXEC) } };
            if fd < 0 { return Err(host_err()); }
            put(u64::from_le_bytes(to), fd)?;
            ok(0)
        }
        54 if a[1] == 0x2000_7365 || a[1] == 0x2000_7366 => ok(0),
        54 if a[1] == 0x4008_7367 => { put(a[2], 0u64)?; ok(0) }
        54 => ok(crate::net::ioctl(fd, a[1] as u32, a[2]).unwrap_or(Err(ENOTTY))?),
        58 => {
            let p = fs().host(cstr(a[0])?, false)?;
            let t = std::fs::read_link(&p).map_err(|e| darwin::errno(e.raw_os_error().unwrap_or(22)))?;
            let t = t.as_os_str().as_bytes();
            let n = t.len().min(a[2] as usize);
            bytes(a[1], n as u64).copy_from_slice(&t[..n]);
            ok(n as u64)
        }
        73 => ok(vm::release(a[0], vm::round(a[1])) as u64),
        74 => host(vm::mprotect(a[0], vm::round(a[1]), a[2] as i32 & 7) as i64),
        // madvise: MADV_ZERO (11) promises zeroed pages, which androk does not make, so it fails and malloc clears them itself (after iDroid); other advice is a hint
        75 => match a[2] {
            11 => Err(ENOTSUP),
            // MADV_FREE (5), MADV_FREE_REUSABLE (7): malloc gives freed pages back; Linux MADV_FREE is the same promise (after iDroid)
            5 | 7 => {
                let (lo, hi) = ((a[0] + 4095) & !4095, (a[0] + a[1]) & !4095);
                if lo < hi { vm::touched(b'f', lo, hi - lo); unsafe { libc::madvise(lo as _, (hi - lo) as usize, libc::MADV_FREE) }; }
                ok(0)
            }
            _ => ok(0),
        },
        46 => super::signal::action(a[0], a[1], a[2]),
        83 => super::signal::timer(a[0], a[1], a[2]),
        86 => if a[1] == 0 { Err(EFAULT) } else { super::signal::timer(a[0], 0, a[1]) },
        48 | 329 => super::signal::mask(a[0], a[1], a[2]),
        330 | 422 => super::signal::wait(a[0], a[1]),
        331 => ok(0), // __disable_threadsignal
        92 | 406 => fcntl(fd, a[1] as i32, a[2]),
        153 | 414 => host(unsafe { libc::pread(fd, a[1] as _, a[2] as usize, a[3] as i64) } as i64),
        154 | 415 => host(unsafe { libc::pwrite(fd, a[1] as _, a[2] as usize, a[3] as i64) } as i64),
        169 | 170 => csops(a),
        194 => { // getrlimit: unlimited, but for open files and the stack, where a program counts with a number (after iDroid)
            const NONE: u64 = u64::MAX >> 1;
            let mut l = libc::rlimit { rlim_cur: NONE, rlim_max: NONE };
            match a[0] & !0x1000 { // _RLIMIT_POSIX_FLAG
                3 => { unsafe { libc::getrlimit(libc::RLIMIT_STACK, &mut l) }; }
                8 => { unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) }; }
                0..=7 => {}
                _ => return Err(EINVAL),
            }
            put(a[1], [l.rlim_cur.min(NONE), l.rlim_max.min(NONE)])?;
            ok(0)
        }
        195 => ok(0),
        197 => mmap(a),
        199 => host(unsafe { libc::lseek(fd, a[1] as i64, a[2] as i32) }),
        202 => {
            let mib = unsafe { std::slice::from_raw_parts(a[0] as *const i32, (a[1] as usize).min(12)) };
            // name2oid [0, 3]: the name (new value) becomes oid [0x7fff, index into SYSCTLS]
            if mib == [0, 3] {
                let name = &bytes(a[4], a[5])[..];
                let name = name.strip_suffix(b"\0").unwrap_or(name);
                let Some(i) = SYSCTLS.iter().position(|(n, _)| n.as_bytes() == name) else {
                    log(&format!("androk: sysctl {} unknown", String::from_utf8_lossy(name)));
                    return Err(ENOENT);
                };
                let oid: Vec<u8> = [0x7fff, i as i32].iter().flat_map(|v| v.to_le_bytes()).collect();
                return answer(Some(oid), a[2], a[3]);
            }
            if let [0x7fff, i] = *mib {
                if SYSCTLS.get(i as usize).is_some_and(|(n, _)| *n == "kern.grade_cputype") { return answer(Some(grade_cputype(a[4], a[5])?), a[2], a[3]); }
                return answer(SYSCTLS.get(i as usize).map(|(_, f)| f()), a[2], a[3]);
            }
            // KERN_PROC_PID: a kinfo_proc, or nothing for a pid with no process.
            let v = match *mib {
                [1, 14, 1, p] => Some(kinfo_proc(p as u32)),
                [4, 17, 0, family, op, arg] => crate::net::route_sysctl(&crate::net::now().1, family, op, arg),
                [4, 18, 0, ref rest @ ..] => crate::net::link_sysctl(&crate::net::now().1, rest),
                _ => sysctl_mib(mib),
            };
            if v.is_none() { log(&format!("androk: sysctl mib {mib:?} unknown")); }
            answer(v, a[2], a[3])
        }
        274 if &bytes(a[0], a[1])[..] == b"kern.grade_cputype" => answer(Some(grade_cputype(a[4], a[5])?), a[2], a[3]),
        274 => answer(sysctl_name(&bytes(a[0], a[1])[..]).or_else(|| { log(&format!("androk: sysctl {} unknown", String::from_utf8_lossy(bytes(a[0], a[1])))); None }), a[2], a[3]),
        142 => { // gethostuuid(uuid, timeout): IOPlatformUUID's bytes (iokit.rs)
            let u: [u8; 16] = [0x6B, 0x0E, 0x3C, 0x9A, 0x08, 0x41, 0x4F, 0x2A, 0x9C, 0x11, 0xA1, 0x98, 0x4A, 0x00, 0x00, 0x01];
            unsafe { *(a[0] as *mut [u8; 16]) = u };
            Ok((0, 0))
        }
        // kqueue_workloop_ctl(cmd, options, params, size): workloops are made on first use by kevent_id, so create (1) and destroy (2) only check their arguments (after iDroid)
        530 => if a[3] < 16 || a[2] == 0 || !(1..=2).contains(&a[0]) { Err(EINVAL) } else { ok(0) },
        550 => Err(ENOTSUP), // map_with_linking_np: dyld maps and links each library itself instead
        26 => if a[0] == 31 { ok(0) } else { Err(1) }, // ptrace: PT_DENY_ATTACH is accepted, as no debugger attaches (after iDroid)
        294 => { // shared_region_check_np: the cache's base; -1 means dyld is done with map_with_linking_np
            if a[0] == u64::MAX { return ok(0); }
            let b = super::cache::BASE.load(std::sync::atomic::Ordering::Relaxed);
            if b == 0 { return Err(EINVAL); }
            put(a[0], b)?;
            ok(0)
        }
        327 => ok(0), // issetugid
        338 | 340 => { let p = path(a[0], n == 338)?; let r = unsafe { if n == 338 { libc::stat(p.as_ptr(), &mut st) } else { libc::lstat(p.as_ptr(), &mut st) } }; icon_store(&p, &mut st); stat_out(r, &st, a[1]) }
        339 => { let r = unsafe { libc::fstat(fd, &mut st) }; stat_out(r, &st, a[1]) }
        // stat64/lstat64/fstat64_extended(.., ub, xsecurity, xsecurity_size): no ACLs, so no extended security (size 0)
        341 | 342 | 343 => {
            if a[3] != 0 { unsafe { *(a[3] as *mut u64) = 0 }; }
            let r = unsafe { match n { 341 => { let p = path(a[0], true)?; libc::stat(p.as_ptr(), &mut st) } 342 => { let p = path(a[0], false)?; libc::lstat(p.as_ptr(), &mut st) } _ => libc::fstat(fd, &mut st) } };
            stat_out(r, &st, a[1])
        }
        470 => {
            let p = at(a[0], a[1], a[3] & 0x20 == 0)?; // AT_SYMLINK_NOFOLLOW is 0x20 on XNU
            let r = unsafe { libc::fstatat(libc::AT_FDCWD, p.as_ptr(), &mut st, if a[3] & 0x20 != 0 { libc::AT_SYMLINK_NOFOLLOW } else { 0 }) };
            stat_out(r, &st, a[2])
        }
        366 => {
            // An app's main thread draws its frames, SpringBoard's too.
            let exe = unsafe { (*std::ptr::addr_of!(EXE)).as_str() };
            if exe.contains(".app/") && !exe.contains(".appex/") { crate::gpu::frame_thread(false); }
            ok(super::thread::register(a))
        }
        360 => ok(super::thread::create(a)?),
        361 => ok(super::thread::terminate(a)?),
        367 => ok(0), // workq_open
        // kqueue, guarded_kqueue_np: a host fd stands for the queue.
        362 | 443 => host(super::kevent::queue()),
        363 | 369 | 374 | 375 => ok(super::kevent::kevent(n, a)?),
        368 => ok(super::thread::workq(a)?),
        372 => ok(unsafe { libc::gettid() } as u64),
        381 => {
            // __mac_syscall("AMFI", 90): dyld's policy; allow everything, as iDroid does.
            let policy = cstr(a[0])?;
            match (policy, a[1]) {
                (b"AMFI", 90) if a[2] != 0 => {
                    let out = unsafe { *((a[2] + 8) as *const u64) };
                    if out != 0 { put(out, 0x3FFu64)?; }
                    ok(0)
                }
                // amfi_launch_constraint_matches_process: every constraint matches (code 0).
                (b"AMFI", 102) if a[2] != 0 => { let r = unsafe { *((a[2] + 0x30) as *const u64) }; put(r, 0u32)?; ok(0) }
                (b"Sandbox", n @ (0 | 1 | 2 | 4 | 5 | 6 | 0x1e | 0x42)) => sandbox(n, a[2]),
                // rootless_set_storage_class(fd, class): what a data vault is for, asked together with its flag.
                (b"Sandbox", 0x105) => {
                    let (fd, class) = unsafe { *(a[2] as *const (u64, u64)) };
                    bsd(237, [fd, c"com.apple.rootless".as_ptr() as u64, class, cstr(class)?.len() as u64, 0, 0, 0, 0])
                }
                // Every other Sandbox call: allowed, nothing denied.
                (b"Sandbox", _) => ok(0),
                (p, n) => { log(&format!("androk: __mac_syscall {} {n} missing", String::from_utf8_lossy(p))); Err(ENOSYS) }
            }
        }
        483 => Err(1), // csrctl: EPERM
        501 => ok(crate::net::necp_open()?),
        502 => { // necp_client_action(fd, action, id, its size, buffer, its size)
            let id = (a[2] != 0).then(|| bytes(a[2], a[3]));
            ok(crate::net::necp_action(fd, a[1], id, if a[4] == 0 { &mut [] } else { bytes(a[4], a[5]) })?)
        }
        500 => { let r = unsafe { libc::getrandom(a[0] as _, a[1] as usize, 0) }; host(if r < 0 { -1 } else { 0 }) }
        // ulock_wait(op, addr, value, timeout_us) / ulock_wait2(op, addr, value, timeout_ns): a futex on the low 32 bits
        515 | 544 => {
            let ns = if n == 515 { a[3].saturating_mul(1000) } else { a[3] };
            WAIT.with(|c| c.set(Some(WaitDetails::Ulock { op: a[0], addr: a[1], expected: a[2], timeout_ns: ns })));
            let ts = libc::timespec { tv_sec: (ns / 1_000_000_000) as _, tv_nsec: (ns % 1_000_000_000) as _ };
            // The low byte of op is the type: 2 UNFAIR_LOCK, 4 UNFAIR_LOCK64_SHARED; 3, 4, 6 are shared across processes.
            let ty = a[0] & 0xff;
            let flag = if matches!(ty, 3 | 4 | 6) { 0 } else { libc::FUTEX_PRIVATE_FLAG };
            if ty == 2 { *ULOCK_WAITERS.lock().unwrap().entry(a[1]).or_insert(0) += 1; }
            let r = unsafe { libc::syscall(libc::SYS_futex, a[1], libc::FUTEX_WAIT | flag, a[2] as u32, if ns != 0 { &ts as *const _ } else { std::ptr::null() }) };
            let e = if r < 0 { match std::io::Error::last_os_error().raw_os_error() { Some(libc::EAGAIN) => 0, Some(libc::ETIMEDOUT) => 60, _ => 4 } } else { 0 };
            // XNU returns the waiters that remain on an unfair lock: libplatform keeps the lock's
            // waiters bit from it, and its unlock wakes the next one only then (after iDroid's bsd.cpp).
            let left = if ty == 2 {
                let mut m = ULOCK_WAITERS.lock().unwrap();
                let n = m.get_mut(&a[1]).map_or(0, |c| { *c -= 1; *c });
                if n <= 0 { m.remove(&a[1]); }
                n.max(0) as u64
            } else { 1 }; // a shared one reports one: at most a needless wake
            if e == 0 && matches!(ty, 2 | 4) { ok(left) } else { ulock_result(a[0], e) }
        }
        516 => { // ulock_wake(op, addr): ULF_WAKE_ALL 0x100; ENOENT when nobody waited
            let all = a[0] & 0x100 != 0;
            let flag = if matches!(a[0] & 0xff, 3 | 4 | 6) { 0 } else { libc::FUTEX_PRIVATE_FLAG };
            let r = unsafe { libc::syscall(libc::SYS_futex, a[1], libc::FUTEX_WAKE | flag, if all { i32::MAX } else { 1 }) };
            ulock_result(a[0], if r > 0 { 0 } else { ENOENT })
        }
        520 | 521 => {
            // terminate/abort_with_payload: the reason string says why.
            let (msg, at) = if n == 521 { (a[4], 4) } else { (a[5], 5) };
            let why = if msg != 0 { String::from_utf8_lossy(cstr(msg).unwrap_or(b"")).into_owned() } else { String::new() };
            // terminate_with_payload names a pid: launchd ends a job this way ("extension check-in
            // timeout"). Only another process goes; this one ending took all of iOS with launchd.
            let pid = a[0] as i32;
            if n == 520 && pid > 0 && pid != unsafe { libc::getpid() } {
                log(&format!("androk: terminate pid {pid} (namespace {}, code {:#x}): {why}", a[1], a[2]));
                // One that took too long (a watchdog's 0x8badf00d) says where each of its threads stands. The first few do.
                static TOLD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                if a[2] == 0x8bad_f00d && TOLD.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 6 {
                    super::dump_threads(pid);
                    unsafe { libc::kill(pid, libc::SIGCONT) }; // runningboardd stopped it first, so none ever told
                    std::thread::sleep(std::time::Duration::from_millis(400));
                }
                return host(unsafe { libc::kill(pid, libc::SIGKILL) } as i64);
            }
            log(&format!("androk: guest aborted (namespace {}, code {:#x}): {why} [{at}]", a[if n == 521 { 0 } else { 1 }], a[if n == 521 { 1 } else { 2 }]));
            crate::ipc::task_end();
            unsafe { libc::_exit(134) }
        }
        427 => {
            // fsgetpath(buf, size, fsid, objid)
            let since = std::time::Instant::now();
            let p = crate::attrlist::find(fs(), a[3]);
            // It looked through folders: who asks for what, the first times.
            static TOLD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if since.elapsed().as_millis() >= 3 && TOLD.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 8 {
                log(&format!("androk: file {} took {} ms to find: {}{}", a[3], since.elapsed().as_millis(), p.as_ref().map_or("none".into(), |p| String::from_utf8_lossy(p)), super::frames(LAST.with(|l| l.get().2))));
            }
            let mut p = p.ok_or(2)?;
            p.push(0);
            if p.len() as u64 > a[1] { return Err(63); } // ENAMETOOLONG
            unsafe { std::ptr::copy_nonoverlapping(p.as_ptr(), a[0] as *mut u8, p.len()) };
            ok(p.len() as u64)
        }
        // Sessions and ids: one process group per program, led by itself.
        147 | 81 => ok(pid() as u64), // setsid, getpgrp
        // getpgid, getsid. shortcut: each process is a group and a session of its own, until a terminal's shell needs jobs.
        151 | 310 => match a[0] as i32 { 0 => ok(pid() as u64), p => crate::ipc::task_of(p).map_or(Err(3), |_| ok(p as u64)) },
        82 => ok(0),                              // setpgid
        50 => ok(0),                              // setlogin
        111 | 410 => super::signal::suspend(a[0] as u32),
        23 | 183 => { crate::ipc::set_uid(a[0] as u32); ok(0) } // setuid, seteuid
        181 | 182 => { crate::ipc::set_gid(a[0] as u32); ok(0) } // setgid, setegid
        126 => { if a[1] as i32 != -1 { crate::ipc::set_uid(a[1] as u32); } ok(0) } // setreuid
        127 => { if a[1] as i32 != -1 { crate::ipc::set_gid(a[1] as u32); } ok(0) } // setregid
        311 => ok(0), // settid
        36 => ok(0),                              // sync
        60 => ok(unsafe { libc::umask(a[0] as u32) } as u64),
        364 => ok(0),                             // lchown: files belong to Android's app user
        55 => { // reboot(howto, msg): launchd's panic path; log why and stop
            let m = cstr(a[1]).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
            log(&format!("androk: reboot {:#x}: {m}", a[0]));
            unsafe { libc::_exit(0) }
        }
        2 | 66 => super::proc::fork(), // fork, vfork
        59 => { // execve(path, argv, envp): posix_spawn with SETEXEC, no descriptor
            super::proc::execve([0, a[0], 0, a[1], a[2], 0, 0, 0], |p| fs().host(p, true)).and_then(ok)
        }
        286 => { let (u, g) = crate::ipc::creds(); put(a[0], u)?; put(a[1], g)?; ok(0) } // gettid: the thread's ids are the process's
        37 => { // kill(pid, sig): guest processes are host processes
            let p = a[0] as i32;
            if p == pid() as i32 || p == 0 { return super::signal::send(None, a[1]); }
            host(unsafe { libc::kill(host_pid(p), darwin::signal(a[1])) } as i64)
        }
        244 => ok(super::proc::posix_spawn(a, |p| fs().host(p, true))?),
        // Coalitions (after iDroid's bsd_misc.cpp): create hands out ids; nothing is accounted.
        458 => {
            // Unique across processes: the pid above a per-process count.
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(100);
            if a[0] == 1 && a[1] != 0 { put(a[1], (std::process::id() as u64) << 20 | NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))?; }
            ok(0)
        }
        _ if crate::names::bsd(n) == "persona" => crate::ipc::persona(&a).map(|v| (v, 0)),
        459 => { // coalition_info: names and efficiency are not kept; resource usage reads zeroes
            if a[0] == 1 && a[2] != 0 && a[3] != 0 { let n = unsafe { *(a[3] as *const u64) }.min(360); bytes(a[2], n).fill(0); }
            ok(0)
        }
        460 => ok(0), // necp_match_policy: no policy
        105 | 118 => ok(crate::net::option(fd, a[1] as i32, a[2] as i32, a[3], a[4], n == 118)?), // setsockopt, getsockopt
        // Extended attributes; options bit 1 is XATTR_NOFOLLOW.
        234 => getxattr(&fs().host(cstr(a[0])?, a[5] & 1 == 0)?, a[1], a[2], a[3], a[4]),
        235 => getxattr(&fd_path(fd)?, a[1], a[2], a[3], a[4]),
        240 => listxattr(&fs().host(cstr(a[0])?, a[3] & 1 == 0)?, a[1], a[2]),
        241 => listxattr(&fd_path(fd)?, a[1], a[2]),
        7 | 400 => { // wait4(pid, status, options, rusage): the same status bits as Linux
            let r = unsafe { libc::wait4(a[0] as i32, a[1] as *mut i32, a[2] as i32, std::ptr::null_mut()) };
            if r > 0 && a[3] != 0 { bytes(a[3], 144).fill(0); }
            if r > 0 { crate::ipc::reaped(r); }
            host(r as i64)
        }
        // A batch after iDroid's list: vectored I/O, poll/select, sockets, *at calls, xattr writes, ...
        120 | 411 => host(unsafe { libc::readv(fd, a[1] as _, a[2] as i32) } as i64),
        121 | 412 => {
            // os_log with OS_ACTIVITY_DT_MODE writes its lines to fd 2 this way
            if unsafe { super::OSLOG } && fd == 2 {
                let iov = unsafe { std::slice::from_raw_parts(a[1] as *const libc::iovec, (a[2] as usize).min(16)) };
                let text: String = iov.iter().map(|v| String::from_utf8_lossy(bytes(v.iov_base as u64, (v.iov_len as u64).min(600))).into_owned()).collect();
                if super::told(&text) { log(&format!("  stderr: {}", text.replace('\n', " "))); }
                return ok(iov.iter().map(|v| v.iov_len as u64).sum());
            }
            if fd < 3 && unsafe { super::ANDARIUM } {
                for v in unsafe { std::slice::from_raw_parts(a[1] as *const libc::iovec, (a[2] as usize).min(16)) } { printed(fd, bytes(v.iov_base as u64, v.iov_len as u64)); }
            }
            host(unsafe { libc::writev(fd, a[1] as _, a[2] as i32) } as i64)
        }
        540 | 542 => host(unsafe { libc::preadv(fd, a[1] as _, a[2] as i32, a[3] as i64) } as i64),
        541 | 543 => host(unsafe { libc::pwritev(fd, a[1] as _, a[2] as i32, a[3] as i64) } as i64),
        230 | 417 => {
            if a[0] != 0 && a[1] <= 65536 { super::kevent::waited((0..a[1]).map(|i| unsafe { *((a[0] + i * 8) as *const i32) })); }
            host(unsafe { libc::poll(a[0] as *mut libc::pollfd, a[1] as _, a[2] as i32) } as i64) // same bits below 0x40
        }
        93 | 407 => { // select: XNU's timeval is {i64 sec, i32 usec}
            super::kevent::waited(read_set(a[0], a[1]));
            let mut tv = libc::timeval { tv_sec: 0, tv_usec: 0 };
            let t = if a[4] == 0 { std::ptr::null_mut() } else {
                unsafe { tv.tv_sec = *(a[4] as *const i64); tv.tv_usec = *((a[4] + 8) as *const i32) as i64; }
                &mut tv as *mut libc::timeval
            };
            host(unsafe { libc::select(a[0] as i32, a[1] as _, a[2] as _, a[3] as _, t) } as i64)
        }
        // pselect: shortcut: the signal mask is not applied, as no signals are delivered yet.
        394 | 395 => { super::kevent::waited(read_set(a[0], a[1])); host(unsafe { libc::pselect(a[0] as i32, a[1] as _, a[2] as _, a[3] as _, a[4] as *const libc::timespec, std::ptr::null()) } as i64) }
        106 => { let r = crate::net::listen(fd, a[1] as i32); super::kevent::wake(); ok(r?) }
        134 => host(unsafe { libc::shutdown(fd, a[1] as i32) } as i64),
        135 => {
            let mut sv = [0i32; 2];
            if unsafe { libc::socketpair(a[0] as i32, a[1] as i32, a[2] as i32, sv.as_mut_ptr()) } < 0 { return Err(host_err()); }
            put(a[3], sv)?;
            ok(0)
        }
        131 => host(unsafe { libc::flock(fd, a[1] as i32) } as i64),
        408 => bsd(95, a),  // fsync_nocancel
        409 => bsd(98, a),  // connect_nocancel
        442 => bsd(6, a),   // guarded_close_np: guards are not kept
        441 => bsd(5, [a[0], a[3], a[4], 0, 0, 0, 0, 0]),       // guarded_open_np(path, guard, guardflags, flags, mode)
        485 => bsd(4, [a[0], a[2], a[3], 0, 0, 0, 0, 0]),       // guarded_write_np
        486 => bsd(154, [a[0], a[2], a[3], a[4], 0, 0, 0, 0]),  // guarded_pwrite_np
        487 => bsd(121, [a[0], a[2], a[3], 0, 0, 0, 0, 0]),     // guarded_writev_np
        444 => ok(0), // change_fdguard_np
        467 => chmod(Ok(&at(a[0], a[1], a[3] & 0x20 == 0)?), a[2]),
        466 => { let p = at(a[0], a[1], a[3] & 0x20 == 0)?; host(unsafe { libc::access(p.as_ptr(), a[2] as i32 & 7) } as i64) }
        34 => chflags(Ok(&path(a[0], true)?), a[1]),
        35 => chflags(Err(fd), a[1]),
        468 => ok(0), // fchownat: owners are not kept
        132 => { let p = path(a[0], true)?; host(unsafe { libc::mkfifo(p.as_ptr(), a[1] as u32) } as i64) }
        488 => { // renameatx_np: RENAME_SWAP (2), RENAME_EXCL (4) as renameat2's EXCHANGE, NOREPLACE
            let (f, t) = (at(a[0], a[1], false)?, at(a[2], a[3], false)?);
            let fl = (if a[4] & 2 != 0 { 2 } else { 0 }) | (if a[4] & 4 != 0 { 1 } else { 0 });
            moved(&f, &t, host(unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, f.as_ptr(), libc::AT_FDCWD, t.as_ptr(), fl) }))
        }
        462 | 517 => { // clonefileat, fclonefileat: a copy (CLONE_NOFOLLOW is 1)
            let (from, to) = if n == 462 { (at(a[0], a[1], a[4] & 1 == 0)?, at(a[2], a[3], false)?) }
                // By the descriptor: Biome clones a file it has already unlinked.
                else { (std::ffi::CString::new(format!("/proc/self/fd/{fd}")).unwrap(), at(a[1], a[2], false)?) };
            copy(&from, &to)
        }
        9 | 471 => { // link, linkat (AT_SYMLINK_FOLLOW is 0x40): a copy where Android refuses hard links
            let (from, to) = if n == 9 { (path(a[0], true)?, path(a[1], false)?) } else { (at(a[0], a[1], a[4] & 0x40 != 0)?, at(a[2], a[3], false)?) };
            if unsafe { libc::link(from.as_ptr(), to.as_ptr()) } == 0 { return ok(0); }
            match host_err() { 1 | 13 => copy(&from, &to), e => Err(e) }
        }
        236 | 237 => { // setxattr, fsetxattr(.., value, size, position, options): into the side directory
            let p = if n == 236 { fs().host(cstr(a[0])?, a[5] & 1 == 0)? } else { fd_path(fd)? };
            let d = xattr_dir(&p).ok_or(ENOTSUP)?;
            std::fs::create_dir_all(&d).map_err(|_| ENOTSUP)?;
            let name = String::from_utf8_lossy(cstr(a[1])?).replace('/', "%2F");
            std::fs::write(d.join(name), bytes(a[2], a[3])).map_err(|_| ENOTSUP)?;
            ok(0)
        }
        238 | 239 => { // removexattr, fremovexattr(.., name, options)
            let p = if n == 238 { fs().host(cstr(a[0])?, a[2] & 1 == 0)? } else { fd_path(fd)? };
            let name = String::from_utf8_lossy(cstr(a[1])?).replace('/', "%2F");
            std::fs::remove_file(xattrs_of(&p).ok_or(93)?.join(name)).map_err(|_| 93)?;
            ok(0)
        }
        79 => { let (_, g) = ipc::creds(); if a[0] > 0 && a[1] != 0 { put(a[1], g)?; } ok(1) } // getgroups: one
        80 | 243 | 285 | 354 | 358 | 203 | 204 | 250 | 482 | 178 | 179 | 180 | 100 => ok(0), // set*: kept nowhere; mlock, minherit; kdebug; getpriority 0
        165 => Err(ENOTSUP), // quotactl: APFS has none
        177 | 439 | 491 | 492 => Err(ENOTSUP), // kdebug_typefilter, kas_info, stackshots
        52 => { if a[0] != 0 { put(a[0], super::signal::pending())?; } ok(0) } // sigpending
        53 => super::signal::alt_stack(a[0], a[1], super::thread::me().map_or(0, |s| s.sp())),
        353 => { put(a[0], u32::MAX)?; ok(0) } // getauid: AU_DEFAUDITID
        357 => { if a[0] != 0 { bytes(a[0], a[1]).fill(0); } ok(0) } // getaudit_addr
        186 => { if a[1] != 0 { bytes(a[1], a[2]).fill(0); } ok(0) } // thread_selfcounts
        49 => { if a[0] != 0 && a[1] >= 5 { bytes(a[0], 5).copy_from_slice(b"root\0"); } ok(0) } // getlogin
        191 | 192 => ok(match a[1] { 1 => 32767, 2 | 4 => 255, 3 | 5 => 1024, 6 => 512, 7 | 8 => 1, _ => 0 }), // pathconf
        65 => host(unsafe { libc::msync(a[0] as _, a[1] as usize, (a[2] & 3) as i32 | if a[2] & 0x10 != 0 { libc::MS_SYNC } else { 0 }) } as i64),
        78 => { if a[2] != 0 { bytes(a[2], a[1].div_ceil(vm::PAGE)).fill(1); } ok(0) } // mincore: all resident
        // psynch: pthread mutexes with waiters and condition variables (after iDroid's bsd.cpp).
        306 | 307 => ok(super::rwlock::lock(n as usize - 306, &a)),
        308 => ok(super::rwlock::unlock(&a)),
        301 => { super::mutex::wait(a[0]); ok(0) }
        302 => { super::mutex::drop(a[0]); ok(0) }
        305 => { // cvwait(cv, lsgen, ugen, mutex, mugen, flags, sec, nsec): sleeps on U while it is ugen
            let u = cv_useq(a[0]);
            // Andarium tries the phone's video encoder before its machine starts, and gives it 300 s; it goes on without.
            let sec = if unsafe { super::ANDARIUM } && matches!(a[6], 298..=300) { 3 } else { a[6] };
            let ts = libc::timespec { tv_sec: sec as i64, tv_nsec: a[7] as i32 as i64 };
            if a[3] != 0 { super::mutex::drop(a[3]); } // the kernel hands a contended mutex on first
            let r = unsafe { libc::syscall(libc::SYS_futex, u, libc::FUTEX_WAIT, a[2] as u32, if a[6] != 0 || a[7] != 0 { &ts as *const _ } else { std::ptr::null() }, 0, 0) };
            if r != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ETIMEDOUT) { return Err(60); }
            Err(4) // EINTR: libpthread takes it for a wakeup and settles the sequence words itself
        }
        // cvsignal and cvbroad wake every waiter: a spurious wakeup is allowed, a lost one is not.
        303 | 304 => {
            if n == 304 && a[3] != 0 { tell_waiter(unsafe { &*(cv_useq(a[0]) as *const std::sync::atomic::AtomicU32) }, a[1] as u32, a[2] as u32); }
            unsafe { libc::syscall(libc::SYS_futex, cv_useq(a[0]), libc::FUTEX_WAKE, i32::MAX, 0, 0, 0) };
            ok(0)
        }
        312 => ok(0), // cvclrprepost
        // mach_eventlink_signal, _wait_until, _signal_wait_until: the count in the low 56 bits, a kern_return_t above.
        496 => ok(ipc::eventlink_signal(a[0] as u32) << 56),
        497 | 498 => {
            let (deadline, option) = if n == 498 { (a[3], a[5]) } else { (a[2], a[4]) };
            let ns = (deadline.saturating_sub(super::commpage::absolute_time()) as u128 * 125 / 3).min(i64::MAX as u128) as u64;
            let left = if option & 1 != 0 { Some(0) } else if deadline == 0 { None } else { Some(ns) }; // 1: do not wait
            let (r, count) = ipc::eventlink_wait(a[0] as u32, a[1], n == 498, left.map(std::time::Duration::from_nanos));
            ok(r << 56 | count & ((1 << 56) - 1))
        }
        117 => { if a[1] != 0 { bytes(a[1], 144).fill(0); } ok(0) } // getrusage: nothing counted
        // work_interval_ctl(op, id, params, len): a joinable work interval is a port (libdispatch's
        // workgroups trap "Invalid workgroup port" on a null one), as iDroid's bsd_misc.cpp.
        _ if crate::names::bsd(n) == "work_interval_ctl" => {
            static FLAGS: std::sync::Mutex<Vec<(u32, u32)>> = std::sync::Mutex::new(Vec::new());
            match a[0] {
                4 | 9 if a[2] == 0 || a[3] < 16 => Err(EINVAL), // struct work_interval_create_params {u64 id; u32 port, flags}
                4 => { // CREATE2
                    let p = bytes(a[2], 16);
                    let flags = u32::from_le_bytes(p[12..16].try_into().unwrap());
                    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
                    let id = (std::process::id() as u64) << 32 | NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) as u64;
                    let port = if flags & 1 != 0 { crate::ipc::new_port() } else { 0 }; // JOINABLE
                    if port != 0 { FLAGS.lock().unwrap().push((port, flags)); }
                    p[0..8].copy_from_slice(&id.to_le_bytes());
                    p[8..12].copy_from_slice(&port.to_le_bytes());
                    ok(0)
                }
                9 => { // GET_FLAGS: id is the port's name
                    let Some(&(_, flags)) = FLAGS.lock().unwrap().iter().find(|e| e.0 == a[1] as u32) else { return Err(EINVAL) };
                    let p = bytes(a[2], 16);
                    p[0..8].fill(0);
                    p[8..12].copy_from_slice(&(a[1] as u32).to_le_bytes());
                    p[12..16].copy_from_slice(&flags.to_le_bytes());
                    ok(0)
                }
                1 => Err(ENOTSUP), // CREATE: gone from XNU
                _ => ok(0), // DESTROY, NOTIFY, JOIN, SET_NAME, SET_WORKLOAD_ID
            }
        }
        // Asynchronous file I/O, done at once: AIO keeps each answer until aio_return.
        313 => aio(a[1], 95),
        318 => aio(a[0], 153),
        319 => aio(a[0], 154),
        320 => { // lio_listio(mode, list, count, sigevent)
            for &cb in bytes(a[1], a[2] * 8).chunks_exact(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect::<Vec<_>>().iter().filter(|cb| **cb != 0) {
                match bytes(cb + 72, 4)[0] { 1 => { aio(cb, 153)?; } 2 => { aio(cb, 154)?; } _ => {} } // aio_lio_opcode
            }
            ok(0)
        }
        314 => AIO.lock().unwrap().remove(&a[0]).ok_or(EINVAL).and_then(|r| ok(r.unwrap_or(u64::MAX))),
        317 => AIO.lock().unwrap().get(&a[0]).ok_or(EINVAL).and_then(|r| ok(r.err().unwrap_or(0) as u64)),
        315 | 421 => { // aio_suspend(list, count, timeout)
            let done = AIO.lock().unwrap();
            if bytes(a[0], a[1] * 8).chunks_exact(8).any(|b| done.contains_key(&u64::from_le_bytes(b.try_into().unwrap()))) { ok(0) } else { Err(EINVAL) }
        }
        316 => ok(1), // aio_cancel: AIO_ALLDONE
        534 => ok(ipc::available_memory()), // memorystatus_available_memory
        // Policy and accounting calls that change nothing here: iDroid answers them with 0 too.
        _ if ["memorystatus_control", "proc_rlimit_control", "process_policy", "proc_uuid_policy", "usrctl", "ledger",
            "vfs_purge", "sfi_ctl", "sfi_pidctl", "system_override", "telemetry", "log_data", "debug_syscall_reject",
            "debug_syscall_reject_config", "coalition_ledger", "objc_bp_assist_cfg_np", "pid_shutdown_sockets",
            "memorystatus_get_level", "record_system_event", "setpriority", "proc_trace_log"].contains(&crate::names::bsd(n)) => ok(0),
        _ => {
            log(&format!("androk: bsd {} ({n}) missing", crate::names::bsd(n)));
            Err(ENOSYS)
        }
    }
}

/// ULF_NO_ERRNO (0x01000000): the error comes back as a negative value, not with the carry flag.
/// A condition variable's U sequence word (its place depends on the cv's alignment bit).
fn cv_useq(cv: u64) -> *mut u32 {
    let bits = unsafe { ((cv + 12) as *const u32).read_unaligned() };
    (cv + if (bits >> 29) & 1 != 0 { 24 } else { 32 }) as *mut u32
}

/// A signal to one thread (pthread_cond_signal_thread_np: SwiftUI's lock between the main thread and the one that draws) comes
/// with U as it was, unlike the others. A waiter that had read U and did not sleep yet missed it, and both threads waited for good:
/// Camera did not leave its video and iOS's watchdog ended it. U goes on to the signaller's L first. After iDroid's bsd.cpp (GPL-3.0).
fn tell_waiter(u: &std::sync::atomic::AtomicU32, l: u32, mut seen: u32) {
    use std::sync::atomic::Ordering::SeqCst;
    let limit = l & !0xff;
    while (limit.wrapping_sub(seen) as i32) > 0 {
        match u.compare_exchange(seen, limit, SeqCst, SeqCst) { Ok(_) => return, Err(now) => seen = now }
    }
}

/// Waiters per unfair-lock address in this process.
static ULOCK_WAITERS: std::sync::Mutex<std::collections::BTreeMap<u64, i32>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

fn ulock_result(op: u64, err: i32) -> R {
    if err == 0 { ok(0) } else if op & 0x0100_0000 != 0 { ok((-(err as i64)) as u64) } else { Err(err) }
}

/// proc_info(callnum, pid, flavor, arg, buffer, size) about this process, laid out as XNU's
/// sys/proc_info.h (after iDroid's bsd_proc.cpp).
#[allow(static_mut_refs)]
/// Guest pid (launchd is 1) of a host pid.
fn guest_pid(host: i32) -> u32 { if host == ipc::init_pid() { 1 } else { host as u32 } }

/// Another process's pid, parent, user, group and executable path, from the shared task table
/// (the parent from Linux: /proc/<pid>/stat).
fn proc_of(p: u32) -> Option<(u32, u32, u32, u32, String)> {
    let host = host_pid(p as i32);
    let (_, uid, gid, exe) = ipc::tasks().into_iter().find(|t| t.0 == host)?;
    let stat = std::fs::read_to_string(format!("/proc/{host}/stat")).ok()?;
    let pp: i32 = stat.rsplit(')').next()?.split_whitespace().nth(1)?.parse().ok()?;
    Some((p, if p == 1 { 0 } else { guest_pid(pp) }, uid, gid, exe))
}

/// struct kinfo_proc (648 bytes on arm64) with what programs read: flags, state, pid, name,
/// credentials, parent. After iDroid's bsd_sysctl.cpp (GPL-3.0).
fn kinfo_proc(p: u32) -> Vec<u8> {
    let me = (p == pid()).then(|| { let (u, g) = ipc::creds(); (p, ppid(), u, g, unsafe { (*std::ptr::addr_of!(EXE)).clone() }) });
    let Some((p, pp, uid, gid, exe)) = me.or_else(|| proc_of(p)) else { return Vec::new() };
    let mut b = vec![0u8; 648];
    if let Some(t) = start_time(host_pid(p as i32)) { b[..16].copy_from_slice(&t); }
    let mut w = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    w(32, 4); // P_LP64
    w(40, p);
    for (at, v) in [(392, uid), (396, uid), (400, gid), (404, gid), (420, uid), (428, gid), (560, pp), (564, p)] { w(at, v); }
    b[36] = 2; // SRUN
    b[424] = 1; // one group
    let name = exe.rsplit('/').next().unwrap_or("").as_bytes();
    let n = name.len().min(16);
    b[243..243 + n].copy_from_slice(&name[..n]);
    b
}

fn proc_info(a: [u64; 8]) -> R {
    match (a[0], a[2]) {
        (2, 24 | 25) => return Err(ENOENT), // exit reasons: none kept, XNU's answer for a process without one (launchd accepts it)
        (15, _) => { ipc::set_dyld(a[4], a[5]); return ok(0); } // PROC_INFO_CALL_SET_DYLD_IMAGES
        // proc_can_use_foreground_hw (chronod asks for each widget): yes, and why (PROC_FGHW_OK).
        (12, _) => { if a[4] != 0 && a[5] >= 4 { bytes(a[4], 4).fill(0); } return ok(1); }
        (11, _) => return ok(0), // LISTCOALITIONS: none told
        (8, _) => return ipc::dirty_control(host_pid(a[1] as i32), a[2], a[3]).and_then(ok), // DIRTYCONTROL
        (7, _) => { // TERMINATE: the signal it sent
            let p = host_pid(a[1] as i32);
            let sig = ipc::terminate(p)?;
            log(&format!("androk: proc_terminate pid {p}: signal {sig}"));
            if unsafe { libc::kill(p, sig) } < 0 { return Err(host_err()); }
            return ok(sig as u64);
        }
        // PIDORIGINATORINFO: for whom this thread works. Nobody else, as without a voucher (ENOATTR).
        (10, 1 | 3) => return Err(93),
        (10, 2) => { if a[4] == 0 || a[5] < 4 { return Err(12); } bytes(a[4], 4).fill(0); return ok(4); } // not in the background
        (2, 28 | 29) => return ok(0), // LISTTHREADIDS, VMRTFAULTINFO (audiomxd): none told
        (2, 1) => return ok(0), // PIDLISTFDS (runningboardd, before it freezes a process, which we do not): none told
        (9, _) => return ok(0), // proc_pid_rusage: callers zero the buffer, so all-zero usage is left as is
        _ => {}
    }
    let (me, ppid, uid, gid, exe) = if a[0] == 2 && a[1] != 0 && a[1] as u32 != pid() {
        proc_of(a[1] as u32).ok_or(3)? // ESRCH
    } else {
        let (uid, gid) = crate::ipc::creds();
        (pid(), ppid(), uid, gid, unsafe { (*std::ptr::addr_of!(EXE)).clone() })
    };
    let (buf, cap) = (a[4], a[5] as usize);
    let out = |b: &[u8]| -> R {
        if buf == 0 || cap < b.len() { return Err(12); } // ENOMEM
        bytes(buf, b.len() as u64).copy_from_slice(b);
        ok(b.len() as u64)
    };
    let name = exe.rsplit('/').next().unwrap_or(&exe).as_bytes();
    let w = |b: &mut [u8], at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    let bsdinfo = |b: &mut [u8]| {
        for (i, v) in [0x10, 2, 0, me, ppid, uid, gid, uid, gid, uid, gid].into_iter().enumerate() { w(b, i * 4, v); }
        let n = name.len().min(15);
        b[48..48 + n].copy_from_slice(&name[..n]);
        let n = name.len().min(31);
        b[64..64 + n].copy_from_slice(&name[..n]);
        w(b, 100, me);
        if let Some(t) = start_time(host_pid(me as i32)) { b[120..136].copy_from_slice(&t); }
    };
    match (a[0], a[2]) {
        (1, _) => { // LISTPIDS: every live process
            let pids: Vec<u8> = ipc::tasks().iter().flat_map(|t| guest_pid(t.0).to_le_bytes()).collect();
            if buf == 0 { return ok(pids.len() as u64 + 64); }
            let n = pids.len().min(cap & !3);
            bytes(buf, n as u64).copy_from_slice(&pids[..n]);
            ok(n as u64)
        }
        (2, 3) => { let mut b = [0u8; 136]; bsdinfo(&mut b); out(&b) }
        (2, 2) => { let mut b = [0u8; 232]; bsdinfo(&mut b); b[136..144].copy_from_slice(&(1u64 << 32).to_le_bytes()); out(&b) }
        (2, 4) => { let mut b = [0u8; 96]; b[..8].copy_from_slice(&(1u64 << 32).to_le_bytes()); out(&b) }
        // proc_pidpath: XNU tells where the file is, without links. Sileo's root helper compares it with a real path.
        (2, 11) => { let mut p = fs().host(exe.as_bytes(), true).map_or(exe.as_bytes().to_vec(), |h| fs().guest(&h)); p.push(0); if cap < p.len() { return Err(12); } bytes(buf, p.len() as u64).copy_from_slice(&p); ok(0) }
        (2, 13) => {
            let mut b = [0u8; 64];
            for (i, v) in [me, ppid, me, 2].into_iter().enumerate() { w(&mut b, i * 4, v); }
            let n = name.len().min(15);
            b[16..16 + n].copy_from_slice(&name[..n]);
            for (i, v) in [0x10, uid, gid, uid, gid, uid, gid].into_iter().enumerate() { w(&mut b, 32 + i * 4, v); }
            out(&b)
        }
        (2, 17) => { let mut b = [0u8; 56]; b[16..24].copy_from_slice(&(me as u64).to_le_bytes()); b[24..32].copy_from_slice(&(ppid as u64).to_le_bytes()); w(&mut b, 32, 1); out(&b) }
        (2, 18) => { let mut b = [0u8; 192]; bsdinfo(&mut b); b[152..160].copy_from_slice(&(me as u64).to_le_bytes()); b[160..168].copy_from_slice(&(ppid as u64).to_le_bytes()); w(&mut b, 168, 1); out(&b) }
        (2, 30) => out(&2u32.to_le_bytes()), // PROC_PIDPLATFORMINFO: PLATFORM_IOS (after iDroid)
        (2, 20) => { let mut b = [0u8; 40]; b[0] = 1; b[8] = 2; out(&b) } // PROC_PIDCOALITIONINFO: resource and jetsam coalitions (after iDroid)
        (5, _) => ok(0), // setcontrol (thread name, ...): nothing kept
        (c, f) => { log(&format!("androk: proc_info call {c} flavor {f} missing")); Err(ENOTSUP) }
    }
}

/// POSIX named semaphores (after iDroid's bsd_fs.cpp): a counter in a file beside the shm_open
/// objects, waited on with a shared futex. The guest's sem_t* is the descriptor.
/// sem_open 268, sem_close 269, sem_unlink 270, sem_wait 271, sem_trywait 272, sem_post 273,
/// sem_wait_nocancel 420.
fn posix_sem(n: u64, a: [u64; 8]) -> R {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    if n == 268 || n == 270 {
        let name: Vec<u8> = cstr(a[0])?.iter().map(|&c| if c == b'/' { b'_' } else { c }).collect();
        let dir = fs().root.join("private/var/run/shm");
        let _ = std::fs::create_dir_all(&dir);
        let mut file = b"sem-".to_vec();
        file.extend_from_slice(&name);
        let hp = dir.join(std::ffi::OsStr::from_bytes(&file));
        let c = std::ffi::CString::new(hp.as_os_str().as_bytes()).map_err(|_| EINVAL)?;
        if n == 270 { return host(unsafe { libc::unlink(c.as_ptr()) } as i64); }
        let (creat, excl) = (a[1] & 0x200 != 0, a[1] & 0x800 != 0); // O_CREAT, O_EXCL as XNU numbers them
        let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
        if fd >= 0 && creat && excl { unsafe { libc::close(fd) }; return Err(17); } // EEXIST
        if fd >= 0 || !creat { return host(fd as i64); }
        // Made under a private name and renamed in place once its value is in, so nobody opens a
        // semaphore without one; a lost race opens the winner's.
        let tmp = std::ffi::CString::new(format!("{}.{}", hp.display(), unsafe { libc::getpid() })).map_err(|_| EINVAL)?;
        let t = unsafe { libc::open(tmp.as_ptr(), libc::O_RDWR | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC, 0o666) };
        if t < 0 { return Err(host_err()); }
        let v = (a[3] as u32).to_le_bytes();
        let ok = unsafe { libc::pwrite(t, v.as_ptr() as _, 4, 0) == 4 && libc::ftruncate(t, 4096) == 0 };
        if ok && unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, tmp.as_ptr(), libc::AT_FDCWD, c.as_ptr(), 1) } == 0 { return ok_fd(t); }
        unsafe { libc::close(t); libc::unlink(tmp.as_ptr()) };
        return host(unsafe { libc::open(c.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) } as i64);
    }
    if n == 269 { return host(unsafe { libc::close(a[0] as i32) } as i64); }
    let m = unsafe { libc::mmap(std::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, a[0] as i32, 0) };
    if m == libc::MAP_FAILED { return Err(EINVAL); }
    let w = unsafe { AtomicU32::from_ptr(m as *mut u32) };
    let r = match n {
        273 => { w.fetch_add(1, SeqCst); crate::shm::wake_all(w); Ok(0) }
        _ => loop {
            let v = w.load(SeqCst);
            if v > 0 { if w.compare_exchange(v, v - 1, SeqCst, SeqCst).is_ok() { break Ok(0); } continue; }
            if n == 272 { break Err(35); } // EAGAIN
            crate::shm::wait(w, 0, None);
        },
    };
    unsafe { libc::munmap(m, 4096) };
    r.and_then(ok)
}

fn ok_fd(fd: i32) -> R { ok(fd as u64) }

/// Tells who holds a record lock that a thread is refused again and again: SQLite gives up after ten seconds of it
/// ("locking protocol"), and its program may end then.
fn lock_refused(fd: i32, mut fl: libc::flock, lc: i32, refused: bool) {
    thread_local!(static LAST: std::cell::Cell<(i64, u32)> = const { std::cell::Cell::new((0, 0)) }); // the first byte, and how often
    let (at, n) = LAST.get();
    if refused { LAST.set((fl.l_start as i64, if at == fl.l_start as i64 { n + 1 } else { 1 })); } else if at == fl.l_start as i64 { LAST.set((0, 0)); }
    if LAST.get().1 != 64 || !refused { return; }
    let get = if lc == libc::F_SETLK { libc::F_GETLK } else { libc::F_OFD_GETLK };
    if unsafe { libc::fcntl(fd, get, &mut fl) } < 0 { return; }
    let path = std::fs::read_link(format!("/proc/self/fd/{fd}")).unwrap_or_default();
    log(&format!("androk: a lock of {} was refused 64 times: bytes {}+{} are held by pid {} (-1: by an open file), type {}", path.display(), fl.l_start, fl.l_len, fl.l_pid, fl.l_type));
}

/// What Andarium says goes into our log too: why its machine did not start, and what its Linux prints.
/// shortcut: at most 6000 lines a run, so that a talking Linux does not fill the log
fn printed(fd: i32, text: &[u8]) {
    static LEFT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(6000);
    for l in String::from_utf8_lossy(&text[..text.len().min(4096)]).lines().filter(|l| !l.trim().is_empty()) {
        if LEFT.fetch_update(std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed, |n| n.checked_sub(1)).is_err() { return; }
        log(&format!("  says {fd}: {l}"));
    }
}

fn fcntl(fd: i32, cmd: i32, arg: u64) -> R {
    match cmd {
        63 => ok(4), // F_GETPROTECTIONCLASS: class D, no data protection (after iDroid)
        95 | 96 => ok(0), // F_SETCONFINED, F_GETCONFINED: the descriptor stays in this process anyway
        // Record locks: F_GETLK, F_SETLK, F_SETLKW, F_SETLKWTIMEOUT and their open-file (OFD)
        // forms, with XNU's struct flock (start, len, pid, type, whence) and lock types.
        7..=10 | 90..=93 => {
            let d = bytes(arg, 24);
            let (start, len) = (i64::from_le_bytes(d[0..8].try_into().unwrap()), i64::from_le_bytes(d[8..16].try_into().unwrap()));
            let (ty, whence) = (i16::from_le_bytes([d[20], d[21]]), i16::from_le_bytes([d[22], d[23]]));
            let mut fl: libc::flock = unsafe { std::mem::zeroed() };
            fl.l_type = match ty { 1 => libc::F_RDLCK, 3 => libc::F_WRLCK, _ => libc::F_UNLCK } as i16;
            (fl.l_whence, fl.l_start, fl.l_len) = (whence, start as _, len as _);
            // shortcut: the timeout forms (10, 93) wait without a limit
            let lc = match cmd { 7 => libc::F_GETLK, 92 => libc::F_OFD_GETLK, 8 => libc::F_SETLK, 90 => libc::F_OFD_SETLK, 9 | 10 => libc::F_SETLKW, _ => libc::F_OFD_SETLKW };
            let e = (unsafe { libc::fcntl(fd, lc, &mut fl) } < 0).then(host_err);
            if (lc == libc::F_SETLK || lc == libc::F_OFD_SETLK) && ty != 2 { lock_refused(fd, fl, lc, e == Some(35)); }
            if let Some(e) = e { return Err(e); }
            if lc == libc::F_GETLK || lc == libc::F_OFD_GETLK {
                let ty = match fl.l_type as i32 { libc::F_RDLCK => 1i16, libc::F_WRLCK => 3, _ => 2 };
                let d = bytes(arg, 24);
                d[0..8].copy_from_slice(&(fl.l_start as i64).to_le_bytes());
                d[8..16].copy_from_slice(&(fl.l_len as i64).to_le_bytes());
                d[16..20].copy_from_slice(&fl.l_pid.to_le_bytes());
                d[20..22].copy_from_slice(&ty.to_le_bytes());
                d[22..24].copy_from_slice(&fl.l_whence.to_le_bytes());
            }
            ok(0)
        }
        0 => host(unsafe { libc::fcntl(fd, libc::F_DUPFD, arg as i32) } as i64),
        67 => host(unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, arg as i32) } as i64),
        1 => host(unsafe { libc::fcntl(fd, libc::F_GETFD) } as i64),
        2 => host(unsafe { libc::fcntl(fd, libc::F_SETFD, arg as i32) } as i64),
        3 => host(unsafe { libc::fcntl(fd, libc::F_GETFL) } as i64).map(|(v, _)| (v & 3 | (v as i32 & libc::O_NONBLOCK != 0) as u64 * 4 | (v as i32 & libc::O_APPEND != 0) as u64 * 8, 0)),
        // The flags that may change: O_NONBLOCK, O_APPEND.
        4 => {
            let now = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if now < 0 { return Err(host_err()); }
            const MAY: i32 = libc::O_NONBLOCK | libc::O_APPEND;
            host(unsafe { libc::fcntl(fd, libc::F_SETFL, now & !MAY | darwin::open_flags(arg) & MAY) } as i64)
        }
        50 => {
            // F_GETPATH: the guest path of the open file.
            let host = std::fs::read_link(format!("/proc/self/fd/{fd}")).map_err(|_| EBADF)?;
            let mut g = fs().guest(&host);
            g.push(0);
            bytes(arg, g.len() as u64).copy_from_slice(&g);
            ok(0)
        }
        97 => {
            // F_ADDFILESIGS_RETURN: the signature covers the whole file (fs_file_start <- size).
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe { libc::fstat(fd, &mut st) } == 0 && arg != 0 { put(arg, st.st_size as u64)?; }
            ok(0)
        }
        48 | 59 | 61 | 83 | 98 | 104 => ok(0), // F_NOCACHE, signatures (F_ADDSIGS ...), F_CHECK_LV
        42 => { // F_PREALLOCATE: nothing reserved ahead; fst_bytesalloc <- fst_length
            if arg != 0 { let len = unsafe { *((arg + 16) as *const u64) }; put(arg + 24, len)?; }
            ok(0)
        }
        99 => { // F_PUNCHHOLE: struct fpunchhole { flags, reserved, i64 offset, i64 length }
            let d = bytes(arg, 24);
            let n = |i: usize| i64::from_le_bytes(d[i..i + 8].try_into().unwrap());
            if n(0) as u32 != 0 || n(8) < 0 || n(16) <= 0 { return Err(EINVAL); }
            host(unsafe { libc::fallocate(fd, libc::FALLOC_FL_PUNCH_HOLE | libc::FALLOC_FL_KEEP_SIZE, n(8) as _, n(16) as _) } as i64)
        }
        44 | 68 | 76 => ok(0), // F_RDADVISE, F_SETSTATICCONTENT (CoreMedia's caches), F_SINGLE_WRITER: hints
        45 | 51 | 64 | 85 | 101 => ok(0), // F_RDAHEAD, F_FULLFSYNC, F_SETPROTECTIONCLASS (no classes), F_BARRIERFSYNC, F_SPECULATIVE_READ
        73 | 74 => ok(cmd as u64 & 1 ^ 1), // F_SETNOSIGPIPE, F_GETNOSIGPIPE: always so (signal.rs)
        _ => { log(&format!("androk: fcntl {cmd} missing")); Err(EINVAL) }
    }
}

#[cfg(test)]
mod xattr_tests {
    #[test]
    fn a_library_learns_what_the_processor_can() {
        for n in ["AdvSIMD", "arm.FEAT_RDM", "arm.FEAT_AES", "arm.FEAT_PMULL", "arm.FEAT_SHA256"] {
            assert_eq!(super::sysctl_name(format!("hw.optional.{n}").as_bytes()).map(|v| v.len()), Some(4), "{n}");
        }
        assert_eq!(super::sysctl_mib(&[6, 16]), Some(super::i64v(128)));
    }

    #[test]
    fn limits_a_program_counts_with_are_numbers() {
        let get = |r: u64| { let mut l = [0u64; 2]; super::bsd(194, [r, l.as_mut_ptr() as u64, 0, 0, 0, 0, 0, 0]).map(|_| l) };
        assert!(get(0).is_ok_and(|l| l == [u64::MAX >> 1; 2]));
        let files = get(8).ok().unwrap();
        assert!(files[0] < 1 << 32 && get(0x1008).is_ok_and(|l| l == files));
        assert!(get(9).is_err());
    }

    #[test]
    fn a_punched_hole_reads_zero_and_keeps_the_size() {
        use std::os::fd::AsRawFd;
        let p = std::env::temp_dir().join(format!("androk-hole-{}", std::process::id()));
        std::fs::write(&p, vec![7u8; 16384]).unwrap();
        let f = std::fs::File::options().write(true).open(&p).unwrap();
        let hole = |at: i64, len: i64| super::fcntl(f.as_raw_fd(), 99, [0i64, at, len].as_ptr() as u64);
        assert!(hole(4096, 8192).is_ok() && hole(4096, 0).is_err());
        let now = std::fs::read(&p).unwrap();
        assert!(now.len() == 16384 && now[4096..12288].iter().all(|&b| b == 0) && now[4095] == 7 && now[12288] == 7);
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn a_data_vault_stays_one() {
        let d = std::env::temp_dir().join(format!("androk-vault-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = std::ffi::CString::new(d.to_str().unwrap()).unwrap();
        let seen = || { use std::os::unix::fs::MetadataExt; crate::darwin::mode_flags(std::fs::metadata(&d).unwrap().mode()) };
        super::chflags(Ok(&p), 0x80).unwrap();
        super::chmod(Ok(&p), 0o755).unwrap();
        assert_eq!(seen(), (0o40755, 0x80));
        super::chflags(Ok(&p), 0).unwrap();
        assert_eq!(seen(), (0o40755, 0));
        std::fs::remove_dir(&d).unwrap();
    }

    #[test]
    fn sidecar_values_are_found_up_the_tree() {
        let root = std::env::temp_dir().join(format!("androk-xa-{}", std::process::id()));
        let file = root.join("System/a.plist");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"x").unwrap();
        let side = root.join(".androk-xattr/System/a.plist");
        std::fs::create_dir_all(&side).unwrap();
        std::fs::write(side.join("com.apple.cs.CodeDirectory"), b"cd").unwrap();
        assert_eq!(super::xattrs_of(&file), Some(side.clone()));
        let name = std::ffi::CString::new("com.apple.cs.CodeDirectory").unwrap();
        assert_eq!(super::getxattr(&file, name.as_ptr() as u64, 0, 0, 0), Ok((2, 0)));
        let mut buf = [0u8; 2];
        assert_eq!(super::getxattr(&file, name.as_ptr() as u64, buf.as_mut_ptr() as u64, 2, 0), Ok((2, 0)));
        assert_eq!(&buf, b"cd");
        let other = std::ffi::CString::new("none").unwrap();
        assert_eq!(super::getxattr(&file, other.as_ptr() as u64, 0, 0, 0), Err(93));
        let mut names = [0u8; 64];
        assert_eq!(super::listxattr(&file, names.as_mut_ptr() as u64, 64), Ok((27, 0)));
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod call_tests {
    #[test]
    fn a_signal_to_one_thread_is_seen_by_one_not_asleep_yet() {
        let after = |u: u32, l: u32, seen: u32| { let u = u.into(); super::tell_waiter(&u, l, seen); u.into_inner() };
        assert_eq!(after(0x100, 0x203, 0x100), 0x200); // was left as it was: the waiter slept on it for good
        assert_eq!(after(0x200, 0x303, 0x100), 0x300); // another signal came between
        assert_eq!(after(0x400, 0x303, 0x100), 0x400); // never back
        assert_eq!(after(0xffff_ff00, 0x103, 0xffff_ff00), 0x100); // round the end
    }

    #[test]
    fn a_thread_that_waits_for_a_lock_stands_still() {
        let took = |option: u64, time: u64| { let t = std::time::Instant::now(); super::mach(61, [0, option, time, 0, 0, 0, 0, 0]); t.elapsed().as_micros() };
        assert!(took(5, 3) >= 3000 && took(2, 3) >= 3000 && took(3, 900) >= 900);
        assert_eq!((super::mach(59, [0; 8]), super::mach(60, [0; 8])), (0, 0));
    }

    #[test]
    fn what_changes_in_the_files_app_reaches_fseventsd() {
        let root = std::env::temp_dir().join(format!("androk-news-{}", std::process::id()));
        let dir = "/private/var/mobile/Containers/Shared/AppGroup/A/File Provider Storage";
        for d in [&dir[1..], "private/var/db"] { std::fs::create_dir_all(root.join(d)).unwrap(); }
        super::init(crate::path::Fs::new(root.clone()), String::new());
        let reader = crate::fsevents::open(&root) as u64;
        let name = |n: &str| std::ffi::CString::new(format!("{dir}/{n}")).unwrap();
        let (a, b, f) = (name("a"), name("b"), name("f"));
        let call = |n: u64, x: u64, y: u64, z: u64| super::bsd(n, [x, y, z, 0, 0, 0, 0, 0]).unwrap().0;
        call(136, a.as_ptr() as u64, 0o755, 0); // mkdir
        call(128, a.as_ptr() as u64, b.as_ptr() as u64, 0); // rename
        let elsewhere = c"/private/var/elsewhere".as_ptr() as u64;
        call(136, elsewhere, 0o755, 0); // no event
        call(128, elsewhere, name("c").as_ptr() as u64, 0); // moved in, as the Files app does with a new folder
        let new = call(5, f.as_ptr() as u64, 0x201, 0o644); // open(O_CREAT | O_WRONLY)
        call(6, new, 0, 0); // close
        call(6, call(5, f.as_ptr() as u64, 0, 0), 0, 0); // no event: only read
        call(10, f.as_ptr() as u64, 0, 0); // unlink
        let mut to = vec![0u8; 0x8000];
        let n = call(3, reader, to.as_mut_ptr() as u64, to.len() as u64) as usize;
        let at = |i: usize| u16::from_le_bytes([to[i], to[i + 1]]) as usize;
        let (mut kinds, mut i) = (Vec::new(), 0);
        while i < n {
            kinds.push(to[i] as u32);
            i += 8;
            while at(i) != 0xb33f { i += 4 + at(i + 2); }
            i += 2;
        }
        use crate::fsevents::*;
        assert_eq!(kinds, [FOLDER, RENAMED, RENAMED, CREATED, WRITTEN, DELETED]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_file_event_log_opens_and_stays_silent() {
        let log = super::bsd(5, [c"/dev/fsevents".as_ptr() as u64, 0, 0, 0, 0, 0, 0, 0]).unwrap().0;
        let mut fd = -1i32;
        let clone = [0u64, 4096 << 32 | 13, &mut fd as *mut i32 as u64];
        super::bsd(54, [log, 0x8018_7301, clone.as_ptr() as u64, 0, 0, 0, 0, 0]).unwrap();
        let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        assert!(fd > 2 && unsafe { libc::poll(&mut p, 1, 0) } == 0);
        let mut last = 7u64;
        super::bsd(54, [fd as u64, 0x4008_7367, &mut last as *mut u64 as u64, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(last, 0);
    }

    #[test]
    fn a_program_knows_when_it_started() {
        let started = super::start_time(std::process::id() as i32).unwrap();
        let word = |i: usize| i64::from_le_bytes(started[i..i + 8].try_into().unwrap());
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        assert!((now - 600..=now + 1).contains(&word(0)) && (0..1_000_000).contains(&word(8)), "{started:?} at {now}");
    }

    #[test]
    fn a_file_ends_in_zeroes_and_jit_memory_is_shared() {
        use std::os::fd::AsRawFd;
        let path = std::env::temp_dir().join(format!("androk-map-{}", std::process::id()));
        std::fs::write(&path, vec![7u8; 5000]).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let (at, _) = super::mmap([0, 0x8000, 1, 2, file.as_raw_fd() as u64, 0, 0, 0]).unwrap(); // PROT_READ, MAP_PRIVATE
        let page = unsafe { std::slice::from_raw_parts(at as *const u8, 0x4000) };
        assert!(page[..5000].iter().all(|&b| b == 7) && page[5000..].iter().all(|&b| b == 0));
        std::fs::remove_file(&path).unwrap();
        let (jit, _) = super::mmap([0, 0x8000, 7, 0x1802, u64::MAX, 0, 0, 0]).unwrap(); // RWX, MAP_JIT | MAP_ANON | MAP_PRIVATE
        let rights = |at: u64| {
            let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
            let line = maps.lines().find(|l| l.starts_with(&format!("{at:x}-")) || l.starts_with(&format!("{at:08x}-"))).unwrap();
            line.split_whitespace().nth(1).unwrap().to_string()
        };
        assert_eq!(rights(jit), "rwxs");
        assert_eq!(super::mach(14, [0, jit + 0x3ffc, 8, 0, 1, 0, 0, 0]), 0); // vm_protect: both pages that the 8 bytes touch
        assert_eq!(rights(jit), "r--s");
        assert_eq!(unsafe { std::ptr::read_volatile((jit + 0x4000) as *const u8) }, 0);
        assert_eq!(super::mach(14, [0, jit + 0x7f00, 8, 0, 0x13, 0, 0, 0]), 0); // read, write, VM_PROT_COPY
        unsafe { std::ptr::write_volatile((jit + 0x7f00) as *mut u8, 1) };
    }
}
