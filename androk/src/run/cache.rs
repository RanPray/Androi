//! The dyld shared cache of the OS cryptex, mapped at its own addresses in every process, as XNU's
//! shared region. The thread-pointer reads in its code are rewritten once, in the files themselves
//! (a marker records it), so each process maps clean file pages that the host shares between them.
//! After iDroid's kernel/loader.cpp (GPL-3.0): mappings, the dynamic region.

use super::{log, vm};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Where the cache starts (0 when this root has none), for shared_region_check_np.
pub static BASE: AtomicU64 = AtomicU64::new(0);
pub const DIR: &str = "System/Cryptexes/OS/System/Library/Caches/com.apple.dyld";
const MAIN: &str = "dyld_shared_cache_arm64e";

struct Mapping { addr: u64, size: u64, off: u64, prot: u32 }

fn le32(b: &[u8], o: usize) -> u32 { u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) }
fn le64(b: &[u8], o: usize) -> u64 { u64::from_le_bytes(b[o..o + 8].try_into().unwrap()) }

fn mappings(f: &std::fs::File) -> Option<(Vec<u8>, Vec<Mapping>)> {
    let mut h = vec![0u8; 0x400];
    f.read_exact_at(&mut h, 0).ok()?;
    if &h[..7] != b"dyld_v1" { return None; }
    let (mo, mc) = (le32(&h, 0x10) as u64, le32(&h, 0x14) as u64);
    let mut m = vec![0u8; (mc * 32) as usize];
    f.read_exact_at(&mut m, mo).ok()?;
    Some((h, m.chunks(32).map(|c| Mapping { addr: le64(c, 0), size: le64(c, 8), off: le64(c, 16), prot: le32(c, 28) }).collect()))
}

/// The cache's files: the main one first, then its subcaches.
fn files(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(MAIN)
            && ![".atlas", ".symbols", ".map", ".json"].iter().any(|s| n.ends_with(s))))
        .collect();
    v.sort_by_key(|p| p.file_name().map(|n| n != MAIN));
    v
}

/// Rewrites the executable mappings of every cache file in place, once.
fn patch(dir: &Path, pac: bool) -> Result<(), String> {
    let marker = dir.join(format!(".androk-rewritten-{}", if pac { "pac" } else { "nopac" }));
    if marker.exists() { return Ok(()); }
    let t = std::time::Instant::now();
    let mut n = 0;
    for p in files(dir) {
        let f = std::fs::OpenOptions::new().read(true).write(true).open(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let Some((_, maps)) = mappings(&f) else { continue };
        for m in maps.iter().filter(|m| m.prot & 4 != 0 && m.size > 0) {
            let r = unsafe { libc::mmap(std::ptr::null_mut(), m.size as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, std::os::fd::AsRawFd::as_raw_fd(&f), m.off as i64) };
            if r == libc::MAP_FAILED { return Err(format!("{}: {}", p.display(), std::io::Error::last_os_error())); }
            n += crate::rewrite::code(unsafe { std::slice::from_raw_parts_mut(r as *mut u32, (m.size / 4) as usize) }, pac);
            unsafe { libc::msync(r, m.size as usize, libc::MS_SYNC); libc::munmap(r, m.size as usize); }
        }
    }
    std::fs::write(&marker, b"").map_err(|e| e.to_string())?;
    log(&format!("androk: shared cache: {n} code words rewritten in {:?}", t.elapsed()));
    Ok(())
}

/// Maps the cache under `root` (if any). Returns the end of the shared region.
pub fn map(root: &Path, pac: bool) -> Result<u64, String> {
    let dir = root.join(DIR);
    if !dir.join(MAIN).is_file() { return Ok(0); }
    patch(&dir, pac)?;
    let mut base = 0;
    let mut hdr = Vec::new();
    for (i, p) in files(&dir).into_iter().enumerate() {
        let f = std::fs::File::open(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let Some((h, maps)) = mappings(&f) else { continue };
        for m in &maps {
            if !vm::inside(m.addr, m.size) { return Err(format!("cache mapping {:#x} outside the guest", m.addr)); }
            let prot = (m.prot & 7) as i32;
            let r = unsafe { libc::mmap(m.addr as _, m.size as usize, prot, libc::MAP_PRIVATE | libc::MAP_FIXED, std::os::fd::AsRawFd::as_raw_fd(&f), m.off as i64) };
            if r == libc::MAP_FAILED { return Err(format!("map {} at {:#x}: {}", p.display(), m.addr, std::io::Error::last_os_error())); }
            if i == 0 && (base == 0 || m.addr < base) { base = m.addr; }
        }
        if i == 0 { hdr = h; }
    }
    if base == 0 { return Ok(0); }
    let size = le64(&hdr, 0xE8); // sharedRegionSize
    dynamic_region(&dir, &hdr, base)?;
    BASE.store(base, Relaxed);
    log(&format!("androk: shared cache at {base:#x}, {size:#x} bytes"));
    Ok(base + size)
}

/// The dynamic region after the cache: on XNU launchd's dyld builds it and the kernel keeps it.
/// Layout (dyld DynamicRegion v3, as iDroid writes it): magic, the cache file's {fsid, objid},
/// offsets of the OS cryptex path and the cache path, the strings.
fn dynamic_region(dir: &Path, hdr: &[u8], base: u64) -> Result<(), String> {
    let (off, len) = (le64(hdr, 0x1F0), le64(hdr, 0x1F8));
    if off == 0 || len == 0 { return Ok(()); }
    let (addr, len) = (base + off, vm::round(len));
    let r = unsafe { libc::mmap(addr as _, len as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) };
    if r == libc::MAP_FAILED { return Err(format!("dynamic region: {}", std::io::Error::last_os_error())); }
    let p = unsafe { std::slice::from_raw_parts_mut(addr as *mut u8, len as usize) };
    p[..16].copy_from_slice(b"dyld_data    v3\0");
    // fsid and objid as the guest's stat64 gives them for the cache file (dyld compares them).
    let host = std::ffi::CString::new(dir.join(MAIN).into_os_string().into_encoded_bytes()).unwrap();
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    unsafe { libc::stat(host.as_ptr(), &mut st) };
    let d = crate::darwin::stat64(&st);
    p[16..20].copy_from_slice(&d[0..4]);
    p[24..32].copy_from_slice(&d[8..16]);
    p[32..36].copy_from_slice(&80u32.to_le_bytes());
    p[36..40].copy_from_slice(&256u32.to_le_bytes());
    let cryptex = b"/System/Cryptexes/OS";
    p[80..80 + cryptex.len()].copy_from_slice(cryptex);
    let path = format!("/{DIR}/{MAIN}");
    p[256..256 + path.len()].copy_from_slice(path.as_bytes());
    unsafe { libc::mprotect(addr as _, len as usize, libc::PROT_READ) };
    Ok(())
}
