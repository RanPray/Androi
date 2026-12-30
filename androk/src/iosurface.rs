//! IOSurface, as IOSurface.framework sees IOSurfaceRootUserClient. After iDroid's
//! kernel/iosurface.cpp (GPL-3.0), reduced: a surface is one block of the GPU host's surface RAM,
//! whose pixels the GPU draws into and reads in place, or of the shared arena without a host (or
//! with its RAM full). Both lie at the same address in every process, so nothing is mapped per
//! surface. The block is a 16 KiB state page every client reads (seed, use count, ...), then the
//! pixels. The table sits in the arena.

use crate::iokit::V;
use crate::shm;
use std::sync::atomic::{AtomicU16, AtomicU32, AtomicU64, Ordering::*};

pub const BAD_ARGUMENT: i32 = 0xe00002c2u32 as i32;
pub const NO_MEMORY: i32 = 0xe00002bdu32 as i32;
pub const NOT_FOUND: i32 = 0xe00002f0u32 as i32;
pub const UNSUPPORTED: i32 = 0xe00002c7u32 as i32;

const MAX: usize = 4096;
/// The GPU host's surface RAM in every process, after the arena (gpu.rs maps it).
pub const RAM: u64 = shm::BASE + shm::SIZE;
const STATE: u64 = 0x4000;
// State page offsets, from IOSurface.framework's accessors.
const ST_REGISTRY_ID: u64 = 0x0;
const ST_SEED: u64 = 0xc;
const ST_USE: u64 = 0x18;
const ST_ATTACH_SEED: u64 = 0x20;
const ST_ATTACH_SIZE: u64 = 0x28;
const ST_DISPLAYABLE: u64 = 0x2d;
/// The bulk attachments (colour description, alpha, ...): where they are in the state page and their size, in iOS 18 and
/// in iOS 27 (IOSurface.framework's IOSurfaceClientSetBulkAttachments of each).
const BULK_18: (u64, usize) = (0x30, 0x74);
const BULK_27: (u64, usize) = (0x34, 0x84);
fn bulk_place() -> (u64, usize) { if crate::identity::A20.load(Relaxed) { BULK_27 } else { BULK_18 } }
/// (offset, size) of what each bit of a change stands for, as IOSurface.framework's _getDirtyMask compares them.
/// The last four are iOS 27's.
const BULK_FIELDS: [(usize, usize); 22] = [(0, 32), (32, 16), (48, 8), (56, 1), (57, 1), (58, 1), (59, 1), (60, 1), (61, 1), (62, 1), (63, 1), (64, 24), (88, 4), (92, 8), (100, 1), (104, 8), (112, 4), (101, 1), (102, 1), (116, 12), (128, 2), (130, 2)];
/// The YCbCr matrix in the bulk attachments, by its number in H.273 (_IOSurfaceClientGetYCbCrMatrix).
const MATRIX: usize = 58;
const STATE2: u64 = 0x2000;
/// androk's own word at the state page's end: set once the GPU works on the surface in place, so CPU locks go to the host.
const ST_ON_GPU: u64 = STATE - 8;
/// How many write to it since before the GPU knew it (write_begins).
const ST_UNTOLD: u64 = STATE - 16;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[repr(C)]
pub struct Plane { pub w: u64, pub h: u64, pub base: u64, pub offset: u64, pub bpr: u64, pub size: u64, pub bpe: u16, pub ew: u8, pub eh: u8, pub has_base: bool }

#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[repr(C)]
pub struct Props { pub w: u64, pub h: u64, pub bpr: u64, pub alloc: u64, pub offset: u64, pub fmt: u32, pub nplanes: u32, pub cache: u32, pub bpe: u16, pub ew: u8, pub eh: u8, pub planes: [Plane; 4] }

/// Its id names its slot (slot_of). Without an id the slot is free (`len`: the arena block it still
/// has for a surface of that size); with one and no references, its pages wait for the GPU to let go.
/// `ports`: the references that are its Mach ports'. `event`: the host's name of the shared Metal event it stands for, `named` once
/// the host took it (after iDroid's iosurface.cpp).
#[repr(C)]
struct Surf { id: u32, refs: i32, at: u64, len: u64, kv: u64, uses: u32, on_gpu: bool, ports: i32, event: u64, named: bool, p: Props }

/// `held`: the references of each task, which go with it. `top`: the slots ever used. `dying`: how
/// many slots wait for the GPU, looked at from `cursor` on. `gone_events`: the events of surfaces that are gone, for the host.
#[repr(C)]
pub struct Table { lock: shm::Lock, top: u32, dying: u32, cursor: u32, gone_events: [u64; 256], s: [Surf; MAX], held: [[u16; crate::ipc::MAXT]; MAX],
    /// How many of a surface's uses (ST_USE) each task added: they go with its last reference.
    used: [[AtomicU16; crate::ipc::MAXT]; MAX],
    /// Uses of killed tasks that are still to be taken off a surface's count (settle).
    owed: [u32; MAX] }

fn table() -> &'static mut Table { crate::ipc::surfaces() }

fn n(d: &V, k: &str) -> u64 { match d.get(k) { Some(V::Num(v, _)) => *v, _ => 0 } }

/// The layout properties of a creation dictionary.
pub fn props(d: &V) -> Props {
    let mut p = Props {
        w: n(d, "IOSurfaceWidth"), h: n(d, "IOSurfaceHeight"), bpr: n(d, "IOSurfaceBytesPerRow"), offset: n(d, "IOSurfaceOffset"),
        alloc: n(d, "IOSurfaceAllocSize"), fmt: n(d, "IOSurfacePixelFormat") as u32, cache: n(d, "IOSurfaceCacheMode") as u32,
        bpe: n(d, "IOSurfaceBytesPerElement") as u16, ew: n(d, "IOSurfaceElementWidth") as u8, eh: n(d, "IOSurfaceElementHeight") as u8,
        ..Props::default()
    };
    if let Some(V::Arr(pl)) = d.get("IOSurfacePlaneInfo") {
        for q in pl.iter().take(4) {
            let base = q.get("IOSurfacePlaneBase");
            p.planes[p.nplanes as usize] = Plane {
                w: n(q, "IOSurfacePlaneWidth"), h: n(q, "IOSurfacePlaneHeight"), base: n(q, "IOSurfacePlaneBase"), has_base: matches!(base, Some(V::Num(..))),
                offset: n(q, "IOSurfacePlaneOffset"), bpr: n(q, "IOSurfacePlaneBytesPerRow"), size: n(q, "IOSurfacePlaneSize"),
                bpe: n(q, "IOSurfacePlaneBytesPerElement") as u16, ew: n(q, "IOSurfacePlaneElementWidth") as u8, eh: n(q, "IOSurfacePlaneElementHeight") as u8,
            };
            p.nplanes += 1;
        }
    }
    p
}

fn align(v: u64, a: u64) -> u64 { v.div_ceil(a) * a }

/// Rows of elements: a stride left out is the row's bytes rounded up to `by`; a size left out is
/// lead + full rows. Returns the extent full rows take, or None when the numbers do not hold.
fn rows(w: u64, h: u64, ew: u64, eh: u64, bytes: u64, known: bool, by: u64, lead: u64, stride: &mut u64, size: &mut u64) -> Option<u64> {
    let (cols, nrows) = (w.div_ceil(ew), h.div_ceil(eh));
    let mut row = cols.checked_mul(bytes)?;
    if *stride == 0 { *stride = align(row, by); } else if !known { row = *stride; } else if nrows > 0 && *stride < row { return None; }
    let extent = nrows.checked_mul(*stride)?;
    if *size == 0 { *size = lead.checked_add(extent)?; return Some(extent); }
    let min = if nrows > 0 { (nrows - 1) * *stride + row } else { 0 };
    (lead <= *size && min <= *size - lead).then_some(extent)
}

/// Apple's losslessly compressed formats as their linear ones, for nothing here compresses: every reader and writer then
/// agrees on the linear surface. The sizes that came with them are those of compressed tiles, so they go. Another '&'
/// format stays, and is refused. From iDroid's kernel/iosurface.cpp (compress_normalize).
fn linear(p: &mut Props) {
    let one = |w: u64, h: u64, bpe: u16| Plane { w, h, bpe, ew: 1, eh: 1, ..Plane::default() };
    let (fmt, bpe) = match p.fmt {
        0x2642_4741 => (0x4247_5241, 4), // &BGA -> BGRA
        0x2652_6841 => (0x5247_6841, 8), // &RhA -> RGhA
        0x2677_3372 => (0x7733_3072, 4), // &w3r -> w30r
        0x2632_3068 => (0x3243_3068, 4), // &20h -> 2C0h
        0x2662_3338 => (0x6233_6138, 0), // &b38 -> b3a8: colours, then alpha
        _ => return,
    };
    if p.nplanes > 0 {
        if p.w == 0 { p.w = p.planes[0].w; }
        if p.h == 0 { p.h = p.planes[0].h; }
    }
    p.planes = Default::default();
    p.nplanes = 0;
    if bpe == 0 {
        p.nplanes = 2;
        p.planes[0] = one(p.w, p.h, 4);
        p.planes[1] = one(p.w, p.h, 1);
    }
    (p.fmt, p.bpe, p.ew, p.eh, p.offset, p.bpr, p.alloc) = (fmt, bpe, 1, 1, 0, 0, 0);
}

/// Works out strides, plane offsets and the size the creator left out, with rows as the GPU host's
/// linear images want them where the creator's numbers allow it. False for a layout that does not
/// hold. shortcut: CoreVideo is not told of a host alignment over 64
/// (iDroid's corevideo_minimum_alignment), so such a host copies its buffers.
pub fn layout(p: &mut Props) -> bool {
    linear(p);
    let mut wide = *p;
    let host = crate::gpu::row_alignment();
    if host > 64 && layout_by(&mut wide, host) { *p = wide; return true; }
    layout_by(p, 64)
}

fn layout_by(p: &mut Props, by: u64) -> bool {
    if p.fmt >> 24 == b'&' as u32 { return false; }
    if p.fmt == 0 && p.bpe == 0 && p.nplanes == 0 && p.alloc == 0 { p.fmt = 0x4247_5241; } // BGRA
    if p.ew == 0 { p.ew = 1; }
    if p.eh == 0 { p.eh = 1; }
    let biplanar = matches!(p.fmt, 0x3432_3076 | 0x3432_3066 | 0x7834_3230 | 0x7866_3230); // 420v 420f x420 xf20
    if biplanar && p.nplanes == 0 {
        let ten = p.fmt >> 24 == b'x' as u32;
        p.nplanes = 2;
        p.planes[0] = Plane { w: p.w, h: p.h, bpe: if ten { 2 } else { 1 }, ew: 1, eh: 1, ..Plane::default() };
        p.planes[1] = Plane { w: p.w.div_ceil(2), h: p.h.div_ceil(2), bpe: if ten { 4 } else { 2 }, ew: 1, eh: 1, ..Plane::default() };
    }
    if p.nplanes > 4 { return false; }
    let mut backed = 0;
    if p.nplanes > 0 {
        p.offset = 0;
        let mut at = 0u64;
        for i in 0..p.nplanes as usize {
            let pl = &mut p.planes[i];
            if pl.ew == 0 { pl.ew = 1; }
            if pl.eh == 0 { pl.eh = 1; }
            let known = pl.bpe != 0;
            if pl.bpe == 0 { pl.bpe = 1; }
            if pl.has_base {
                if pl.offset == 0 { pl.offset = pl.base; }
                if pl.base > pl.offset { return false; }
            } else {
                if pl.offset == 0 && i > 0 { pl.offset = align(at, by); }
                pl.base = pl.offset;
            }
            let Some(extent) = rows(pl.w, pl.h, pl.ew as u64, pl.eh as u64, pl.bpe as u64, known, by, pl.offset - pl.base, &mut pl.bpr, &mut pl.size) else { return false };
            if pl.base + pl.size > 1 << 31 || pl.offset + extent > 1 << 31 { return false; }
            at = at.max(pl.base + pl.size);
            backed = backed.max((pl.base + pl.size).max(pl.offset + extent));
        }
        if p.alloc == 0 { p.alloc = at; }
        if p.alloc < at { return false; }
        if p.bpr == 0 { p.bpr = p.planes[0].bpr; }
        if p.bpe == 0 { p.bpe = p.planes[0].bpe; }
    } else {
        let mut known = true;
        if p.bpe == 0 {
            p.bpe = match p.fmt {
                0x4c30_3038 | 0x4130_3038 => 1,                // L008 A008
                0x4c30_3068 | 0x4c30_3136 | 0x3243_3038 => 2,  // L00h L016 2C08
                0x3243_3066 | 0x5247_6841 => 8,                // 2C0f RGhA
                0x5247_6641 => 16,                             // RGfA
                0x4247_5241 | 0x5247_4241 | 0x7733_3072 => 4,  // BGRA RGBA w30r
                _ => { known = false; 4 }
            };
        }
        let Some(extent) = rows(p.w, p.h, p.ew as u64, p.eh as u64, p.bpe as u64, known, by, p.offset, &mut p.bpr, &mut p.alloc) else { return false };
        if p.offset + extent > 1 << 31 { return false; }
        backed = extent + p.offset;
    }
    if p.alloc != 0 && p.alloc < backed { p.alloc = backed; }
    if p.alloc == 0 { p.alloc = 0x4000; }
    if p.alloc > 1 << 31 { return false; }
    p.alloc = align(p.alloc, 0x4000);
    true
}

fn slot_of(id: u32) -> usize { id.wrapping_sub(1) as usize % MAX }
fn find(t: &mut Table, id: u32) -> Option<&mut Surf> { let s = &mut t.s[slot_of(id)]; (id != 0 && s.id == id && s.refs > 0).then_some(s) }
fn word(s: &Surf, at: u64) -> &'static AtomicU32 { unsafe { &*((s.at + at) as *const AtomicU32) } }
/// This process's own references to the surface in a slot.
fn mine(t: &mut Table, slot: usize) -> &mut u16 { &mut t.held[slot][crate::ipc::task().max(0) as usize] }
/// Surface `id` for a caller that holds a reference, so it cannot go meanwhile: no lock.
fn held(id: u32) -> Option<&'static Surf> {
    let t = table();
    (id != 0 && *mine(t, slot_of(id)) != 0 && t.s[slot_of(id)].id == id).then(|| &t.s[slot_of(id)])
}

/// The create/lookup reply ("lock result"): 0x88 bytes, then 0x98 a plane (at least one).
fn reply(s: &Surf) -> Vec<u8> {
    let p = &s.p;
    let mut b = vec![0u8; 0x88 + p.nplanes.max(1) as usize * 0x98];
    let mut put = |o: usize, v: &[u8]| b[o..o + v.len()].copy_from_slice(v);
    let a = s.at;
    put(0x00, &(a + STATE).to_le_bytes());
    put(0x08, &a.to_le_bytes());
    put(0x10, &(a + STATE2).to_le_bytes());
    put(0x18, &s.id.to_le_bytes());
    put(0x20, &p.alloc.to_le_bytes());
    put(0x28, &p.w.to_le_bytes());
    put(0x30, &p.h.to_le_bytes());
    put(0x38, &p.bpr.to_le_bytes());
    put(0x40, &p.offset.to_le_bytes());
    put(0x48, &p.fmt.to_le_bytes());
    put(0x58, &p.nplanes.to_le_bytes());
    put(0x60, &p.bpe.to_le_bytes());
    put(0x62, &[p.ew, p.eh]);
    put(0x64, &p.cache.to_le_bytes());
    put(0x78, &(0x1_0000_1000 + s.id as u64).to_le_bytes());
    for (i, pl) in p.planes.iter().take(p.nplanes as usize).enumerate() {
        let o = 0x88 + i * 0x98;
        for (j, v) in [pl.w, pl.h, pl.base, pl.offset, pl.bpr, pl.size].iter().enumerate() { put(o + j * 8, &v.to_le_bytes()); }
        put(o + 0x30, &pl.bpe.to_le_bytes());
        put(o + 0x32, &[pl.ew, pl.eh]);
    }
    b
}

/// Room for `len` bytes in the surface RAM of `size` bytes: the lowest gap that fits.
fn ram_room(t: &Table, len: u64, size: u64) -> Option<u64> {
    let mut taken: Vec<(u64, u64)> = t.s[..t.top as usize].iter().filter(|s| s.id != 0 && s.at >= RAM).map(|s| (s.at - RAM, s.len)).collect();
    taken.sort_unstable();
    let mut from = 0;
    for (at, n) in taken {
        if at >= from + len { break; }
        from = from.max(at + n);
    }
    (from + len <= size).then_some(RAM + from)
}

/// A new surface of layout p (already laid out): its lock result.
pub fn create(p: Props) -> Result<Vec<u8>, i32> {
    tell(&p);
    let ram = crate::gpu::surface_ram();
    let len = STATE + p.alloc;
    let by_ports: u64 = { let _g = table().lock.lock(); table().s[..table().top as usize].iter().filter(|s| s.id != 0 && s.refs > 0 && s.refs == s.ports).map(|s| s.len).sum() };
    if by_ports > 128 << 20 { crate::ipc::sweep_for_surfaces(); } // only ports hold these: are they still used?
    collect();
    let _g = table().lock.lock();
    let t = table();
    settle(t, ram.is_some());
    let used = &t.s[..t.top as usize];
    let room = ram.and_then(|size| ram_room(t, len, size));
    // Without room there, an arena block: a freed one of the same size first; shortcut: other sizes are never given back to the arena.
    let again = if room.is_some() { None } else { used.iter().position(|s| s.id == 0 && s.len == len) };
    let slot = match again.or_else(|| used.iter().position(|s| s.id == 0 && s.len == 0)) {
        Some(i) => i,
        None if used.len() < MAX => { t.top += 1; t.top as usize - 1 }
        None => return Err(NO_MEMORY),
    };
    let s = &mut t.s[slot];
    if let Some(at) = room { (s.at, s.len) = (at, len); }
    else if again.is_some() { shm::zero(s.at, len); }
    else { (s.at, s.len) = (shm::BASE + shm::alloc_pages(len).ok_or(NO_MEMORY)?, len); }
    s.uses = s.uses.wrapping_add(1) % (1 << 19); // ids stay under 2^31
    (s.id, s.refs, s.kv, s.on_gpu, s.ports, s.p) = (s.uses * MAX as u32 + slot as u32 + 1, 1, 0, false, 0, p);
    t.held[slot] = [0; crate::ipc::MAXT];
    t.used[slot] = [const { AtomicU16::new(0) }; crate::ipc::MAXT];
    t.owed[slot] = 0;
    *mine(t, slot) = 1;
    let s = &t.s[slot];
    unsafe { *((s.at + ST_REGISTRY_ID) as *mut u64) = 0x1_0000_1000 + s.id as u64; *((s.at + ST_DISPLAYABLE) as *mut u8) = 1; }
    word(s, ST_SEED).store(1, Relaxed);
    Ok(reply(s))
}

/// Whether the log tells the kinds of surface this program makes: an app that is not Apple's.
pub static TELLS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Each kind once, and no more than 40: a picture an app does not show may be of a format nothing here draws.
fn tell(p: &Props) {
    static TOLD: std::sync::Mutex<Vec<(u32, u64, u64)>> = std::sync::Mutex::new(Vec::new());
    if !TELLS.load(Relaxed) { return; }
    let mut t = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    if t.len() >= 40 || t.contains(&(p.fmt, p.w, p.h)) { return; }
    t.push((p.fmt, p.w, p.h));
    crate::ipc::log(&format!("androk: a surface: {}x{} {} ({:#x}), {} planes, {} bytes a row", p.w, p.h, String::from_utf8_lossy(&p.fmt.to_be_bytes()).escape_debug(), p.fmt, p.nplanes, p.bpr));
}

/// Another reference of this process to surface id: its lock result.
pub fn lookup(id: u32) -> Result<Vec<u8>, i32> {
    let ram = crate::gpu::surface_ram(); // mapped here before an address in it is given
    let _g = table().lock.lock();
    let t = table();
    let s = find(t, id).ok_or(NOT_FOUND)?;
    if s.at >= RAM && ram.is_none() { return Err(NO_MEMORY); }
    s.refs += 1;
    let b = reply(s);
    *mine(t, slot_of(id)) += 1;
    Ok(b)
}

/// A Mach port now names the surface, and holds it until the port table's sweep finds it unused.
pub fn port_made(id: u32) { let _g = table().lock.lock(); if let Some(s) = find(table(), id) { s.refs += 1; s.ports += 1; } }
pub fn port_gone(id: u32) { let _g = table().lock.lock(); if let Some(s) = find(table(), id) { s.ports -= 1; } drop_refs(table(), id, 1); }

/// Holds a reference that is no task's: the screen's.
pub fn retain(id: u32) -> bool { let _g = table().lock.lock(); let t = table(); find(t, id).map(|s| s.refs += 1).is_some() }

/// Lets go of `n` references. The last frees the surface: an arena block at once, pages of the
/// surface RAM once the GPU has let go of them too (collect).
fn drop_refs(t: &mut Table, id: u32, n: i32) -> bool {
    let Some(s) = find(t, id) else { return false };
    s.refs -= n;
    if s.refs > 0 { return true; }
    if s.kv != 0 { shm::free(s.kv as *mut u8); s.kv = 0; }
    let event = std::mem::take(&mut s.event);
    s.named = false;
    if s.at >= RAM { t.dying += 1; } else { s.id = 0; }
    // shortcut: past 256 names the host keeps the events until it ends
    if let (true, Some(e)) = (event != 0, t.gone_events.iter_mut().find(|e| **e == 0)) { *e = event; }
    true
}
/// The shared events whose surfaces are gone, once: the host is yet to hear of them.
pub fn gone_events() -> Vec<u64> { let _g = table().lock.lock(); table().gone_events.iter_mut().map(std::mem::take).filter(|&e| e != 0).collect() }

/// The shared Metal event a surface stands for, once the host has taken its name.
pub fn event_name(id: u32) -> Option<u64> { let _g = table().lock.lock(); find(table(), id).filter(|s| s.named).map(|s| s.event) }

/// Keeps `name` for the event that surface `id` is to stand for. False where it has one or is gone.
pub fn reserve_event(id: u32, name: u64) -> bool {
    let _g = table().lock.lock();
    match find(table(), id) { Some(s) if s.event == 0 => { s.event = name; true } _ => false }
}

/// What the host said of the name kept for surface `id`.
pub fn event_named(id: u32, taken: bool) { let _g = table().lock.lock(); if let Some(s) = find(table(), id) { s.named = taken; if !taken { s.event = 0; } } }

pub fn release(id: u32) -> bool { let _g = table().lock.lock(); drop_refs(table(), id, 1) }

/// Takes back the uses of a task that has no reference left: one that was killed ends none itself, and a buffer pool made a new
/// buffer each time for one that looked used for ever. After iDroid's iosurface.cpp (GPL-3.0).
fn end_uses(t: &mut Table, slot: usize, task: usize) {
    let n = t.used[slot][task].swap(0, AcqRel) as u64;
    if n != 0 && t.s[slot].id != 0 { less(&t.s[slot], n); }
}
fn less(s: &Surf, n: u64) { let _ = uses(s).fetch_update(AcqRel, Acquire, |v| Some(v.saturating_sub(n))); }

/// Takes the uses of killed tasks off the counts. Not where they end (task_gone): that is launchd, which has no surface RAM
/// and died of the write. A process that makes a surface has it, and is the one whose pool looks at the counts.
fn settle(t: &mut Table, ram: bool) {
    for slot in 0..t.top as usize {
        if t.owed[slot] == 0 || (t.s[slot].at >= RAM && !ram) { continue; }
        let n = std::mem::take(&mut t.owed[slot]) as u64;
        if t.s[slot].id != 0 && t.s[slot].refs > 0 { less(&t.s[slot], n); }
    }
}
fn uses(s: &Surf) -> &'static AtomicU64 { unsafe { &*((s.at + ST_USE) as *const AtomicU64) } }

/// The references a task that ended still had.
pub fn task_gone(task: usize) {
    let _g = table().lock.lock();
    for slot in 0..table().top as usize {
        let n = std::mem::take(&mut table().held[slot][task]);
        if n != 0 { let t = table(); t.owed[slot] += t.used[slot][task].swap(0, AcqRel) as u32; let id = table().s[slot].id; drop_refs(table(), id, n as i32); }
    }
}

/// Gives the pages of surfaces nobody holds back to the system, once the GPU let go of them: a
/// Metal buffer or texture can outlive the surface it was made from, so the host is asked, some at
/// a time. Not for a caller with the kernel lock.
pub fn collect() {
    if table().dying == 0 || crate::gpu::surface_ram().is_none() { return; }
    let mut ask = Vec::new();
    {
        let _g = table().lock.lock();
        let t = table();
        let (top, from) = (t.top as usize, t.cursor as usize);
        for i in (0..top).map(|i| (from + i) % top) {
            if t.s[i].id == 0 || t.s[i].refs > 0 { continue; }
            if !t.s[i].on_gpu { clear(t, i); } else if ask.len() < 16 { ask.push(t.s[i].id); }
        }
        if let Some(&id) = ask.last() { t.cursor = slot_of(id) as u32 + 1; }
    }
    if ask.is_empty() { return; }
    let gone = crate::gpu::released_surfaces(&ask);
    let _g = table().lock.lock();
    let t = table();
    for (bit, &id) in ask.iter().enumerate() {
        let i = slot_of(id);
        if gone >> bit & 1 != 0 && t.s[i].id == id && t.s[i].refs <= 0 { clear(t, i); }
    }
}

/// A slot's pages of the surface RAM: zero again, and no memory of the phone's until they are used.
fn clear(t: &mut Table, slot: usize) {
    let s = &mut t.s[slot];
    if unsafe { libc::madvise(s.at as _, s.len as usize, libc::MADV_REMOVE) } != 0 { unsafe { std::ptr::write_bytes(s.at as *mut u8, 0, s.len as usize) }; }
    (s.id, s.len) = (0, 0);
    t.dying -= 1;
}

/// The GPU is to work on surface `id` in place, its `length` bytes from `base`: where its pixels lie
/// in the surface RAM, and how many they are. None for one that does not: it is copied. Takes a
/// reference, to let go (release) once the host answered: until then a poll would not find its block.
pub fn gpu_pages(id: u32, base: u64, length: u64) -> Option<(u64, u64)> {
    let _g = table().lock.lock();
    let s = find(table(), id)?;
    if s.at < RAM || base != s.at + STATE || length > s.len - STATE { return None; }
    s.refs += 1;
    s.on_gpu = true;
    word(s, ST_ON_GPU).store(1, SeqCst);
    Some((s.at + STATE - RAM, s.len - STATE))
}

/// A CPU begins to write the surface: true where the GPU works on it, which is to be told. Where it does not yet, the end tells
/// it (write_ends): a GPU without the phone's memory (Mali) may copy the pages in the middle of the write, and a photo stayed green.
fn write_begins(s: &Surf) -> bool {
    word(s, ST_UNTOLD).fetch_add(1, SeqCst);
    let told = word(s, ST_ON_GPU).load(SeqCst) != 0;
    if told { word(s, ST_UNTOLD).fetch_sub(1, SeqCst); }
    told
}
/// The write is done: whether the GPU came to know the surface meanwhile, and is to read it again.
fn write_ends(s: &Surf) -> bool {
    word(s, ST_UNTOLD).fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1)).is_ok() && word(s, ST_ON_GPU).load(SeqCst) != 0
}

/// Its layout and pixels' address, for the display (None: no such surface), holding what the GPU drew.
pub fn pixels(id: u32) -> Option<(Props, u64)> {
    let (p, at, on_gpu) = { let _g = table().lock.lock(); let s = find(table(), id)?; (s.p, s.at + STATE, s.on_gpu) };
    if on_gpu { crate::gpu::surface_lock(id, true); }
    Some((p, at))
}

/// As `pixels`, to write to them: `written` once that is done.
pub fn pixels_mut(id: u32) -> Option<(Props, u64)> {
    let (p, at, on_gpu) = { let _g = table().lock.lock(); let s = find(table(), id)?; (s.p, s.at + STATE, write_begins(s)) };
    if on_gpu { crate::gpu::surface_lock(id, false); }
    Some((p, at))
}
/// Whoever keeps a copy by the seed takes a new one.
pub fn written(id: u32) {
    let late = { let _g = table().lock.lock(); find(table(), id).is_some_and(|s| { word(s, ST_SEED).fetch_add(1, AcqRel); write_ends(s) }) };
    if late { crate::gpu::surface_lock(id, false); }
}

/// The surface's values: a dictionary in one arena block (u32 length, then OSSerializeBinary).
fn values(s: &Surf) -> Vec<(String, V)> {
    if s.kv == 0 { return vec![]; }
    let n = unsafe { *(s.kv as *const u32) } as usize;
    let b = unsafe { std::slice::from_raw_parts((s.kv + 4) as *const u8, n) };
    match crate::iokit::unserialize(b) { Some(V::Dict(d)) => d, _ => vec![] }
}

fn store(s: &mut Surf, d: Vec<(String, V)>) -> Result<(), i32> {
    let b = crate::iokit::serialize(&V::Dict(d));
    let p = shm::alloc(b.len() + 4).ok_or(NO_MEMORY)?;
    unsafe { *(p as *mut u32) = b.len() as u32; std::ptr::copy_nonoverlapping(b.as_ptr(), p.add(4), b.len()); }
    if s.kv != 0 { shm::free(s.kv as *mut u8); }
    s.kv = p as u64;
    word(s, ST_ATTACH_SIZE).store(b.len() as u32, Relaxed);
    Ok(())
}

/// Puts the changed bulk attachments of `from` into the state page, where every client reads them; without `from`, zeros.
fn change_bulk(id: u32, from: Option<&[u8]>, have: usize, changed: u64) -> Result<Vec<u8>, i32> {
    let _g = table().lock.lock();
    let s = find(table(), id).ok_or(NOT_FOUND)?;
    let at = unsafe { std::slice::from_raw_parts_mut((s.at + bulk_place().0) as *mut u8, bulk_place().1) };
    for (bit, &(o, n)) in BULK_FIELDS.iter().enumerate() {
        if changed >> bit & 1 == 0 || o + n > have.min(at.len()) { continue; }
        match from { Some(f) => at[o..o + n].copy_from_slice(&f[o..o + n]), None => at[o..o + n].fill(0) }
    }
    // Android's encoders write 5, whose numbers are BT.601's; iOS has a name for them only as 6. The GPU driver in
    // iOS makes no texture with a matrix without a name, and the video is black.
    if at[MATRIX] == 5 { at[MATRIX] = 6; }
    // QuartzCore looks a key up in IOSurfaceCopyAllValues' result of such a surface without checking it:
    // NULL while the size is 0. An empty dictionary takes 8 bytes.
    if from.is_some() && changed != 0 && word(s, ST_ATTACH_SIZE).load(Relaxed) == 0 {
        word(s, ST_ATTACH_SIZE).store(8, Relaxed);
        let _ = word(s, ST_ATTACH_SEED).compare_exchange(0, 3, Relaxed, Relaxed);
    }
    Ok(vec![])
}

fn key_of(b: &[u8]) -> String { String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).into_owned() }

/// A user-client method other than create (selector 0); its struct output.
pub fn method(sel: u32, scalars: &[u64], inb: &[u8], oscal: &mut [u64]) -> Result<Vec<u8>, i32> {
    let id_in = |b: &[u8]| b.get(..4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    match sel {
        4 => lookup(*scalars.first().ok_or(BAD_ARGUMENT)? as u32),
        13 => { // limits: alignment masks, max bytes per row, width, height; version 1 at 0x22
            let mut b = vec![0u8; 40];
            let mask = (crate::gpu::row_alignment() as u32 - 1).to_le_bytes();
            b[0..4].copy_from_slice(&mask);
            b[4..8].copy_from_slice(&mask);
            for (i, v) in [16384u64 * 16, 16384, 16384].iter().enumerate() { b[8 + i * 8..16 + i * 8].copy_from_slice(&v.to_le_bytes()); }
            b[0x22] = 1;
            Ok(b)
        }
        34 => lookup(crate::ipc::surface_of_port(*scalars.first().ok_or(BAD_ARGUMENT)? as u32).ok_or(BAD_ARGUMENT)?),
        35 => {
            let id = *scalars.first().ok_or(BAD_ARGUMENT)? as u32;
            { let _g = table().lock.lock(); find(table(), id).ok_or(NOT_FOUND)?; }
            if let Some(o) = oscal.first_mut() { *o = crate::ipc::surface_port(id) as u64; }
            Ok(vec![])
        }
        9 => { // set_value(id, pad, flags, OSSerializeBinary [value, key] or {key: value, ...}) -> seed
            let v = inb.get(12..).and_then(crate::iokit::unserialize).ok_or(BAD_ARGUMENT)?;
            let ups: Vec<(String, V)> = match v {
                V::Arr(a) if a.len() == 2 => match &a[1] { V::Str(k) => vec![(k.clone(), a[0].clone())], _ => return Err(BAD_ARGUMENT) },
                V::Dict(d) => d,
                V::Arr(a) if a.len() == 1 => match a.into_iter().next() { Some(V::Dict(d)) => d, _ => return Err(BAD_ARGUMENT) },
                _ => return Err(BAD_ARGUMENT),
            };
            let _g = table().lock.lock();
            let t = table();
            let s = find(t, id_in(inb)).ok_or(NOT_FOUND)?;
            let mut d = values(s);
            for (k, v) in ups { match d.iter_mut().find(|(n, _)| *n == k) { Some(e) => e.1 = v, None => d.push((k, v)) } }
            store(s, d)?;
            let seed = (word(s, ST_ATTACH_SEED).load(Relaxed) | 1) + 2;
            word(s, ST_ATTACH_SEED).store(seed, Relaxed);
            Ok(seed.to_le_bytes().to_vec())
        }
        10 | 11 => { // get_value / remove_value(id, pad, flags, key)
            let key = key_of(inb.get(12..).ok_or(BAD_ARGUMENT)?);
            let _g = table().lock.lock();
            let t = table();
            let s = find(t, id_in(inb)).ok_or(NOT_FOUND)?;
            let mut d = values(s);
            if sel == 11 {
                d.retain(|(n, _)| *n != key);
                store(s, d)?;
                let seed = (word(s, ST_ATTACH_SEED).load(Relaxed) | 1) + 2;
                word(s, ST_ATTACH_SEED).store(seed, Relaxed);
                return Ok(seed.to_le_bytes().to_vec());
            }
            let v = if key.is_empty() { Some(V::Dict(d)) } else { d.into_iter().find(|(n, _)| *n == key).map(|e| e.1) };
            let Some(v) = v else { return Ok(vec![]) };
            let seed = word(s, ST_ATTACH_SEED).load(Relaxed).max(3);
            let mut b = [seed, seed, 0].iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
            b.extend(crate::iokit::serialize(&v));
            Ok(b)
        }
        27 => { // set bulk attachments (the attachments, how many bytes of them, the changed ones, id)
            let size = bulk_place().1;
            let at = size.next_multiple_of(8); // 0x78, in iOS 27 0x88
            if inb.len() < at + 0x18 { return Err(BAD_ARGUMENT); }
            let long = |o: usize| u64::from_le_bytes(inb[o..o + 8].try_into().unwrap());
            if long(at) > size as u64 { return Err(BAD_ARGUMENT); }
            change_bulk(id_in(&inb[at + 0x10..]), Some(inb), long(at) as usize, long(at + 8))
        }
        // iOS 27's IOSurfaceClientQueryTransactionList (surface, records, room, two more): none waits, three zeros. After iDroid
        // (GPL-3.0). backboardd asks for each surface of a frame.
        58 => held(*scalars.first().ok_or(BAD_ARGUMENT)? as u32).map(|_| vec![]).ok_or(BAD_ARGUMENT),
        5 | 12 | 17..=22 | 24 | 31 | 33 | 43 | 44 | 50 | 52 | 54 => Ok(vec![]),
        _ => Err(UNSUPPORTED),
    }
}

/// iokit_user_client_trap on IOSurfaceRoot: index, then its arguments. CoreAnimation makes many a frame: no lock where the caller's reference is enough.
pub fn trap(index: u32, p: &[u64]) -> i32 {
    let id = p[0] as u32;
    match index {
        0 | 1 => { // the global use count up or down
            let Some(s) = held(id) else { return NOT_FOUND };
            let (n, own) = (uses(s), &table().used[slot_of(id)][crate::ipc::task().max(0) as usize]);
            if index == 0 {
                n.fetch_add(1, AcqRel);
                let _ = own.fetch_update(AcqRel, Acquire, |v| v.checked_add(1));
            } else {
                let _ = own.fetch_update(AcqRel, Acquire, |v| v.checked_sub(1)); // it may end another's use
                let _ = n.fetch_update(AcqRel, Acquire, |v| v.checked_sub(1));
            }
            0
        }
        2 | 3 => { // lock / unlock (id, options, seed*): a writer's unlock changes the seed
            let Some(s) = held(id) else { return NOT_FOUND };
            let read_only = p[1] & 1 != 0;
            // What the GPU drew is in the pixels once the lock is given, and it reads what is written under one.
            let tell = match (index, read_only) {
                (2, false) => write_begins(s),
                (2, true) => word(s, ST_ON_GPU).load(Acquire) != 0,
                (_, w) => !w && write_ends(s),
            };
            if tell { crate::gpu::surface_lock(id, read_only); }
            let w = word(s, ST_SEED);
            let seed = if index == 3 && !read_only { w.fetch_add(1, AcqRel) + 1 } else { w.load(Acquire) };
            if p[2] != 0 { unsafe { *(p[2] as *mut u32) = seed }; }
            0
        }
        4 => if held(id).is_some() { 0 } else { NOT_FOUND }, // the client's end: trap 5 lets go of its reference
        5 => {
            {
                let _g = table().lock.lock();
                let t = table();
                if *mine(t, slot_of(id)) == 1 { end_uses(t, slot_of(id), crate::ipc::task().max(0) as usize); }
                if *mine(t, slot_of(id)) == 0 || !drop_refs(t, id, 1) { return NOT_FOUND; }
                *mine(t, slot_of(id)) -= 1;
            }
            collect();
            0
        }
        // Remove bridged values: the matrix, primaries and transfer function. After iDroid (GPL-3.0): with a stale one in a
        // surface used again, CoreVideo does not write the new picture's, and WebKit's video fails with -12743.
        8 => change_bulk(id, None, bulk_place().1, 0xe0).err().unwrap_or(0),
        9 => change_bulk(id, None, bulk_place().1, p[1]).err().unwrap_or(0), // remove bulk attachments
        _ => UNSUPPORTED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What YouTube asks for before an HDR picture: compressed tiles of 16x16, served as linear rows.
    #[test]
    fn a_compressed_surface_is_a_linear_one() {
        let mut p = Props { w: 1088, h: 1152, fmt: 0x2652_6841, alloc: 1_976_384, bpr: 17408, nplanes: 1, ..Props::default() };
        p.planes[0] = Plane { w: 1088, h: 1152, bpe: 2048, ew: 16, eh: 16, bpr: 139_264, ..Plane::default() };
        assert!(layout(&mut p));
        assert_eq!((p.fmt, p.nplanes, p.bpe, p.bpr), (0x5247_6841, 0, 8, 1088 * 8));
        assert!(p.alloc >= 1088 * 8 * 1152);
        let mut two = Props { w: 64, h: 32, fmt: 0x2662_3338, ..Props::default() };
        assert!(layout(&mut two));
        assert_eq!((two.fmt, two.nplanes, two.planes[0].bpr, two.planes[1].bpr), (0x6233_6138, 2, 256, 64));
        assert!(two.planes[1].offset >= 256 * 32);
        assert!(!layout(&mut Props { w: 64, h: 32, fmt: 0x2634_3230, ..Props::default() }));
    }

    #[test]
    fn bgra_layout() {
        let mut p = Props { w: 828, h: 1792, fmt: 0x4247_5241, ..Props::default() };
        assert!(layout(&mut p));
        assert_eq!((p.bpe, p.bpr), (4, 3328)); // 828 * 4 = 3312, rounded up to 64
        assert_eq!(p.alloc, align(3328 * 1792, 0x4000));
        let mut y = Props { w: 100, h: 50, fmt: 0x3432_3076, ..Props::default() };
        assert!(layout(&mut y));
        assert_eq!(y.nplanes, 2);
        assert_eq!(y.planes[1].offset, align(128 * 50, 64));
    }

    #[test]
    fn a_surface_stands_for_one_event_until_it_is_gone() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        gone_events();
        let mut p = Props { w: 16, h: 16, ..Props::default() };
        assert!(layout(&mut p));
        let id = u32::from_le_bytes(create(p).unwrap()[0x18..0x1c].try_into().unwrap());
        assert!(reserve_event(id, 91) && !reserve_event(id, 92));
        assert_eq!(event_name(id), None); // not before the host took it
        event_named(id, false);
        assert!(reserve_event(id, 93));
        event_named(id, true);
        assert_eq!(event_name(id), Some(93));
        assert!(retain(id));
        while event_name(id).is_some() { release(id); }
        assert_eq!((gone_events(), gone_events()), (vec![93], vec![]));
        assert!(!reserve_event(id, 94));
    }

    #[test]
    fn a_killed_tasks_uses_end_with_it() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let mut p = Props { w: 16, h: 16, ..Props::default() };
        assert!(layout(&mut p));
        let id = u32::from_le_bytes(create(p).unwrap()[0x18..0x1c].try_into().unwrap());
        assert!(retain(id)); // another holds it too
        let count = || uses(find(table(), id).unwrap()).load(Acquire);
        for i in [0, 0, 0, 1] { assert_eq!(trap(i, &[id as u64, 0, 0]), 0); }
        uses(find(table(), id).unwrap()).fetch_add(1, AcqRel); // the other's use
        assert_eq!(count(), 3);
        assert_eq!(trap(5, &[id as u64, 0, 0]), 0); // this task's last reference
        assert_eq!(count(), 1);
        // Killed, with the surface in memory that the process that sees to it has not mapped: only told to those that have.
        let (slot, task) = (slot_of(id), crate::ipc::task().max(0) as usize);
        lookup(id).unwrap();
        assert_eq!(trap(0, &[id as u64, 0, 0]), 0);
        let at = std::mem::replace(&mut table().s[slot].at, RAM + 0x4000);
        task_gone(task);
        settle(table(), false);
        assert_eq!(table().owed[slot], 1);
        table().s[slot].at = at;
        assert_eq!(count(), 2);
        settle(table(), true);
        assert_eq!((count(), table().owed[slot]), (1, 0));
        assert!(release(id));
    }

    /// The call as iOS 27.3's IOSurfaceClientSetBulkAttachments makes it (0xa0 bytes).
    #[test]
    fn bulk_attachments_of_27() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let mut p = Props { w: 16, h: 16, ..Props::default() };
        assert!(layout(&mut p));
        let id = u32::from_le_bytes(create(p).unwrap()[0x18..0x1c].try_into().unwrap());
        let mut arg = vec![7u8; 0x84];
        arg.resize(0xa0, 0);
        arg[0x88..0x90].copy_from_slice(&0x84u64.to_le_bytes());
        arg[0x90..0x98].copy_from_slice(&(1u64 << 1 | 1 << 19).to_le_bytes());
        arg[0x98..0x9c].copy_from_slice(&id.to_le_bytes());
        crate::identity::A20.store(true, Relaxed);
        let r = method(27, &[], &arg, &mut []);
        crate::identity::A20.store(false, Relaxed);
        r.unwrap();
        let s = find(table(), id).unwrap();
        let at = |o: usize| unsafe { *((s.at + 0x34) as *const u8).add(o) };
        assert_eq!((at(31), at(32), at(47), at(115), at(116), at(127), at(128)), (0, 7, 7, 0, 7, 7, 0));
        assert_eq!(trap(5, &[id as u64, 0, 0]), 0);
    }

    /// The call as iOS 18.7.2's IOSurfaceClientSetBulkAttachments makes it (0x90 bytes).
    #[test]
    fn bulk_attachments() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let mut p = Props { w: 16, h: 16, ..Props::default() };
        assert!(layout(&mut p));
        let b = create(p).unwrap();
        let id = u32::from_le_bytes(b[0x18..0x1c].try_into().unwrap());
        let mut arg = vec![7u8; BULK_18.1];
        arg.resize(0x90, 0);
        arg[0x78..0x80].copy_from_slice(&(BULK_18.1 as u64).to_le_bytes());
        arg[0x80..0x88].copy_from_slice(&(1u64 << 1 | 1 << 17).to_le_bytes());
        arg[0x88..0x8c].copy_from_slice(&id.to_le_bytes());
        method(27, &[], &arg, &mut []).unwrap();
        let s = find(table(), id).unwrap();
        let at = |o: usize| unsafe { *((s.at + BULK_18.0) as *const u8).add(o) };
        assert_eq!((at(31), at(32), at(47), at(48), at(100), at(101), at(102)), (0, 7, 7, 0, 0, 7, 0));
        assert_eq!(word(s, ST_ATTACH_SIZE).load(Relaxed), 8);
        assert_eq!(trap(9, &[id as u64, 1 << 1, 0]), 0);
        assert_eq!((at(32), at(101)), (0, 7));
        for (given, kept) in [(5, 6), (1, 1), (9, 9)] {
            arg[MATRIX] = given;
            arg[0x80..0x88].copy_from_slice(&(1u64 << 5).to_le_bytes());
            method(27, &[], &arg, &mut []).unwrap();
            assert_eq!(at(MATRIX), kept);
        }
        assert_eq!((trap(8, &[id as u64, 0, 0]), at(MATRIX), at(101)), (0, 0, 7));
        assert_eq!((trap(5, &[id as u64, 0, 0]), trap(5, &[id as u64, 0, 0])), (0, NOT_FOUND));
    }

    #[test]
    fn a_write_begun_before_the_gpu_knew_the_surface_is_told_at_its_end() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let mut p = Props { w: 8, h: 8, fmt: 0x4247_5241, ..Props::default() };
        assert!(layout(&mut p));
        let id = u32::from_le_bytes(create(p).unwrap()[0x18..0x1c].try_into().unwrap());
        let s = held(id).unwrap();
        // The GPU never comes; then in the middle of the first of two writes; then it is there before.
        assert_eq!((write_begins(s), write_ends(s)), (false, false));
        assert_eq!((write_begins(s), write_begins(s)), (false, false));
        word(s, ST_ON_GPU).store(1, SeqCst);
        assert_eq!((write_ends(s), write_ends(s)), (true, true));
        assert_eq!((write_begins(s), write_ends(s)), (true, false));
        word(s, ST_ON_GPU).store(0, SeqCst);
        trap(5, &[id as u64, 0, 0]);
    }

    /// Needs the GPU's host (tools/gpu-linux): ANDROI_GPU=<its socket> cargo test --release -- --ignored
    #[test]
    #[ignore]
    fn the_gpu_works_on_a_surface_in_place_and_its_pages_come_back() {
        use crate::gpu;
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        unsafe { gpu::WINDOW = |size| Some(libc::mmap(std::ptr::null_mut(), size as usize, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE, -1, 0) as u64) };
        let mut p = Props { w: 828, h: 1792, fmt: 0x4247_5241, ..Props::default() };
        assert!(layout(&mut p));
        let new = || { let b = create(p).unwrap(); let w = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap()); (w(0), w(0x18) as u32) };
        let (base, id) = new();
        assert!(base >= RAM, "{base:#x}");
        let px = base as *mut u32;
        unsafe { px.write_volatile(0xff11_2233) };
        assert_eq!(gpu::open(gpu::RGFX), 0);
        gpu::method(gpu::RGFX, 0x100, &[], &[], 0, &mut [0; 5]).unwrap();
        let mut block = [0; 5];
        gpu::method(gpu::RGFX, 0x109, &[base, p.alloc, 0x4000, 1, id as u64, 1], &[], 0, &mut block).unwrap();
        let mut seed = 0u32;
        assert_eq!(trap(2, &[id as u64, 0, &mut seed as *mut u32 as u64]), 0); // waits for the GPU
        assert_eq!((seed, unsafe { px.read_volatile() }), (1, 0xff11_2233));
        assert_eq!(gpu::present_surface(id, 0, 0, 1, 0), None); // no display there
        // Let go of here while the GPU still has it: another surface gets other pages.
        assert_eq!(trap(5, &[id as u64, 0, 0]), 0);
        let (other, other_id) = new();
        assert!(other != base && other_id != id && find(table(), id).is_none());
        // Let go of there too: the pages are given out again, as zeroes.
        gpu::method(gpu::RGFX, 8, &[block[0]], &[], 0, &mut []).unwrap();
        for _ in 0..100 { collect(); if table().dying == 0 { break; } std::thread::sleep(std::time::Duration::from_millis(10)); }
        let (again, again_id) = new();
        assert_eq!((again, unsafe { px.read_volatile() }), (base, 0));
        assert!(again_id != id);
        // A task that ends lets go of what it had.
        task_gone(crate::ipc::task() as usize);
        assert!(find(table(), other_id).is_none() && find(table(), again_id).is_none());
    }
}
