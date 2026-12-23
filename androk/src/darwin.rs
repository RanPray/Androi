//! What differs between XNU's and Linux's system call ABI: error numbers, open flags, struct stat.

/// Linux errno to XNU errno (the same below 35, except EAGAIN).
pub fn errno(e: i32) -> i32 {
    match e {
        11 => 35,  // EAGAIN
        35 => 11,  // EDEADLK
        36 => 63,  // ENAMETOOLONG
        37 => 77,  // ENOLCK
        38 => 78,  // ENOSYS
        39 => 66,  // ENOTEMPTY
        40 => 62,  // ELOOP
        61 => 96,  // ENODATA -> ENODATA
        62 => 60,  // ETIME -> ETIMEDOUT
        75 => 84,  // EOVERFLOW
        84 => 92,  // EILSEQ
        // The sockets' errors, ENOTSOCK to ENETRESET and the rest, in both orders.
        88..=94 => e - 50,
        95 => 45,  // EOPNOTSUPP
        96..=107 => e - 50,
        110 => 60, // ETIMEDOUT
        111 => 61, // ECONNREFUSED
        112 => 64, // EHOSTDOWN
        113 => 65, // EHOSTUNREACH
        114 => 37, // EALREADY
        115 => 36, // EINPROGRESS
        116 => 70, // ESTALE
        125 => 89, // ECANCELED
        e => e,
    }
}

pub const ENOENT: i32 = 2;
pub const ELOOP: i32 = 62;
pub const EBADF: i32 = 9;
pub const EFAULT: i32 = 14;
pub const EINVAL: i32 = 22;
pub const ENOTTY: i32 = 25;
pub const ENOTSUP: i32 = 45;
pub const ENOSYS: i32 = 78;

/// XNU open(2) flags to Linux's.
pub fn open_flags(f: u64) -> i32 {
    let mut o = (f & 3) as i32;
    for (x, l) in [(0x4, libc::O_NONBLOCK), (0x8, libc::O_APPEND), (0x200, libc::O_CREAT), (0x400, libc::O_TRUNC), (0x800, libc::O_EXCL),
        (0x100, libc::O_NOFOLLOW), (0x2_0000, libc::O_NOCTTY), (0x10_0000, libc::O_DIRECTORY), (0x100_0000, libc::O_CLOEXEC)] {
        if f & x != 0 { o |= l; }
    }
    o
}

/// A directory's UF_DATAVAULT is its set-user-ID bit here, which means nothing on one: each stat brings
/// the flag along. No other file flag is kept.
pub const UF_DATAVAULT: u32 = 0x80;
pub const VAULT: u32 = 0o4000;
/// The file has a document id (attrlist.rs).
pub const UF_TRACKED: u32 = 0x40;
/// A mode as the guest sees it, and the file's flags.
pub fn mode_flags(mode: u32) -> (u32, u32) {
    if mode & (libc::S_IFMT | VAULT) == libc::S_IFDIR | VAULT { (mode & !VAULT, UF_DATAVAULT) } else { (mode, 0) }
}

/// struct stat64 of XNU (144 bytes) from Linux's.
pub fn stat64(s: &libc::stat) -> [u8; 144] {
    let mut b = [0u8; 144];
    let mut put = |o: usize, v: &[u8]| b[o..o + v.len()].copy_from_slice(v);
    // One volume: st_dev is the device getattrlist and statfs give (attrlist.rs FSID), so
    // LaunchServices finds each file's volume.
    let _ = s.st_dev;
    put(0, &0x0100_0001i32.to_le_bytes());
    let (mode, flags) = mode_flags(s.st_mode);
    put(4, &(mode as u16).to_le_bytes());
    put(116, &flags.to_le_bytes());
    put(6, &(s.st_nlink as u16).to_le_bytes());
    put(8, &(s.st_ino as u64).to_le_bytes());
    // Files of the app's own host user are the system's: root and wheel.
    // shortcut: /var/mobile reads as root too; give it uid 501 when a daemon checks its owner.
    let own = s.st_uid == unsafe { libc::getuid() };
    put(16, &(if own { 0 } else { s.st_uid as u32 }).to_le_bytes());
    put(20, &(if own { 0 } else { s.st_gid as u32 }).to_le_bytes());
    put(24, &(s.st_rdev as i32).to_le_bytes());
    for (o, sec, ns) in [(32, s.st_atime, s.st_atime_nsec), (48, s.st_mtime, s.st_mtime_nsec), (64, s.st_ctime, s.st_ctime_nsec), (80, s.st_mtime, s.st_mtime_nsec)] {
        put(o, &(sec as i64).to_le_bytes());
        put(o + 8, &(ns as i64).to_le_bytes());
    }
    put(96, &(s.st_size as i64).to_le_bytes());
    put(104, &(s.st_blocks as i64).to_le_bytes());
    put(112, &(s.st_blksize as i32).to_le_bytes());
    b
}

#[cfg(test)]
mod tests {
    #[test]
    fn conversions() {
        assert_eq!(super::errno(11), 35);
        assert_eq!(super::errno(2), 2);
        assert_eq!(super::open_flags(0x601), libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC);
        let mut s: libc::stat = unsafe { std::mem::zeroed() };
        s.st_mode = 0o100644;
        s.st_size = 42;
        let b = super::stat64(&s);
        assert_eq!(u16::from_le_bytes([b[4], b[5]]), 0o100644);
        assert_eq!((b[96], b[116]), (42, 0));
        s.st_mode = 0o044700;
        let b = super::stat64(&s);
        assert_eq!((u16::from_le_bytes([b[4], b[5]]), b[116]), (0o040700, 0x80));
    }
}

/// A Darwin signal number as Linux numbers it (0 stays 0, for existence checks).
pub fn signal(s: u64) -> i32 {
    use libc::*;
    const MAP: [i32; 32] = [0, SIGHUP, SIGINT, SIGQUIT, SIGILL, SIGTRAP, SIGABRT, SIGSYS /* EMT */, SIGFPE, SIGKILL, SIGBUS, SIGSEGV, SIGSYS, SIGPIPE, SIGALRM, SIGTERM,
        SIGURG, SIGSTOP, SIGTSTP, SIGCONT, SIGCHLD, SIGTTIN, SIGTTOU, SIGIO, SIGXCPU, SIGXFSZ, SIGVTALRM, SIGPROF, SIGWINCH, SIGPWR /* INFO */, SIGUSR1, SIGUSR2];
    MAP.get(s as usize).copied().unwrap_or(s as i32)
}
