//! The GPU through iDroid's path (androgpu/reims): an accelerator service Metal finds
//! (RgfxAccelerator, IOAcceleratorES) and the user clients of reims-vgpu's guest Metal bundle
//! (/System/Library/Extensions/reims-graphics.bundle, class RgfxMetalDevice) on it, whose calls
//! go as they are to the GPU's host process (gpu-host, in the app) over the socket in
//! ANDROI_GPU. The host holds reims-vgpu's device and does the guest kext's part; androk maps
//! the blocks of the device's region it hands out into the caller's window.
//! The IOSurfaces' memory is the host's too (surface_ram), so the GPU works on them in place.
//! A port of iDroid's kernel/gpu.cpp (GPL-3.0) host path; the wire is its kernel/gpu_link.h.
//! Shared events across processes and with the display ('RGSE'): iOS 27's compositor waits for them before
//! it draws into a surface again; iOS 18.7.2's has them off (CADeviceUseSharedEvents).

use std::collections::BTreeMap;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::sync::{Mutex, OnceLock};

#[path = "gpu_ring.rs"]
mod ring;

const MAGIC: u32 = 0x4b4c4749; // "IGLK"
const SCALARS: usize = 16;
const STRUCT_MAX: usize = 64 * 1024;
const HELLO: u32 = 1;
const OPEN: u32 = 2;
const ATTACH: u32 = 3;
const METHOD: u32 = 4;
const EVENT_PORT: u32 = 5;
const EVENT_EXPORT: u32 = 6;
const EVENT_IMPORT: u32 = 7;
const EVENT_UNNAME: u32 = 8;
const EVENT_WAIT: u32 = 9;
const EVENT_SIGNAL: u32 = 10;
const PRESENT: u32 = 11;
const SURFACE_RAM: u32 = 12;
const SURFACE_LOCK: u32 = 13;
const SWAP: u32 = 15;
const SHOWN: u32 = 16;
const FRAME_THREAD: u32 = 17;
const SURFACE_POLL: u32 = 18;
const METHOD_NO_REPLY: u32 = 21;
const ATTACH_RING: u32 = 22;

const RECORD_MAGIC: u32 = 0x56444749; // "IGDV"
const WIRE_VERSION: u32 = 3;

pub const RGFX: u32 = 0x52474658; // 'RGFX': the bundle's own client
pub const RGSE: u32 = 0x52475345; // 'RGSE': a shared event's port, a kernel object of its own (ipc.rs, Kobj::IoEvent)
const IOGPU_DEVICE: u32 = 1;
const SEL_DOORBELL: u32 = 0;
const SEL_FEATURES: u32 = 3;
const SEL_SUBMIT_BATCH: u32 = 5;
const SEL_SURFACE_RETIRE: u32 = 9;
const SEL_POOL_TAKE: u32 = 16;
const SEL_POOL_GIVE: u32 = 17;
const SEL_EVENT_EXPORT: u32 = 28;
const SEL_EVENT_IMPORT: u32 = 29;
const SEL_SUBMIT: u32 = 0x105;
const SEL_OPEN_CONTEXT: u32 = 0x100;
const SEL_FREE: u32 = 0x102;
const SEL_WAIT_COMPLETIONS: u32 = 0x107;
const SEL_SURFACE_BLOCK: u32 = 0x109;
const SEL_SURFACE_WRITES: u32 = 0x10c;

pub const UNSUPPORTED: i32 = 0xE00002C7u32 as i32;
const BAD_ARGUMENT: i32 = 0xE00002C2u32 as i32;
const NO_MEMORY: i32 = 0xE00002BDu32 as i32;
const NOT_OPEN: i32 = 0xE00002CDu32 as i32;
const NOT_READY: i32 = 0xE00002D8u32 as i32;
const NOT_FOUND: i32 = 0xE00002F0u32 as i32;
const NO_RESOURCES: i32 = 0xE00002BEu32 as i32;
const EXCLUSIVE: i32 = 0xE00002C5u32 as i32;
const ABORTED: i32 = 0xE00002EBu32 as i32;

/// The guest range for the window: set by run (the guest's address space), none in tests.
pub static mut WINDOW: fn(u64) -> Option<u64> = |_| None;

fn log(s: &str) { crate::ipc::log(s) }

/// gpu_link.h's Request: 64 bytes, then the scalars.
fn request(op: u32, client: u64, key: u64, selector: u32, n_in: usize, n_out: usize, struct_in: usize, struct_out_max: u64, scalars: &[u64]) -> Vec<u8> {
    let mut b = Vec::with_capacity(48 + SCALARS * 8);
    b.extend(MAGIC.to_le_bytes());
    b.extend(op.to_le_bytes());
    b.extend(client.to_le_bytes());
    b.extend(key.to_le_bytes());
    b.extend(selector.to_le_bytes());
    b.extend((n_in as u32).to_le_bytes());
    b.extend((n_out as u32).to_le_bytes());
    b.extend((struct_in as u32).to_le_bytes());
    b.extend(struct_out_max.to_le_bytes());
    for i in 0..SCALARS { b.extend(scalars.get(i).copied().unwrap_or(0).to_le_bytes()); }
    b
}

/// gpu_link.h's Reply, decoded.
#[derive(Default, Debug)]
struct Reply { result: i32, scalars_out: u32, client: u64, key: u64, map_offset: u64, map_size: u64, out: [u64; SCALARS], bytes: Vec<u8> }
const REPLY: usize = 48 + SCALARS * 8;

fn decode(b: &[u8]) -> Option<Reply> {
    if b.len() < REPLY { return None; }
    let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let u64_at = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let size = u32_at(8) as usize;
    if REPLY + size != b.len() || u32_at(4) as usize > SCALARS { return None; }
    let mut out = [0u64; SCALARS];
    for (i, o) in out.iter_mut().enumerate() { *o = u64_at(48 + i * 8); }
    Some(Reply { result: u32_at(0) as i32, scalars_out: u32_at(4), client: u64_at(16), key: u64_at(24), map_offset: u64_at(32), map_size: u64_at(40), out, bytes: b[REPLY..].to_vec() })
}

/// One request and its reply on a SOCK_SEQPACKET connection; a file the reply carries comes back too.
fn exchange(fd: RawFd, rq: &[u8], struct_in: &[u8]) -> Option<(Reply, Option<RawFd>)> {
    unsafe {
        let mut iov = [libc::iovec { iov_base: rq.as_ptr() as _, iov_len: rq.len() }, libc::iovec { iov_base: struct_in.as_ptr() as _, iov_len: struct_in.len() }];
        let mut m: libc::msghdr = std::mem::zeroed();
        m.msg_iov = iov.as_mut_ptr();
        m.msg_iovlen = if struct_in.is_empty() { 1 } else { 2 };
        let want = rq.len() + struct_in.len();
        let n = loop { let n = libc::sendmsg(fd, &m, libc::MSG_NOSIGNAL); if n >= 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) { break n; } };
        if n != want as isize { return None; }
        let mut buf = vec![0u8; REPLY + STRUCT_MAX + 4096];
        let mut iov = libc::iovec { iov_base: buf.as_mut_ptr() as _, iov_len: buf.len() };
        let mut ctl = [0u64; 8];
        let mut r: libc::msghdr = std::mem::zeroed();
        r.msg_iov = &mut iov;
        r.msg_iovlen = 1;
        r.msg_control = ctl.as_mut_ptr() as _;
        r.msg_controllen = std::mem::size_of_val(&ctl) as _;
        let n = loop { let n = libc::recvmsg(fd, &mut r, libc::MSG_CMSG_CLOEXEC); if n >= 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) { break n; } };
        if n < 0 { return None; }
        let mut got = None;
        let mut cm = libc::CMSG_FIRSTHDR(&r);
        while !cm.is_null() {
            if (*cm).cmsg_level == libc::SOL_SOCKET && (*cm).cmsg_type == libc::SCM_RIGHTS { got = Some(*(libc::CMSG_DATA(cm) as *const i32)); }
            cm = libc::CMSG_NXTHDR(&r, cm);
        }
        let rp = if r.msg_flags & libc::MSG_TRUNC == 0 { decode(&buf[..n as usize]) } else { None };
        if rp.is_none() { if let Some(f) = got { libc::close(f); } return None; }
        Some((rp.unwrap(), got))
    }
}

fn dial(path: &str) -> Option<RawFd> {
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 { return None; }
    let mut a: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    a.sun_family = libc::AF_UNIX as _;
    let p = path.as_bytes();
    if p.len() >= a.sun_path.len() { unsafe { libc::close(fd) }; return None; }
    for (i, c) in p.iter().enumerate() { a.sun_path[i] = *c as _; }
    if p.first() == Some(&b'@') { a.sun_path[0] = 0; } // the abstract namespace
    let len = (std::mem::size_of::<libc::sa_family_t>() + p.len()) as u32;
    if unsafe { libc::connect(fd, &a as *const _ as _, len) } != 0 { unsafe { libc::close(fd) }; return None; }
    Some(fd)
}

/// The device the host gave (its record): the region's size, and the alignment it wants of the
/// rows of a surface that a texture lies over in place.
struct Device { host: String, region_size: u64, row_alignment: u64 }

/// The host's device, asked once a process (a fork's child has its parent's answer).
fn device() -> Option<&'static Device> {
    static D: OnceLock<Option<Device>> = OnceLock::new();
    D.get_or_init(|| {
        let host = std::env::var("ANDROI_GPU").ok().filter(|h| !h.is_empty())?;
        // A socket no one listens on: its host has ended and the app starts another (rust/src/ios.rs,
        // keep_gpu). A missing one is waited for only as long as the new host takes to put its own.
        let mut fd = dial(&host);
        for n in 0..200 {
            let why = std::io::Error::last_os_error().raw_os_error();
            if fd.is_some() || !(why == Some(libc::ECONNREFUSED) || why == Some(libc::ENOENT) && n < 10) { break; }
            std::thread::sleep(std::time::Duration::from_millis(25));
            fd = dial(&host);
        }
        let fd = fd?;
        let r = exchange(fd, &request(HELLO, 0, 0, 0, 0, 0, 0, 0, &[]), &[]);
        unsafe { libc::close(fd) };
        let (rp, _) = r?;
        let b = &rp.bytes;
        if rp.result != 0 || b.len() < 48 { log("androk: GPU host gave no device"); return None; }
        let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let region_size = u64::from_le_bytes(b[8..16].try_into().unwrap());
        if u32_at(0) != RECORD_MAGIC || u32_at(4) != WIRE_VERSION || !region_size.is_power_of_two() || region_size < 4 << 20 || region_size > 4 << 30 {
            log(&format!("androk: GPU host's device record is not one androk reads (wire {})", u32_at(4)));
            return None;
        }
        // The device info follows the 48 bytes above: its version, and linear_row_alignment at 0x454.
        let row_alignment = if b.len() >= 48 + 0x458 && u32_at(48) >= 3 { u32_at(48 + 0x454) as u64 } else { 64 };
        let row_alignment = if row_alignment.is_power_of_two() && (64..=4096).contains(&row_alignment) { row_alignment } else { 64 };
        log(&format!("androk: GPU host at {host}: a region of {} MiB, rows of {row_alignment}", region_size >> 20));
        Some(Device { host, region_size, row_alignment })
    }).as_ref()
}

/// Whether there is a GPU: the registry has the accelerator only then.
pub fn present() -> bool { device().is_some() }
/// Whether this process draws with it. With the CPU renderer only a few programs do (ANDROI_GPU_ONLY): the others still ask the
/// host for the pages of the surfaces those drew on.
pub fn here() -> bool { !unsafe { crate::iokit::NO_GPU } && present() }
/// Whether the program is kept from the GPU: `only` names those that are not, all where it is empty.
pub fn kept_from(program: &str, only: &str) -> bool { !only.is_empty() && !only.split(',').any(|n| program.rsplit('/').next() == Some(n)) }
/// What an IOSurface's rows are aligned to.
pub fn row_alignment() -> u64 { device().map_or(64, |d| d.row_alignment) }

/// This process's client at the host and its window.
#[derive(Default)]
struct Client { client: u64, key: u64, region: Option<RawFd>, idle: Vec<RawFd>, plain: Vec<RawFd>, generation: u32, window: u64, blocks: BTreeMap<u64, u64>, pool: BTreeMap<u64, (u64, u64)>, opens: u32, pid: u32 }
static C: Mutex<Client> = Mutex::new(Client { client: 0, key: 0, region: None, idle: Vec::new(), plain: Vec::new(), generation: 0, window: 0, blocks: BTreeMap::new(), pool: BTreeMap::new(), opens: 0, pid: 0 });

/// The client's state here, forgotten in a fork's child (the parent's is the parent's).
fn me() -> std::sync::MutexGuard<'static, Client> {
    let mut c = C.lock().unwrap();
    let pid = std::process::id();
    if c.pid != pid {
        // A child: the parent's connections and region are only closed here.
        for fd in std::mem::take(&mut c.idle).into_iter().chain(std::mem::take(&mut c.plain)) { unsafe { libc::close(fd) }; }
        if let Some(f) = c.region.take() { unsafe { libc::close(f) }; }
        *c = Client { pid, generation: c.generation + 1, ..Default::default() };
    }
    c
}

/// A connection of this process's client for one call, the client opened at the first.
fn take(d: &Device) -> Option<(RawFd, u32)> {
    let mut c = me();
    if let Some(fd) = c.idle.pop() { return Some((fd, c.generation)); }
    let fd = dial(&d.host).or_else(|| { log(&format!("androk: the GPU's host at {} is gone", d.host)); None })?;
    let op = if c.client != 0 { ATTACH } else { OPEN };
    match exchange(fd, &request(op, c.client, c.key, 0, 0, 0, 0, 0, &[]), &[]) {
        Some((rp, region)) if rp.result == 0 && (c.client != 0 || region.is_some()) => {
            if c.client == 0 { c.client = rp.client; c.key = rp.key; c.region = region; }
            else if let Some(f) = region { unsafe { libc::close(f) }; }
            Some((fd, c.generation))
        }
        other => {
            if let Some((_, Some(f))) = other { unsafe { libc::close(f) }; }
            unsafe { libc::close(fd) };
            None
        }
    }
}

fn give(fd: RawFd, generation: u32, good: bool) {
    let mut c = me();
    if good && generation == c.generation { c.idle.push(fd); } else { unsafe { libc::close(fd) }; }
}

/// The ring of this process (gpu_ring.rs): None before its first call, Some(None) where the host has no ring.
/// Taken before `C`, never after it.
struct Calls { ring: Option<Option<ring::Ring>>, pid: u32 }
static CALLS: Mutex<Calls> = Mutex::new(Calls { ring: None, pid: 0 });
/// A call went into the ring without a wait for its end, and none after it was answered.
static BEHIND: AtomicBool = AtomicBool::new(false);

/// For a fork: no other thread is in the middle of a call (run/proc.rs).
pub fn still() -> Option<impl Sized> { Some((CALLS.try_lock().ok()?, C.try_lock().ok()?)) }

/// The ring for a call, made at the first. Err: the host is gone.
fn calls(d: &Device) -> Result<std::sync::MutexGuard<'static, Calls>, i32> {
    let mut c = CALLS.lock().unwrap();
    let pid = std::process::id();
    if c.pid != pid { *c = Calls { ring: None, pid }; BEHIND.store(false, SeqCst); }
    if c.ring.is_none() {
        let (fd, _) = take(d).ok_or(NOT_READY)?;
        let ring = match exchange(fd, &request(ATTACH_RING, 0, 0, 0, 0, 1, 0, 0, &[]), &[]) {
            Some((rp, Some(memory))) if rp.result == 0 && rp.out[0] == ring::SIZE as u64 => ring::Ring::map(memory, fd),
            other => {
                if let Some((_, Some(f))) = other { unsafe { libc::close(f) }; }
                unsafe { libc::close(fd) };
                None
            }
        };
        if ring.is_none() { log("androk: the GPU's host has no call ring; its calls go over the socket"); }
        c.ring = Some(ring);
    }
    Ok(c)
}

/// Whether the host answers the call at once, whatever the GPU does: only such a call may use the ring, where all others of
/// the process wait for its answer. A block's release is answered once the frames that use it are done, and room for a new
/// one may wait for that; such a frame can wait for the display's signal, which waits behind the ring: iOS stood still for good.
fn is_quick(sel: u32, struct_in: &[u8]) -> bool {
    matches!(sel, SEL_DOORBELL | SEL_FEATURES | SEL_SUBMIT_BATCH | SEL_SURFACE_RETIRE | SEL_SURFACE_WRITES)
        // All but the commands that make libraries and pipelines, and a surface's texture, which waits for who draws into it (iDroid cbbd031).
        || sel == SEL_SUBMIT && !struct_in.first_chunk().is_some_and(|b| matches!(u32::from_le_bytes(*b), 521 | 524..=526 | 530 | 531 | 558 | 569))
}

/// A call through the ring. Ok(None): there is no ring.
fn through_ring(d: &Device, sel: u32, inp: &[u64], struct_in: &[u8], struct_out_max: u64, n_out: usize) -> Result<Option<(Reply, u32)>, i32> {
    // Its answer would say nothing that the bundle uses: the ring's doorbell, a surface given up.
    let one_way = n_out == 0 && struct_in.is_empty() && (sel == SEL_DOORBELL && inp.len() == 1 && (1..=u32::MAX as u64).contains(&inp[0]) || sel == SEL_SURFACE_RETIRE && inp.len() == 2);
    let rq = request(if one_way { METHOD_NO_REPLY } else { METHOD }, 0, 0, sel, inp.len(), n_out, struct_in.len(), struct_out_max, inp);
    let mut c = calls(d)?;
    let Some(Some(r)) = &c.ring else { return Ok(None) };
    let got = if one_way { r.send(&rq, struct_in, false).map(|_| Reply::default()) } else { r.exchange(&rq, struct_in).and_then(|b| decode(&b)) };
    match got {
        Some(rp) => { BEHIND.store(one_way, SeqCst); Ok(Some((rp, me().generation))) }
        None => {
            if let Some(Some(r)) = c.ring.take() { r.close(); }
            Err(ABORTED)
        }
    }
}

/// The host has done all that went into the ring so far; for a request that goes another way.
fn catch_up() {
    if !BEHIND.load(SeqCst) { return; }
    if let Some(d) = device() { let _ = through_ring(d, SEL_FEATURES, &[], &[], 0, 3); }
}

/// A request of no client's (the surfaces' and the display's), on a connection kept for those.
/// None: the host is gone, or there is none.
fn plain(op: u32, scalars: &[u64], n_out: usize) -> Option<(Reply, Option<RawFd>)> {
    let d = device()?;
    let kept = me().plain.pop();
    let fd = kept.or_else(|| dial(&d.host))?;
    let r = exchange(fd, &request(op, 0, 0, 0, scalars.len(), n_out, 0, 0, scalars), &[]);
    if r.is_some() { me().plain.push(fd); } else { unsafe { libc::close(fd) }; }
    r
}

/// The host's surface RAM: the memory of the IOSurfaces the GPU works on in place, mapped at
/// iosurface::RAM in this process from its first use of it on. Its size; None where the device
/// takes no surface in place (surfaces then lie in the arena and are copied).
pub fn surface_ram() -> Option<u64> {
    static R: OnceLock<Option<u64>> = OnceLock::new();
    *R.get_or_init(|| {
        let (rp, fd) = plain(SURFACE_RAM, &[], 2)?;
        let fd = fd?;
        let (size, at) = (rp.out[0], crate::iosurface::RAM as *mut libc::c_void);
        // Without the poll (out[1] bit 0) nothing says when a surface's pages are free again.
        let ok = rp.result == 0 && rp.out[1] & 1 != 0 && size != 0 && size % 0x4000 == 0 && unsafe {
            let got = libc::mmap(at, size as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED | libc::MAP_NORESERVE | crate::shm::MAP_FIXED_NOREPLACE, fd, 0);
            if got != at && got != libc::MAP_FAILED { libc::munmap(got, size as usize); }
            got == at
        };
        unsafe { libc::close(fd) };
        if !ok { log(&format!("androk: no surface RAM (result {:#x}, {size} bytes): the surfaces are copied", rp.result)); }
        ok.then_some(size)
    })
}

/// A CPU's lock of a surface the GPU works on: its pages hold what the GPU drew on return, and the
/// GPU reads them again after a lock that writes.
pub fn surface_lock(id: u32, read_only: bool) {
    if let Some((rp, _)) = plain(SURFACE_LOCK, &[id as u64, read_only as u64], 0) { if rp.result != 0 { log(&format!("androk: surface {id}'s pages may miss what the GPU drew ({:#x})", rp.result)); } }
}

/// Which of these surfaces (16 at most, gone from every process) the GPU has let go of: a bit each.
pub fn released_surfaces(ids: &[u32]) -> u64 {
    let ids: Vec<u64> = ids.iter().map(|&i| i as u64).collect();
    plain(SURFACE_POLL, &ids, 1).filter(|(rp, _)| rp.result == 0).map_or(0, |(rp, _)| rp.out[0])
}

/// The host shows the surface `id` (0: none) from its own picture of it, on the GPU, in the app's
/// display layer: `swap`'s, which SwapEnd gave at `since` (ns), not before `not_before`, on a screen
/// with this refresh period. Some(whether the screen has its own copy of it already), None where the
/// host cannot (no app layer, or no picture of the surface): the caller shows the surface's pages.
pub fn present_surface(id: u32, since: u64, period: u64, swap: u32, not_before: u64) -> Option<bool> {
    catch_up();
    let (rp, _) = plain(PRESENT, &[id as u64, since, period, swap as u64, not_before], 1)?;
    (rp.result == 0).then_some(rp.out[0] == 1)
}

/// A new shared event's port: the host's name for it, None where the device makes none.
pub fn event_open() -> Option<u64> {
    for gone in crate::ipc::gone_events().into_iter().chain(crate::iosurface::gone_events()) { plain(EVENT_UNNAME, &[gone], 0); }
    plain(EVENT_PORT, &[], 1).filter(|(rp, _)| rp.result == 0 && rp.out[0] != 0).map(|(rp, _)| rp.out[0])
}

/// A call on the event port `name`: Export (10) names the caller's event by it, Import (11) makes the caller
/// an event of its own of it. In: the context, the event's id, its listen queue's. Out: the device's status, and for Import the value.
pub fn event_method(name: u64, sel: u32, inp: &[u64], out: &mut [u64]) -> i32 {
    let (op, n) = match sel { 10 => (EVENT_EXPORT, 1), 11 => (EVENT_IMPORT, 2), _ => return UNSUPPORTED };
    if inp.len() != 3 || out.len() != n { return UNSUPPORTED; }
    if me().opens == 0 { return BAD_ARGUMENT; }
    catch_up();
    let Some((fd, generation)) = device().and_then(take) else { return NOT_READY };
    let r = exchange(fd, &request(op, 0, 0, 0, 4, n, 0, 0, &[name, inp[0], inp[1], inp[2]]), &[]);
    give(fd, generation, r.is_some());
    let Some((rp, _)) = r else { return ABORTED };
    out.copy_from_slice(&rp.out[..n]);
    rp.result
}

/// A shared event whose name is a surface of the caller's (selectors 28 and 29: the context, the event's id, its listen queue's, the
/// surface). After iDroid's iosurface.cpp (event_token).
fn event_token(export: bool, inp: &[u64], out: &mut [u64]) -> i32 {
    let (id, inp) = (inp[3] as u32, &inp[..3]);
    // The surface stays while the host answers.
    if !crate::iosurface::retain(id) { return NOT_FOUND; }
    let r = if !export {
        crate::iosurface::event_name(id).map_or(NOT_READY, |name| event_method(name, 11, inp, out))
    } else if let Some(name) = event_open() {
        if crate::iosurface::reserve_event(id, name) {
            let r = event_method(name, 10, inp, out);
            let taken = r == 0 && out[0] == 0;
            crate::iosurface::event_named(id, taken);
            if !taken { plain(EVENT_UNNAME, &[name], 0); }
            r
        } else { plain(EVENT_UNNAME, &[name], 0); EXCLUSIVE }
    } else { NO_RESOURCES };
    crate::iosurface::release(id);
    r
}

/// The display's part in a swap: waits up to `ms` until the event is at least `value`, or sets it to `value`.
pub fn event_wait(name: u64, value: u64, ms: u64) -> bool { plain(EVENT_WAIT, &[name, value, ms], 1).is_some_and(|(rp, _)| rp.result == 0) }
pub fn event_signal(name: u64, value: u64) { plain(EVENT_SIGNAL, &[name, value], 0); }

/// What became of `swap`: the host waits, shows and signals in one request.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Swapped { Separate, Panel, Held, Copied, Released }
/// present_surface with an event to wait for and one to signal once the surface is off the glass (name, value).
pub fn swap(id: u32, since: u64, period: u64, swap: u32, not_before: u64, wait: (u64, u64), ms: u64, signal: (u64, u64)) -> Swapped {
    catch_up();
    match plain(SWAP, &[id as u64, since, period, wait.0, wait.1, ms, signal.0, signal.1, swap as u64, not_before], 1) {
        Some((rp, _)) if rp.result != 0 => Swapped::Separate,
        Some((rp, _)) => match rp.out[0] { 0 | 1 => Swapped::Separate, 3 => Swapped::Held, 4 => Swapped::Copied, 5 => Swapped::Released, _ => Swapped::Panel },
        None => Swapped::Panel, // the host is gone
    }
}

/// A swap the screen has shown: on the glass at `glass` (CLOCK_MONOTONIC ns), taken by Android's
/// compositor `lead` ns before; from the host's send of its picture, `age` ns to the glass and
/// `transit` until it was ready (0: not measured).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown { pub swap: u32, pub glass: u64, pub lead: u64, pub age: u64, pub transit: u64 }

/// The swaps shown since the last call, waiting up to a second for one. None: the host tells of
/// none, now or ever.
pub fn shown() -> Option<Vec<Shown>> {
    const TRANSIT: u64 = 2;
    let (rp, _) = plain(SHOWN, &[1000, TRANSIT], SCALARS)?;
    if rp.result != 0 { return None; }
    Some(rp.out[1..].chunks_exact(5).take(rp.out[0] as usize)
        .map(|w| Shown { swap: w[0] as u32, glass: w[1], lead: w[2], age: w[4] >> 32, transit: w[4] & 0xffff_ffff }).collect())
}

/// This thread carries the screen's frames (`compositor`: it gives the swaps): the host puts it under
/// Android's performance hint, which keeps it on a fast core at a fast clock; an app's gets it at once, for its start. After iDroid's gpu.cpp.
pub fn frame_thread(compositor: bool) {
    let tid = unsafe { libc::syscall(libc::SYS_gettid) } as u64;
    let r = plain(FRAME_THREAD, &[tid, if compositor { 1 } else { 2 }], 0);
    log(&format!("androk: frame thread {tid} hinted: {:?}", r.map(|(rp, _)| rp.result)));
    #[cfg(target_arch = "aarch64")]
    crate::run::thread::frame();
}

/// IOServiceOpen on the accelerator with this connect type: an IOReturn.
pub fn open(t: u32) -> i32 {
    if !present() { return UNSUPPORTED; }
    if t == RGFX { me().opens += 1; return 0; }
    if t & 0xffff == IOGPU_DEVICE || t & 0xffff == 5 { 0 } else { UNSUPPORTED }
}

/// A block of the Shared pool, memory of the GPU's own that the processor writes too (iDroid's kernel/gpu.cpp): mapped here.
/// A Mali driver takes no pages of the region in place, so without the pool every shared buffer is copied there and back.
/// shortcut: writes to it are not watched, so the host copies a linear texture over it whole (iDroid's ShmRpcWatch tells pages).
fn pool_block(rp: &Reply, memory: Option<RawFd>, generation: u32, out: &mut [u64]) -> Result<(), i32> {
    let fd = memory.ok_or(NO_MEMORY)?;
    let mut c = me();
    let r = if generation != c.generation { Err(NOT_OPEN) }
        else if rp.map_size == 0 || out.len() < 3 || rp.out[2] != rp.map_size { Err(NO_MEMORY) }
        else { unsafe { WINDOW(rp.map_size) }.ok_or(NO_MEMORY).and_then(|va| {
            let at = unsafe { libc::mmap(va as _, rp.map_size as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED | libc::MAP_FIXED, fd, rp.map_offset as i64) };
            if at == libc::MAP_FAILED {
                log(&format!("androk: no mapping of the GPU pool's block at {:#x} ({} bytes): {}", rp.out[1], rp.map_size, std::io::Error::last_os_error()));
                unsafe { crate::ipc::VM_FREE(va, rp.map_size) };
                return Err(NO_MEMORY);
            }
            Ok(va)
        }) };
    unsafe { libc::close(fd) };
    let va = r?;
    c.pool.insert(rp.out[1], (va, rp.map_size));
    for (i, o) in out.iter_mut().enumerate() { *o = rp.out[i]; }
    out[0] = va;
    Ok(())
}

/// The host has a pool block back that could not be mapped here.
fn pool_give(d: &Device, offset: u64) -> Option<()> {
    let (fd, generation) = take(d)?;
    let r = exchange(fd, &request(METHOD, 0, 0, SEL_POOL_GIVE, 1, 0, 0, 0, &[offset]), &[]);
    give(fd, generation, r.is_some());
    Some(())
}

/// A user-client method on a connection of type `t`: an IOReturn, the scalars out in `out`
/// (as many as asked for), the struct out returned.
pub fn method(t: u32, sel: u32, inp: &[u64], struct_in: &[u8], struct_out_max: u64, out: &mut [u64]) -> Result<Vec<u8>, i32> {
    let d = device().ok_or(UNSUPPORTED)?;
    if t != RGFX {
        // The IOGPU base's device client: device info all zero (no table), config with the
        // shared memory's size, the region's.
        if !inp.is_empty() || !out.is_empty() || !struct_in.is_empty() { return Err(UNSUPPORTED); }
        return match (sel, struct_out_max) {
            (2, 0x218) => Ok(vec![0; 0x218]),
            (0, 0x40) => { let mut b = vec![0u8; 0x40]; b[0x20..0x28].copy_from_slice(&d.region_size.to_le_bytes()); Ok(b) }
            _ => Err(UNSUPPORTED),
        };
    }
    if inp.len() > SCALARS || out.len() > SCALARS || struct_in.len() > STRUCT_MAX { return Err(BAD_ARGUMENT); }
    if me().opens == 0 { return Err(NOT_OPEN); }
    if matches!(sel, SEL_EVENT_EXPORT | SEL_EVENT_IMPORT) {
        let export = sel == SEL_EVENT_EXPORT;
        if inp.len() != 4 || out.len() != if export { 1 } else { 2 } || !struct_in.is_empty() || struct_out_max != 0 { return Err(BAD_ARGUMENT); }
        return match event_token(export, inp, out) { 0 => Ok(Vec::new()), r => Err(r) };
    }
    // A surface's block in place (base, length, size, 1, IOSurfaceID, cacheable): the host hears
    // where the pixels lie in its surface RAM. One that lies elsewhere is copied by the bundle.
    // Cacheable goes on as 1: the host takes the bundle's 2 (it knows the pages in use) for iDroid's leave to map them late.
    if sel == SEL_SURFACE_BLOCK && inp.len() == 6 {
        let id = inp[4] as u32;
        let (at, length) = crate::iosurface::gpu_pages(id, inp[0], inp[1]).ok_or(UNSUPPORTED)?;
        let r = method(t, sel, &[&inp[..5], &[(inp[5] != 0) as u64, at, length]].concat(), struct_in, struct_out_max, out);
        // shortcut: after a call cut off halfway the host may still name the pages, so the surface
        // stays for good; ask for the client's end (kSurfaceClientGone) if that ever fills the RAM.
        if !matches!(r, Err(ABORTED)) { crate::iosurface::release(id); }
        return r;
    }
    if sel == SEL_FREE && inp.len() == 1 {
        // The block leaves the process before the host learns of its release.
        let mut c = me();
        if let Some(size) = c.blocks.remove(&inp[0]) {
            if c.window != 0 { unsafe { libc::mmap((c.window + inp[0]) as _, size as usize, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | libc::MAP_FIXED, -1, 0) }; }
        }
    }
    if sel == SEL_POOL_GIVE && inp.len() == 1 {
        let mut c = me();
        let (va, size) = c.pool.remove(&inp[0]).ok_or(NOT_FOUND)?;
        unsafe { crate::ipc::VM_FREE(va, size) };
    }
    #[cfg(target_arch = "aarch64")]
    if sel == SEL_WAIT_COMPLETIONS { crate::run::thread::hears_the_gpu(); }
    let (rp, generation) = match if is_quick(sel, struct_in) { through_ring(d, sel, inp, struct_in, struct_out_max, out.len())? } else { None } {
        Some(r) => r,
        None => {
            if sel != SEL_WAIT_COMPLETIONS { catch_up(); }
            let (fd, generation) = take(d).ok_or(NOT_READY)?;
            let rq = request(METHOD, 0, 0, sel, inp.len(), out.len(), struct_in.len(), struct_out_max, inp);
            let r = exchange(fd, &rq, struct_in);
            give(fd, generation, r.is_some());
            let Some((rp, extra)) = r else { return Err(if sel == SEL_WAIT_COMPLETIONS { NOT_OPEN } else { ABORTED }) };
            if sel == SEL_POOL_TAKE && rp.result == 0 {
                let r = pool_block(&rp, extra, generation, out);
                if r == Err(NO_MEMORY) { let _ = pool_give(d, rp.out[1]); }
                return r.map(|_| Vec::new());
            }
            if let Some(f) = extra { unsafe { libc::close(f) }; }
            (rp, generation)
        }
    };
    for (i, o) in out.iter_mut().enumerate() { *o = rp.out[i]; }
    let mut bytes = rp.bytes;
    bytes.truncate(struct_out_max as usize);
    if rp.result != 0 { return Err(rp.result); }
    if sel != SEL_OPEN_CONTEXT && rp.map_size == 0 { return Ok(bytes); }
    let mut c = me();
    if generation != c.generation { return Err(NOT_OPEN); }
    if sel == SEL_OPEN_CONTEXT {
        // The window: the region's size of this process's addresses, nothing of it mapped yet.
        if c.window == 0 { c.window = unsafe { WINDOW(d.region_size) }.unwrap_or(0); }
        if c.window == 0 { return Err(NO_MEMORY); }
        if out.len() > 4 { out[3] = c.window; out[4] = d.region_size; }
    }
    if rp.map_size != 0 {
        let ok = c.window != 0 && rp.map_offset <= d.region_size && rp.map_size <= d.region_size - rp.map_offset && c.region.is_some_and(|f| unsafe {
            libc::mmap((c.window + rp.map_offset) as _, rp.map_size as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED | libc::MAP_FIXED, f, rp.map_offset as i64) != libc::MAP_FAILED
        });
        if !ok {
            log(&format!("androk: no mapping of the GPU region's block at {:#x} ({} bytes)", rp.map_offset, rp.map_size));
            return Err(NO_MEMORY);
        }
        c.blocks.insert(rp.map_offset, rp.map_size);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    /// What waits for the GPU's work must not hold the ring that the display's signals go behind.
    #[test]
    fn only_the_named_programs_get_the_gpu() {
        let only = "cameracaptured,com.apple.WebKit.GPU";
        assert!(!super::kept_from("/usr/libexec/cameracaptured", only) && !super::kept_from("/S/GPUExtension.appex/com.apple.WebKit.GPU", only));
        assert!(super::kept_from("/usr/libexec/backboardd", only) && super::kept_from("/S/com.apple.WebKit.WebContent", only));
        assert!(!super::kept_from("/usr/libexec/backboardd", ""));
    }

    #[test]
    fn a_pool_block_is_mapped_where_the_bundle_is_told() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        unsafe { super::WINDOW = |size| Some(libc::mmap(std::ptr::null_mut(), size as usize, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) as u64) };
        let fd = unsafe { libc::memfd_create(c"pool".as_ptr(), 0) };
        assert_eq!(unsafe { libc::ftruncate(fd, 0x20000) }, 0);
        assert_eq!(unsafe { libc::pwrite(fd, b"x".as_ptr() as _, 1, 0x10000) }, 1);
        let mut rp = super::Reply { map_offset: 0x10000, map_size: 0x10000, ..Default::default() };
        rp.out[..4].copy_from_slice(&[0, 0x40000, 0x10000, 77]);
        let generation = super::me().generation;
        let mut out = [0; 4];
        assert_eq!(super::pool_block(&rp, Some(unsafe { libc::dup(fd) }), generation, &mut out), Ok(()));
        assert_eq!((unsafe { *(out[0] as *const u8) }, &out[1..]), (b'x', &[0x40000, 0x10000, 77][..]));
        assert_eq!(super::me().pool.remove(&0x40000), Some((out[0], 0x10000)));
        rp.out[2] = 1; // the host's words do not fit each other
        assert_eq!(super::pool_block(&rp, Some(fd), generation, &mut out), Err(super::NO_MEMORY));
    }

    #[test]
    fn a_call_that_waits_for_the_gpu_stays_off_the_ring() {
        for sel in [super::SEL_FREE, 0x101 /* alloc */, super::SEL_WAIT_COMPLETIONS, super::SEL_SURFACE_BLOCK] { assert!(!super::is_quick(sel, &[])); }
        for cmd in [521u32 /* a surface's texture */, 525 /* a pipeline */] { assert!(!super::is_quick(super::SEL_SUBMIT, &cmd.to_le_bytes())); }
        assert!(super::is_quick(super::SEL_SUBMIT, &514u32.to_le_bytes()) && super::is_quick(super::SEL_DOORBELL, &[]));
    }

    #[test]
    fn wire_sizes_match_gpu_link_h() {
        assert_eq!(super::request(4, 0, 0, 3, 0, 3, 0, 0, &[]).len(), 48 + 16 * 8);
        let mut b = vec![0u8; super::REPLY + 5];
        b[8] = 5;
        b[16] = 9;
        let r = super::decode(&b).unwrap();
        assert_eq!((r.client, r.bytes.len()), (9, 5));
        assert!(super::decode(&b[..super::REPLY]).is_none());
    }
}
