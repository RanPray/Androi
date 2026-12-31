//! Mach IPC shared by every guest process: the port table, each task's port names, the message
//! queues and the kernel's MIG answers for the task, host and thread ports. Lives in the shared
//! kernel memory (shm.rs). Follows iDroid's kernel (ipc.cpp, mig.cpp, mach.cpp; GPL-3.0): a message
//! is kept with port ids in place of names, and the receiver gets names of its own for them.
//! Send rights are counted for MACH_NOTIFY_NO_SENDERS (no_senders); a port's slot is freed by a sweep
//! that looks for it everywhere (sweep_ports), not by the count.

use crate::shm;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering::*};

/// Where messages go (androk's log) and how out-of-line memory is mapped (androk's guest memory):
/// set by `run`, so the IPC itself has no guest and is tested on any machine.
pub static mut LOG: fn(&str) = |s| { use std::io::Write; let _ = writeln!(std::io::stderr(), "{s}"); }; // a closed stderr must not panic
pub static mut MAP: fn(u64) -> Option<u64> = |size| {
    let p = unsafe { libc::mmap(std::ptr::null_mut(), size as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) };
    (p != libc::MAP_FAILED).then_some(p as u64)
};
/// Where guest memory of an address, size, alignment and VM_FLAGS goes (androk's allocator); None: no space.
/// Reservations without access that the program made in a range: empty where nobody asks for them.
pub static mut VM_HELD: fn(u64, u64) -> Vec<(u64, u64)> = |_, _| Vec::new();
pub static mut VM_PLACE: fn(u64, u64, u64, u32) -> Option<u64> = |_, _, _, _| None;
/// Gives a guest range back (androk's allocator), for mach_vm_deallocate.
pub static mut VM_FREE: fn(u64, u64) = |_, _| {};
/// mprotect of guest memory, code too (vm::mprotect).
/// The guest's return addresses at this thread's system call, for the log (set by run).
pub static mut WHERE: fn() -> String = String::new;
pub static mut VM_PROTECT: fn(u64, u64, i32) -> i32 = |at, len, prot| unsafe { libc::mprotect(at as _, len as usize, prot) };
pub(crate) fn log(s: &str) { unsafe { LOG(s) } }

/// Fixed names in every task.
pub const TASK: u32 = 0x103;
pub const HOST: u32 = 0x203;
pub const HOST_PRIV: u32 = 0x303;
pub const THREAD: u32 = 0x403;
pub const CLOCK: u32 = 0x503;

const SEND_INVALID_DEST: u64 = 0x1000_0003;
const SEND_INVALID_HEADER: u64 = 0x1000_0010;
const SEND_TIMED_OUT: u64 = 0x1000_0004;
const SEND_NO_BUFFER: u64 = 0x1000_000d;
const RCV_INVALID_NAME: u64 = 0x1000_4002;
const RCV_TIMED_OUT: u64 = 0x1000_4003;
const RCV_TOO_LARGE: u64 = 0x1000_4004;
const RCV_PORT_CHANGED: u64 = 0x1000_4006;
const COMPLEX: u32 = 0x8000_0000;
const MIG_BAD_ID: i32 = -303;
const KERN_INVALID_ARGUMENT: i32 = 4;
const PORT_RECEIVE: u8 = 16;
const PORT_SEND: u32 = 17;
const PORT_SEND_ONCE: u32 = 18;

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
enum Kobj { None, Set, Task, Host, HostPriv, Thread, Clock, Semaphore, MemEntry, IoMain, IoIterator, IoEntry, IoConnect, Voucher, IoSurface, Fileport, Eventlink, TaskToken, IoEvent }

const MAXP: usize = 1 << 17;
pub const MAXT: usize = 512;
const MAXN: usize = 8192;

/// `refs`: the references to it: its send rights (a task's user references, those in messages and those
/// the kernel keeps), and one for the name of its receive right; `mscount`: how many send rights were
/// made. `ns`: the port to tell once no send right is left (MACH_NOTIFY_NO_SENDERS); `dn`: who is told
/// of its death (DeadS).
#[repr(C)]
struct PortS { used: u8, kobj: Kobj, special_reply: bool, trace_move: bool, watched: bool, recv_task: i32, kdata: u64, head: u64, tail: u64, count: u32, seq: AtomicU32, limit: u32, links: u64, ctx: u64, pd: u32, trace_request: u32, boot_sync_dest: u32, idle: u32, sync_dest: u32, carrier: u32, refs: u32, mscount: u32, ns: u32, dn: u64 }
/// Somebody asked to be told, at port `tell`, when the port that task `task` calls `name` dies.
#[repr(C)]
struct DeadS { next: u64, task: u32, name: u32, tell: u32 }
/// A port's place in a port set (Kobj::Set). As in XNU a port may be in many sets at once (CFRunLoop
/// has one for each mode) and its messages stay on the port. `next`: the port's next link. A set's
/// list (`before`, `after`; `head` its first) begins with the links whose ports hold messages, the
/// one waiting longest in front: `tail` is the last of those, 0 while no port has any.
#[repr(C)]
struct LinkS { port: u32, set: u32, next: u64, before: u64, after: u64 }
/// `container`: the data container the sandbox knows it by (NUL-terminated, empty without one);
/// `once`: the names that are send-once rights, a bit each (mach_port_type tells them apart);
/// `band`: the jetsam priority runningboardd gave it (memorystatus_control), 0 for idle; `suspended`: since
/// when it keeps it suspended (pid_suspend; monotonic seconds, 0 while it may run), `held`: 1 meanwhile; `dirty`, `clean`: whether it
/// has work, and since when it has none (dirty_control).
#[repr(C)]
struct TaskS { used: u8, _p: [u8; 3], pid: i32, held: AtomicU32, uid: u32, gid: u32, persona: u32, exe: [u8; 256], special: [u32; 16], registered: [u32; 3], dyld: [u64; 2], names: [u32; MAXN], urefs: [u16; MAXN], once: [u64; MAXN / 64], springboard_boot_until: u64, band: i32, suspended: u64, dirty: u32, clean: u64, container: [u8; 1024] }
const NO_PERSONA: u32 = u32::MAX;
#[repr(C)]
struct Kernel { events: [AtomicU32; MAXT], lock: shm::Lock, ready: u32, next_port: u32, next_task: u32, since_sweep: u32, swept: u32, next_trace: u32, init_pid: i32, host_special: [u32; 16], entries: [Entry; MAXE], made: Made, ports: [PortS; MAXP], tasks: [TaskS; MAXT], npersona: u32, persona_next: u32, personas: [[u8; 348]; 64], surfaces: crate::iosurface::Table, battery: Battery, watchers: [Watcher; 256], passcode: crate::passcode::State, net: crate::net::Shared, motion: crate::hid::Motion, folders: AtomicU32, gone_events: [u64; 512], costs: [crate::jetsam::Cost; crate::jetsam::COSTS] }
/// The last battery reading (none while `readings` is 0).
#[repr(C)]
struct Battery { readings: u32, last: crate::battery::Report }
/// Who is told of a change of an IOKit service (`node`). `wake`: the notification port; `notifier`: the iterator
/// port the client holds while interested, with its data (0: a free slot); `task`, `pid`: whose they are.
#[repr(C)]
#[derive(Clone, Copy)]
struct Watcher { node: u32, wake: u32, notifier: u32, data: u64, task: u32, pid: i32, refs: [u64; 8] }
impl Watcher {
    fn there(&self) -> bool {
        let (n, w, t) = (&k().ports[self.notifier as usize], &k().ports[self.wake as usize], &k().tasks[self.task as usize]);
        self.notifier != 0 && t.used != 0 && t.pid == self.pid && w.used != 0 && w.recv_task == self.task as i32 && n.used != 0 && n.kobj == Kobj::IoIterator && n.kdata == self.data
    }
}
const _: () = assert!(0x1000 + std::mem::size_of::<Kernel>() < 64 << 20); // below the arena's allocations
/// A memory entry: [off, off + size) of the kernel memory file, inside the run of pages it came with
/// (shm::alloc_pages), which other entries may stand for too. `serial`: the run's, never used
/// twice (0: a free slot). `port`: its kernel port, 0 once nobody holds it; the run goes back when no
/// process maps it either (collect). `snapshot`: a copy nobody may write in place, since several
/// processes got it as their own. `maker`: the pid it was made for.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Entry { off: u64, size: u64, run: u64, run_size: u64, serial: u64, port: u32, maker: i32, snapshot: bool }
/// What the entries made since the last collection came to, and when the next may be.
#[repr(C)]
struct Made { bytes: u64, entries: u32, serial: u64, not_before: u64 }
const MAXE: usize = 16384;
#[repr(u8)]
#[derive(Clone, Copy, Debug)]
enum TraceKind { Request, Reply, Transfer }

#[repr(C)]
#[derive(Clone, Copy)]
struct MsgTrace { number: u32, kind: TraceKind }

#[repr(C)]
struct MsgS { next: u64, len: u32, sender: i32, trace: MsgTrace } // sender: task index, -1 = the kernel
const MSG_HEADER: usize = std::mem::size_of::<MsgS>();

/// Each task's event word: a message queued for it, or a change to its knotes, moves it on, and its
/// kevent waits sleep on it (run/kevent.rs) whichever process queued the message.
pub fn events() -> &'static AtomicU32 { &k().events[me()] }
/// Something happened for task `t` (a port's recv_task; negative: no receiver).
fn raise(t: i32) {
    if let Some(e) = usize::try_from(t).ok().and_then(|t| k().events.get(t)) { e.fetch_add(1, Release); shm::wake_all(e); }
}
pub fn raise_me() { raise(me() as i32) }

fn k() -> &'static mut Kernel { shm::fixed::<Kernel>(0x1000) }
#[track_caller]
fn lock() -> shm::Guard<'static> { k().lock.lock() }
/// Runs f without the kernel lock that the caller (send, for a kernel object) holds.
#[track_caller]
pub fn unlocked<T>(f: impl FnOnce() -> T) -> T { k().lock.unlocked(f) }

/// This process's task (an index into the shared table).
static ME: AtomicI32 = AtomicI32::new(-1);
fn me() -> usize { ME.load(Relaxed) as usize }
pub fn task() -> i32 { ME.load(Relaxed) }

fn new_id(kobj: Kobj, kdata: u64, recv: i32) -> u32 {
    let k = k();
    k.since_sweep += 1;
    if k.since_sweep as usize >= MAXP / 8 { k.since_sweep = 0; sweep_ports(); }
    for _ in 1..MAXP {
        k.next_port = (k.next_port % (MAXP as u32 - 1)) + 1;
        let p = &mut k.ports[k.next_port as usize];
        if p.used == 0 {
            p.used = 1; p.kobj = kobj; p.special_reply = false; p.trace_move = false; p.watched = false; p.kdata = kdata; p.recv_task = recv; p.head = 0; p.tail = 0; p.count = 0; p.limit = 0; p.links = 0; p.pd = 0; p.trace_request = 0; p.boot_sync_dest = 0; p.sync_dest = 0; p.carrier = 0; p.idle = 0; p.refs = 0; p.mscount = 0; p.ns = 0; p.dn = 0;
            return k.next_port;
        }
    }
    log("androk: Mach port table full");
    0
}

/// Frees the ports nothing refers to any longer: no task's name or special port, no message on a
/// queue, no other port. Without it every reply port and dead service port kept its slot, and a boot
/// filled the table (launchd then got port 0 and crashed). A port goes at the second sweep in a row
/// that finds it so, and not within 2 s of the first: a right may be between two holders outside
/// the lock. The lock is held.
fn sweep_ports() -> u32 {
    let k = k();
    // Processes that ended unseen by reaped (not this kernel's children).
    let gone: Vec<usize> = (0..MAXT).filter(|&t| {
        let p = k.tasks[t].pid;
        k.tasks[t].used != 0 && p > 0 && unsafe { libc::kill(p, 0) } != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }).collect();
    for t in gone { task_gone(t); }
    let mut held = vec![false; MAXP];
    let mut refs = vec![0u32; MAXP];
    let mut hold = |id: u32, n: u32| if (id as usize) < MAXP { held[id as usize] = true; refs[id as usize] += n; };
    k.host_special.iter().for_each(|&id| hold(id, 1));
    for t in k.tasks.iter().filter(|t| t.used != 0) {
        for (i, &id) in t.names.iter().enumerate() { hold(id, if t.once[i / 64] >> (i % 64) & 1 != 0 { 0 } else { t.urefs[i] as u32 }); }
        t.special.iter().chain(&t.registered).for_each(|&id| hold(id, 1));
    }
    for p in k.ports.iter().filter(|p| p.used != 0) {
        for id in [p.pd, p.boot_sync_dest, p.sync_dest, p.ns] { hold(id, 0); }
        let mut at = p.dn;
        while at != 0 { let d = unsafe { &*(at as *const DeadS) }; hold(d.tell, 0); at = d.next; }
        let mut at = if p.kobj == Kobj::Set { 0 } else { p.head };
        while at != 0 {
            let m = unsafe { &*(at as *const MsgS) };
            let msg = unsafe { std::slice::from_raw_parts_mut((at as *mut u8).add(MSG_HEADER), m.len as usize) };
            hold(u32_at(msg, 12), 0);
            for (id, kind) in rights(msg) { hold(id, (kind as u32 == PORT_SEND) as u32); }
            at = m.next;
        }
    }
    // The count goes by what is there: a right counted twice would keep NO_SENDERS from ever coming.
    let mut wrong = 0;
    for id in 1..MAXP as u32 {
        let p = &mut k.ports[id as usize];
        if p.used == 0 || p.kobj != Kobj::None || p.recv_task == DEAD || p.refs == refs[id as usize] { continue; }
        wrong += 1;
        if wrong <= 5 { log(&format!("androk: {} has {} references, {} were counted (told: {})", holder(id), refs[id as usize], p.refs, p.ns)); }
        p.refs = refs[id as usize];
        no_senders(id);
    }
    let now = (monotonic_seconds() as u32).max(1);
    let (mut used, mut freed) = (0, 0);
    for (id, p) in k.ports.iter_mut().enumerate().filter(|(_, p)| p.used != 0) {
        used += 1;
        // A live receive right goes with its task.
        let may = match p.kobj {
            Kobj::None | Kobj::Set => p.recv_task == DEAD,
            Kobj::Semaphore => p.count == 0, // no waiter
            Kobj::Host | Kobj::HostPriv | Kobj::Clock => false,
            _ => true,
        };
        if !may || held[id] { p.idle = 0; }
        else if p.idle == 0 { p.idle = now; }
        else if now.saturating_sub(p.idle) >= 2 {
            p.used = 0;
            while let Some(d) = unsafe { (p.dn as *mut DeadS).as_ref() } { let next = d.next; shm::free(p.dn as *mut u8); p.dn = next; }
            freed += 1;
            if p.kobj == Kobj::IoSurface { crate::iosurface::port_gone(p.kdata as u32); }
            if p.kobj == Kobj::Eventlink { end_link(id as u32); }
            // shortcut: past 512 names the host keeps the events until it ends
            if let (Kobj::IoEvent, Some(e)) = (p.kobj, k.gone_events.iter_mut().find(|e| **e == 0)) { *e = p.kdata; }
            if p.kobj == Kobj::MemEntry { k.entries[p.kdata as usize].port = 0; } // collect takes its pages back
        }
    }
    log(&format!("androk: ports: {used} in use, {freed} freed, {wrong} miscounted"));
    if used > 24_000 { log(&census()); }
    wrong
}

/// Who keeps the ports. The table filled in 4.8 hours on a phone (Snapdragon 720G), and all of iOS ended. The lock is held.
fn census() -> String {
    let k = k();
    let name = |t: usize| { let e = &k.tasks[t].exe; let e = &e[..e.iter().position(|&c| c == 0).unwrap_or(0)]; format!("{} {}", String::from_utf8_lossy(e.rsplit(|&c| c == b'/').next().unwrap_or(e)), k.tasks[t].pid) };
    let (mut kinds, mut names, mut lost) = (std::collections::HashMap::<String, u32>::new(), vec![], 0);
    let mut named = vec![false; MAXP];
    for (t, task) in k.tasks.iter().enumerate().filter(|(_, t)| t.used != 0) {
        let (mut n, mut dead) = (0, 0);
        for &id in task.names.iter().filter(|&&id| id != 0) {
            let p = &k.ports[id as usize];
            n += 1;
            dead += matches!(p.kobj, Kobj::None | Kobj::Set) as u32 * (p.recv_task == DEAD) as u32;
            if p.recv_task == t as i32 || p.recv_task < 0 { named[id as usize] = true; }
        }
        names.push((n, dead, name(t)));
    }
    let mut queues = vec![];
    for (id, p) in k.ports.iter().enumerate().filter(|(_, p)| p.used != 0) {
        let state = match p.recv_task { DEAD => "dead", IN_TRANSIT => match &k.ports[p.carrier as usize] {
            c if c.used == 0 => "on its way to a freed port",
            _ if p.carrier == id as u32 => "on its way to itself",
            c => match c.recv_task { DEAD => "on its way to a dead port", IN_TRANSIT => "on its way to one on its way", _ => "on its way" },
        }, t if t >= 0 => "live", _ => "" };
        // A receive right that its task has no name for, or an object that no task has.
        let kept = if named[id] { "" } else { " unnamed" };
        lost += (p.recv_task >= 0 && !named[id]) as u32;
        *kinds.entry(format!("{:?} {state}{kept}", p.kobj)).or_default() += 1;
        if p.kobj != Kobj::Set && p.count > 20 { queues.push((p.count, id as u32)); }
    }
    let mut kinds: Vec<_> = kinds.into_iter().collect();
    kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
    names.sort_by_key(|n| std::cmp::Reverse(n.0));
    queues.sort_by_key(|q| std::cmp::Reverse(q.0));
    let list = |v: Vec<String>| v.join(", ");
    format!("androk: ports by kind: {}; {lost} live ones without a name; names (dead ones): {}; longest queues: {}",
        list(kinds.iter().take(12).map(|(k, n)| format!("{k} {n}")).collect()), list(names.iter().take(10).map(|(n, d, who)| format!("{who} {n} ({d})")).collect()),
        list(queues.iter().take(5).map(|&(_, id)| holder(id)).collect()))
}

/// The sweep now, for its surfaces' ports, but not again within 2 s: a port goes at the second one.
pub fn sweep_for_surfaces() {
    let _g = lock();
    let now = monotonic_seconds() as u32;
    if now.saturating_sub(k().swept) >= 2 { k().swept = now; sweep_ports(); }
}

/// Task `t`'s process is gone: its rights go, its task and thread ports are dead names, and its slot
/// may be another process's. Its pid stays for the messages it left queued.
fn task_gone(t: usize) {
    for i in 1..MAXN {
        let id = k().tasks[t].names[i];
        let p = &k().ports[id as usize];
        if id != 0 && matches!(p.kobj, Kobj::Task | Kobj::Thread) && p.kdata == t as u64 { end_port(id); }
    }
    end_names(t);
    let task = &mut k().tasks[t];
    for slot in task.special.iter_mut().chain(&mut task.registered) { keep(slot, 0); }
    crate::iosurface::task_gone(t);
    k().tasks[t].used = 0;
}

/// As XNU's ipc_space_terminate: task `t`'s receive rights are destroyed (launchd takes back service
/// ports), the port of each send-once right it holds gets MACH_NOTIFY_SEND_ONCE (a client blocked on a
/// reply from it gets an error instead of waiting forever), and its send rights go. Names of kernel
/// objects stay for what still runs in it.
fn end_names(t: usize) {
    for i in 6..MAXN {
        let id = k().tasks[t].names[i];
        let p = &k().ports[id as usize];
        // Who waits at the other end in another process is told at once.
        if id != 0 && p.kobj == Kobj::Eventlink { end_link(id); }
        if id == 0 || p.recv_task != t as i32 { continue; }
        match p.kobj { Kobj::None => destroy_receive_id(id), Kobj::Set => destroy_set_id(id), _ => {} }
    }
    for i in 6..MAXN {
        let task = &mut k().tasks[t];
        let id = task.names[i];
        let p = &mut k().ports[id as usize];
        if id == 0 || !matches!(p.kobj, Kobj::None | Kobj::Set) { continue; }
        let (n, once) = (task.urefs[i] as u32, is_once(t, i));
        (task.names[i], task.urefs[i]) = (0, 0);
        set_once(t, i, false);
        forget_dead(t, name_of(i), id);
        if once { notify_send_once(id); } else { p.refs = p.refs.saturating_sub(n); no_senders(id); }
    }
}

fn name_of(i: usize) -> u32 { (i as u32) << 8 | 3 }
fn is_once(t: usize, i: usize) -> bool { k().tasks[t].once[i / 64] >> (i % 64) & 1 != 0 }
fn set_once(t: usize, i: usize, on: bool) {
    let w = &mut k().tasks[t].once[i / 64];
    *w = *w & !(1 << (i % 64)) | (on as u64) << (i % 64);
}

/// A send right to port `id` went. With none left, who asked is told (MACH_NOTIFY_NO_SENDERS), once.
/// CoreAnimation's fences end this way, and an XPC service learns that its client went: without it
/// every app that opened or closed stood still for the fences' time-outs, half a second each.
fn no_senders(id: u32) {
    let p = &mut k().ports[id as usize];
    // A task's receive right has one of the references.
    if p.ns == 0 || p.recv_task == DEAD || p.refs > (p.recv_task >= 0) as u32 { return; }
    let to = std::mem::take(&mut p.ns);
    notify(to, 70, Some(p.mscount));
}
fn drop_send(id: u32) {
    let p = &mut k().ports[id as usize];
    p.refs = p.refs.saturating_sub(1);
    no_senders(id);
}
/// The kernel keeps a send right to port `id` in `slot` instead of the one there.
fn keep(slot: &mut u32, id: u32) {
    k().ports[id as usize].refs += 1;
    let old = std::mem::replace(slot, id);
    if old != 0 { drop_send(old); }
}

/// Port `id` is dead: the kernel object (a task or a thread) it stood for is gone.
fn end_port(id: u32) {
    let p = &mut k().ports[id as usize];
    (p.kobj, p.recv_task) = (Kobj::None, DEAD);
    tell_dead(id);
}
/// Port `id` just died: whoever asked gets MACH_NOTIFY_DEAD_NAME for its name of it, and that name a
/// reference more, which goes with the message.
fn tell_dead(id: u32) {
    let p = &mut k().ports[id as usize];
    let ns = std::mem::take(&mut p.ns);
    if ns != id { notify_send_once(ns); }
    let mut at = std::mem::take(&mut p.dn);
    while let Some(d) = unsafe { (at as *const DeadS).as_ref() } {
        let (t, name, tell) = (d.task as usize, d.name, d.tell);
        let next = d.next;
        shm::free(at as *mut u8);
        at = next;
        if k().tasks[t].used == 0 || id_of(t, name) != id { continue; }
        dead_ref(t, name);
        notify(tell, 72, Some(name));
    }
}
/// One reference more to task t's dead name, for a notification that tells of it.
fn dead_ref(t: usize, name: u32) {
    let i = (name >> 8) as usize;
    let task = &mut k().tasks[t];
    if is_once(t, i) { set_once(t, i, false); k().ports[task.names[i] as usize].refs += task.urefs[i] as u32; }
    if task.urefs[i] != u16::MAX { task.urefs[i] += 1; k().ports[task.names[i] as usize].refs += 1; }
}
/// Task t's request about its name of port `id` is over: the port it was to tell.
fn forget_dead(t: usize, name: u32, id: u32) -> u32 {
    let mut at = &mut k().ports[id as usize].dn;
    while let Some(d) = unsafe { (*at as *mut DeadS).as_mut() } {
        if (d.task as usize, d.name) != (t, name) { at = &mut d.next; continue; }
        let (tell, next) = (d.tell, d.next);
        shm::free(*at as *mut u8);
        *at = next;
        return tell;
    }
    0
}

/// The port id a name stands for in task t.
fn id_of(t: usize, name: u32) -> u32 {
    let i = (name >> 8) as usize;
    if name & 0xff != 3 || i == 0 || i >= MAXN { return 0; }
    k().tasks[t].names[i]
}

/// Task t's name for port id with the kind of right: the one it has (counting a new user ref
/// when `count`), or a new one. A send-once right gets its own name, as in XNU, so mach_port_type
/// can tell it apart (BoardServices checks).
fn name_in_for(t: usize, id: u32, once: bool, count: bool) -> u32 {
    if id == 0 { return 0; }
    let task = &mut k().tasks[t];
    let p = &mut k().ports[id as usize];
    if !once {
        for j in 1..MAXN {
            if task.names[j] == id && !is_once(t, j) {
                if count && task.urefs[j] != u16::MAX { task.urefs[j] += 1; p.refs += 1; }
                return name_of(j);
            }
        }
    }
    // Freed names are not handed out again at once: XNU's names carry a generation, these do not.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let from = NEXT.load(Relaxed) as usize;
    match (0..MAXN - 6).map(|i| 6 + (from + i) % (MAXN - 6)).find(|&i| task.names[i] == 0) {
        Some(i) => {
            NEXT.store((i - 5) as u32, Relaxed);
            (task.names[i], task.urefs[i]) = (id, 1);
            set_once(t, i, once);
            if !once { p.refs += 1; }
            name_of(i)
        }
        None => {
            static ONCE_FULL: std::sync::Once = std::sync::Once::new();
            ONCE_FULL.call_once(|| {
                let mut kinds = std::collections::BTreeMap::new();
                for &id in task.names.iter().filter(|&&id| id != 0) {
                    let p = &k().ports[id as usize];
                    let what = match p.recv_task { _ if p.used == 0 => "freed", DEAD => "dead", x if x == t as i32 => "receive", _ => "send" };
                    *kinds.entry(format!("{:?} {what}", p.kobj)).or_insert(0) += 1;
                }
                log(&format!("androk: port name space full: {kinds:?}"));
            });
            0
        }
    }
}

/// A right under `name` left this task (moved in a message, or its port is gone): one user ref
/// less, and no name once none is left. The lock is held.
fn drop_ref(name: u32) {
    let (t, i) = (me(), (name >> 8) as usize);
    let id = id_of(t, name);
    let task = &mut k().tasks[t];
    // Of a name with more references than fit it is not known how many went: it stays.
    if id == 0 || i < 6 || is_once(t, i) || task.urefs[i] == u16::MAX { return; }
    task.urefs[i] -= 1;
    k().ports[id as usize].refs = k().ports[id as usize].refs.saturating_sub(1);
    if task.urefs[i] == 0 { free_name(t, i); }
}
/// drop_ref for a send right: the last reference to a receive right's name is that right's.
fn drop_send_ref(name: u32) {
    let (t, i) = (me(), (name >> 8) as usize);
    if i < MAXN && k().tasks[t].urefs[i] == 1 && k().ports[id_of(t, name) as usize].recv_task == t as i32 { return; }
    drop_ref(name);
}
/// Name `i` of task t is free again; who waits to hear of its port's death is told that the name went.
fn free_name(t: usize, i: usize) {
    let id = std::mem::take(&mut k().tasks[t].names[i]);
    k().tasks[t].urefs[i] = 0;
    set_once(t, i, false);
    let tell = forget_dead(t, name_of(i), id);
    if tell != 0 { notify(tell, 65, Some(name_of(i))); } // MACH_NOTIFY_PORT_DELETED
}
fn name_in_right(t: usize, id: u32, once: bool) -> u32 { name_in_for(t, id, once, true) }
fn name_in(t: usize, id: u32) -> u32 { name_in_right(t, id, false) }

/// Sets up the shared table (once) and a task for this process: `task` made by the parent, or new.
pub fn init(task: Option<i32>) {
    if shm::init(None).is_err() { return; } // tests: the arena exists after the first call
    let _g = lock();
    let k = k();
    if k.ready == 0 {
        k.ready = 1;
        for (n, kind) in [(2usize, Kobj::Host), (3, Kobj::HostPriv), (5, Kobj::Clock)] { let _ = n; let _ = new_id(kind, 0, -1); }
    }
    // A program that posix_spawn made of this process (SETEXEC, xpcproxy) keeps only the special ports.
    let t = match task { Some(t) => { end_names(t as usize); t as usize } None => match new_task_locked() { Some(t) => t, None => return } };
    k.tasks[t].pid = unsafe { libc::getpid() };
    ME.store(t as i32, Relaxed);
}

/// A fork's child: from here on this process is that task.
pub fn become_task(t: i32) {
    ME.store(t, Relaxed);
    ENDING.store(0, Relaxed);
    k().tasks[t as usize].pid = unsafe { libc::getpid() };
}
/// The host pid of a task whose process has just been made; and a task whose process could not be.
pub fn set_pid(t: i32, pid: i32) { let _g = lock(); k().tasks[t as usize].pid = pid; }
pub fn drop_task(t: i32) { let _g = lock(); task_gone(t as usize); }
/// This process's path as its task has it, for a fork's child.
pub fn my_exe() -> String { exe(&k().tasks[me()]).unwrap_or_default() }
/// Tables a fork must find at rest (proc::fork).
pub fn still() -> Option<impl Sized> { Some((SHARED.try_lock().ok()?, SNAPSHOTS.try_lock().ok()?)) }

fn new_task_locked() -> Option<usize> {
    let k = k();
    // The slot unused the longest: a message still queued names its sender by its slot.
    let t = (0..MAXT).map(|i| (k.next_task as usize + i) % MAXT).find(|&t| k.tasks[t].used == 0)?;
    k.next_task = t as u32 + 1;
    let task = &mut k.tasks[t];
    task.used = 1;
    task.pid = 0;
    task.exe[0] = 0;
    task.springboard_boot_until = 0;
    task.dyld = [0; 2];
    (task.band, task.suspended, task.dirty) = (-1, 0, 0);
    task.held.store(0, SeqCst);
    task.container[0] = 0;
    (task.uid, task.gid) = (0, 0); // root, as launchd and the boot tasks run
    task.persona = NO_PERSONA;
    task.names = [0; MAXN];
    task.urefs = [0; MAXN];
    task.once = [0; MAXN / 64];
    task.special = [0; 16];
    task.registered = [0; 3];
    let ids = [new_id(Kobj::Task, t as u64, -1), 1, 2, new_id(Kobj::Thread, t as u64, -1), 3];
    for (i, id) in ids.into_iter().enumerate() { k.tasks[t].names[i + 1] = id; }
    Some(t)
}

/// A task for a process about to be spawned: it inherits this task's special ports (bootstrap among
/// them). Port actions then set its special ports from names of this task.
pub fn spawn_task(ports: &[(i32, u32)]) -> Option<i32> {
    let _g = lock();
    let t = new_task_locked()?;
    let k = k();
    for i in 0..16 { let id = k.tasks[me()].special[i]; keep(&mut k.tasks[t].special[i], id); }
    for i in 0..3 { let id = k.tasks[me()].registered[i]; keep(&mut k.tasks[t].registered[i], id); }
    (k.tasks[t].uid, k.tasks[t].gid) = (k.tasks[me()].uid, k.tasks[me()].gid);
    k.tasks[t].persona = k.tasks[me()].persona;
    k.tasks[t].container = k.tasks[me()].container;
    set_ports(t, ports);
    Some(t as i32)
}

/// This task's own special ports from port actions, for posix_spawn with SETEXEC: xpcproxy empties
/// its bootstrap port and hands the job's one to the program it becomes this way.
pub fn exec_ports(ports: &[(i32, u32)]) {
    let _g = lock();
    set_ports(me(), ports);
}

fn set_ports(t: usize, ports: &[(i32, u32)]) {
    let k = k();
    for &(which, name) in ports {
        let id = id_of(me(), name);
        match which { 0..=15 => keep(&mut k.tasks[t].special[which as usize], id), 100..=102 => keep(&mut k.tasks[t].registered[which as usize - 100], id), _ => {} }
    }
}

const SPRINGBOARD_EXE: &str = "/System/Library/CoreServices/SpringBoard.app/SpringBoard";
const SPRINGBOARD_BOOT_SECS: u64 = 300;
const BOOT_TRANSIT_WAIT: std::time::Duration = std::time::Duration::from_secs(20);
const MACH_SEND_TIMEOUT: u64 = 0x10;
const MACH_SEND_NOTIFY: u64 = 0x80;
const MACH_RCV_TIMEOUT: u64 = 0x100;
const MACH_RCV_SYNC_WAIT: u64 = 0x4000;
const XPC_SYNC_REQUEST: u32 = 0x4000_0000;

pub fn monotonic() -> std::time::Duration {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now); }
    std::time::Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}
fn monotonic_seconds() -> u64 { monotonic().as_secs() }

/// Records task `t`'s host pid and guest executable path, for csops and proc_info from other processes.
pub fn set_task(t: i32, pid: i32, p: &str) {
    let _g = lock();
    let task = &mut k().tasks[t as usize];
    task.pid = pid;
    let n = p.len().min(255);
    task.exe[..n].copy_from_slice(&p.as_bytes()[..n]);
    task.exe[n] = 0;
    // Who waits for this (NOTE_EXEC): launchd and the program that started it. It looked for it twenty times a second.
    let parent = unsafe { libc::getppid() };
    for (t, _) in k().tasks.iter().enumerate().filter(|(i, t)| t.used != 0 && (*i == 0 || t.pid == parent)) { raise(t as i32); }
    task.springboard_boot_until = if p == SPRINGBOARD_EXE { monotonic_seconds() + SPRINGBOARD_BOOT_SECS } else { 0 };
}

/// This process's dyld_all_image_infos, as its dyld tells.
pub fn set_dyld(addr: u64, size: u64) { let _g = lock(); k().tasks[me()].dyld = [addr, size]; }

/// The guest executable path of the process with host pid `pid`.
pub fn exe_of(pid: i32) -> Option<String> { exe(k().tasks.iter().find(|t| t.used != 0 && t.pid == pid)?) }
fn exe(t: &TaskS) -> Option<String> {
    let n = t.exe.iter().position(|&c| c == 0)?;
    (n > 0).then(|| String::from_utf8_lossy(&t.exe[..n]).into_owned())
}

/// The data container of the process with host pid `pid`, as sandbox_container_path_for_pid tells it. Without it
/// PlugInKit ends an extension as it starts (the Calendar widget and every intents extension among them).
pub fn container_of(pid: i32) -> Option<String> {
    let _g = lock();
    let t = k().tasks.iter().find(|t| t.used != 0 && t.pid == pid)?;
    let n = t.container.iter().position(|&c| c == 0)?;
    (n > 0).then(|| String::from_utf8_lossy(&t.container[..n]).into_owned())
}
/// Gives task `t` the container `path` (empty: none).
pub fn set_container(t: i32, path: &[u8]) {
    let _g = lock();
    let c = &mut k().tasks[t as usize].container;
    let n = path.len().min(c.len() - 1);
    c[..n].copy_from_slice(&path[..n]);
    c[n] = 0;
}
pub fn task_of(pid: i32) -> Option<i32> { k().tasks.iter().position(|t| t.used != 0 && t.pid == pid).map(|t| t as i32) }

/// memorystatus_control(SET_PRIORITY_PROPERTIES): the jetsam band runningboardd puts a process in.
pub fn set_band(pid: i32, band: i32) {
    let _g = lock();
    if let Some(t) = k().tasks.iter_mut().find(|t| t.used != 0 && t.pid == pid) { t.band = band; }
}

/// pid_suspend and pid_resume, which runningboardd calls as nothing or something needs a process again.
/// False: no such process. Its threads stand still as they next leave the kernel (`stand_still`).
pub fn suspend(pid: i32, on: bool) -> bool {
    let _g = lock();
    let Some(t) = k().tasks.iter_mut().find(|t| t.used != 0 && t.pid == pid) else { return false };
    if on == (t.suspended != 0) { return true; }
    t.suspended = if on { monotonic_seconds().max(1) } else { 0 };
    t.held.store(on as u32, SeqCst);
    if !on { shm::wake_all(&t.held); }
    if let Some(exe) = exe(t) { crate::jetsam::tell_android(pid, &exe, on); }
    if on { log(&format!("androk: suspended pid {pid} (band {}): {}", t.band, exe(t).unwrap_or_default())); }
    true
}

/// The seconds a suspended program still runs. Its own threads tell the render server that its last picture is done; iOS 27's
/// wallpaper, stopped between the picture and the telling, left the screen waiting for that for good.
const GRACE: u64 = 3;
/// Before this thread goes back to guest code: waits while the process is suspended. Widgets and wallpapers that iOS 27 had
/// suspended drew on and took the CPU from the screen. Nowhere else, so that none stands still with a lock of the kernel's
/// (after iDroid's wait_task_hold, GPL-3.0).
pub fn stand_still() {
    let Some(t) = k().tasks.get(me()) else { return };
    while t.held.load(SeqCst) != 0 {
        if monotonic_seconds() < t.suspended + GRACE { return; }
        shm::wait(&t.held, 1, None);
    }
}

/// proc_info's dirty control (bsd/kern/kern_memorystatus.c): a daemon that tracks says when it has work, so the
/// kernel may end it while it has none. The flags as proc_get_dirty tells them, and TERMINATED: asked to end.
const TRACKED: u32 = 1;
const MAY_EXIT: u32 = 2;
const DIRTY: u32 = 4;
const TERMINATED: u32 = 0x100;
/// It asked for longer before it ends (PROC_DIRTY_DEFER, PROC_DIRTY_DEFER_ALWAYS); proc_get_dirty does not tell.
const DEFERS: u32 = 0x200;
pub fn dirty_control(pid: i32, flavor: u64, arg: u64) -> Result<u64, i32> {
    let _g = lock();
    let mine = pid == k().tasks[me()].pid;
    let t = k().tasks.iter_mut().find(|t| t.used != 0 && t.pid == pid).ok_or(3)?; // ESRCH
    match flavor {
        3 => return Ok((t.dirty & 0xf) as u64),
        4 => return Ok(0), // DEFER and LAUNCH_IN_PROGRESS: neither kept
        _ if !mine => return Err(1), // EPERM. shortcut: nobody else marks a process (proc_set_dirty of another, for a shutdown)
        _ if t.dirty & TERMINATED != 0 && !(flavor == 2 && arg != 0 && t.dirty & DIRTY != 0) => return Err(16), // EBUSY: it exits then
        1 => t.dirty |= TRACKED | if arg & 2 != 0 { MAY_EXIT } else { 0 } | if arg & 0x14 != 0 { DEFERS } else { 0 },
        _ => t.dirty = t.dirty & !DIRTY | if arg != 0 { DIRTY } else { 0 },
    }
    t.clean = monotonic_seconds().max(1);
    Ok(0)
}
/// proc_terminate: SIGKILL for a daemon without work, SIGTERM for any other; it gets no new work.
pub fn terminate(pid: i32) -> Result<i32, i32> {
    let _g = lock();
    let t = k().tasks.iter_mut().find(|t| t.used != 0 && t.pid == pid).ok_or(3)?;
    t.dirty |= TERMINATED;
    Ok(if t.dirty & (TRACKED | DIRTY) == TRACKED || t.suspended != 0 { 9 } else { 15 })
}

/// A program that nothing needs now, and since when: suspended by runningboardd, or a daemon without work.
#[derive(Clone, Debug)]
pub struct Idle { pub pid: i32, pub since: u64, pub exe: String, pub suspended: bool, pub defers: bool }
fn idle_since(t: &TaskS) -> Option<(u64, bool)> {
    if t.suspended != 0 { return Some((t.suspended, true)); }
    (t.dirty & (TRACKED | MAY_EXIT | DIRTY) == TRACKED | MAY_EXIT).then_some((t.clean, false))
}
pub fn idle() -> Vec<Idle> {
    let _g = lock();
    k().tasks.iter().filter(|t| t.used != 0 && t.pid > 0).filter_map(|t| {
        let (since, suspended) = idle_since(t)?;
        Some(Idle { pid: t.pid, since, exe: exe(t).unwrap_or_default(), suspended, defers: t.dirty & DEFERS != 0 })
    }).collect()
}
/// Ends it if it is still idle; a daemon that has a message to read is not, unless `force`.
pub fn end_idle(p: &Idle, force: bool) -> bool {
    let _g = lock();
    let Some(t) = k().tasks.iter().position(|t| t.used != 0 && t.pid == p.pid) else { return false };
    if idle_since(&k().tasks[t]) != Some((p.since, p.suspended)) { return false; }
    if !p.suspended && !force && k().ports.iter().any(|q| q.used != 0 && q.recv_task == t as i32 && q.kobj == Kobj::None && q.count != 0) { return false; }
    // With the lock held, so it does not end with a kernel table half changed; what runs of it
    // stops within microseconds.
    unsafe { libc::kill(p.pid, libc::SIGKILL); libc::usleep(100); }
    true
}
pub fn say(s: &str) { log(s) }

/// What this process may still take, as iOS tells an app: up to half of the phone's memory, if Android has it.
pub fn available_memory() -> u64 {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    let mut pages = statm.split(' ').skip(1).map(|n| n.parse::<u64>().unwrap_or(0));
    let mine = pages.next().unwrap_or(0).saturating_sub(pages.next().unwrap_or(0)) * unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    let m = crate::jetsam::Memory::now();
    ((m.total << 19).saturating_sub(mine)).min(m.free << 20)
}

/// The jetsam band of an iOS program (100: on the screen), -1 where runningboardd gave none; None for a program of Androi's own.
pub fn band(pid: i32) -> Option<i32> { let _g = lock(); k().tasks.iter().find(|t| t.used != 0 && t.pid == pid).map(|t| t.band) }
/// Every live task: host pid, user, group, guest executable path.
pub fn tasks() -> Vec<(i32, u32, u32, String)> {
    let k = k();
    k.tasks.iter().filter(|t| t.used != 0 && t.pid > 0).map(|t| {
        let n = t.exe.iter().position(|&c| c == 0).unwrap_or(0);
        (t.pid, t.uid, t.gid, String::from_utf8_lossy(&t.exe[..n]).into_owned())
    }).collect()
}

/// This process's guest user and group (one id for real and effective).
pub fn creds() -> (u32, u32) { let t = &k().tasks[me()]; (t.uid, t.gid) }
pub fn set_uid(u: u32) { k().tasks[me()].uid = u; }
pub fn set_gid(g: u32) { k().tasks[me()].gid = g; }

/// posix_spawn's persona attributes (_posix_spawn_persona_info: id, flags, uid, gid): the task
/// enters the persona, with the ids the flags name (POSIX_SPAWN_PERSONA_UID/GID). After iDroid's
/// proc.cpp adopt_persona (GPL-3.0).
pub fn adopt_persona(t: i32, info: [u32; 4]) {
    let task = &mut k().tasks[t as usize];
    task.persona = info[0];
    if info[1] & 0x10000 != 0 { task.uid = info[2]; }
    if info[1] & 0x20000 != 0 { task.gid = info[3]; }
}

/// launchd's host pid (guest pid 1): set by launchd, read by the others for getppid and kill.
pub fn set_init_pid(pid: i32) { k().init_pid = pid; }
pub fn init_pid() -> i32 { k().init_pid }

/// task_for_pid / task_name_for_pid: a port for the task of host pid `pid` (0: none).
pub fn task_port_of_pid(pid: i32) -> u32 {
    let _g = lock();
    match k().tasks.iter().position(|t| t.used != 0 && t.pid == pid) { Some(t) => name_in(me(), k().tasks[t].names[1]), None => 0 }
}

/// A send right standing for a descriptor (fileport): data is host pid << 32 | the host fd that keeps it open.
pub fn fileport(data: u64) -> u32 { let _g = lock(); kernel_port_with(Kobj::Fileport, data) }
/// What a fileport name of this task stands for.
pub fn fileport_of(name: u32) -> Option<u64> {
    let _g = lock();
    match kobject(me(), name) { Some((Kobj::Fileport, d)) => Some(d as u64), _ => None }
}
/// pid_for_task: the host pid behind a task port.
pub fn pid_of_task(name: u32) -> Option<i32> {
    let _g = lock();
    match kobject(me(), name) { Some((Kobj::Task, t)) => k().tasks.get(t as usize).filter(|t| t.used != 0).map(|t| t.pid), _ => None }
}
/// A new thread's port.
pub fn thread_port() -> u32 { let _g = lock(); kernel_port(Kobj::Thread) }
/// Translate a dispatch drain-lock name to a live thread port in this task.
pub fn workloop_owner(name: u32) -> Option<u32> {
    let _g = lock();
    // Every name androk assigns has generation bits 3, which libdispatch masks out.
    let name = name | 3;
    let t = me();
    match kobject(t, name) {
        Some((Kobj::Thread, task)) if task == t => Some(name),
        _ => None,
    }
}
/// A thread's port goes with the thread: its name and the port are free again.
pub fn drop_thread_port(name: u32) {
    let _g = lock();
    let i = (name >> 8) as usize;
    if name & 0xff != 3 || i < 6 || i >= MAXN { return; } // the task's fixed names stay
    let k = k();
    let id = k.tasks[me()].names[i] as usize;
    if id == 0 || !matches!(k.ports[id].kobj, Kobj::Thread) { return; }
    k.ports[id].refs = k.ports[id].refs.saturating_sub(k.tasks[me()].urefs[i] as u32);
    free_name(me(), i);
    end_port(id as u32);
    if k.ports[id].refs == 0 { k.ports[id].used = 0; } // or another task has a name for it: the sweep frees it
}

/// A port for a kernel object: the same object keeps its port (and so its name in this task),
/// or each registry lookup would take a new name and fill the task's names (backboardd did).
/// An iterator is new every time; io_object_release frees it (release_iterator).
fn kernel_port_with(kind: Kobj, data: u64) -> u32 {
    use std::collections::HashMap;
    static SEEN: std::sync::Mutex<Option<HashMap<(u8, u64), u32>>> = std::sync::Mutex::new(None);
    let key = (kind as u8, data);
    let mut seen = SEEN.lock().unwrap();
    let seen = seen.get_or_insert_with(HashMap::new);
    let own = matches!(kind, Kobj::IoIterator | Kobj::IoEvent); // one of a kind, never looked up again
    let id = match seen.get(&key) {
        Some(&id) if !own && { let p = &k().ports[id as usize]; p.used != 0 && p.kobj == kind && p.kdata == data } => id,
        _ => {
            let id = new_id(kind, data, -1);
            if !own { seen.insert(key, id); }
            if kind == Kobj::IoSurface { crate::iosurface::port_made(data as u32); } // held for as long as the port lives (sweep_ports)
            id
        }
    };
    name_in(me(), id)
}

/// mach_port_deallocate of an IOKit iterator (io_object_release): its name and port are free again.
pub fn release_iterator(name: u32) {
    let _g = lock();
    let i = (name >> 8) as usize;
    if name & 0xff != 3 || i < 6 || i >= MAXN { return; }
    let id = k().tasks[me()].names[i] as usize;
    if id == 0 || k().ports[id].kobj != Kobj::IoIterator { return; }
    free_name(me(), i);
    k().ports[id].used = 0;
}

/// Gives the pages back that only entries without a port stand for and no process maps. lsd hands every
/// process a copy of the LaunchServices store: with none given back the 4 GiB were full 140 s
/// into a boot, and every message after that was dropped. After iDroid's memobj.cpp (GPL-3.0). It
/// reads every process's maps, so it runs on a thread of its own, and without the lock.
fn collect() {
    { let _g = lock(); sweep_ports(); } // a port nobody holds goes at the second sweep
    std::thread::sleep(std::time::Duration::from_millis(2200));
    { let _g = lock(); sweep_ports(); }
    give_back();
}

fn give_back() {
    let (mut gone, pids) = {
        let _g = lock();
        let k = k();
        (k.entries.iter().copied().enumerate().filter(|(_, e)| e.serial != 0 && e.port == 0).collect::<Vec<_>>(),
         k.tasks.iter().filter(|t| t.used != 0 && t.pid > 0).map(|t| t.pid).collect::<Vec<_>>())
    };
    let mut mapped = vec![];
    for pid in pids {
        match std::fs::read_to_string(format!("/proc/{pid}/maps")) {
            Ok(maps) => mapped.extend(arena_maps(&maps).map(|(_, len, off, _)| (off, off + len))),
            Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ESRCH)) => {} // it ended
            Err(e) => { log(&format!("androk: memory entries stay: maps of {pid}: {e}")); return; }
        }
    }
    gone.retain(|(_, e)| !mapped.iter().any(|&(lo, hi)| lo < e.run + e.run_size && e.run < hi));
    let (runs, live, bytes, most) = {
        let _g = lock();
        let k = k();
        let mut runs = std::collections::HashMap::new();
        for (i, e) in gone {
            // Another collection may have been quicker, and the slot be another entry's.
            if k.entries[i].serial != e.serial || k.entries[i].port != 0 { continue; }
            k.entries[i] = Entry::default();
            runs.insert(e.serial, (e.run, e.run_size));
        }
        let mut live = std::collections::HashMap::new();
        for e in k.entries.iter().filter(|e| e.serial != 0) { live.insert(e.serial, (e.maker, e.run_size)); runs.remove(&e.serial); }
        let mut makers = std::collections::HashMap::<i32, u64>::new();
        for &(maker, size) in live.values() { *makers.entry(maker).or_default() += size; }
        (runs, live.len(), makers.values().sum::<u64>(), makers.into_iter().max_by_key(|m| m.1).unwrap_or_default())
    };
    for &(run, size) in runs.values() { shm::free_pages(run, size); }
    log(&format!("androk: kernel memory: {} MiB ever used, memory entries keep {} MiB in {live} runs (most: {} MiB of pid {}), {} MiB in {} runs given back",
        shm::used() >> 20, bytes >> 20, most.1 >> 20, most.0, runs.values().map(|r| r.1).sum::<u64>() >> 20, runs.len()));
}

/// The arena's pages a process maps besides the arena itself, from its maps: address, length,
/// offset in the arena, whether shared.
fn arena_maps(maps: &str) -> impl Iterator<Item = (u64, u64, u64, bool)> + '_ {
    maps.lines().filter(|l| l.contains("androk-kernel")).filter_map(|l| {
        let mut f = l.split_whitespace();
        let ((lo, hi), perms, off) = (f.next()?.split_once('-')?, f.next()?, f.next()?);
        let hex = |s| u64::from_str_radix(s, 16).ok();
        let (lo, hi) = (hex(lo)?, hex(hi)?);
        (lo < shm::BASE || lo >= shm::BASE + shm::SIZE).then_some((lo, hi - lo, hex(off)?, perms.ends_with('s')))
    })
}

/// mach_port_deallocate / mod_refs(SEND, -1): one send right on `name` goes. The name is
/// forgotten once its last send right goes (a live receive right of this task keeps it), so
/// names are reused instead of filling the task's table.
pub fn release_send(name: u32) {
    let _g = lock();
    let id = id_of(me(), name);
    drop_send_ref(name); // not a send-once right: drop_send_once takes it
    no_senders(id);
}

/// n more send rights under `name`: copies (mod_refs(SEND, +n)), or `made` from the receive right.
pub fn add_send_refs(name: u32, n: u32, made: bool) {
    let _g = lock();
    let (t, i) = (me(), (name >> 8) as usize);
    let id = id_of(t, name);
    if id == 0 || i < 6 || is_once(t, i) { return; }
    let (task, p) = (&mut k().tasks[t], &mut k().ports[id as usize]);
    let n = n.min((u16::MAX - task.urefs[i]) as u32);
    task.urefs[i] += n as u16;
    p.refs += n;
    if made { p.mscount += n; }
}

/// The kernel object a name of task t stands for.
fn kobject(t: usize, name: u32) -> Option<(Kobj, usize)> {
    let id = id_of(t, name);
    let p = &k().ports[id as usize];
    (id != 0 && p.used != 0).then_some((p.kobj, p.kdata as usize))
}
/// What the calls of all programs cost.
pub fn costs() -> &'static [crate::jetsam::Cost] { &k().costs }
/// The IOSurface table, in the shared arena with the rest of the kernel.
pub fn surfaces() -> &'static mut crate::iosurface::Table { &mut k().surfaces }
/// A send right to a port standing for surface id (IOSurfaceCreateMachPort). The caller holds the lock (serve).
pub fn surface_port(id: u32) -> u32 { kernel_port_with(Kobj::IoSurface, id as u64) }
/// The surface a port of this task stands for. The caller holds the lock (serve).
pub fn surface_of_port(name: u32) -> Option<u32> { match kobject(me(), name) { Some((Kobj::IoSurface, id)) => Some(id as u32), _ => None } }
/// The shared event a port of this task stands for (gpu.rs). The caller holds the lock (serve).
/// A surface can stand for one too (iosurface.rs, event_name).
pub fn event_of_port(name: u32) -> Option<u64> {
    match kobject(me(), name) { Some((Kobj::IoEvent, e)) => Some(e as u64), Some((Kobj::IoSurface, id)) => crate::iosurface::event_name(id as u32), _ => None }
}
/// The shared events whose ports nobody holds any more, once: the host is yet to hear of them.
pub fn gone_events() -> Vec<u64> { let _g = lock(); k().gone_events.iter_mut().map(std::mem::take).filter(|&e| e != 0).collect() }
/// The registry node and type of a user client's port (iokit_user_client_trap).
/// Without the lock, as every IOSurface call asks it: this task's name holds the port.
pub fn connection(name: u32) -> Option<(usize, u32)> {
    match kobject(me(), name) { Some((Kobj::IoConnect, d)) => Some((d & 0xffff_ffff, (d >> 32) as u32)), _ => None }
}
fn kernel_port(kind: Kobj) -> u32 { let id = new_id(kind, me() as u64, -1); name_in(me(), id) }

/// A port whose receive right is gone: sends to it fail.
const DEAD: i32 = -2;
/// A receive right carried by an enqueued message, between the sender and receiver.
const IN_TRANSIT: i32 = -3;

/// The receive right `name` is destroyed (mach_port_destruct, mod_refs -1 on the receive right): its
/// queued messages go, the send-once reply right of each gets MACH_NOTIFY_SEND_ONCE (as XNU's
/// ipc_kmsg_destroy, which wakes a client waiting for a reply that will not come), and later sends
/// fail with MACH_SEND_INVALID_DEST.
pub fn destroy_receive(name: u32) {
    let _g = lock();
    let id = id_of(me(), name);
    if id == 0 { return; }
    let p = &k().ports[id as usize];
    if p.kobj != Kobj::None || p.recv_task != me() as i32 { return; }
    destroy_receive_id(id);
    drop_ref(name); // the send rights left, if any, are a dead name
}

/// mod_refs(PORT_SET, -1): the set is gone and its members, with their messages, are in one less.
pub fn destroy_set(name: u32) {
    let _g = lock();
    let id = id_of(me(), name);
    if id == 0 || k().ports[id as usize].kobj != Kobj::Set { return; }
    destroy_set_id(id);
    drop_ref(name);
}

fn destroy_set_id(id: u32) {
    while let Some(l) = link(k().ports[id as usize].head) { leave_set(l.port, id); }
    let p = &mut k().ports[id as usize];
    p.recv_task = DEAD;
    p.seq.fetch_add(1, Release);
    shm::wake_all(&p.seq);
}

fn link(at: u64) -> Option<&'static mut LinkS> { (at != 0).then(|| unsafe { &mut *(at as *mut LinkS) }) }

/// Takes a link out of its set's list.
fn unlist(l: &LinkS) {
    let set = &mut k().ports[l.set as usize];
    if set.tail == l as *const LinkS as u64 { set.tail = l.before; }
    match link(l.before) { Some(b) => b.after = l.after, None => set.head = l.after }
    if let Some(a) = link(l.after) { a.before = l.before; }
}

/// Puts a link in its set's list, behind those with messages; `full`: it is one of them.
fn list(l: &mut LinkS, full: bool) {
    let at = l as *mut LinkS as u64;
    let set = &mut k().ports[l.set as usize];
    l.before = set.tail;
    l.after = match link(set.tail) { Some(b) => std::mem::replace(&mut b.after, at), None => std::mem::replace(&mut set.head, at) };
    if let Some(a) = link(l.after) { a.before = at; }
    if full { set.tail = at; }
}

/// The queue of port `id` got its first message, or lost one: its links take their new places.
fn relist(id: u32) {
    let (mut at, full) = (k().ports[id as usize].links, k().ports[id as usize].head != 0);
    while let Some(l) = link(at) {
        unlist(l);
        list(l, full);
        at = l.next;
    }
}

fn join_set(port: u32, set: u32) -> bool {
    let mut at = k().ports[port as usize].links;
    while let Some(l) = link(at) {
        if l.set == set { return false; }
        at = l.next;
    }
    let Some(b) = shm::alloc(std::mem::size_of::<LinkS>()) else { log("androk: kernel memory full, port not in its set"); return false };
    let l = link(b as u64).unwrap();
    let p = &mut k().ports[port as usize];
    *l = LinkS { port, set, next: std::mem::replace(&mut p.links, b as u64), before: 0, after: 0 };
    let full = p.head != 0;
    list(l, full);
    if full { signal(set); }
    true
}

fn leave_set(port: u32, set: u32) -> bool {
    let mut at = &mut k().ports[port as usize].links;
    while let Some(l) = link(*at) {
        if l.set != set { at = &mut l.next; continue; }
        unlist(l);
        *at = l.next;
        shm::free(l as *mut LinkS as *mut u8);
        return true;
    }
    false
}
fn leave_sets(port: u32) { while let Some(l) = link(k().ports[port as usize].links) { leave_set(port, l.set); } }

/// A message waits on port or set `id`: its receivers look again.
fn signal(id: u32) {
    let p = &k().ports[id as usize];
    p.seq.fetch_add(1, Release);
    shm::wake_all(&p.seq);
    if p.watched { raise(p.recv_task); }
}

/// A MACHPORT knote looks at this port or set from now on: its messages move the task's event word.
/// The others' only wake the threads that receive on it, not the kevent poller as well.
pub fn watch(name: u32) {
    let _g = lock();
    if let Some(id) = receive_id(name) { k().ports[id as usize].watched = true; }
}

/// Where a receive on `id` finds its first message: the port itself, or the member of the set that
/// has waited longest (then the next one: a port that keeps its messages goes behind the others).
/// 0: no message.
fn source(id: u32) -> u32 {
    let p = &k().ports[id as usize];
    if p.kobj != Kobj::Set { return if p.head != 0 { id } else { 0 }; }
    if p.tail == 0 { 0 } else { link(p.head).map_or(0, |l| l.port) }
}

/// Takes the first message off port `id`'s queue.
fn take_first(id: u32) -> *mut MsgS {
    let p = &mut k().ports[id as usize];
    let first = p.head as *mut MsgS;
    p.head = unsafe { (*first).next };
    if p.head == 0 { p.tail = 0; }
    p.count -= 1;
    relist(id);
    first
}

fn destroy_receive_id(id: u32) {
    leave_sets(id);
    let p = &mut k().ports[id as usize];
    if p.pd != 0 {
        // MACH_NOTIFY_PORT_DESTROYED: the receive right and its queue go to the notify port's
        // receiver (launchd takes back a service port this way), not to death.
        let to = std::mem::take(&mut p.pd);
        (p.recv_task, p.carrier) = (IN_TRANSIT, to);
        let h = [PORT_SEND_ONCE << 8 | COMPLEX, 40, 0, to, 0, 69, 1, id, 0, 16 << 16];
        enqueue_from(to, bytemuck(&h).to_vec(), -1);
        p.seq.fetch_add(1, Release);
        shm::wake_all(&p.seq);
        return;
    }
    p.recv_task = DEAD;
    // Wake a receiver blocked on the destroyed right so it leaves mach_msg (PORT_CHANGED).
    p.seq.fetch_add(1, Release);
    shm::wake_all(&p.seq);
    tell_dead(id);
    discard_queue(id);
}

/// The messages on dead port `id` go, with the rights in them.
fn discard_queue(id: u32) {
    let p = &mut k().ports[id as usize];
    let mut at = p.head;
    (p.head, p.tail, p.count) = (0, 0, 0);
    while at != 0 {
        let m = unsafe { &*(at as *const MsgS) };
        let next = m.next;
        let msg = unsafe { std::slice::from_raw_parts((at as *const u8).add(MSG_HEADER), m.len as usize) };
        trace_message(m.trace, "discarded: receive right destroyed", id, msg);
        discard(at as *mut MsgS);
        at = next;
    }
}

/// The thread that is ending this process (0: none). Its ports go before the process does: another
/// thread that sees them gone would crash on it, and could take the shared lock into the grave.
static ENDING: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
pub fn stay_if_ending() {
    let t = ENDING.load(Acquire);
    if t != 0 && t != unsafe { libc::gettid() } { k().lock.release_if_mine("a task's end"); loop { unsafe { libc::pause() }; } }
}

/// This process is ending (exit, abort, crash): its rights go now, before it is reaped.
pub fn task_end() {
    let me = unsafe { libc::gettid() };
    if ENDING.compare_exchange(0, me, std::sync::atomic::Ordering::AcqRel, Relaxed).is_err_and(|t| t != me) { stay_if_ending(); }
    let t = ME.load(Relaxed);
    if t < 0 || shm::init(None).is_err() { return; }
    let _g = lock();
    end_names(t as usize);
}

/// A child reaped by wait4 (one killed with no chance to run task_end too): its receive rights go.
pub fn reaped(pid: i32) {
    if pid <= 0 { return; }
    let _g = lock();
    let Some(t) = k().tasks.iter().position(|t| t.used != 0 && t.pid == pid) else { return };
    task_gone(t);
}

/// A notification of the kernel's (mach/notify.h) to port `to`: the header, the NDR record and, but
/// for MACH_NOTIFY_SEND_ONCE, a word (a name or a count).
fn notify(to: u32, id: u32, word: Option<u32>) -> bool {
    if to == 0 || k().ports[to as usize].recv_task == DEAD { return false; }
    let mut msg = bytemuck(&[PORT_SEND_ONCE << 8, 32 + 4 * word.is_some() as u32, 0, to, 0, id]).to_vec();
    msg.extend_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0]);
    msg.extend(word.unwrap_or(0).to_le_bytes().iter().take(4 * word.is_some() as usize));
    enqueue_from(to, msg, -1)
}
fn notify_send_once(id: u32) -> bool { notify(id, 71, None) }

/// mach_port_request_notification: `notify` names the port to tell, with the disposition `how` (0: no
/// longer). As XNU's, except that the right of a request it replaces is not handed back. A kern_return_t.
pub fn request_notification(name: u32, what: u32, sync: u32, notify: u32, how: u32) -> u64 { let _g = lock(); request_notification_locked(name, what, sync, notify, how) }
fn request_notification_locked(name: u32, what: u32, sync: u32, to: u32, how: u32) -> u64 {
    const INVALID_NAME: u64 = 15; const INVALID_RIGHT: u64 = 17; const INVALID_CAPABILITY: u64 = 20;
    let t = me();
    let tell = if how == PORT_SEND_ONCE { take_send_once(to).unwrap_or(0) } else { id_of(t, to) };
    if to != 0 && tell == 0 { return INVALID_CAPABILITY; }
    let id = id_of(t, name);
    if id == 0 { return INVALID_NAME; }
    let p = &mut k().ports[id as usize];
    let mine = p.kobj == Kobj::None && p.recv_task == t as i32;
    match what {
        69 if mine => p.pd = tell, // PORT_DESTROYED
        70 if mine => { // NO_SENDERS: now, if there were `sync` send rights and none is left
            p.ns = tell;
            if sync <= p.mscount { no_senders(id); }
        }
        // DEAD_NAME, SEND_POSSIBLE (which tells of the port's death too, and is all libdispatch asks for).
        72 | 66 => {
            forget_dead(t, name, id);
            if tell == 0 { return 0; }
            if p.recv_task == DEAD {
                if what == 72 { return KERN_INVALID_ARGUMENT as u64; }
                dead_ref(t, name);
                self::notify(tell, 72, Some(name));
            } else if what == 66 && sync != 0 {
                self::notify(tell, 66, Some(name)); // a queue takes all it gets (send)
            } else {
                let Some(b) = shm::alloc(std::mem::size_of::<DeadS>()) else { return 3 }; // KERN_NO_SPACE
                unsafe { *(b as *mut DeadS) = DeadS { next: p.dn, task: t as u32, name, tell } };
                p.dn = b as u64;
            }
        }
        _ => return INVALID_RIGHT,
    }
    0
}

/// mach_port_get_attributes: MACH_PORT_LIMITS_INFO (1), MACH_PORT_RECEIVE_STATUS (2); others are zeroes.
pub fn attributes(name: u32, flavor: u32, count: u32) -> Vec<u32> { let _g = lock(); attributes_locked(name, flavor, count) }
fn attributes_locked(name: u32, flavor: u32, count: u32) -> Vec<u32> {
    let p = &k().ports[id_of(me(), name) as usize];
    let limit = if p.limit != 0 { p.limit } else { 5 };
    let mut v = match flavor {
        1 => vec![limit],
        2 => vec![(p.links != 0) as u32, p.seq.load(Relaxed), p.mscount, limit, p.count, 0, (p.refs > 1) as u32, (p.pd != 0) as u32, (p.ns != 0) as u32, 0],
        7 => vec![0; 17], // MACH_PORT_INFO_EXT
        8 => vec![0; 2], // MACH_PORT_GUARD_INFO
        _ => vec![0],
    };
    v.truncate(count as usize);
    v
}

/// An empty message to port id from the kernel (a HID queue that has events again).
pub fn kernel_notify(id: u32) {
    if id == 0 || id as usize >= MAXP { return; }
    let _g = lock();
    let p = &k().ports[id as usize];
    // XNU sends these without waiting: a queue that is full (5 messages, or the owner's limit) has it told already.
    if p.recv_task == DEAD || p.count >= if p.limit != 0 { p.limit } else { 5 } { return; }
    enqueue_from(id, bytemuck(&[17u32 << 8, 24, 0, id, 0, 0]).to_vec(), -1);
}

/// The network as the app last told it (None: not yet), and how many times it did.
pub fn network() -> (u32, Option<crate::net::Link>) {
    let n = &k().net;
    let changes = n.word.load(Acquire);
    (changes, (n.told != 0).then_some(n.link))
}
/// What iOS did to its Wi-Fi (wifi.rs), and doing it: every process hears of it.
pub fn radio() -> crate::wifi::Radio { k().net.radio }
pub fn set_radio(f: impl FnOnce(&mut crate::wifi::Radio)) {
    let _g = lock();
    let n = &mut k().net;
    f(&mut n.radio);
    n.word.fetch_add(1, Release);
    shm::wake_all(&n.word);
}
/// Moves when a known folder may be another one (path.rs).
pub fn folders_moved() -> &'static AtomicU32 { &k().folders }
/// Moves with every change of the network: every process sleeps on it (shm::wait).
pub fn link_word() -> &'static AtomicU32 { &k().net.word }
/// Whether it is another network, not the same with another signal, which wakes nobody.
pub fn set_link(l: crate::net::Link) -> bool {
    let _g = lock();
    let n = &mut k().net;
    let was = n.link;
    let same = n.told != 0 && crate::net::Link { rssi: was.rssi, mhz: was.mhz, mbps: was.mbps, ..l } == was;
    (n.link, n.told) = (l, 1);
    if same { return false; }
    n.word.fetch_add(1, Release);
    shm::wake_all(&n.word);
    true
}

/// The guest's pid, user and group behind a host pid.
pub fn who(pid: i32) -> (u32, u32, u32) {
    let k = k();
    k.tasks.iter().find(|t| t.used != 0 && t.pid == pid).map_or((pid as u32, 0, 0), |t| (if pid == k.init_pid { 1 } else { pid as u32 }, t.uid, t.gid))
}

/// The motion sensors' state, which every process of iOS's shares (hid.rs).
pub fn motion() -> &'static crate::hid::Motion { &k().motion }

/// The phone's battery now, with the lock held: the app's last reading, or the one it started with.
pub fn battery() -> Option<crate::battery::Report> {
    let b = &k().battery;
    if b.readings != 0 { return Some(b.last); }
    std::env::var("ANDROI_BATTERY").ok().and_then(|s| crate::battery::parse(&s))
}

/// A new reading: kept, and told to every client.
pub fn battery_report(r: crate::battery::Report) {
    let _g = lock();
    k().battery.last = r;
    k().battery.readings = k().battery.readings.wrapping_add(1).max(1);
    tell("AppleSmartBattery", 0xe002_4100, 0); // kIOPMMessageBatteryStatusHasChanged
}

/// The passcode's state (passcode.rs), with the lock held.
pub fn passcode() -> &'static mut crate::passcode::State { &mut k().passcode }

/// Tells every client still interested in the service of class `cls` that it changed, as XNU's
/// IOServiceMessageUserNotification does (id 53: the service, an OSNotificationHeader64, the message).
/// With the lock held.
pub fn tell(cls: &str, what: u32, argument: u64) {
    let Some(node) = crate::iokit::reg().iter().position(|n| n.cls == cls) else { return };
    let service = id_of(me(), kernel_port_with(Kobj::IoEntry, node as u64));
    for i in 0..k().watchers.len() {
        let c = k().watchers[i];
        if c.notifier == 0 || c.node != node as u32 { continue; }
        if !c.there() { k().watchers[i].notifier = 0; continue; }
        let mut msg = bytemuck(&[COMPLEX | PORT_SEND << 8, 124, 0, c.wake, 0, 53]).to_vec();
        msg.extend(u32s(&[1, service, 0, PORT_SEND << 16, 12, 160])); // 160: kIOServiceMessageNotificationType
        for v in c.refs { msg.extend(v.to_le_bytes()); }
        msg.extend(u32s(&[what, argument as u32, (argument >> 32) as u32]));
        enqueue_from(c.wake, msg, -1);
    }
}

/// io_service_add_interest_notification(_64) on a service that changes: `data` is type, count, references.
fn watch_service(node: usize, wake: u32, notifier: u32, wide: bool, data: &[u8]) {
    let len = get32(data, 4) as usize;
    if wake == 0 || notifier == 0 || len > 128 || !data.get(8..).is_some_and(|d| d.starts_with(b"IOGeneralInterest\0")) { return; }
    let at = 8 + ((len + 3) & !3);
    let mut refs = [0u64; 8];
    for (i, r) in refs.iter_mut().enumerate().take(get32(data, at) as usize) {
        *r = if wide { get64(data, at + 4 + i * 8) } else { get32(data, at + 4 + i * 4) as u64 };
    }
    let (task, pid) = (me() as u32, k().tasks[me()].pid);
    let c = Watcher { node: node as u32, wake, notifier, data: k().ports[notifier as usize].kdata, task, pid, refs };
    match k().watchers.iter_mut().find(|c| !c.there()) { Some(s) => *s = c, None => log("androk: too many clients watch a service") }
}

/// A new receive right (with a send right under the same name), as XNU names them: index << 8 | 3.
pub fn new_port() -> u32 { let _g = lock(); recv_port() }
pub fn new_set() -> u32 { let _g = lock(); recv_set() }
fn recv_set() -> u32 { name_in(me(), new_id(Kobj::Set, 0, me() as i32)) }

/// MACH_PORT_LIMITS_INFO: how many messages the owner lets wait on the port.
pub fn set_limit(name: u32, limit: u32) { let _g = lock(); set_limit_locked(name, limit); }
fn set_limit_locked(name: u32, limit: u32) {
    if let Some(id) = receive_id(name) { k().ports[id as usize].limit = limit; }
}

/// A special reply port can accept a workloop attachment through a send-once right.
pub fn new_special_reply_port() -> u32 {
    let _g = lock();
    let name = recv_port();
    let id = id_of(me(), name);
    if id != 0 { k().ports[id as usize].special_reply = true; }
    name
}

/// Resolve the Mach object that a sync-IPC knote attaches to.
pub fn sync_ipc_port(name: u32) -> Option<u32> {
    let _g = lock();
    let task = me();
    let id = id_of(task, name);
    let port = &k().ports[id as usize];
    if id == 0 || port.used == 0 || port.kobj != Kobj::None || port.recv_task < 0 {
        return None;
    }
    let send_once = is_once(task, (name >> 8) as usize);
    if port.special_reply {
        send_once.then_some(id)
    } else {
        (!send_once && port.recv_task == task as i32).then_some(id)
    }
}


/// mach_port_construct's context: the receiver reads it back in the trailer.
pub fn new_port_ctx(ctx: u64) -> u32 { let _g = lock(); let n = recv_port(); let id = id_of(me(), n); k().ports[id as usize].ctx = ctx; n }

/// mach_port_guard / unguard: XNU keeps the guard as the port's context, which the trailer hands back.
pub fn set_ctx(name: u32, ctx: u64) {
    let _g = lock();
    let id = id_of(me(), name);
    if id != 0 { k().ports[id as usize].ctx = ctx; }
}

/// host_create_mach_voucher's recipes {key, command, previous voucher, content size; content}.
/// Of a voucher's attributes only the bank attribute's persona is kept (libdispatch asks the
/// adopted voucher for it); a voucher without one is the null voucher (0). After iDroid's mach.cpp.
pub fn create_voucher(recipes: &[u8]) -> Result<u32, u32> {
    const ALL: u32 = !0; const BANK: u32 = 3;
    let _g = lock();
    let (mut persona, mut have, mut off) = (0u32, false, 0usize);
    while off + 16 <= recipes.len() {
        let r = |i: usize| u32_at(recipes, off + i * 4);
        let (key, cmd, prev, size) = (r(0), r(1), r(2), r(3) as usize);
        if size > recipes.len() - off - 16 { return Err(KERN_INVALID_ARGUMENT as u32); }
        let bank = key == BANK;
        if (key == ALL && cmd == 1) || (bank && (cmd == 1 || cmd == 10)) { // copy, redeem
            match kobject(me(), prev) {
                Some((Kobj::Voucher, p)) => { persona = p as u32; have = true; }
                _ if bank && cmd == 10 => return Err(0x14), // KERN_INVALID_CAPABILITY: nothing to redeem
                _ => {}
            }
        } else if bank && cmd == 610 { persona = k().tasks[me()].persona; have = true; } // BANK_CREATE: this task's
        else if bank && cmd == 611 && size >= 4 { persona = u32_at(recipes, off + 16); have = true; } // modify persona
        else if (bank || key == ALL) && cmd == 2 { have = false; } // remove
        off += 16 + size;
    }
    Ok(if have { kernel_port_with(Kobj::Voucher, persona as u64) } else { 0 })
}
/// Whether this task takes on the persona a message brings: one of the system does (system 4, system
/// proxy 6), an app stays in its own (XNU's bank.c, persona_is_adoption_allowed). The photo picker
/// took PosterBoard's for its own, and fileproviderd turned it away.
fn may_adopt() -> bool {
    let k = k();
    let own = k.tasks[me()].persona;
    k.personas[..k.npersona as usize].iter().find(|p| u32_at(&p[..], 4) == own).is_none_or(|p| matches!(p[8], 4 | 6))
}
fn recv_port() -> u32 { let id = new_id(Kobj::None, 0, me() as i32); name_in(me(), id) }

/// An mk_timer's expiry: the 48-byte message (header and 3 unused words) on its port; one that was not read
/// yet stands for all after it, as XNU's (a run loop arms its timers in each of its modes, and runs in one).
pub fn timer_fire(name: u32) {
    let _g = lock();
    let id = id_of(me(), name);
    if id == 0 || k().ports[id as usize].kobj != Kobj::None || k().ports[id as usize].count > 0 { return; }
    let mut msg = vec![0u8; 48];
    msg[..24].copy_from_slice(bytemuck(&[0u32, 48, 0, id, 0, 0]));
    enqueue_from(id, msg, -1);
}

/// mach_port_insert_member, extract_member and move_member: `only` takes the port out of every
/// other set first (`set` 0: out of all of them). The kern_return_t.
pub fn set_member(member: u32, set: u32, insert: bool, only: bool) -> u64 {
    const ALREADY_IN_SET: u64 = 11;
    const NOT_IN_SET: u64 = 12;
    let _g = lock();
    let is = |name: u32, kind: Kobj| receive_id(name).filter(|&id| k().ports[id as usize].kobj == kind);
    let Some(m) = is(member, Kobj::None) else { return 15 };
    if only { leave_sets(m); }
    if only && set == 0 { return 0; }
    let Some(s) = is(set, Kobj::Set) else { return 15 };
    match insert {
        true => if join_set(m, s) { 0 } else { ALREADY_IN_SET },
        false => if leave_set(m, s) { 0 } else { NOT_IN_SET },
    }
}

/// _kernelrpc_mach_port_type: send-once names are checked first, then dead names; receive
/// and send rights for a port this task receives on, send otherwise.
pub fn port_type(name: u32) -> Option<u32> {
    let _g = lock();
    let id = id_of(me(), name);
    if id == 0 { return None; }
    let p = &k().ports[id as usize];
    let once = is_once(me(), (name >> 8) as usize);
    Some(if p.kobj == Kobj::None && p.recv_task == DEAD { 0x10_0000 } // dead name
        else if p.kobj == Kobj::Set { 0x8_0000 }
        else if once { 0x4_0000 }
        else if p.kobj == Kobj::None && p.recv_task == me() as i32 { 0x3_0000 } else { 0x1_0000 })
}

/// mach_msg_trap / mach_msg_overwrite_trap: (msg, option, send_size, rcv_size, rcv_name, timeout).
pub fn mach_msg(a: [u64; 8]) -> u64 {
    let h = unsafe { *(a[0] as *const [u32; 6]) };
    let m = Msg { options: a[1], buf: a[0], send_size: a[2] as u32, rcv_size: a[3] as u32, rcv_name: a[4] as u32, header: h, timeout_ms: a[5] };
    note_error(&m, run(&m))
}

/// Logs the rare mach_msg errors (CoreAnimation aborts on one without saying which).
fn note_error(m: &Msg, r: u64) -> u64 {
    static N: AtomicU32 = AtomicU32::new(0);
    if !matches!(r, 0 | RCV_TIMED_OUT | SEND_TIMED_OUT | SEND_INVALID_DEST | RCV_TOO_LARGE) && N.fetch_add(1, Relaxed) < 300 {
        log(&format!("androk: mach_msg {:#x} options {:#x} dest {:#x} rcv {:#x}", r, m.options, m.header[2], m.rcv_name));
    }
    r
}

/// mach_msg2_trap: the header in registers, the rest in the buffer (iDroid mach.cpp, mach_msg2).
pub fn mach_msg2(a: [u64; 8]) -> u64 {
    let options = a[1];
    if options & (1 << 32) != 0 {
        // MACH64_MSG_VECTOR: a[0] points at {data, rcv_addr, send_size | rcv_size << 32}.
        let v = unsafe { *(a[0] as *const [u64; 3]) };
        let header = [a[2] as u32, (v[2] as u32), a[3] as u32, (a[3] >> 32) as u32, a[4] as u32, (a[4] >> 32) as u32];
        if v[1] != 0 {
            let send = Msg { options: options & !2, buf: v[0], send_size: v[2] as u32, rcv_size: 0, rcv_name: 0, header, timeout_ms: a[7] };
            if options & 1 != 0 { let r = run(&send); if r != 0 { return r; } }
            if options & 2 == 0 { return 0; }
            let rcv = Msg { options: options & !1, buf: v[1], send_size: 0, rcv_size: (v[2] >> 32) as u32, rcv_name: (a[5] >> 32) as u32, header, timeout_ms: a[7] };
            return run(&rcv);
        }
        let m = Msg { options, buf: v[0], send_size: v[2] as u32, rcv_size: (v[2] >> 32) as u32, rcv_name: (a[5] >> 32) as u32, header, timeout_ms: a[7] };
        return note_error(&m, run(&m));
    }
    let header = [a[2] as u32, (a[2] >> 32) as u32, a[3] as u32, (a[3] >> 32) as u32, a[4] as u32, (a[4] >> 32) as u32];
    let m = Msg { options, buf: a[0], send_size: (a[2] >> 32) as u32, rcv_size: a[6] as u32, rcv_name: (a[5] >> 32) as u32, header, timeout_ms: a[7] };
    note_error(&m, run(&m))
}

/// timeout_ms counts only with MACH_RCV_TIMEOUT (0x100) or MACH_SEND_TIMEOUT (0x10).
struct Msg { options: u64, buf: u64, send_size: u32, rcv_size: u32, rcv_name: u32, header: [u32; 6], timeout_ms: u64 }

const LATE: std::time::Duration = std::time::Duration::from_secs(3);

fn run(m: &Msg) -> u64 {
    if m.options & 1 != 0 {
        let r = { let _g = lock(); send(m) };
        if r != 0 { return r; }
    }
    if m.options & 2 == 0 { return 0; }
    k().lock.release_if_mine("a Mach receive");
    // A receive waits until a message comes (on a shared futex), or for MACH_RCV_TIMEOUT's time.
    let end = (m.options & MACH_RCV_TIMEOUT != 0).then(|| std::time::Instant::now() + std::time::Duration::from_millis(m.timeout_ms));
    let mut transit_end: Option<std::time::Instant> = None;
    let mut waiting = false;
    // An answer that takes long is told once, with who owes it: what stands still waits for that.
    let mut late = (m.options & MACH_RCV_SYNC_WAIT != 0).then(|| std::time::Instant::now() + LATE);
    loop {
        let (id, seq, trace_request, special_reply) = {
            let _g = lock();
            let Some(id) = receive_id(m.rcv_name) else {
                if waiting { stay_if_ending(); }
                return if waiting { RCV_PORT_CHANGED } else { RCV_INVALID_NAME };
            };
            let from = source(id);
            if from != 0 { return receive(m, from); }
            let now = std::time::Instant::now();
            if !waiting && end.is_none() && m.options & MACH_RCV_SYNC_WAIT != 0 && k().ports[id as usize].boot_sync_dest != 0 {
                transit_end = Some(now + BOOT_TRANSIT_WAIT);
            } else if transit_end.is_some_and(|deadline| now >= deadline) {
                transit_end = None;
                if cancel_boot_transit_request(id) { return receive(m, id); }
            }
            let p = &k().ports[id as usize];
            if late.is_some_and(|t| now >= t) {
                late = None;
                if p.sync_dest != 0 { log(&format!("androk: thread {} waits {LATE:?} already for an answer from {}{}", unsafe { libc::gettid() }, holder(p.sync_dest), unsafe { WHERE() })); }
            }
            (id, p.seq.load(Acquire), p.trace_request, p.special_reply)
        };
        let left = match end {
            Some(e) => {
                let now = std::time::Instant::now();
                if now >= e {
                    if trace_request != 0 {
                        log(&format!("androk: Mach trace {trace_request} Reply timed out on port {id}"));
                    }
                    if m.timeout_ms >= 1000 {
                        log(&format!("androk: a receive on port {id} waited {} ms for nothing, thread {}", m.timeout_ms, unsafe { libc::gettid() }));
                    }
                    return RCV_TIMED_OUT;
                }
                Some(e - now)
            }
            None => None,
        };
        if !waiting && TRACE.load(Relaxed) && special_reply {
            let tid = unsafe { libc::gettid() };
            log(&format!("androk: Mach trace {trace_request} Reply wait tid {tid} name {:#x} port {id} options {:#x}", m.rcv_name, m.options));
        }
        let left = transit_end.map(|deadline| deadline.saturating_duration_since(std::time::Instant::now())).or(left);
        let left = [left, late.map(|t| t.saturating_duration_since(std::time::Instant::now()))].into_iter().flatten().min();
        waiting = true;
        let word = &k().ports[id as usize].seq;
        if shm::watch(id, left, || (word.load(Acquire) != seq || unsafe { shm::SIGNALLED }()).then_some(())).is_none() { shm::wait(word, seq, left); }
        if unsafe { shm::SIGNALLED }() { return 0x1000_4005; } // MACH_RCV_INTERRUPTED: libsystem_kernel asks again
    }
}

fn u32_at(b: &[u8], at: usize) -> u32 { b.get(at..at + 4).map_or(0, |x| u32::from_le_bytes(x.try_into().unwrap())) }
fn put32(b: &mut [u8], at: usize, v: u32) { b[at..at + 4].copy_from_slice(&v.to_le_bytes()); }

/// Sends with the lock held. A message to a kernel port is answered at once, into the reply port.
/// --trace: messages and paths are logged too.
pub static TRACE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A request this process sent that wants an answer: the port the answer comes to, whom it went to, when, and what it says.
struct Ask { reply: u32, to: String, at: f64, id: u32, words: String }
/// The last requests, kept only where a dump is wanted (ANDROK_DUMP_FOR).
static ASKS: std::sync::Mutex<Option<std::collections::VecDeque<Ask>>> = std::sync::Mutex::new(None);
pub fn keep_asks() { *ASKS.lock().unwrap() = Some(Default::default()); }

/// The names in a message (keys, selectors) without what looks like a path, an address or a mail's name.
fn names_in(b: &[u8]) -> String {
    let part = |c: u8| c.is_ascii_alphanumeric() || b"_:.-".contains(&c);
    let mut s = String::new();
    let mut i = 0;
    while i < b.len() && s.len() < 220 {
        let n = b[i..].iter().take_while(|&&c| part(c)).count();
        let near = |at: Option<usize>| at.and_then(|at| b.get(at)).is_some_and(|c| b"/@%?=".contains(c));
        if n >= 5 && !near(i.checked_sub(1)) && !near(Some(i + n)) {
            s.extend([" ", std::str::from_utf8(&b[i..i + n.min(80)]).unwrap()]);
        }
        i += n + 1;
    }
    s
}

fn ask(reply: u32, dest: u32, id: u32, msg: &[u8]) {
    let mut asks = ASKS.lock().unwrap();
    let Some(list) = asks.as_mut() else { return };
    let to = whose(dest);
    let words = if to.contains("securityd") { String::new() } else { names_in(msg.get(24..msg.len().min(4096)).unwrap_or_default()) };
    list.retain(|a| a.reply != reply);
    if list.len() >= 400 { list.pop_front(); }
    list.push_back(Ask { reply, to, at: monotonic().as_secs_f64(), id, words });
}
fn whose(port: u32) -> String {
    let t = k().ports[port as usize].recv_task;
    if t < 0 { return holder(port); }
    let t = &k().tasks[t as usize];
    format!("{} [{}]", exe(t).unwrap_or_default().rsplit('/').next().unwrap_or_default(), t.pid)
}

/// For the log: which of this process's requests have no answer yet and who has them, and which messages lie unread.
pub fn unanswered() -> Vec<String> {
    let _g = lock();
    let asks = ASKS.lock().unwrap();
    let (mine, now) = (me() as i32, monotonic().as_secs_f64());
    let waits = |id: u32| id != 0 && k().ports[id as usize].recv_task == mine;
    let mut has: std::collections::HashMap<u32, String> = Default::default();
    for (i, t) in k().tasks.iter().enumerate().filter(|(i, t)| *i as i32 != mine && t.used != 0) {
        for (n, &id) in t.names.iter().enumerate().filter(|(_, id)| waits(**id)) {
            if is_once(i, n) { has.insert(id, format!("{} [{}] has it", exe(t).unwrap_or_default().rsplit('/').next().unwrap_or_default(), t.pid)); }
        }
    }
    let mut unread = vec![];
    for id in 1..k().next_port.min(MAXP as u32) {
        let p = &k().ports[id as usize];
        if p.used == 0 || p.count == 0 || p.kobj != Kobj::None { continue; }
        let (mut at, mut from_me, mut left) = (p.head, 0, 10_000);
        let mut kinds: std::collections::BTreeMap<(i32, u32), (u32, String)> = Default::default(); // by sender and id
        while at != 0 && left > 0 {
            let m = unsafe { &*(at as *const MsgS) };
            let reply = unsafe { *((at + MSG_HEADER as u64 + 8) as *const u32) };
            if waits(reply) && has.len() < 10_000 { has.insert(reply, format!("{} has not read it", whose(id))); }
            from_me += (m.sender == mine) as u32;
            let msg = unsafe { std::slice::from_raw_parts((at + MSG_HEADER as u64) as *const u8, m.len as usize) };
            let kind = kinds.entry((m.sender, u32::from_le_bytes(msg[20..24].try_into().unwrap()))).or_default();
            if kind.0 == 0 && !whose(id).contains("securityd") { kind.1 = names_in(&msg[24..msg.len().min(4096)]); }
            kind.0 += 1;
            (at, left) = (m.next, left - 1);
        }
        if from_me > 0 || p.recv_task == mine {
            let mut l = format!("port {id} of {}: {} unread, {from_me} from here", whose(id), p.count);
            if p.recv_task == mine {
                let name = |id: u32| k().tasks[me()].names.iter().position(|&n| n == id).map_or(0, name_of);
                let mut sets = vec![];
                let mut link = p.links;
                while link != 0 { let s = unsafe { &*(link as *const LinkS) }; sets.push(name(s.set)); link = s.next; }
                l += &format!("; name {:#x}, limit {}, in sets {sets:x?}, watched {}", name(id), p.limit, p.watched);
            }
            for ((sender, msgh_id), (n, words)) in kinds.iter().take(4) {
                let who = usize::try_from(*sender).ok().and_then(|t| exe(&k().tasks[t])).unwrap_or_else(|| "the kernel".into());
                l += &format!("; {n} of id {msgh_id:#x} by {}:{words}", who.rsplit('/').next().unwrap_or_default());
            }
            unread.push(l);
        }
    }
    let mut out: Vec<String> = asks.iter().flatten().filter_map(|a| Some(format!("{:.1} s ago to {}, id {:#x}: {};{}", now - a.at, a.to, a.id, has.get(&a.reply)?, a.words))).collect();
    out.extend(unread);
    out
}

fn send(m: &Msg) -> u64 {
    let [bits, _, remote, local, _, id] = m.header;
    if TRACE.load(Relaxed) {
        let dest = id_of(me(), remote);
        let reply = id_of(me(), local);
        let p = &k().ports[dest as usize];
        let receiver_pid = if p.recv_task >= 0 { k().tasks[p.recv_task as usize].pid } else { 0 };
        let tid = unsafe { libc::gettid() };
        log(&format!("send id {id} ({}) tid {tid} to {remote:#x} (port {dest}, set {}, receiver pid {receiver_pid}), reply {local:#x} (port {reply}), {} bytes", crate::names::mig(id), link(p.links).map_or(0, |l| l.set), m.send_size));
        if p.kobj == Kobj::None || id == 3218 {
            let n = m.send_size.min(128) as usize;
            let b = unsafe { std::slice::from_raw_parts(m.buf as *const u8, n) };
            log(&format!("  bits {bits:#x} body {}", b.iter().map(|x| format!("{x:02x}")).collect::<String>()));
        }
    }
    let size = m.send_size.max(24);
    if size % 4 != 0 { return SEND_INVALID_HEADER; }
    let mut msg = unsafe { std::slice::from_raw_parts(m.buf as *const u8, size as usize) }.to_vec();
    msg[..24].copy_from_slice(bytemuck(&m.header));
    let dest = id_of(me(), remote);
    if dest == 0 {
        stay_if_ending();
        log(&format!("androk: mach_msg id {id} ({}) to port {remote:#x}: no such port", crate::names::mig(id)));
        return SEND_INVALID_DEST;
    }
    // A voucher is no more than its persona here (create_voucher), and travels as that number: `receive`.
    let how = (bits >> 16 & 0x1f) as u8;
    let persona = match kobject(me(), m.header[4]) { Some((Kobj::Voucher, p)) if how != 0 && p as u32 != NO_PERSONA => p as u32, _ => 0 };
    let p = &k().ports[dest as usize];
    if p.kobj == Kobj::Set || p.kobj == Kobj::None && p.recv_task == DEAD { return SEND_INVALID_DEST; }
    // A port that wakes a run loop holds one message (its limit), and a sender that will not wait is
    // refused another: many CFRunLoopWakeUp calls make one pass of the loop.
    // shortcut: every other queue takes all it gets. A refused XPC client waits for a send-possible
    // notification, which androk does not send: with other limits kept, most daemons hung at boot.
    if p.limit == 1 && p.count >= 1 && p.recv_task == me() as i32 && m.options & (MACH_SEND_TIMEOUT | MACH_SEND_NOTIFY) == MACH_SEND_TIMEOUT && m.timeout_ms == 0 && !matches!(bits & 0x1f, 18 | 21) {
        return SEND_TIMED_OUT;
    }
    if p.kobj != Kobj::None {
        let (kind, kdata) = (p.kobj, p.kdata as usize);
        let reply = serve(kind, kdata, bits, local, id, &msg);
        enqueue_from(id_of(me(), local), globalize(reply), -1);
        if bits & 0x1f == PORT_SEND { drop_ref(remote); } // moved to the kernel, which keeps none
        return 0;
    }
    // Received header: remote = the sender's reply port, local = this port.
    let (rd, ld) = (bits & 0x1f, (bits >> 8) & 0x1f);
    let as_rcv = |d: u32| match d { 18 | 21 => PORT_SEND_ONCE, 0 => 0, _ => PORT_SEND };
    // Received remote is the sender's reply port, so it takes the reply's right; local the destination's.
    let h = [(bits & !0x1f1f1f) | as_rcv(ld) | (as_rcv(rd) << 8), size, local, remote, persona, id];
    msg[..24].copy_from_slice(bytemuck(&h));
    let sender = me();
    let reply = id_of(sender, local);
    if as_rcv(ld) == PORT_SEND_ONCE && reply != 0 { ask(reply, dest, id, &msg); }
    let queued = enqueue_from(dest, globalize(msg), sender as i32);
    if queued && as_rcv(ld) == PORT_SEND_ONCE && reply != 0 {
        let kernel = k();
        let eligible = id == XPC_SYNC_REQUEST && bits & COMPLEX == 0
            && kernel.ports[dest as usize].recv_task == IN_TRANSIT
            && monotonic_seconds() < kernel.tasks[sender].springboard_boot_until;
        let port = &mut kernel.ports[reply as usize];
        if port.special_reply && port.recv_task == sender as i32 {
            port.boot_sync_dest = if eligible { dest } else { 0 };
            port.sync_dest = dest;
        }
    }
    if rd == PORT_SEND_ONCE && !queued { return SEND_NO_BUFFER; }
    leave(local, ld as u8);
    leave(remote, rd as u8);
    if how != 0 { leave(m.header[4], how); }
    0
}

/// A right this task sends as `how` (a message's disposition), and its port's id: one that is moved
/// leaves its name, one that is made counts. Who waits for no more senders is not told yet: the
/// message has the right.
fn leave(name: u32, how: u8) -> u32 {
    let id = id_of(me(), name);
    match how {
        PORT_RECEIVE => drop_ref(name),
        17 => drop_send_ref(name),
        18 => { take_send_once(name); }
        20 => k().ports[id as usize].mscount += 1,
        _ => {}
    }
    id
}

/// The message with this task's names turned into port ids, and out-of-line memory into the arena.
fn globalize(mut msg: Vec<u8>) -> Vec<u8> {
    let t = me();
    let v = id_of(t, u32_at(&msg, 8));
    put32(&mut msg, 8, v);
    let v = id_of(t, u32_at(&msg, 12));
    put32(&mut msg, 12, v);
    if u32_at(&msg, 0) & COMPLEX == 0 { return msg; }
    descriptors(&mut msg, |kind, d| match kind {
        0 => { let n = u32_at(d, 0); put32(d, 0, leave(n, d[10])); }
        1 | 3 => {
            let (addr, size) = (u64::from_le_bytes(d[0..8].try_into().unwrap()), u32_at(d, 12) as usize);
            if size >= 16 << 20 { log(&format!("androk: big ool {size:#x}")); }
            let at = if size > 0 && addr != 0 { shm::alloc(size).map_or(0, |b| { unsafe { std::ptr::copy_nonoverlapping(addr as *const u8, b, size) }; b as u64 }) } else { 0 };
            d[0..8].copy_from_slice(&at.to_le_bytes());
        }
        2 => {
            let (addr, n) = (u64::from_le_bytes(d[0..8].try_into().unwrap()), u32_at(d, 12) as usize);
            let at = if n > 0 && addr != 0 { shm::alloc(n * 4).map_or(0, |b| { for i in 0..n { unsafe { *(b as *mut u32).add(i) = leave(*(addr as *const u32).add(i), d[10]) } }; b as u64 }) } else { 0 };
            d[0..8].copy_from_slice(&at.to_le_bytes());
        }
        _ => {}
    });
    msg
}

/// The message as task t receives it: names of its own, out-of-line memory in its address space.
/// A right as the receiver gets it: copy and make become move (as XNU's copyout).
fn received_right(d: u8) -> u8 { match d { 16 => 16, 18 | 21 => 18, 0 => 0, _ => 17 } }

/// Consume a local send-once name with the IPC lock held.
fn take_send_once(name: u32) -> Option<u32> {
    let (t, i) = (me(), (name >> 8) as usize);
    let id = id_of(t, name);
    if id == 0 || !is_once(t, i) { return None; }
    free_name(t, i);
    Some(id)
}

fn drop_send_once_locked(name: u32) {
    if let Some(id) = take_send_once(name) {
        notify_send_once(id);
    }
}

/// Deallocating an unused reply right wakes the client with MACH_NOTIFY_SEND_ONCE.
pub fn drop_send_once(name: u32) {
    let _g = lock();
    drop_send_once_locked(name);
}

fn localize(msg: &mut [u8], t: usize) {
    let hd = u32_at(msg, 0);
    let v = name_in_right(t, u32_at(msg, 8), hd & 0x1f == 18);
    put32(msg, 8, v);
    let v = name_in_for(t, u32_at(msg, 12), false, false);
    put32(msg, 12, v);
    if hd & COMPLEX == 0 { return; }
    descriptors(msg, |kind, d| match kind {
        0 => {
            let id = u32_at(d, 0);
            if d[10] == PORT_RECEIVE && id != 0 { finish_receive_move(id, t); }
            let right = received_right(d[10]);
            let name = name_in_right(t, id, right == 18);
            put32(d, 0, name);
            d[10] = right;
        }
        1 | 3 => {
            let (b, size) = (u64::from_le_bytes(d[0..8].try_into().unwrap()), u32_at(d, 12) as u64);
            let at = if b != 0 { unsafe { MAP(size) }.inspect(|&at| unsafe { std::ptr::copy_nonoverlapping(b as *const u8, at as *mut u8, size as usize) }).unwrap_or(0) } else { 0 };
            shm::free(b as *mut u8);
            d[0..8].copy_from_slice(&at.to_le_bytes());
        }
        2 => {
            let (b, n) = (u64::from_le_bytes(d[0..8].try_into().unwrap()), u32_at(d, 12) as u64);
            let right = received_right(d[10]);
            let once = right == 18;
            if d[10] == PORT_RECEIVE && b != 0 {
                for i in 0..n as usize {
                    let id = unsafe { *(b as *const u32).add(i) };
                    if id != 0 { finish_receive_move(id, t); }
                }
            }
            let at = if b != 0 { unsafe { MAP(n * 4) }.inspect(|&at| for i in 0..n as usize { let name = name_in_right(t, unsafe { *(b as *const u32).add(i) }, once); unsafe { *(at as *mut u32).add(i) = name }; }).unwrap_or(0) } else { 0 };
            d[10] = right;
            shm::free(b as *mut u8);
            d[0..8].copy_from_slice(&at.to_le_bytes());
        }
        _ => {}
    });
}

/// For the trace: (port, disposition) of each port descriptor.
fn port_descs(msg: &mut [u8]) -> Vec<(u32, u8)> {
    let mut v = Vec::new();
    if u32_at(msg, 0) & COMPLEX != 0 { descriptors(msg, |kind, d| if kind == 0 { v.push((u32_at(d, 0), d[10])) }); }
    v
}

/// Calls f(type, descriptor) for each descriptor of a complex message.
fn descriptors(msg: &mut [u8], mut f: impl FnMut(u8, &mut [u8])) {
    let n = u32_at(msg, 24);
    let mut p = 28usize;
    for _ in 0..n.min(1024) {
        if p + 12 > msg.len() { return; }
        let kind = msg[p + 11];
        let len = if kind == 0 { 12 } else { 16 };
        if p + len > msg.len() { return; }
        f(kind, &mut msg[p..p + len]);
        p += len;
    }
}

fn begin_receive_move(id: u32, sender: i32, carrier: u32, msg_id: u32) {
    if id == 0 { return; }
    let port = &k().ports[id as usize];
    if port.kobj != Kobj::None || port.recv_task != sender { return; }
    leave_sets(id);
    let port = &mut k().ports[id as usize];
    port.recv_task = IN_TRANSIT;
    port.carrier = carrier;
    port.mscount = 0;
    port.trace_move = TRACE.load(Relaxed);
    port.seq.fetch_add(1, Release);
    shm::wake_all(&port.seq);
    if port.trace_move {
        log(&format!("androk: Mach receive right {id} left task {sender} in message {msg_id} to port {carrier}"));
    }
}

/// Who has the receive right of port `id`, for the log.
fn holder(id: u32) -> String {
    let p = &k().ports[id as usize];
    let who = match usize::try_from(p.recv_task) {
        Ok(t) => { let exe = &k().tasks[t].exe; String::from_utf8_lossy(&exe[..exe.iter().position(|&c| c == 0).unwrap_or(0)]).into_owned() }
        Err(_) if p.recv_task == IN_TRANSIT && p.carrier != id => format!("nobody yet: it is in a message to {}", holder(p.carrier)),
        Err(_) => "nobody".into(),
    };
    format!("port {id} ({} messages wait) of {who}", p.count)
}

fn finish_receive_move(id: u32, receiver: usize) {
    let port = &mut k().ports[id as usize];
    port.recv_task = receiver as i32;
    port.watched = true; // a knote may have waited for this name
    if std::mem::take(&mut port.trace_move) {
        log(&format!("androk: Mach receive right {id} arrived in task {receiver}"));
    }
}

fn moved_rights(msg: &mut [u8], mut visit: impl FnMut(u32)) {
    if u32_at(msg, 0) & COMPLEX == 0 { return; }
    descriptors(msg, |kind, d| {
        if d[10] != PORT_RECEIVE { return; }
        match kind {
            0 => visit(u32_at(d, 0)),
            2 => {
                let addr = u64::from_le_bytes(d[0..8].try_into().unwrap());
                let count = u32_at(d, 12) as usize;
                if addr != 0 {
                    for i in 0..count {
                        visit(unsafe { *(addr as *const u32).add(i) });
                    }
                }
            }
            _ => {}
        }
    });
}

/// The rights in a queued message, as its receiver gets them: the reply port's, the descriptors', and
/// a send right (not a send-once one) it was sent with.
fn rights(msg: &mut [u8]) -> Vec<(u32, u8)> {
    let bits = u32_at(msg, 0);
    let mut v = vec![(u32_at(msg, 8), (bits & 0x1f) as u8)];
    if bits & COMPLEX != 0 {
        descriptors(msg, |kind, d| match kind {
            0 => v.push((u32_at(d, 0), received_right(d[10]))),
            2 => {
                let addr = u64::from_le_bytes(d[0..8].try_into().unwrap());
                if addr != 0 { for i in 0..u32_at(d, 12) as usize { v.push((unsafe { *(addr as *const u32).add(i) }, received_right(d[10]))); } }
            }
            _ => {}
        });
    }
    if bits >> 8 & 0x1f == PORT_SEND { v.push((u32_at(msg, 12), PORT_SEND as u8)); }
    v.retain(|&(id, _)| id != 0);
    v
}

/// A message that nobody gets, off its queue already: as XNU's ipc_kmsg_destroy, its send rights go, a
/// send-once right's port gets MACH_NOTIFY_SEND_ONCE (which wakes a client that waits for the reply),
/// a receive right is destroyed, and its memory is free.
fn discard(m: *mut MsgS) {
    let msg = unsafe { std::slice::from_raw_parts_mut((m as *mut u8).add(MSG_HEADER), (*m).len as usize) };
    for (id, kind) in rights(msg) {
        match kind {
            PORT_RECEIVE => if k().ports[id as usize].recv_task == IN_TRANSIT { destroy_receive_id(id) },
            17 => drop_send(id),
            _ => { notify_send_once(id); }
        }
    }
    if u32_at(msg, 0) & COMPLEX != 0 { descriptors(msg, |kind, d| if matches!(kind, 1..=3) { shm::free(u64::from_le_bytes(d[0..8].try_into().unwrap()) as *mut u8); }); }
    shm::free(m as *mut u8);
}

/// The special reply port is reserved for a single synchronous call. Keep its request
/// number in shared IPC state so the server can log the reply without enabling its syscall trace.
fn message_trace(id: u32, msg: &[u8], sender: i32, moved: bool) -> MsgTrace {
    let kernel = k();
    let number = kernel.ports[id as usize].trace_request;
    if number != 0 && (u32_at(msg, 0) >> 8) & 0x1f == PORT_SEND_ONCE {
        return MsgTrace { number, kind: TraceKind::Reply };
    }
    if sender >= 0 && TRACE.load(Relaxed) {
        let reply = u32_at(msg, 8);
        if reply != 0 && kernel.ports[reply as usize].special_reply && u32_at(msg, 0) & 0x1f == PORT_SEND_ONCE {
            kernel.next_trace = kernel.next_trace.wrapping_add(1).max(1);
            kernel.ports[reply as usize].trace_request = kernel.next_trace;
            return MsgTrace { number: kernel.next_trace, kind: TraceKind::Request };
        }
        if moved {
            kernel.next_trace = kernel.next_trace.wrapping_add(1).max(1);
            return MsgTrace { number: kernel.next_trace, kind: TraceKind::Transfer };
        }
    }
    MsgTrace { number: 0, kind: TraceKind::Request }
}

fn trace_message(trace: MsgTrace, action: &str, queue: u32, msg: &[u8]) {
    if trace.number == 0 { return; }
    let dest = u32_at(msg, 12);
    let owner = k().ports.get(dest as usize).map_or(-1, |port| port.recv_task);
    let reply = u32_at(msg, 8);
    let msg_id = u32_at(msg, 20);
    let tid = unsafe { libc::gettid() };
    log(&format!(
        "androk: Mach trace {} {:?} {action} msg {msg_id:#x} task {} tid {tid} dest {dest} owner task {owner} queue {queue} reply {reply}",
        trace.number, trace.kind, task(),
    ));
}

/// Queues a message (global form) on port id, with the lock held.
fn enqueue_from(id: u32, mut msg: Vec<u8>, sender: i32) -> bool {
    if id == 0 || k().ports[id as usize].kobj != Kobj::None { log(&format!("androk: message to port id {id} dropped (not a receive right)")); return false; }
    let Some(b) = shm::alloc(MSG_HEADER + msg.len()) else { log("androk: kernel memory full, message dropped"); return false };
    let mut moved = false;
    if sender >= 0 {
        let msg_id = u32_at(&msg, 20);
        moved_rights(&mut msg, |port| {
            moved |= port != 0;
            begin_receive_move(port, sender, id, msg_id);
        });
    }
    for (id, kind) in rights(&mut msg) { if kind as u32 == PORT_SEND { k().ports[id as usize].refs += 1; } }
    let trace = message_trace(id, &msg, sender, moved);
    let p = &mut k().ports[id as usize];
    unsafe {
        let m = &mut *(b as *mut MsgS);
        m.next = 0;
        m.len = msg.len() as u32;
        m.sender = sender;
        m.trace = trace;
        std::ptr::copy_nonoverlapping(msg.as_ptr(), b.add(MSG_HEADER), msg.len());
    }
    let first = p.tail == 0;
    if !first { unsafe { (*(p.tail as *mut MsgS)).next = b as u64 } } else { p.head = b as u64; }
    p.tail = b as u64;
    p.count += 1;
    if first { relist(id); }
    signal(id);
    let mut at = p.links;
    while let Some(l) = link(at) { signal(l.set); at = l.next; }
    trace_message(trace, "queued", id, &msg);
    // Nobody reads a dead port: a receive right sent there (the notification of a destroyed port, when a
    // program ends and the port to tell went first) stayed on its way for good, and hours of them filled the table.
    if k().ports[id as usize].recv_task == DEAD { discard_queue(id); }
    true
}

/// Cancel only an undelivered inline call whose destination still has no receiver.
fn cancel_boot_transit_request(reply: u32) -> bool {
    let dest = std::mem::take(&mut k().ports[reply as usize].boot_sync_dest);
    if dest == 0 || k().ports[dest as usize].recv_task != IN_TRANSIT { return false; }

    let mut node = k().ports[dest as usize].head;
    let mut previous = 0;
    while node != 0 {
        let header = unsafe { &*(node as *const MsgS) };
        let next = header.next;
        let msg = unsafe { std::slice::from_raw_parts((node as *const u8).add(MSG_HEADER), header.len as usize) };
        if header.sender == me() as i32 && u32_at(msg, 8) == reply && u32_at(msg, 20) == XPC_SYNC_REQUEST
            && u32_at(msg, 0) & (COMPLEX | 0x1f) == PORT_SEND_ONCE
        {
            if !notify_send_once(reply) { return false; }
            let port = &mut k().ports[dest as usize];
            if previous == 0 { port.head = next; } else { unsafe { (*(previous as *mut MsgS)).next = next; } }
            if port.tail == node { port.tail = previous; }
            port.count -= 1;
            trace_message(header.trace, "discarded: startup port still in transit", dest, msg);
            log(&format!("androk: SpringBoard startup request to port {dest} expired in transit; notified reply {reply}; {}", holder(dest)));
            put_reply_away(node as *mut MsgS);
            return true;
        }
        previous = node;
        node = next;
    }
    false
}

/// Discards a message whose reply port has been told already.
fn put_reply_away(m: *mut MsgS) {
    unsafe { *((m as *mut u8).add(MSG_HEADER + 8) as *mut u32) = 0 };
    discard(m);
}

/// Takes the first message of port id into m's buffer, with the lock held.
fn receive(m: &Msg, id: u32) -> u64 {
    let p = &mut k().ports[id as usize];
    let first = p.head as *mut MsgS;
    let (len, sender, trace) = unsafe { ((*first).len, (*first).sender, (*first).trace) };
    let tsize = [8u32, 12, 20, 52, 60, 68, 68, 68][((m.options >> 24) & 7) as usize];
    if len + tsize > m.rcv_size {
        // MACH_RCV_LARGE: the message stays queued and msgh_size says how long it is (without the
        // trailer); with MACH_RCV_LARGE_IDENTITY msgh_local_port names its port, which a receive on
        // a set asks next (the compositor does: a commit past 16 KiB ended it on port 0).
        // Without MACH_RCV_LARGE the message is lost.
        let msg = unsafe { std::slice::from_raw_parts_mut((first as *mut u8).add(MSG_HEADER), len as usize) };
        if m.options & 4 != 0 {
            trace_message(trace, "kept queued: receive buffer too small", id, msg);
            if m.rcv_size >= 8 { unsafe { *((m.buf + 4) as *mut u32) = len } }
            if m.options & 8 != 0 && m.rcv_size >= 16 { unsafe { *((m.buf + 12) as *mut u32) = name_in_for(me(), id, false, false) } }
        } else {
            take_first(id);
            trace_message(trace, "discarded: receive buffer too small", id, msg);
            discard(first);
        }
        return RCV_TOO_LARGE;
    }
    take_first(id);
    if p.special_reply { (p.boot_sync_dest, p.sync_dest) = (0, 0); }
    let mut msg = unsafe { std::slice::from_raw_parts((first as *const u8).add(MSG_HEADER), len as usize) }.to_vec();
    shm::free(first as *mut u8);
    trace_message(trace, "delivered", id, &msg);
    if u32_at(&msg, 20) == crate::config::OPEN && !p.special_reply { crate::config::PORT.store(name_in_for(me(), id, false, false), Relaxed); }
    if matches!(trace.kind, TraceKind::Reply) {
        let dest = u32_at(&msg, 12) as usize;
        if let Some(port) = k().ports.get_mut(dest) {
            if port.trace_request == trace.number { port.trace_request = 0; }
        }
    }
    let before = (TRACE.load(Relaxed) && sender >= 0).then(|| port_descs(&mut msg.clone()));
    let sent = rights(&mut msg);
    localize(&mut msg, me());
    for (id, kind) in sent { if kind as u32 == PORT_SEND { drop_send(id); } } // the names have them now
    // Its voucher, for one that asks for it (MACH_RCV_VOUCHER) and is not of that persona itself: what a
    // daemon does for an app it does as the user (the photo picker's fileproviderd turned it away).
    let persona = u32_at(&msg, 16);
    let told = persona != 0 && m.options & 0x800 != 0 && persona != k().tasks[me()].persona && may_adopt();
    put32(&mut msg, 16, if told { kernel_port_with(Kobj::Voucher, persona as u64) } else { 0 });
    if told { let b = u32_at(&msg, 0) | PORT_SEND << 16; put32(&mut msg, 0, b); }
    if let Some(b) = before {
        // Each port right as sent (global port id) and as received (this task's name).
        log(&format!("recv id {} on port {id} from task {sender}: rights {b:?} as {:?}", u32_at(&msg, 20), port_descs(&mut msg.clone())));
    }
    let out = unsafe { std::slice::from_raw_parts_mut(m.buf as *mut u8, (len + tsize) as usize) };
    out[..msg.len()].copy_from_slice(&msg);
    let tr = trailer(sender, tsize, k().ports[id as usize].ctx);
    out[msg.len()..].copy_from_slice(&bytemuck(&tr)[..tsize as usize]);
    0
}

/// A message's trailer: type 0, size, seqno, sender token (uid, gid), audit token, context.
/// launchd finds the sender's job by the audit token's pid.
fn trailer(sender: i32, size: u32, ctx: u64) -> [u32; 17] {
    let (pid, uid, gid) = match sender {
        s if s >= 0 && (s as usize) < MAXT => { let t = &k().tasks[s as usize]; (if t.pid == k().init_pid { 1 } else { t.pid as u32 }, t.uid, t.gid) }
        _ => (0, 0, 0),
    };
    let mut tr = [0u32; 17];
    tr[1] = size;
    // audit_token_t: auid, euid, egid, ruid, rgid, pid, asid, pidversion. The kernel's is all zeroes.
    if sender >= 0 { tr[5..13].copy_from_slice(&[uid, uid, gid, uid, gid, pid, 100000, 1]); }
    (tr[13], tr[14]) = (ctx as u32, (ctx >> 32) as u32);
    tr
}

/// mach_port_peek: what a receive on `name` would get, left in the queue: seqno, size, id, the trailer's
/// size and the trailer; or the kern_return_t XNU gives. Chromium's WaitableEvent asks its port this
/// way whether it is signalled, and ends the program at any answer but these. After iDroid's port_peek.
/// shortcut: ports count no sequence numbers here, so only the first message (0) can be asked for.
fn peek_message_locked(name: u32, trailer_type: u32, seqno: u32, room: u32) -> Result<Vec<u32>, i32> {
    const FAILURE: i32 = 5; const INVALID_NAME: i32 = 15; const INVALID_RIGHT: i32 = 17; const INVALID_VALUE: i32 = 18;
    if name == 0 || name == !0 { return Err(INVALID_RIGHT); }
    // Up to the audit trailer, and only into a buffer that holds it.
    let tsize = [8u32, 12, 20, 52].get((trailer_type >> 24 & 15) as usize).copied().filter(|&t| t <= room).ok_or(INVALID_VALUE)?;
    let id = id_of(me(), name);
    let p = &k().ports[id as usize];
    if id == 0 || p.recv_task == DEAD { return Err(INVALID_NAME); }
    if p.kobj != Kobj::None || p.recv_task != me() as i32 { return Err(INVALID_RIGHT); }
    if seqno != 0 || p.head == 0 { return Err(FAILURE); }
    let m = unsafe { &*(p.head as *const MsgS) };
    let mut msg = unsafe { std::slice::from_raw_parts((p.head as *const u8).add(MSG_HEADER), m.len as usize) }.to_vec();
    // The kernel's size: its header is 8 bytes longer, and each port descriptor 4.
    let size = m.len + 8 + 4 * port_descs(&mut msg).len() as u32;
    let mut v = vec![0, size, u32_at(&msg, 20), tsize];
    v.extend_from_slice(&trailer(m.sender, 8, 0)[..tsize as usize / 4]);
    Ok(v)
}

/// Whether a message waits on this receive right (for kevent).
/// For the timeout dump, without the lock: the port a name stands for, its queue head and receiver.
pub fn peek(name: u32) -> (u32, u64, i32) {
    let id = id_of(me(), name);
    let p = &k().ports[id as usize];
    (id, p.head, p.recv_task)
}

/// For the knote dump: a port's queue length, its newest set, and whether that set has a message.
pub fn queue_info(name: u32) -> (u32, u32, u32) {
    let id = id_of(me(), name);
    let p = &k().ports[id as usize];
    let set = link(p.links).map_or(0, |l| l.set);
    (p.count, set, (set != 0 && source(set) != 0) as u32)
}

fn receive_id(name: u32) -> Option<u32> {
    let task = me();
    let id = id_of(task, name);
    let port = &k().ports[id as usize];
    (id != 0 && matches!(port.kobj, Kobj::None | Kobj::Set) && port.recv_task == task as i32).then_some(id)
}

/// Without the kernel lock: kevent's poller asks this of every Mach knote of its process every
/// pass (launchd has about a thousand), and taking the lock each time made every task in the
/// system queue on it (launchd's bootstrap port 15 to 55 messages deep, first boot over 20 min).
/// A stale answer only delays or repeats a scan: the receive itself takes the lock and looks again.
pub fn pending(name: u32) -> bool {
    receive_id(name).is_some_and(|id| unsafe { std::ptr::read_volatile(&k().ports[id as usize].tail) } != 0)
}

/// Receives the first message into buf (kevent's MACH_RCV_MSG): the result code, the size used and
/// the name of the port it is on (a member of the set `name`).
pub fn receive_into(name: u32, buf: u64, size: u32, options: u64) -> (u64, u32, u32) {
    let _g = lock();
    let Some(id) = receive_id(name) else { return (RCV_TIMED_OUT, 0, 0) };
    let id = source(id);
    if id == 0 { return (RCV_TIMED_OUT, 0, 0); }
    let on = name_in_for(me(), id, false, false);
    let m = Msg { options, buf, send_size: 0, rcv_size: size, rcv_name: name, header: [0; 6], timeout_ms: 0 };
    let tsize = [8u32, 12, 20, 52, 60, 68, 68, 68][((options >> 24) & 7) as usize];
    // Too large: the size to ask for, from the message still queued.
    let need = unsafe { (*(k().ports[id as usize].head as *const MsgS)).len } + tsize;
    let r = receive(&m, id);
    let used = match r { 0 => (unsafe { *((buf + 4) as *const u32) }) + tsize, RCV_TOO_LARGE => need, _ => 0 };
    (r, used, on)
}

fn bytemuck<T>(v: &[T]) -> &[u8] { unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) } }

/// A MIG reply: simple (NDR, return code, data) or complex (port descriptors, then NDR and data).
struct Reply { body: Vec<u8>, complex: bool }
impl Reply {
    fn simple(ret: i32, data: &[u8]) -> Reply {
        let mut body = vec![0, 0, 0, 0, 1, 0, 0, 0];
        body.extend_from_slice(&ret.to_le_bytes());
        body.extend_from_slice(data);
        Reply { body, complex: false }
    }
    fn port(name: u32, disposition: u32) -> Reply { Reply::ports(&[name], disposition) }
    /// Port descriptors, one per name.
    fn ports(names: &[u32], disposition: u32) -> Reply {
        let mut body = (names.len() as u32).to_le_bytes().to_vec();
        for n in names { body.extend(u32s(&[*n, 0, disposition << 16])); }
        Reply { body, complex: true }
    }
}

fn u32s(v: &[u32]) -> Vec<u8> { bytemuck(v).to_vec() }
fn arg(msg: &[u8], i: usize) -> u32 {
    // Simple request: header (24), NDR (8), then the arguments.
    msg.get(32 + i * 4..36 + i * 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()))
}

/// The kernel's answer to a request on one of its ports. Received with the reply port as local.
fn serve(kind: Kobj, kdata: usize, _bits: u32, reply_port: u32, id: u32, msg: &[u8]) -> Vec<u8> {
    let kt = &mut k().tasks[kdata.min(MAXT - 1)];
    let ncpu = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_CONF) } as u32;
    let mem = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) as u64 * libc::sysconf(libc::_SC_PAGESIZE) as u64 };
    let counted = |words: Vec<u32>, cap: u32| { let n = (words.len() as u32).min(cap); let mut v = vec![n]; v.extend_from_slice(&words[..n as usize]); u32s(&v) };
    let r = match (kind, id) {
        // host_info(flavor, count): HOST_BASIC_INFO, SCHED, PRIORITY, CAN_HAS_DEBUGGER, PREFERRED_USER_ARCH.
        (Kobj::Host | Kobj::HostPriv, 200) => {
            let (flavor, cap) = (arg(msg, 0), arg(msg, 1));
            let mm = mem.min(0x8000_0000) as u32;
            let w = match flavor {
                1 => vec![ncpu, ncpu, mm, 0x0100_000c, crate::identity::cpu_subtype(), 0, ncpu, ncpu, ncpu, ncpu, mem as u32, (mem >> 32) as u32],
                3 => vec![1, 1],
                // kernel, system, server, user, depress, idle, min, max. After iDroid (GPL-3.0): with a user priority of 0,
                // sched_get_priority_min is negative, and threads made with it are refused.
                5 => vec![80, 80, 64, 31, 0, 0, 0, 79],
                11 => vec![0],
                12 => vec![0x0100_000c, crate::identity::cpu_subtype()],
                _ => { log(&format!("androk: host_info flavor {flavor} refused")); vec![] }
            };
            if w.is_empty() { Reply::simple(KERN_INVALID_ARGUMENT, &[]) } else { Reply::simple(0, &counted(w, cap)) }
        }
        (Kobj::Host | Kobj::HostPriv, 202) => Reply::simple(0, &16384u64.to_le_bytes()), // host_page_size
        (Kobj::Host | Kobj::HostPriv, 206) => Reply::port(CLOCK, PORT_SEND),          // host_get_clock_service
        (Kobj::Host | Kobj::HostPriv, 216 | 219) => match unlocked(|| crate::usage::host(arg(msg, 0), id == 219)) {
            Some(v) => Reply::simple(0, &counted(v, arg(msg, 1))),
            None => Reply::simple(KERN_INVALID_ARGUMENT, &[]),
        },
        (Kobj::Host | Kobj::HostPriv, 412) => {
            // host_get_special_port(node, which): 1 host, 2 host_priv, others as set (launchd sets them).
            let which = arg(msg, 1) as i32;
            let name = match which {
                1 => HOST, 2 => HOST_PRIV, 3 => kernel_port(Kobj::IoMain), // 3: HOST_IO_MAIN_PORT
                w => { let id = k().host_special.get(w as usize).copied().unwrap_or(0); if id == 0 { log(&format!("androk: host special port {w} not set")); } name_in(me(), id) }
            };
            Reply::port(name, PORT_SEND)
        }
        // task_info(flavor, count): zeroes of the asked size, with what dyld and libc read.
        (Kobj::Task, 3405) => {
            let (flavor, cap) = (arg(msg, 0), arg(msg, 1));
            if flavor == 15 { // TASK_AUDIT_TOKEN: auid, euid, egid, ruid, rgid, pid, asid, pidversion
                let pid = if kt.pid == k().init_pid { 1 } else { kt.pid as u32 };
                Reply::simple(0, &counted(vec![kt.uid, kt.uid, kt.gid, kt.uid, kt.gid, pid, 100000, 1], cap))
            } else if flavor == 17 { // TASK_DYLD_INFO: dyld_all_image_infos' address and size, format 1 (64 bits)
                let word = |i: usize| [kt.dyld[i] as u32, (kt.dyld[i] >> 32) as u32];
                Reply::simple(0, &counted([&word(0)[..], &word(1), &[1]].concat(), cap))
            } else if flavor == 13 { // TASK_SECURITY_TOKEN
                Reply::simple(0, &counted(vec![kt.uid, kt.gid], cap))
            } else {
                let pid = kt.pid;
                match unlocked(|| crate::usage::task(flavor, pid)) {
                    Some(v) => Reply::simple(0, &counted(v, cap)),
                    None => { log(&format!("androk: task_info flavor {flavor} refused")); Reply::simple(KERN_INVALID_ARGUMENT, &[]) }
                }
            }
        }
        (Kobj::Host | Kobj::HostPriv, 225 | 228) => Reply::simple(0, &[]), // host_set_atm_diagnostic_flag, _multiuser_config_flags
        // mach_ports_register3: three port descriptors, kept for mach_ports_lookup3 here and in
        // tasks spawned later (launchd hands its port to boot tasks this way).
        (Kobj::Task, 3403) => {
            for i in 0..3 { keep(&mut kt.registered[i], id_of(me(), u32_at(msg, 28 + 12 * i))); }
            Reply::simple(0, &[])
        }
        // No exception handlers, now (get) or before (swap): 32 null port descriptors, NDR, masksCnt 0 (after iDroid).
        (Kobj::Host | Kobj::HostPriv, 415 | 416) | (Kobj::Task, 3414 | 3415) | (Kobj::Thread, 3614 | 3615) => {
            let mut r = Reply::ports(&[0; 32], PORT_SEND);
            r.body.extend(u32s(&[0, 1, 0]));
            r
        }
        (Kobj::Host | Kobj::HostPriv, 414) | (Kobj::Task, 3413) | (Kobj::Thread, 3613) => Reply::simple(0, &[]), // set_exception_ports: kept nowhere
        // mach_voucher_attr_command(key, command, in[], out size): the bank attribute's
        // BANK_PERSONA_ID (3) and BANK_PERSONA_ADOPT_ANY (4).
        (Kobj::Voucher, 5403) => {
            let (key, cmd, n) = (arg(msg, 0), arg(msg, 1), arg(msg, 2));
            let cap = if n <= 4096 { u32_at(msg, 44 + ((n as usize + 3) & !3)) } else { 0 };
            if key != 3 || !(3..=4).contains(&cmd) || cap < 4 { Reply::simple(KERN_INVALID_ARGUMENT, &[]) }
            else { Reply::simple(0, &u32s(&[4, if cmd == 3 { kdata as u32 } else { may_adopt() as u32 }])) }
        }
        (Kobj::Task, 3404) => { let r = kt.registered; Reply::ports(&r.map(|id| name_in(me(), id)), PORT_SEND) } // mach_ports_lookup3
        (Kobj::Task, 3409) => Reply::port(name_in(me(), kt.special.get(arg(msg, 0) as usize).copied().unwrap_or(0)), PORT_SEND), // task_get_special_port
        (Kobj::Task, 3410) => {
            // task_set_special_port(which, port): the port arrives as a descriptor.
            let name = u32::from_le_bytes(msg.get(28..32).unwrap_or(&[0; 4]).try_into().unwrap());
            let which = u32::from_le_bytes(msg.get(48..52).unwrap_or(&[0; 4]).try_into().unwrap()) as i32;
            if let Some(v) = kt.special.get_mut(which as usize) { keep(v, id_of(me(), name)); }
            Reply::simple(0, &[])
        }
        (Kobj::Host | Kobj::HostPriv, 413) => {
            // host_set_special_port(which, port): kept for host_get_special_port.
            let name = u32::from_le_bytes(msg.get(28..32).unwrap_or(&[0; 4]).try_into().unwrap());
            let which = u32::from_le_bytes(msg.get(48..52).unwrap_or(&[0; 4]).try_into().unwrap()) as i32;
            if let Some(v) = k().host_special.get_mut(which as usize) { keep(v, id_of(me(), name)); }
            Reply::simple(0, &[])
        }
        (Kobj::Clock, 1000) => { // clock_get_time: {sec, nsec} of the realtime clock
            let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            Reply::simple(0, &u32s(&[d.as_secs() as u32, d.subsec_nanos()]))
        }
        (Kobj::Task, 3204) => Reply::simple(0, &(if arg(msg, 0) == 3 { recv_set() } else { recv_port() }).to_le_bytes()), // mach_port_allocate(right)
        (Kobj::Task, 3206) => {
            if kdata == me() { drop_send_once_locked(arg(msg, 0)); }
            Reply::simple(0, &[])
        }
        (Kobj::Task, 3208) => {
            if kdata == me() && arg(msg, 1) == 2 && arg(msg, 2) as i32 == -1 {
                drop_send_once_locked(arg(msg, 0));
            }
            Reply::simple(0, &[])
        }
        (Kobj::Task, 3214) => Reply::simple(0, &[]), // insert_right
        (Kobj::Task, 3218) => { // set_attributes(name, flavor, count, words): only MACH_PORT_LIMITS_INFO is kept
            if kdata == me() && arg(msg, 1) == 1 && arg(msg, 2) >= 1 { set_limit_locked(arg(msg, 0), arg(msg, 3)); }
            Reply::simple(0, &[])
        }
        (Kobj::Task, 3209) if kdata == me() => match peek_message_locked(arg(msg, 0), arg(msg, 1), arg(msg, 2), arg(msg, 3)) { // mach_port_peek
            Ok(v) => Reply::simple(0, &u32s(&v)),
            Err(e) => Reply::simple(e, &[]),
        },
        // mach_port_request_notification(name, what, sync), the port to tell in a descriptor: no previous
        (Kobj::Task, 3213) if kdata == me() => {
            match request_notification_locked(u32_at(msg, 48), u32_at(msg, 52), u32_at(msg, 56), u32_at(msg, 28), msg.get(38).copied().unwrap_or(0) as u32) {
                0 => Reply::port(0, PORT_SEND_ONCE),
                r => Reply::simple(r as i32, &[]),
            }
        }
        // mach_port_is_connection_for_service(connection, service) -> filter_policy_id: yes, policy 0.
        // shortcut: whether the connection port was made for that service is not kept; record it at
        // mach_port_construct (MPO_CONNECTION_PORT) if a daemon must turn other ports away.
        (Kobj::Task, 3240) => Reply::simple(0, &0u64.to_le_bytes()),
        (Kobj::Task, 3217) => { let cap = arg(msg, 2); Reply::simple(0, &counted(attributes_locked(arg(msg, 0), arg(msg, 1), cap), cap)) }
        // semaphore_create(policy, value): the semaphore traps need no state with one thread.
        (Kobj::Task, 3418) => { // semaphore_create(policy, value): the count lives in the port's seq word
            let name = kernel_port(Kobj::Semaphore);
            k().ports[id_of(me(), name) as usize].seq.store(arg(msg, 1), Relaxed);
            Reply::port(name, PORT_SEND)
        }
        (Kobj::Task, 3419) => { // semaphore_destroy(semaphore), a moved right
            if kdata == me() { drop_ref(u32_at(msg, 28)); }
            Reply::simple(0, &[])
        }
        (Kobj::Task, 716200) => { // mach_eventlink_create(task, option) -> its two ends
            let ids = [0u32; 2].map(|_| new_id(Kobj::Eventlink, 0, -1));
            for (end, other) in [(ids[0], ids[1]), (ids[1], ids[0])] {
                let p = &mut k().ports[end as usize];
                (p.kdata, p.count, p.limit) = (other as u64, 0, 0);
            }
            Reply::ports(&ids.map(|id| name_in(me(), id)), PORT_SEND)
        }
        // mach_eventlink_destroy, _associate (thread, ..., option), _disassociate. An end's `kdata` is the other end.
        (Kobj::Eventlink, 716201..=716203) => {
            let end = k().ports[kdata].kdata as u32;
            let p = &mut k().ports[end as usize];
            let taken = p.limit & 1 != 0;
            let r = match id {
                _ if kdata == 0 => 37, // KERN_TERMINATED
                716201 => { end_link(end); 0 }
                716202 if taken => 13, // KERN_NAME_EXISTS
                716203 if !taken => KERN_INVALID_ARGUMENT,
                // `limit` is odd while a thread may wait there; which one is not kept.
                _ => { p.limit += 1; wake_link(end); 0 }
            };
            Reply::simple(r, &[])
        }
        (Kobj::Host | Kobj::HostPriv, 205) => Reply::port(kernel_port(Kobj::IoMain), PORT_SEND), // host_get_io_main
        // io_connect_add_client: the GPU bundle asks whether a port it was handed is a shared event's.
        (Kobj::IoConnect, 2820) => Reply::simple(if event_of_port(first_port(msg)).is_some() { 0 } else { crate::iokit::BAD_ARGUMENT }, &[]),
        (Kobj::IoEvent, 2816) => Reply::simple(0, &[]), // io_service_close
        (Kobj::IoEvent, 2865) => { crate::jetsam::method(0xffff, 0); let o = crate::iokit::event_call(kdata as u64, data_of(msg)); Reply::simple(o.ret, if o.ret == 0 { &o.data } else { &[] }) }
        (Kobj::IoMain | Kobj::IoIterator | Kobj::IoEntry | Kobj::IoConnect, _) => iokit_reply(kind, kdata, id, msg),
        (Kobj::Task, 4817 | 3825) => make_entry(kdata, msg), // _mach_make_memory_entry, mach_make_memory_entry_64
        // mach_vm_allocate(address, size, flags) -> address; VM_FLAGS_ANYWHERE is 1.
        // These work on the caller's own memory: no need to stop every process's messages for it.
        (Kobj::Task, 4800) => unlocked(|| vm_allocate(kdata, msg)),
        // mach_vm_protect(address, size, set_maximum, protection)
        (Kobj::Task, 4802) => {
            let d = data_of(msg);
            let (addr, size, max, prot) = (get64(d, 0), get64(d, 8), get32(d, 16), get32(d, 20));
            if max == 0 && kdata == me() { unlocked(|| unsafe { VM_PROTECT(addr & !0x3fff, (size + (addr & 0x3fff) + 0x3fff) & !0x3fff, (prot & 7) as i32) }); }
            Reply::simple(0, &[])
        }
        // mach_vm_deallocate(address, size): the range goes back to the allocator (lsd frees
        // every store mapping it copies; leaving them mapped ran the address space out).
        (Kobj::Task, 4801) if kdata == me() => {
            let d = data_of(msg);
            let (addr, size) = (get64(d, 0) & !0x3fff, (get64(d, 8) + 0x3fff) & !0x3fff);
            if size != 0 { unlocked(|| unsafe { VM_FREE(addr, size) }); }
            Reply::simple(0, &[])
        }
        (Kobj::Task, 4801 | 4803 | 4810) => Reply::simple(0, &[]), // inherit, behavior_set (and another task's deallocate)
        (Kobj::Task, 4815) if kdata == me() => unlocked(|| vm_region_recurse(msg)),
        (Kobj::Task, 4815) => Reply::simple(1, &[]), // of another task: KERN_INVALID_ADDRESS, no regions told
        (Kobj::Task, 4816) if kdata == me() => unlocked(|| vm_region(msg)),
        (Kobj::Task, 4816) => Reply::simple(1, &[]),
        (Kobj::Task, 3229) => { // mach_port_set_context(name, context)
            let id = id_of(kdata, arg(msg, 0));
            if id != 0 { k().ports[id as usize].ctx = msg.get(36..44).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap())); }
            Reply::simple(0, &[])
        }
        // task_create_identity_token: a port that names the task, for another process (Core Audio's converters give
        // shared memory to their client this way); task_identity_token_get_task_port: the task's port again (after iDroid).
        (Kobj::Task, 3457) => Reply::port(kernel_port_with(Kobj::TaskToken, kdata as u64), PORT_SEND),
        (Kobj::TaskToken, 3458) => match k().tasks.get(kdata) {
            Some(t) if t.used != 0 => Reply::port(name_in(me(), t.names[1]), PORT_SEND),
            _ => Reply::simple(KERN_INVALID_ARGUMENT, &[]),
        },
        // mach_memory_entry_ownership(owner, ledger tag, flags): whose memory it counts as. Nothing is counted here, but
        // Core Audio drops a system sound or a key's click where this fails (after iDroid).
        (Kobj::MemEntry, 4902) => {
            let (tag, flags) = (u32_at(msg, 48) as i32, u32_at(msg, 52));
            Reply::simple(if flags & !3 == 0 && (-1..=5).contains(&tag) { 0 } else { KERN_INVALID_ARGUMENT }, &[])
        }
        // task_policy_get(flavor, room, default?): no role, no suppression, no QoS
        (Kobj::Task, 3421) => {
            let n = match arg(msg, 0) { 1 => 1, 3 => 16, 8 | 9 => 2, _ => 0 };
            if n == 0 || arg(msg, 1) < n { Reply::simple(KERN_INVALID_ARGUMENT, &[]) }
            else { let mut b = counted(vec![0; n as usize], n); b.extend(u32s(&[arg(msg, 2)])); Reply::simple(0, &b) }
        }
        (Kobj::Task, 3420 | 3407 | 3408 | 3242) => Reply::simple(0, &[]), // task_policy_set, suspend, resume; port attributes
        (Kobj::Task, 3207) => Reply::simple(0, &u32s(&[1])), // mach_port_get_refs: one
        (Kobj::Task, 3228) => { let id = id_of(kdata, arg(msg, 0)); Reply::simple(0, &k().ports[id as usize].ctx.to_le_bytes()) } // mach_port_get_context
        #[cfg(target_arch = "aarch64")]
        // thread_get_state: ARM_THREAD_STATE64, alone (6) or behind its flavor and size (1); ARM_EXCEPTION_STATE64 (7) and ARM_DEBUG_STATE64 (15, no breakpoints): none
        (Kobj::Thread, 3603) if kdata == me() && matches!(arg(msg, 0), 1 | 6 | 7 | 15) => {
            let name = u32_at(msg, 8);
            match unlocked(|| crate::run::thread::state(name)) {
                Ok(v) => Reply::simple(0, &counted(match arg(msg, 0) { 1 => [&[6, 68], &v[..]].concat(), 7 => vec![0; 4], 15 => vec![0; 130], _ => v.to_vec() }, arg(msg, 1))),
                Err(e) => Reply::simple(e as i32, &[]),
            }
        }
        (Kobj::Thread, 3603) => { log(&format!("androk: thread_get_state flavor {} missing", arg(msg, 0))); Reply::simple(KERN_INVALID_ARGUMENT, &[]) }
        #[cfg(target_arch = "aarch64")]
        (Kobj::Thread, 3605 | 3606) if kdata == me() => { // thread_suspend, thread_resume
            let name = u32_at(msg, 8);
            Reply::simple(unlocked(|| if id == 3605 { crate::run::thread::suspend(name) } else { crate::run::thread::resume(name) }) as i32, &[])
        }
        (Kobj::Thread, 3605 | 3606) => Reply::simple(0, &[]), // another task's thread goes on
        (Kobj::Thread, 3616 | 3617) => { // thread_policy, thread_policy_set
            #[cfg(target_arch = "aarch64")]
            crate::run::thread::set_policy(id, u32_at(msg, 8), [arg(msg, 0) as i32, arg(msg, 1) as i32, arg(msg, 2) as i32]);
            Reply::simple(0, &[])
        }
        (Kobj::Thread, 3618) => { let cap = arg(msg, 1); let mut b = counted(vec![0; match arg(msg, 0) { 2 => 4, 9 => 2, _ => 1 }], cap); b.extend(u32s(&[0])); Reply::simple(0, &b) } // thread_policy_get
        (Kobj::Host | Kobj::HostPriv, 217) => Reply::simple(0, &[]), // host_request_notification
        (Kobj::Task, 4811) => vm_map(kdata, msg),
        #[cfg(target_arch = "aarch64")]
        (Kobj::Task, 3402) if kdata == me() => { // task_threads: send rights, out of line (ElleKit stops them to change code)
            let names = unlocked(crate::run::thread::ports);
            let n = names.len() as u32;
            let addr = OOL.with(|k| { *k.borrow_mut() = u32s(&names); k.borrow().as_ptr() as u64 });
            let mut body = 1u32.to_le_bytes().to_vec();
            body.extend(addr.to_le_bytes());
            body.extend(u32s(&[2 << 24 | 19 << 16 | 1 << 8, n, 0, 1, n])); // OOL ports as copies, NDR, act_listCnt
            Reply { body, complex: true }
        }
        (Kobj::Task, 4804) => { // mach_vm_read(address, size): the bytes out of line (backboardd reads its clients)
            let d = data_of(msg);
            let (at, size) = (get64(d, 0), get64(d, 8) as usize);
            let mut b = vec![0u8; size.min(64 << 20)];
            let pid = k().tasks[kdata].pid;
            let (l, r) = (libc::iovec { iov_base: b.as_mut_ptr() as _, iov_len: b.len() }, libc::iovec { iov_base: at as _, iov_len: b.len() });
            // process_vm_readv: an unmapped address fails (KERN_INVALID_ADDRESS) instead of faulting androk.
            if size == 0 || size > 64 << 20 || unlocked(|| unsafe { libc::process_vm_readv(pid, &l, 1, &r, 1, 0) }) != size as isize { Reply::simple(1, &[]) } else {
            let addr = OOL.with(|k| { *k.borrow_mut() = b; k.borrow().as_ptr() as u64 });
            let mut body = 1u32.to_le_bytes().to_vec();
            body.extend(addr.to_le_bytes());
            body.extend(u32s(&[1 << 24 | 1 << 8, size as u32, 0, 1, size as u32])); // OOL virtual copy, NDR, dataCnt
            Reply { body, complex: true } }
        }
        (Kobj::Task, 4808) => { // mach_vm_read_overwrite(address, size, data), into the caller's memory
            let d = data_of(msg);
            let (at, size, to) = (get64(d, 0), get64(d, 8), get64(d, 16));
            let pid = k().tasks[kdata].pid;
            let (l, r) = (libc::iovec { iov_base: to as _, iov_len: size as _ }, libc::iovec { iov_base: at as _, iov_len: size as _ });
            if unlocked(|| unsafe { libc::process_vm_readv(pid, &l, 1, &r, 1, 0) }) as u64 == size { Reply::simple(0, bytemuck(&[size])) } else { Reply::simple(1, &[]) } // KERN_INVALID_ADDRESS
        }
        (Kobj::Task, 4807) => { // mach_vm_copy(src, size, dst): this task's own memory only (after iDroid)
            let d = data_of(msg);
            let (src, size, dst) = (get64(d, 0), get64(d, 8), get64(d, 16));
            if kdata != me() || src == 0 || dst == 0 { Reply::simple(1, &[]) } // KERN_INVALID_ADDRESS
            else { unlocked(|| unsafe { std::ptr::copy(src as *const u8, dst as *mut u8, size as usize) }); Reply::simple(0, &[]) }
        }
        // mach_port_extract_right(name, msgt_name): the right goes back in the reply, as a message would carry it (after iDroid)
        (Kobj::Task, 3215) if kdata == me() => Reply::ports(&[arg(msg, 0)], arg(msg, 1)),
        (Kobj::Task, 4813) => unlocked(|| vm_remap(kdata, msg)),
        (Kobj::Task, 8000 | 8001) => Reply::simple(0, &[]), // task_restartable_ranges_register, _synchronize
        // kext_request: no kexts to load or list, as for a caller without the entitlement.
        (Kobj::Host | Kobj::HostPriv, 425) => Reply::simple(46, &[]), // KERN_NOT_SUPPORTED
        #[cfg(target_arch = "aarch64")]
        (Kobj::Thread, 3612) if kdata == me() => { // thread_info
            let (name, flavor) = (u32_at(msg, 8), arg(msg, 0));
            match unlocked(|| crate::run::thread::info(name, flavor)) { Ok(v) => Reply::simple(0, &counted(v, arg(msg, 1))), Err(e) => Reply::simple(e as i32, &[]) }
        }
        (Kobj::Thread, 3612) => Reply::simple(0, &counted(vec![0; match arg(msg, 0) { 3 => 10, 4 => 6, 5 => 28, _ => 5 }], arg(msg, 1))), // another task's thread
        _ => {
            log(&format!("androk: MIG {id} ({}) on {kind:?} port missing", crate::names::mig(id)));
            Reply::simple(if id < 100 { KERN_INVALID_ARGUMENT } else { MIG_BAD_ID }, &[])
        }
    };
    let size = 24 + r.body.len() as u32;
    // Received: remote null, local = the reply port (a send-once right), id + 100.
    let h = [(PORT_SEND_ONCE << 8) | if r.complex { COMPLEX } else { 0 }, size, 0, reply_port, 0, id + 100];
    let mut out = bytemuck(&h).to_vec();
    out.extend_from_slice(&r.body);
    out
}

/// Where a MIG request's data starts: after the header, the descriptors (complex) and the NDR.
fn data_of(msg: &[u8]) -> &[u8] {
    let mut start = 32;
    if get32(msg, 0) & COMPLEX != 0 {
        start = 28;
        for _ in 0..get32(msg, 24).min(64) { start += if msg.get(start + 11) == Some(&0) { 12 } else { 16 }; }
        start += 8;
    }
    msg.get(start..).unwrap_or(&[])
}

thread_local! {
    /// Out-of-line reply bytes, alive until the reply is copied into the arena.
    static OOL: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A request on an IOKit object, answered by iokit.rs. An entry's data is its registry index, an
/// iterator's its index in this process's list, a user client's node | type << 32.
fn iokit_reply(kind: Kobj, kdata: usize, id: u32, msg: &[u8]) -> Reply {
    use crate::iokit::{self, Obj};
    let (k, node, ctype) = match kind {
        Kobj::IoMain => (0, None, 0),
        Kobj::IoEntry => (1, Some(kdata), 0),
        Kobj::IoIterator => (2, None, 0),
        _ => (3, Some(kdata & 0xffff_ffff), (kdata >> 32) as u32),
    };
    let mut none = (vec![], 0);
    // io_connect_set_notification_port(_64): the port a HID service's queue tells (hid.rs), or the display's (display.rs).
    if k == 3 && (id == 2818 || id == 2867) && u32_at(msg, 0) & COMPLEX != 0 && msg.len() >= 40 {
        let (node, port) = (kdata & 0xffff_ffff, id_of(me(), u32_at(msg, 28)));
        if iokit::reg()[node].cls != "IOMobileFramebufferShim" { crate::hid::set_port(node, port); }
        else if data_of(msg).get(..4) == Some(&crate::display::INFO_TYPE.to_le_bytes()) { crate::display::set_port(port); }
    }
    if let (Some(n), 2821 | 2828) = (node, id) {
        let (at, size) = (get64(msg, 28), get32(msg, 40) as usize);
        if u32_at(msg, 0) & COMPLEX != 0 && at != 0 && size <= 1 << 20 { iokit::set_properties(n, unsafe { std::slice::from_raw_parts(at as *const u8, size) }); }
    }
    // ITERS only around an iterator's own call: a user client's call can let the kernel lock go
    // (the GPU host), and a thread holding ITERS then would stop the next IOKit call, which waits
    // for ITERS with the kernel lock held: every task stopped (the GPU boot, Dec 21).
    let out = if kind == Kobj::IoIterator {
        let mut iters = iokit::ITERS.lock().unwrap();
        let items = iters.get_mut(kdata).unwrap_or(&mut none);
        iokit::serve(k, node, ctype, items, id, data_of(msg), &|s| log(s))
    } else {
        iokit::serve(k, node, ctype, &mut none, id, data_of(msg), &|s| log(s))
    };
    if out.ret != 0 { return Reply::simple(out.ret, &[]); }
    let watched = node.filter(|&n| matches!(id, 2850 | 2869) && matches!(iokit::reg()[n].cls.as_str(), "AppleSmartBattery" | "AppleKeyStore"));
    let mut iters = iokit::ITERS.lock().unwrap();
    if out.ports.is_empty() && out.ool.is_none() { return Reply::simple(0, &out.data); }
    let mut body = ((out.ports.len() + out.ool.is_some() as usize) as u32).to_le_bytes().to_vec();
    for o in out.ports {
        let name = match o {
            Obj::Null => 0,
            Obj::Entry(i) => kernel_port_with(Kobj::IoEntry, i as u64),
            Obj::Iter(v) => { iters.push((v, 0)); kernel_port_with(Kobj::IoIterator, iters.len() as u64 - 1) }
            Obj::Connect(n, t) => kernel_port_with(Kobj::IoConnect, n as u64 | (t as u64) << 32),
            Obj::Event(e) => kernel_port_with(Kobj::IoEvent, e),
        };
        if let Some(n) = watched { watch_service(n, id_of(me(), first_port(msg)), id_of(me(), name), id == 2869, data_of(msg)); }
        body.extend(u32s(&[name, 0, PORT_SEND << 16]));
    }
    if let Some(b) = out.ool {
        let (addr, n) = OOL.with(|k| { *k.borrow_mut() = b; let k = k.borrow(); (if k.is_empty() { 0 } else { k.as_ptr() as u64 }, k.len() as u32) });
        body.extend(addr.to_le_bytes());
        body.extend(u32s(&[1 << 24 | 1 << 8, n])); // type OOL, virtual copy
    }
    // A reply with only descriptors has no NDR record.
    if !out.data.is_empty() { body.extend(u32s(&[0, 1])); body.extend(out.data); }
    Reply { body, complex: true }
}
fn get32(d: &[u8], o: usize) -> u32 { d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap())) }
fn get64(d: &[u8], o: usize) -> u64 { d.get(o..o + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap())) }
/// The name in a request's first port descriptor (0 for none).
fn first_port(msg: &[u8]) -> u32 { if get32(msg, 0) & COMPLEX != 0 && get32(msg, 24) > 0 { get32(msg, 28) } else { 0 } }

/// _mach_make_memory_entry(task; size, offset, permission, parent) -> entry, size.
fn make_entry(task: usize, msg: &[u8]) -> Reply {
    let d = data_of(msg);
    let (size, offset, perm) = (get64(d, 0), get64(d, 8), get32(d, 16));
    let made = if task != me() { Err(KERN_INVALID_ARGUMENT) } else { entry_for(offset, size, perm, first_port(msg)) };
    let (name, size) = match made {
        Ok(v) => v,
        Err(e) => { log(&format!("androk: make_memory_entry size {size:#x} offset {offset:#x} perm {perm:#x}: error {e}")); return Reply::simple(e, &[]); }
    };
    let mut r = Reply::port(name, PORT_SEND);
    r.body.extend(u32s(&[0, 1]));
    r.body.extend(size.to_le_bytes());
    r
}

const NAMED_CREATE: u32 = 0x20000;
const VM_COPY: u32 = 0x200000;

/// An entry of this task and its size: new pages (MAP_MEM_NAMED_CREATE), part of the entry `parent`, a
/// copy of the range at `offset` (MAP_MEM_VM_COPY), or that range itself, whose bytes move into
/// shared pages mapped in its place unless they are in some already. The lock is held, and let go
/// while bytes are copied. After iDroid's memobj.cpp (GPL-3.0), much reduced.
/// shortcut: what another thread writes to the range while its bytes move is lost; hold it as
/// vm::make_shared does if a client is seen to.
fn entry_for(offset: u64, size: u64, perm: u32, parent: u32) -> Result<(u32, u64), i32> {
    let at = offset & !0x3fff;
    // A range not on a page boundary: the entry covers the pages it touches (as XNU's).
    let size = if perm & NAMED_CREATE == 0 { offset.checked_add(size).ok_or(KERN_INVALID_ARGUMENT)?.saturating_add(0x3fff) & !0x3fff } else { size.saturating_add(0x3fff) & !0x3fff };
    let size = if perm & NAMED_CREATE == 0 { size - at } else { size };
    if size == 0 || size > shm::SIZE { return Err(KERN_INVALID_ARGUMENT); }
    let part = |e: &Entry, off: u64| Entry { off, size, ..*e };
    let known = if parent != 0 {
        let Some((Kobj::MemEntry, p)) = kobject(me(), parent) else { return Err(KERN_INVALID_ARGUMENT) };
        let p = &k().entries[p];
        if at + size > p.size { return Err(KERN_INVALID_ARGUMENT); }
        Some(part(p, p.off + at))
    } else if perm & NAMED_CREATE != 0 { None }
    else if perm & VM_COPY != 0 { unlocked(|| same_snapshot(at, size)).filter(|s| k().entries.iter().any(|e| e.serial == s.serial)) }
    else { unlocked(|| shared_range(at, size)).and_then(|off| k().entries.iter().find(|e| e.run <= off && off + size <= e.run + e.run_size).map(|e| part(e, off))) };
    let entry = match known {
        Some(e) => e,
        None => {
            let Some(off) = shm::alloc_pages(size) else { return Err(6) }; // KERN_RESOURCE_SHORTAGE
            if size >= 16 << 20 { log(&format!("androk: big memory entry {size:#x} perm {perm:#x}")); }
            let copied = perm & NAMED_CREATE != 0 || unlocked(|| {
                copy_readable(at, shm::BASE + off, size, true);
                // The owner keeps its own access: the entry's rights are for whoever maps it.
                perm & VM_COPY != 0 || unsafe { libc::mmap(at as _, size as usize, libc::PROT_READ | libc::PROT_WRITE | (perm & 4) as i32, libc::MAP_SHARED | libc::MAP_FIXED, shm::fd(), off as i64) } != libc::MAP_FAILED
            });
            if !copied { shm::free_pages(off, size); return Err(KERN_INVALID_ARGUMENT); }
            let made = &mut k().made;
            made.serial += 1;
            made.bytes += size;
            Entry { off, size, run: off, run_size: size, serial: made.serial, snapshot: perm & (VM_COPY | NAMED_CREATE) == VM_COPY, ..Entry::default() }
        }
    };
    if known.is_none() {
        if entry.snapshot { remember_snapshot(entry); } else if perm & NAMED_CREATE == 0 { note_shared(at, size); }
    }
    let k = k();
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let from = NEXT.load(Relaxed) as usize;
    let Some(i) = (0..MAXE).map(|i| (from + i) % MAXE).find(|&i| k.entries[i].serial == 0) else {
        log("androk: memory entries full"); // its pages, if new, stay: the caller's range may be them now
        return Err(6);
    };
    NEXT.store(i as u32 + 1, Relaxed);
    k.entries[i] = Entry { maker: k.tasks[me()].pid, ..entry };
    let name = kernel_port_with(Kobj::MemEntry, i as u64);
    k.entries[i].port = id_of(me(), name);
    k.made.entries += 1;
    let now = monotonic_seconds();
    if (k.made.bytes >= 64 << 20 || k.made.entries as usize >= MAXE / 4) && now >= k.made.not_before {
        (k.made.bytes, k.made.entries, k.made.not_before) = (0, 0, now + 30);
        let _ = std::thread::Builder::new().spawn(collect);
    }
    Ok((name, size))
}

/// The last big copies this process handed out. lsd copies the LaunchServices store for every process that
/// asks, and the store seldom changes in between: the same bytes need not be copied and kept again.
static SNAPSHOTS: std::sync::Mutex<Vec<Entry>> = std::sync::Mutex::new(Vec::new());
fn remember_snapshot(e: Entry) {
    if e.size < 1 << 20 { return; }
    let mut s = SNAPSHOTS.lock().unwrap();
    if s.len() == 4 { s.remove(0); }
    s.push(e);
}
/// One of them with the bytes of [at, at + size). Its pages may have gone back meanwhile: the caller
/// looks, with the lock held, whether its run still has an entry.
fn same_snapshot(at: u64, size: u64) -> Option<Entry> {
    let known: Vec<Entry> = SNAPSHOTS.lock().unwrap().iter().filter(|e| e.size == size).copied().collect();
    let mut buf = vec![0u8; if known.is_empty() { 0 } else { 256 << 10 }];
    known.into_iter().rev().find(|e| (0..size).step_by(256 << 10).all(|o| {
        let n = (size - o).min(256 << 10) as usize;
        read_self(at + o, &mut buf[..n]) == n && buf[..n] == *unsafe { std::slice::from_raw_parts((shm::BASE + e.off + o) as *const u8, n) }
    }))
}

/// Ranges of this process that were made shared pages of the arena, or mapped from an entry: address to length.
static SHARED: std::sync::Mutex<std::collections::BTreeMap<u64, u64>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
fn note_shared(at: u64, size: u64) {
    let mut s = SHARED.lock().unwrap();
    let inside: Vec<u64> = s.range(at..at + size).map(|r| *r.0).collect(); // older mappings, gone now
    for a in inside { s.remove(&a); }
    s.insert(at, size);
}
/// Where in the arena [at, at + size) is, when it is shared pages of it already: a second entry for
/// a range must stand for the same pages, or the holder of the first is cut off.
fn shared_range(at: u64, size: u64) -> Option<u64> {
    let known = |s: &std::collections::BTreeMap<u64, u64>| s.range(..=at).next_back().map(|(&a, &n)| (a, n)).filter(|(a, n)| at + size <= a + n);
    let (from, _) = known(&SHARED.lock().unwrap())?;
    // The list is a hint, so that most calls need not read the maps: the range may be other memory by now.
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    let found = arena_maps(&maps).find(|&(a, n, _, shared)| shared && a <= at && at + size <= a + n).map(|(a, _, off, _)| off + at - a);
    if found.is_none() { SHARED.lock().unwrap().remove(&from); }
    found
}

/// Reads this process's memory at `from`: how much of it could be read.
fn read_self(from: u64, to: &mut [u8]) -> usize {
    let local = libc::iovec { iov_base: to.as_mut_ptr() as *mut libc::c_void, iov_len: to.len() };
    let remote = libc::iovec { iov_base: from as *mut libc::c_void, iov_len: to.len() };
    unsafe { libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) }.max(0) as usize
}

/// Copies the pages of [from, from + size) that can be read: a file mapped past its end has pages
/// that would raise SIGBUS (logd's log files), and those stay zero, as a read of them never comes.
/// `to` is fresh anonymous memory, or (`shared`) pages of the kernel file.
fn copy_readable(from: u64, to: u64, size: u64, shared: bool) {
    let mut buf = vec![0u8; 0x4000];
    for o in (0..size).step_by(0x4000) {
        let n = (size - o).min(0x4000) as usize;
        let got = read_self(from + o, &mut buf[..n]);
        // Zero (or unreadable) pages are punched out of the shared file instead of written:
        // big reservations nobody touched (biomed's) would otherwise fill RAM with zeroes.
        if buf[..got].iter().all(|&b| b == 0) {
            if shared { unsafe { libc::fallocate(shm::fd(), libc::FALLOC_FL_PUNCH_HOLE | libc::FALLOC_FL_KEEP_SIZE, (to + o - shm::BASE) as i64, n as i64) }; }
        } else {
            unsafe { std::ptr::copy_nonoverlapping(buf.as_ptr(), (to + o) as *mut u8, got) };
        }
    }
}

/// mach_vm_allocate(address, size, flags) -> address; VM_FLAGS_ANYWHERE is 1.
fn vm_allocate(task: usize, msg: &[u8]) -> Reply {
    let d = data_of(msg);
    let (addr, size, flags) = (get64(d, 0), (get64(d, 8) + 0x3fff) & !0x3fff, get32(d, 16));
    if task != me() || size == 0 { return Reply::simple(KERN_INVALID_ARGUMENT, &[]); }
    let Some(at) = (unsafe { VM_PLACE(addr, size, 0, flags) }) else { return Reply::simple(3, &[]) };
    let p = unsafe { libc::mmap(at as _, size as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) };
    MEMORY.fetch_add(1, SeqCst);
    if p == libc::MAP_FAILED { Reply::simple(3, &[]) } else { Reply::simple(0, &at.to_le_bytes()) }
}

/// mach_vm_map(target; address, size, mask, flags, object, offset, copy, cur, max, inheritance)
/// -> address, for a memory entry (or no object: new zeroed memory).
fn vm_map(task: usize, msg: &[u8]) -> Reply {
    let d = data_of(msg);
    let (addr, size, mask, flags, offset, copy, cur) = (get64(d, 0), get64(d, 8), get64(d, 16), get32(d, 24), get64(d, 28), get32(d, 36), get32(d, 40));
    let size = (size + 0x3fff) & !0x3fff;
    if task != me() || size == 0 { log(&format!("androk: vm_map size {size:#x} into task {task} from {}: unsupported", me())); return Reply::simple(KERN_INVALID_ARGUMENT, &[]); }
    let Some(at) = (unsafe { VM_PLACE(addr, size, mask.wrapping_add(1), flags) }) else { return Reply::simple(3, &[]) };
    let obj = first_port(msg);
    if size >= 16 << 20 { log(&format!("androk: big vm_map {size:#x} object {obj:#x}")); }
    let p = if obj == 0 {
        unsafe { libc::mmap(at as _, size as usize, cur as i32 & 7, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) }
    } else {
        let Some((Kobj::MemEntry, e)) = kobject(me(), obj) else {
            log(&format!("androk: vm_map object {obj:#x} is no memory entry"));
            return Reply::simple(KERN_INVALID_ARGUMENT, &[]);
        };
        let e = k().entries[e];
        if offset + size > e.size {
            log(&format!("androk: vm_map offset {offset:#x} size {size:#x} past its entry's {:#x} (flags {flags:#x})", e.size));
            return Reply::simple(KERN_INVALID_ARGUMENT, &[]);
        }
        let share = if copy != 0 || e.snapshot { libc::MAP_PRIVATE } else { note_shared(at, size); libc::MAP_SHARED };
        unlocked(|| unsafe { libc::mmap(at as _, size as usize, cur as i32 & 7, share | libc::MAP_FIXED, shm::fd(), (e.off + offset) as i64) })
    };
    MEMORY.fetch_add(1, SeqCst);
    if p == libc::MAP_FAILED { log(&format!("androk: vm_map at {at:#x} size {size:#x}: {}", std::io::Error::last_os_error())); return Reply::simple(3, &[]); } // KERN_NO_SPACE
    Reply::simple(0, &at.to_le_bytes())
}

/// The protection of the host mapping holding addr, from /proc/self/maps (0 when unmapped).
fn prot_at(addr: u64) -> i32 { region_at(addr).filter(|r| r.0 <= addr).map_or(0, |r| r.2) }

/// Moves after each change to the program's memory: what region_at read before is old then.
pub static MEMORY: AtomicU32 = AtomicU32::new(0);
/// The lines of /proc/self/maps, read as they are asked for: a big app has thousands, and most callers stop early.
pub fn maps() -> impl Iterator<Item = String> {
    use std::io::BufRead;
    std::fs::File::open("/proc/self/maps").into_iter().flat_map(|f| std::io::BufReader::new(f).lines().map_while(Result::ok))
}
/// The first host mapping that ends after addr, from /proc/self/maps: start, end, protection.
/// PROT_NONE is a reservation, not a mapping, but for VM_HELD.
/// Who goes from region to region over all of memory (TikTok's watchdog, thousands of them) is answered from one
/// reading for 50 ms, as long as nothing changed: each reading takes over a millisecond in a big app.
fn region_at(addr: u64) -> Option<(u64, u64, i32)> {
    struct Walk { next: u64, steps: u32, at: Option<(std::time::Instant, u32)>, maps: Vec<(u64, u64, i32)> }
    static WALK: std::sync::Mutex<Walk> = std::sync::Mutex::new(Walk { next: 0, steps: 0, at: None, maps: Vec::new() });
    let changes = MEMORY.load(SeqCst); // before the reading: a change during it makes it old
    let regions = || {
        maps().filter_map(|l| {
            let mut f = l.split_whitespace();
            let ((lo, hi), b) = (f.next()?.split_once('-')?, f.next()?.as_bytes());
            let (lo, hi) = (u64::from_str_radix(lo, 16).ok()?, u64::from_str_radix(hi, 16).ok()?);
            let prot = (b[0] == b'r') as i32 | ((b[1] == b'w') as i32) << 1 | ((b[2] == b'x') as i32) << 2;
            Some(if prot != 0 { vec![(lo, hi, prot)] } else { (unsafe { VM_HELD })(lo, hi).into_iter().map(|(a, b)| (a, b, 0)).collect() })
        }).flatten()
    };
    let find = |maps: &[(u64, u64, i32)]| maps.get(maps.partition_point(|r| r.1 <= addr)).copied();
    // Mapped since the reading: the reading has a hole here, and memory can be read.
    // Linux reads the 8 bytes (EFAULT) before it refuses the unknown request (EINVAL).
    let new = |r: Option<(u64, u64, i32)>| r.is_none_or(|r| r.0 > addr)
        && unsafe { libc::syscall(libc::SYS_rt_sigprocmask, -1, addr & !7, 0, 8) } != 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::EFAULT);
    let mut w = WALK.lock().unwrap();
    w.steps = if addr != 0 && addr == w.next { w.steps + 1 } else { 0 };
    let kept = if w.steps > 4 && w.at.is_some_and(|(t, n)| n == changes && t.elapsed().as_millis() < 50) { Some(find(&w.maps)).filter(|r| !new(*r)) } else { None };
    let found = kept.unwrap_or_else(|| {
        if w.steps < 4 { (w.at, w.maps) = (None, Vec::new()); return regions().find(|r| r.1 > addr); }
        (w.at, w.maps) = (Some((std::time::Instant::now(), changes)), regions().collect());
        find(&w.maps)
    });
    w.next = found.map_or(0, |r| r.1);
    found
}

const GUEST_END: u64 = 0x10_0000_0000; // vm::HI: above it is androk's own memory

/// mach_vm_region_recurse(address, depth, count) -> address, size, depth, info: ElleKit asks it for the
/// protection of code before it changes it, and leaves it when told nothing.
fn vm_region_recurse(msg: &[u8]) -> Reply {
    let d = data_of(msg);
    // vm_region_submap_short_info_64 (12 words), or vm_region_submap_info_64 with four counts of pages more.
    let words = match get32(d, 12) { 12..=15 => 12, 16 => 16, 17..=18 => 17, n if n >= 19 => 19, _ => return Reply::simple(KERN_INVALID_ARGUMENT, &[]) };
    let Some((lo, hi, prot)) = region_at(get64(d, 0)).filter(|r| r.0 < GUEST_END) else { return Reply::simple(1, &[]) }; // KERN_INVALID_ADDRESS
    let mut out = lo.to_le_bytes().to_vec();
    out.extend((hi - lo).to_le_bytes());
    // Depth 0, count; protection, max_protection, inheritance (copy), offset (2), tag; no pages told.
    out.extend(u32s(&[0, words, prot as u32, 7, 1]));
    let mut rest = vec![0u32; words as usize - 3];
    let refs = if words == 12 { 3 } else { 7 };
    (rest[refs], rest[refs + 1]) = (1, 2 << 24); // one user; share_mode: SM_PRIVATE
    out.extend(u32s(&rest));
    Reply::simple(0, &out)
}

/// mach_vm_region(address, flavor, count) -> object name (null), address, size, info: the Metal
/// driver asks it before it takes memory in place (newBufferWithBytesNoCopy), and gives no buffer
/// when told nothing. After iDroid's mig.cpp.
fn vm_region(msg: &[u8]) -> Reply {
    let d = data_of(msg);
    let (want, flavor, cap) = (get64(d, 0), get32(d, 8), get32(d, 12));
    // VM_REGION_BASIC_INFO_64: an offset of 64 bits; VM_REGION_BASIC_INFO: of 32.
    let words = match flavor { 9 => 9, 10 => 8, _ => 0 };
    if words == 0 || cap < words { return Reply::simple(KERN_INVALID_ARGUMENT, &[]); }
    let Some((lo, hi, prot)) = region_at(want).filter(|r| r.0 < GUEST_END) else { return Reply::simple(1, &[]) }; // KERN_INVALID_ADDRESS
    let mut r = Reply::ports(&[0], PORT_SEND);
    r.body.extend([0, 0, 0, 0, 1, 0, 0, 0]); // NDR
    r.body.extend(lo.to_le_bytes());
    r.body.extend((hi - lo).to_le_bytes());
    // protection, max_protection, inheritance (copy), shared, reserved, offset, behavior, wired
    let mut info = vec![words, prot as u32, 7, 1];
    info.resize(words as usize + 1, 0);
    r.body.extend(u32s(&info));
    r
}

/// mach_vm_remap(target; address, size, mask, flags, [src task], src_address, copy, inheritance)
/// -> address, cur_protection, max_protection.
/// shortcut: within this task only; a file-backed private range is copied even when sharing was asked for
fn vm_remap(task: usize, msg: &[u8]) -> Reply {
    let d = data_of(msg);
    let (addr, size, flags, src, copy) = (get64(d, 0), (get64(d, 8) + 0x3fff) & !0x3fff, get32(d, 24), get64(d, 28), get32(d, 36) != 0);
    if task != me() || size == 0 { log(&format!("androk: vm_remap size {size:#x} into task {task} from {}: unsupported", me())); return Reply::simple(KERN_INVALID_ARGUMENT, &[]); }
    let Some(at) = (unsafe { VM_PLACE(addr, size, 0, flags) }) else { return Reply::simple(3, &[]) };
    #[cfg(target_arch = "aarch64")]
    let shared = (!copy && src & 0x3fff == 0 && (at + size <= src || src + size <= at)).then(|| crate::run::vm::share(src, size, at)).flatten();
    #[cfg(not(target_arch = "aarch64"))]
    let shared = None; // no guest runs here
    let cur = shared.unwrap_or_else(|| prot_at(src));
    if cur == 0 {
        log(&format!("androk: vm_remap of unmapped {src:#x}"));
        #[cfg(target_arch = "aarch64")]
        if flags & 1 != 0 { crate::run::vm::release(at, size); }
        return Reply::simple(KERN_INVALID_ARGUMENT, &[]);
    }
    if shared.is_none() {
        if !copy { log(&format!("androk: vm_remap {src:#x}+{size:#x} asked to share, copied")); }
        let p = unsafe { libc::mmap(at as _, size as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) };
        if p == libc::MAP_FAILED { return Reply::simple(3, &[]); }
        copy_readable(src, at, size, false);
        unsafe { libc::mprotect(at as _, size as usize, cur) };
        #[cfg(target_arch = "aarch64")]
        if cur & 4 != 0 { crate::run::clear_cache(at, size); }
    }
    MEMORY.fetch_add(1, SeqCst);
    let mut out = at.to_le_bytes().to_vec();
    out.extend_from_slice(&cur.to_le_bytes());
    out.extend_from_slice(&7i32.to_le_bytes());
    Reply::simple(0, &out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The IPC tables are one process-wide kernel; the tests share them, so they run one at a time.
    pub(crate) static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn a_suspended_program_stands_still_until_it_is_resumed() {
        use std::time::{Duration, Instant};
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let task = { let _g = lock(); new_task_locked().unwrap() };
        let was = ME.swap(task as i32, Relaxed);
        let pid = i32::MAX - 1; // no process that is there
        k().tasks[task].pid = pid;
        stand_still(); // not suspended: at once
        assert!(suspend(pid, true) && suspend(pid, true));
        stand_still(); // not yet: it tells of its last picture
        k().tasks[task].suspended = monotonic_seconds().saturating_sub(GRACE);
        let start = Instant::now();
        let t = std::thread::spawn(move || { stand_still(); start.elapsed() });
        std::thread::sleep(Duration::from_millis(30));
        assert!(!t.is_finished());
        assert!(suspend(pid, false)); // once is enough
        assert!(t.join().unwrap() >= Duration::from_millis(30));
        ME.store(was, Relaxed);
        k().tasks[task].used = 0;
        assert!(!suspend(pid, true));
    }

    #[test]
    fn a_battery_reading_reaches_its_client() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let wake = new_port();
        let _g = lock();
        let notifier = kernel_port_with(Kobj::IoIterator, 77);
        let mut d = u32s(&[0, 18]);
        d.extend(b"IOGeneralInterest\0\0\0");
        d.extend(u32s(&[1, 0x1234, 1]));
        let (w, n) = (id_of(me(), wake), id_of(me(), notifier));
        watch_service(crate::iokit::reg().iter().position(|n| n.cls == "AppleSmartBattery").unwrap(), w, n, true, &d);
        drop(_g);
        battery_report([85, 3, 0, 1, 300, 4100, -400, 4000, -1]);
        let _g = lock();
        assert_eq!(battery().map(|r| r[0]), Some(85));
        assert_eq!(k().ports[w as usize].count, 1);
        let m = k().ports[w as usize].head as *const u8;
        let msg = unsafe { std::slice::from_raw_parts(m.add(MSG_HEADER), 124) };
        assert_eq!((u32_at(msg, 4), u32_at(msg, 20), u32_at(msg, 44), get64(msg, 48), u32_at(msg, 112)), (124, 53, 160, 0x1_0000_1234, 0xe002_4100));
    }

    #[test]
    fn a_peek_tells_of_a_message_and_leaves_it() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let (port, set, reply) = (new_port(), new_set(), new_port());
        // mach_port_peek(name, MACH_RCV_TRAILER_NULL, 0, &trailer) as Chromium sends it.
        let peek = |name: u32, elements: u32, seqno: u32, room: u32| {
            let mut buf = [0u32; 64];
            buf[..12].copy_from_slice(&[0x1513, 48, k().tasks[me()].special[1], reply, 0, 3209, 0, 1, name, elements << 24, seqno, room]);
            let _g = lock();
            serve(Kobj::Task, me(), 0, reply, 3209, bytemuck(&buf[..12])).chunks(4).skip(8).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect::<Vec<_>>()
        };
        assert_eq!(peek(port, 0, 0, 8), [5]); // KERN_FAILURE: not signalled
        let mut m = [19u32, 28, port, 0, 0, 77, 0xabcd];
        assert_eq!(mach_msg([m.as_mut_ptr() as u64, 1, 28, 0, 0, 0, 0, 0]), 0);
        for _ in 0..2 { assert_eq!(peek(port, 0, 0, 8), [0, 0, 36, 77, 8, 0, 8]); }
        let audit = peek(port, 3, 0, 68);
        assert_eq!((audit.len(), audit[4]), (5 + 13, 52));
        assert_eq!(peek(port, 3, 0, 51), [18]);
        assert_eq!(peek(port, 7, 0, 68), [18]);
        assert_eq!(peek(port, 0, 1, 8), [5]);
        assert_eq!((peek(0, 0, 0, 8), peek(set, 0, 0, 8)), (vec![17], vec![17]));
        let mut out = [0u32; 32];
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, port as u64, 0, 0, 0]), 0);
        assert_eq!((out[5], out[6]), (77, 0xabcd));
        assert_eq!(peek(port, 0, 0, 8), [5]);
    }

    #[test]
    fn host_info_round_trip() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let reply = recv_port();
        // host_info(HOST_BASIC_INFO, 12) as libc sends it: header, NDR, flavor, count.
        let mut msg = [0u32; 10];
        msg[..6].copy_from_slice(&[0x1513, 40, HOST, reply, 0, 200]);
        msg[7] = 1;
        msg[8] = 1;
        msg[9] = 12;
        let mut buf = [0u32; 64];
        buf[..10].copy_from_slice(&msg);
        let p = buf.as_mut_ptr() as u64;
        let r = mach_msg([p, 3, 40, 256, reply as u64, 0, 0, 0]);
        assert_eq!(r, 0);
        assert_eq!(buf[3], reply);
        assert_eq!(buf[5], 300);
        assert_eq!(buf[8], 0); // KERN_SUCCESS
        assert_eq!(buf[9], 12); // count
        assert_eq!(buf[13], 0x0100_000c); // cpu_type

        // A message to a port of this task (one test: the table is shared, tests run in parallel).
        let port = recv_port();
        let mut buf = [0u32; 32];
        buf[..7].copy_from_slice(&[19, 28, port, 0, 0, 77, 0xabcd]); // COPY_SEND, 4 bytes of data
        let p = buf.as_mut_ptr() as u64;
        assert_eq!(mach_msg([p, 1, 28, 0, 0, 0, 0, 0]), 0);
        let mut out = [0u32; 32];
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, port as u64, 0, 0, 0]), 0);
        assert_eq!((out[3], out[5], out[6]), (port, 77, 0xabcd));
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2 | 0x100, 0, 128, port as u64, 0, 0, 0]), RCV_TIMED_OUT);

        // MACH_RCV_LARGE: too small a buffer leaves the message queued and says the size needed.
        buf[..7].copy_from_slice(&[19, 28, port, 0, 0, 78, 0xabcd]);
        assert_eq!(mach_msg([p, 1, 28, 0, 0, 0, 0, 0]), 0);
        assert_eq!(receive_into(port, out.as_mut_ptr() as u64, 16, 4), (RCV_TOO_LARGE, 36, port));
        // MACH_RCV_LARGE_IDENTITY, on a set: the length, and the port to receive it from.
        let set = new_set();
        assert_eq!(set_member(port, set, true, false), 0);
        (out[1], out[3]) = (0, 0);
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2 | 4 | 8, 0, 28, set as u64, 0, 0, 0]), RCV_TOO_LARGE);
        assert_eq!((out[1], out[3]), (28, port));
        assert_eq!(receive_into(port, out.as_mut_ptr() as u64, 128, 4), (0, 36, port));
        assert_eq!(out[5], 78);

        // A destroyed receive right: the queued message's send-once reply gets MACH_NOTIFY_SEND_ONCE,
        // and a later send fails.
        let (dead, reply) = (recv_port(), recv_port());
        buf[..7].copy_from_slice(&[19 | 21 << 8, 28, dead, reply, 0, 79, 0]); // COPY_SEND, MAKE_SEND_ONCE reply
        assert_eq!(mach_msg([p, 1, 28, 0, 0, 0, 0, 0]), 0);
        destroy_receive(dead);
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, reply as u64, 0, 0, 0]), 0);
        assert_eq!((out[3], out[5]), (reply, 71));
        assert_eq!(mach_msg([p, 1, 28, 0, 0, 0, 0, 0]), SEND_INVALID_DEST);

        // A receiver already blocked on a receive right leaves mach_msg when another thread
        // destroys the right, instead of sleeping on its futex forever.
        let blocked = recv_port();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let mut out = [0u32; 32];
            ready_tx.send(()).unwrap();
            let r = mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, blocked as u64, 0, 0, 0]);
            done_tx.send(r).unwrap();
        });
        ready_rx.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        destroy_receive(blocked);
        let r = done_rx.recv_timeout(std::time::Duration::from_secs(2));
        assert_eq!(r.expect("destroyed receive right left its receiver blocked"), RCV_PORT_CHANGED);
        waiter.join().unwrap();

        // MACH_NOTIFY_PORT_DESTROYED: the receive right goes to the notify port instead.
        let (svc, back) = (recv_port(), recv_port());
        assert_eq!(request_notification(svc, 69, 0, back, 21), 0);
        destroy_receive(svc);
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, back as u64, 0, 0, 0]), 0);
        assert_eq!((out[5], out[7] != 0), (69, true));
        let svc = out[7]; // its name went with the right
        buf[..7].copy_from_slice(&[19, 28, svc, 0, 0, 80, 0]);
        assert_eq!(mach_msg([p, 1, 28, 0, 0, 0, 0, 0]), 0);

        // A right in transit still accepts sends. The old port set must relinquish queued messages.
        let (moved, set, carrier) = (new_port(), new_set(), new_port());
        add_send_refs(moved, 1, true); // insert_right(MAKE_SEND)
        assert_eq!(set_member(moved, set, true, false), 0);
        buf[..7].copy_from_slice(&[19, 28, moved, 0, 0, 81, 1]);
        assert_eq!(mach_msg([p, 1, 28, 0, 0, 0, 0, 0]), 0);
        assert!(pending(set));
        buf[..10].copy_from_slice(&[COMPLEX | 19, 40, carrier, 0, 0, 82, 1, moved, 0, 16 << 16]);
        assert_eq!(mach_msg([p, 1, 40, 0, 0, 0, 0, 0]), 0);
        assert_eq!(port_type(moved), Some(0x1_0000));
        assert!(!pending(set));
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, moved as u64, 0, 0, 0]), RCV_INVALID_NAME);
        buf[..7].copy_from_slice(&[19, 28, moved, 0, 0, 83, 2]);
        assert_eq!(mach_msg([p, 1, 28, 0, 0, 0, 0, 0]), 0);
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, carrier as u64, 0, 0, 0]), 0);
        assert_eq!(out[7], moved);
        assert_eq!(port_type(moved), Some(0x3_0000));
        for (msg_id, value) in [(81, 1), (83, 2)] {
            assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, moved as u64, 0, 0, 0]), 0);
            assert_eq!((out[5], out[6]), (msg_id, value));
        }

        // A carrier discarded before copyout destroys the in-transit receive right.
        let (moved, carrier) = (new_port(), new_port());
        add_send_refs(moved, 1, true); // insert_right(MAKE_SEND)
        buf[..10].copy_from_slice(&[COMPLEX | 19, 40, carrier, 0, 0, 84, 1, moved, 0, 16 << 16]);
        assert_eq!(mach_msg([p, 1, 40, 0, 0, 0, 0, 0]), 0);
        destroy_receive(carrier);
        assert_eq!(port_type(moved), Some(0x10_0000));

        // The server can enqueue a tagged reply with its own syscall trace disabled.
        let (server, reply) = (new_port(), new_special_reply_port());
        buf[..6].copy_from_slice(&[19 | 21 << 8, 24, server, reply, 0, 85]);
        let was_tracing = TRACE.swap(true, Relaxed);
        assert_eq!(mach_msg([p, 1, 24, 0, 0, 0, 0, 0]), 0);
        TRACE.store(false, Relaxed);
        let request_number = {
            let _g = lock();
            let queued = k().ports[id_of(me(), server) as usize].head as *const MsgS;
            let trace = unsafe { (*queued).trace };
            assert!(matches!(trace.kind, TraceKind::Request));
            assert_ne!(trace.number, 0);
            trace.number
        };
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, server as u64, 0, 0, 0]), 0);
        buf[..6].copy_from_slice(&[18, 24, out[2], 0, 0, 86]);
        assert_eq!(mach_msg([p, 1, 24, 0, 0, 0, 0, 0]), 0);
        {
            let _g = lock();
            let queued = k().ports[id_of(me(), reply) as usize].head as *const MsgS;
            let trace = unsafe { (*queued).trace };
            assert!(matches!(trace.kind, TraceKind::Reply));
            assert_eq!(trace.number, request_number);
        }
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, reply as u64, 0, 0, 0]), 0);
        TRACE.store(was_tracing, Relaxed);
        assert_eq!(k().ports[id_of(me(), reply) as usize].trace_request, 0);

        // A stalled transit request is removed without dropping its neighbors. Once the
        // receive right is installed the pending request must be left to the real server.
        let (transit, reply) = (new_port(), new_special_reply_port());
        {
            let _g = lock();
            let dest = id_of(me(), transit);
            let reply = id_of(me(), reply);
            let sender = me() as i32;
            let traffic = |id| bytemuck(&[PORT_SEND << 8, 24, 0, dest, 0, id]).to_vec();
            let request = bytemuck(&[PORT_SEND_ONCE | PORT_SEND << 8, 24, reply, dest, 0, XPC_SYNC_REQUEST]).to_vec();
            assert!(enqueue_from(dest, traffic(88), sender));
            assert!(enqueue_from(dest, request, sender));
            assert!(enqueue_from(dest, traffic(89), sender));
            k().ports[reply as usize].boot_sync_dest = dest;
            assert!(!cancel_boot_transit_request(reply));

            k().ports[dest as usize].recv_task = IN_TRANSIT;
            k().ports[reply as usize].boot_sync_dest = dest;
            assert!(cancel_boot_transit_request(reply));
            assert!(!cancel_boot_transit_request(reply));
            assert_eq!(k().ports[dest as usize].count, 2);
            k().ports[dest as usize].recv_task = sender;
        }
        assert_eq!(receive_into(reply, out.as_mut_ptr() as u64, 128, 0).0, 0);
        assert_eq!(out[5], 71);
        for id in [88, 89] {
            assert_eq!(receive_into(transit, out.as_mut_ptr() as u64, 128, 0).0, 0);
            assert_eq!(out[5], id);
        }
        assert!(!pending(transit));

        // Semaphores: a signal lets one wait through; an empty one times out.
        let sem = { let _g = lock(); kernel_port(Kobj::Semaphore) };
        assert_eq!(sem_wait(sem, Some(std::time::Duration::from_millis(10))), 49);
        let t = std::thread::spawn(move || sem_wait(sem, Some(std::time::Duration::from_secs(5))));
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(sem_signal(sem, false), 0);
        assert_eq!(t.join().unwrap(), 0);
        assert_eq!(sem_signal(sem, true), 0); // nobody waits: nothing banked
        assert_eq!(sem_wait(sem, Some(std::time::Duration::ZERO)), 49);

        // A send-once right for a port this task receives on gets its own name, so mach_port_type
        // tells it apart from the receive/send name (BoardServices checks before encoding a reply).
        let port = recv_port();
        let once = name_in_right(me(), id_of(me(), port), true);
        assert_ne!(port, once);
        assert_eq!(name_in(me(), id_of(me(), port)), port);
        let another = name_in_right(me(), id_of(me(), port), true);
        assert_ne!(another, once);
        assert_eq!(port_type(port), Some(0x3_0000));
        assert_eq!(port_type(once), Some(0x4_0000));

        // A normal reply consumes just its own right and never generates a notification.
        buf[..6].copy_from_slice(&[18, 24, once, 0, 0, 87]);
        assert_eq!(mach_msg([p, 1, 24, 0, 0, 0, 0, 0]), 0);
        assert_eq!(mach_msg([p, 1, 24, 0, 0, 0, 0, 0]), SEND_INVALID_DEST);
        drop_send_once(once);
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, port as u64, 0, 0, 0]), 0);
        assert_eq!(out[5], 87);
        assert!(!pending(port));

        // Deallocating another received right for the same port is independently observable.
        drop_send_once(another);
        assert_eq!(port_type(another), None);
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, port as u64, 0, 0, 0]), 0);
        assert_eq!(out[5], 71);
        drop_send_once(another);
        assert!(!pending(port));

        // Personas: the system proxy by type, then the mobile user's as the user manager registers it.
        let mut ids = [0u32; 4];
        let mut n = 4u64;
        let mut info = [0u8; 348];
        info[8..12].copy_from_slice(&6i32.to_le_bytes());
        assert_eq!(persona(&[9, 0, info.as_ptr() as u64, ids.as_mut_ptr() as u64, &mut n as *mut u64 as u64, 0]), Ok(0));
        assert_eq!((n, ids[0]), (1, 1001)); // the system proxy
        let id = 1000u32;
        assert_eq!(persona(&[5, 0, info.as_mut_ptr() as u64, &id as *const u32 as u64, 0, 0]), Err(3));
        let (mut user, mut made) = ([0u8; 348], 0u32);
        persona_fill(&mut user, id, 5, 501, "A1E92F6F");
        let alloc = [2, 0, user.as_ptr() as u64, &mut made as *mut u32 as u64, 0, 0];
        assert_eq!((persona(&alloc), made, persona(&alloc)), (Ok(0), id, Err(17))); // each id once
        assert_eq!(persona(&[5, 0, info.as_mut_ptr() as u64, &id as *const u32 as u64, 0, 0]), Ok(0));
        assert_eq!((&info[88..97], &info[344..348]), (&b"A1E92F6F\0"[..], &501u32.to_le_bytes()[..]));
        user[4..8].copy_from_slice(&NO_PERSONA.to_le_bytes());
        assert_eq!(persona(&[7, 0, user.as_ptr() as u64, ids.as_mut_ptr() as u64, &mut n as *mut u64 as u64, 0]), Ok(0)); // by name
        assert_eq!((n, ids[0]), (1, id));
        user[88] = b'B';
        assert_eq!(persona(&[7, 0, user.as_ptr() as u64, ids.as_mut_ptr() as u64, &mut n as *mut u64 as u64, 0]), Err(3));
        assert_eq!(persona(&[4, 0, 0, 0, 0, 0]), Err(3));
    }

    #[test]
    fn a_message_brings_its_voucher() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let port = new_port();
        let user = create_voucher(bytemuck(&[3u32, 611, 0, 4, 1000])).unwrap(); // the bank's persona
        let (kind, count) = (|name: u32| { let _g = lock(); kobject(me(), name).map(|(_, p)| p) }, |name: u32| { let _g = lock(); k().tasks[me()].urefs[(name >> 8) as usize] });
        assert_eq!(kind(user), Some(1000));
        let send = |voucher: u32, how: u32| { let mut m = [19 | how << 16, 24, port, 0, voucher, 7]; assert_eq!(mach_msg([m.as_mut_ptr() as u64, 1, 24, 0, 0, 0, 0, 0]), 0) };
        let recv = |options: u64| { let mut m = [0u32; 32]; assert_eq!(mach_msg([m.as_mut_ptr() as u64, 2 | options, 0, 128, port as u64, 0, 0, 0]), 0); (m[0] >> 16 & 0x1f, m[4]) };
        send(user, 19);
        assert_eq!(recv(0), (0, 0)); // not asked for
        let before = count(user);
        send(user, 19);
        let (how, got) = recv(0x800);
        assert_eq!((how, kind(got), count(user)), (17, Some(1000), before + 1));
        send(user, 17); // moved: the reference goes with it
        assert_eq!((count(user), recv(0x800).0, count(user)), (before, 17, before + 1));
        // This task's own voucher has its persona, and that is no news to one of the same.
        { let _g = lock(); k().tasks[me()].persona = 200; }
        let own = create_voucher(bytemuck(&[3u32, 610, 0, 0])).unwrap();
        assert_eq!(kind(own), Some(200));
        send(own, 19);
        assert_eq!(recv(0x800), (0, 0));
        // An app stays in its own, whatever a message brings.
        { let _g = lock(); let k = k(); let n = k.npersona as usize; persona_fill(&mut k.personas[n], 4242, 5, 501, "app"); k.npersona += 1; k.tasks[me()].persona = 4242; }
        send(user, 19);
        assert_eq!(recv(0x800), (0, 0));
        { let _g = lock(); let k = k(); k.npersona -= 1; k.tasks[me()].persona = NO_PERSONA; }
    }

    #[test]
    fn a_port_in_many_sets() {
        // CFRunLoop has a set for each mode and puts its wake-up port in all of them.
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let (a, b, wake, other) = (new_set(), new_set(), new_port(), new_port());
        for set in [a, b] { assert_eq!(set_member(wake, set, true, false), 0); }
        assert_eq!(set_member(wake, a, true, false), 11);
        assert_eq!(set_member(other, a, true, false), 0);
        assert_eq!((port_type(a), port_type(wake)), (Some(0x8_0000), Some(0x3_0000)));
        let send = |port: u32, id: u32, options: u64| { let mut m = [19, 24, port, 0, 0, id]; mach_msg([m.as_mut_ptr() as u64, 1 | options, 24, 0, 0, 0, 0, 0]) };
        let recv = |name: u32| { let mut m = [0u32; 32]; if mach_msg([m.as_mut_ptr() as u64, 0x102, 0, 128, name as u64, 0, 0, 0]) == 0 { m[5] } else { 0 } };
        // A message shows in every set, once.
        for set in [a, b] {
            assert_eq!(send(wake, 1, 0), 0);
            assert!(pending(a) && pending(b));
            assert_eq!(recv(set), 1);
            assert!(!pending(a) && !pending(b));
        }
        // The members of a set take turns.
        for (port, id) in [(wake, 3), (wake, 4), (other, 5)] { assert_eq!(send(port, id, 0), 0); }
        assert_eq!([recv(a), recv(a), recv(a), recv(a)], [3, 5, 4, 0]);
        // Received from the port itself, or after it left one set or joined with a message waiting.
        assert_eq!(send(wake, 6, 0), 0);
        assert_eq!((recv(wake), pending(a), pending(b)), (6, false, false));
        assert_eq!(send(wake, 7, 0), 0);
        assert_eq!((set_member(wake, b, false, false), set_member(wake, b, false, false)), (0, 12));
        assert_eq!((recv(b), recv(a)), (0, 7));
        assert_eq!(send(wake, 8, 0), 0);
        assert_eq!(set_member(wake, b, true, false), 0);
        assert_eq!(recv(b), 8);
        // A set that ends keeps no member, a port that ends is in no set.
        destroy_set(a);
        assert_eq!(port_type(a), None);
        assert_eq!(send(b, 9, 0), SEND_INVALID_DEST);
        assert_eq!(send(wake, 9, 0), 0);
        assert_eq!(recv(b), 9);
        assert_eq!(send(wake, 10, 0), 0);
        destroy_receive(wake);
        assert!(!pending(b));
        // One wake-up waits on a port with a limit of 1, however often it is sent.
        set_limit(other, 1);
        assert_eq!([send(other, 11, 0x10), send(other, 12, 0x10), send(other, 13, 0x90)], [0, SEND_TIMED_OUT, 0]);
        assert_eq!([recv(other), recv(other), recv(other)], [11, 13, 0]);
        assert_eq!(send(other, 14, 0x10), 0);
        assert_eq!(recv(other), 14);
        // Any other limit refuses no one.
        set_limit(other, 2);
        assert_eq!([send(other, 15, 0x10), send(other, 16, 0x10), send(other, 17, 0x10)], [0, 0, 0]);
        assert_eq!([recv(other), recv(other), recv(other)], [15, 16, 17]);
        // Only a port that a knote looks at, or whose set one does, moves the event word.
        let moved = |f: &dyn Fn()| { let seen = events().load(Acquire); f(); events().load(Acquire) != seen };
        assert!(!moved(&|| assert_eq!(send(other, 18, 0), 0)));
        watch(b);
        assert_eq!(set_member(other, b, true, false), 0);
        assert!(moved(&|| assert_eq!(send(other, 19, 0), 0)));
        assert_eq!((set_member(other, b, false, false), recv(other), recv(other)), (0, 18, 19));
        // mach_msg2's timeout is its last argument.
        let (mut m, from) = ([0u32; 32], std::time::Instant::now());
        assert_eq!(mach_msg2([m.as_mut_ptr() as u64, 0x102, 0, 0, 0, (b as u64) << 32, 128, 30]), RCV_TIMED_OUT);
        assert!(from.elapsed() >= std::time::Duration::from_millis(30));
    }

    #[test]
    fn persona_0_is_the_callers_own() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let (mut info, id) = ([0u8; 348], 0u32);
        let ask = |info: &mut [u8; 348]| persona(&[5, 0, info.as_mut_ptr() as u64, &id as *const u32 as u64, 0, 0]);
        assert_eq!(ask(&mut info), Err(3), "in no persona");
        k().tasks[me()].persona = 1001;
        assert_eq!(ask(&mut info), Ok(0));
        assert_eq!(info[4..8], 1001u32.to_le_bytes());
        k().tasks[me()].persona = NO_PERSONA;
    }

    #[test]
    fn a_request_without_an_answer_is_told() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        keep_asks();
        let (server, reply) = (new_port(), new_port());
        let mut msg = [0u8; 64];
        for (i, v) in [19 | 21 << 8, 64, server, reply, 0, 0x5151].iter().enumerate() { put32(&mut msg, i * 4, *v); }
        msg[24..55].copy_from_slice(b"getThing:reply\0/varia/a x@y.com");
        assert_eq!(mach_msg([msg.as_mut_ptr() as u64, 1, 64, 0, 0, 0, 0, 0]), 0);
        let told = || unanswered().into_iter().filter(|l| l.contains(", id 0x5151")).collect::<Vec<_>>();
        let l = told();
        assert!(l.len() == 1 && l[0].contains("has not read it") && l[0].ends_with("; getThing:reply"), "{l:?}");
        let unread = format!("; name {server:#x}, limit 0, in sets [], watched false; 1 of id 0x5151 by ");
        assert!(unanswered().iter().any(|l| l.contains(": 1 unread, 1 from here") && l.contains(&unread) && l.ends_with(": getThing:reply")), "{:?}", unanswered());
        let mut out = [0u32; 32];
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, server as u64, 0, 0, 0]), 0);
        let to = out[2];
        out[..6].copy_from_slice(&[18, 24, to, 0, 0, 1]);
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 1, 24, 0, 0, 0, 0, 0]), 0);
        assert_eq!(told(), Vec::<String>::new());
        *ASKS.lock().unwrap() = None;
    }

    #[test]
    fn move_member_puts_the_port_in_the_set_queue() {
        // launchd's runtime_add_mport moves each service port into a port set with
        // mach_port_move_member(task, member, set); a message to that member must then be
        // found by a kevent MACHPORT knote on the set (which is how the job is dispatched).
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let (set, member) = (new_set(), new_port());
        assert_eq!(set_member(member, set, true, true), 0); // what trap 20 does for a non-null `after`
        assert!(pending(set) == false);
        let mut msg = [0u32; 6];
        msg[..6].copy_from_slice(&[19, 24, member, 0, 0, 91]);
        let p = msg.as_mut_ptr() as u64;
        assert_eq!(mach_msg([p, 1, 24, 0, 0, 0, 0, 0]), 0);
        assert!(pending(set), "a message to a set member wakes the set's knote");
        let mut out = [0u32; 32];
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, set as u64, 0, 0, 0]), 0);
        assert_eq!(out[5], 91);
        assert!(!pending(set));
        // after == 0 leaves every set again (machservice_ignore when the job starts).
        assert_eq!(set_member(member, 0, true, true), 0);
        assert_eq!(mach_msg([p, 1, 24, 0, 0, 0, 0, 0]), 0);
        assert!(!pending(set));
        assert_eq!(mach_msg([out.as_mut_ptr() as u64, 2, 0, 128, member as u64, 0, 0, 0]), 0);
        assert_eq!(out[5], 91);
    }

    #[test]
    fn the_census_tells_kinds_and_names() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let before = census();
        let n = new_port();
        assert!(before.contains("None live") && census().contains("names (dead ones)"), "{before}");
        destroy_receive(n);
    }
    #[test]
    fn a_right_sent_to_a_dead_port_dies() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let (service, tell, inner) = (new_port(), new_port(), new_port());
        let _g = lock();
        let id = |n| id_of(me(), n);
        let (service, tell, inner) = (id(service), id(tell), id(inner));
        k().ports[service as usize].pd = tell;
        // A message with a receive right waits on the service port, as an XPC client's first one.
        k().ports[inner as usize].recv_task = IN_TRANSIT;
        enqueue_from(service, bytemuck(&[COMPLEX, 40, 0, service, 0, 1, 1, inner, 0, 16 << 16]).to_vec(), -1);
        destroy_receive_id(tell);
        destroy_receive_id(service);
        for p in [service, tell, inner] {
            let p = &k().ports[p as usize];
            assert_eq!((p.recv_task, p.head, p.count), (DEAD, 0, 0));
        }
    }
    #[test]
    fn sweep_frees_only_ports_nothing_holds() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let _g = lock();
        let t = me();
        let dead = |held: bool| { let id = new_id(Kobj::None, 0, DEAD); if held { name_in(t, id); } id };
        let (lost, named, queued) = (dead(false), dead(true), dead(false));
        let live = new_id(Kobj::None, 0, t as i32);
        // A message on the live port carries the last reference to `queued`.
        enqueue_from(live, bytemuck(&[17u32, 24, live, queued, 0, 1]).to_vec(), -1);
        sweep_ports();
        assert_eq!(k().ports[lost as usize].used, 1, "freed at the first sweep");
        for id in [lost, named, queued] { let p = &mut k().ports[id as usize]; if p.idle != 0 { p.idle = 1; } }
        sweep_ports();
        let used = |id: u32| k().ports[id as usize].used;
        assert_eq!((used(lost), used(named), used(queued), used(live)), (0, 1, 1, 1));
    }

    fn as_task<T>(t: usize, f: impl FnOnce() -> T) -> T { let me = ME.swap(t as i32, Relaxed); let r = f(); ME.store(me, Relaxed); r }
    fn send_port(to: u32, port: u32, how: u32) -> u64 {
        let mut m = [COMPLEX | 19, 40, to, 0, 0, 5, 1, port, 0, how << 16];
        mach_msg([m.as_mut_ptr() as u64, 1, 40, 0, 0, 0, 0, 0])
    }
    fn next(on: u32) -> Option<[u32; 32]> {
        let mut m = [0u32; 32];
        (mach_msg([m.as_mut_ptr() as u64, 0x102, 0, 128, on as u64, 0, 0, 0]) == 0).then_some(m)
    }

    #[test]
    fn who_asked_is_told_of_no_senders_and_dead_names() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let (service_task, client) = { let _g = lock(); sweep_ports(); (new_task_locked().unwrap(), new_task_locked().unwrap()) };
        let service = as_task(service_task, new_port);
        let name_for = |t: usize| { let _g = lock(); name_in(t, id_of(service_task, service)) };
        let (to, clients) = (name_for(me()), name_for(client));

        // CoreAnimation's fence: it ends when nobody has a send right any more, a queued message included.
        let (fence, tell) = (new_port(), new_port());
        add_send_refs(fence, 1, true);
        assert_eq!(request_notification(fence, 70, 0, tell, 21), 0);
        assert_eq!((send_port(to, fence, 19), send_port(to, fence, 17)), (0, 0)); // a copy, then the right itself
        assert!(next(tell).is_none());
        let take = || as_task(service_task, || release_send(next(service).unwrap()[7]));
        take();
        assert!(next(tell).is_none(), "the second message still has one");
        take();
        let m = next(tell).unwrap();
        assert_eq!((m[1], m[3], m[5], m[8]), (36, tell, 70, 1));
        assert!(next(tell).is_none());
        // Asked again with no send right left: at once, unless for one made later than the last.
        assert_eq!(request_notification(fence, 70, 2, tell, 21), 0);
        assert!(next(tell).is_none());
        assert_eq!(request_notification(fence, 70, 1, tell, 21), 0);
        assert_eq!(next(tell).unwrap()[5], 70);

        // An XPC connection: the service has the receive right, and is told at the port itself when the
        // client is gone. A reply the client owed ends in MACH_NOTIFY_SEND_ONCE.
        let owed = as_task(client, || {
            let peer = new_port();
            add_send_refs(peer, 1, true);
            assert_eq!(send_port(clients, peer, 16), 0);
            assert_eq!(port_type(peer), Some(0x1_0000));
            new_port()
        });
        let peer = as_task(service_task, || { let p = next(service).unwrap()[7]; assert_eq!(request_notification(p, 70, 1, p, 21), 0); p });
        let owed_here = { let _g = lock(); name_in(me(), id_of(client, owed)) };
        let mut m = [19 | 21 << 8, 24, owed_here, tell, 0, 6];
        assert_eq!(mach_msg([m.as_mut_ptr() as u64, 1, 24, 0, 0, 0, 0, 0]), 0);
        let reply = as_task(client, || next(owed).unwrap()[2]);
        assert_eq!(as_task(client, || port_type(reply)), Some(0x4_0000));
        assert!(as_task(service_task, || next(peer)).is_none() && next(tell).is_none());
        { let _g = lock(); task_gone(client); }
        assert_eq!(as_task(service_task, || next(peer)).unwrap()[5], 70);
        assert_eq!(next(tell).unwrap()[5], 71);

        // A dead service: its client's name of it is dead, with a reference more for the message.
        assert_eq!(request_notification(to, 66, 0, tell, 21), 0);
        assert!(next(tell).is_none());
        { let _g = lock(); task_gone(service_task); }
        let m = next(tell).unwrap();
        assert_eq!((m[5], m[8]), (72, to));
        assert!(next(tell).is_none());
        assert_eq!(request_notification(to, 72, 0, tell, 21), KERN_INVALID_ARGUMENT as u64);
        release_send(to);
        assert_eq!(port_type(to), Some(0x10_0000));
        release_send(to);
        assert_eq!(port_type(to), None);
        // Of a name given back before its port dies: MACH_NOTIFY_PORT_DELETED.
        assert_eq!(request_notification(owed_here, 66, 0, tell, 21), 0);
        assert_eq!(next(tell).unwrap()[5], 72); // that port was the client's
        let live = { let _g = lock(); let id = new_id(Kobj::None, 0, IN_TRANSIT); name_in(me(), id) };
        assert_eq!(request_notification(live, 66, 0, tell, 21), 0);
        release_send(live);
        assert_eq!(next(tell).map(|m| (m[5], m[8])), Some((65, live)));
        assert_eq!({ let _g = lock(); sweep_ports() }, 0, "a right counted wrongly");
    }

    fn anon(size: usize) -> &'static mut [u8] {
        // 16 KiB aligned, as every guest range is.
        let p = unsafe { libc::mmap(std::ptr::null_mut(), size + 0x4000, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) } as u64;
        unsafe { std::slice::from_raw_parts_mut(((p + 0x3fff) & !0x3fff) as *mut u8, size) }
    }
    /// qemu-user has no process_vm_readv; arm64 CI and phones run these tests for real.
    fn no_reads() -> bool { read_self(b"x".as_ptr() as u64, &mut [0]) == 0 }
    fn entry_of(name: u32) -> Entry { let _g = lock(); let Some((Kobj::MemEntry, e)) = kobject(me(), name) else { panic!("no memory entry") }; k().entries[e] }
    fn entry(at: &[u8], perm: u32) -> (u32, Entry) {
        let name = { let _g = lock(); entry_for(at.as_ptr() as u64, at.len() as u64, perm, 0).unwrap().0 };
        (name, entry_of(name))
    }
    /// What two sweeps 2 s apart do.
    fn forget_ports() {
        let _g = lock();
        sweep_ports();
        for p in k().ports.iter_mut() { if p.used != 0 && p.idle != 0 { p.idle = 1; } }
        sweep_ports();
    }
    fn has(e: &Entry) -> bool { let _g = lock(); k().entries.iter().any(|x| x.serial == e.serial) }

    #[test]
    fn a_shared_events_port_is_known_until_nobody_holds_it() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let (a, b, gpu) = { let _g = lock(); (kernel_port_with(Kobj::IoEvent, 71), kernel_port_with(Kobj::IoEvent, 72), kernel_port_with(Kobj::IoConnect, 1)) };
        assert_eq!((event_of_port(a), event_of_port(b), event_of_port(gpu)), (Some(71), Some(72), None));
        // io_connect_add_client says which port is an event's.
        let asked = |port: u32| {
            let _g = lock();
            let r = serve(Kobj::IoConnect, 1, 0, 0, 2820, bytemuck(&[COMPLEX, 0, 0, 0, 0, 2820, 1, port, 0, 0]));
            get32(&r, 32)
        };
        assert_eq!((asked(a), asked(gpu)), (0, crate::iokit::BAD_ARGUMENT as u32));
        release_send(a);
        forget_ports();
        assert_eq!((gone_events(), gone_events()), (vec![71], vec![]));
        release_send(b);
        forget_ports();
        gone_events();
    }

    #[test]
    fn memory_entry_outlives_one_holders_release() {
        // SpringBoard's audio buffers: the server gave its entry back after sending it, androk
        // freed it for everyone, and the client's vm_map found no memory entry.
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let (a, e) = entry(anon(0x4000), VM_COPY | 3);
        let b = { let _g = lock(); name_in_right(me(), id_of(me(), a), true) };
        release_send(a);
        forget_ports();
        give_back();
        assert_eq!(entry_of(b).serial, e.serial, "freed while another name holds it");
        { let _g = lock(); k().tasks[me()].names[(b >> 8) as usize] = 0; } // the client ended
        forget_ports();
        give_back();
        assert!(!has(&e));
    }

    #[test]
    fn the_same_copy_is_kept_once_and_its_pages_go_back_unmapped() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        if no_reads() { return; }
        let m = anon(3 << 20);
        (m[5], m[2 << 20]) = (7, 9);
        let ((a, ea), (b, eb)) = (entry(m, VM_COPY | 3), entry(m, VM_COPY | 3));
        assert_eq!((ea.off, ea.serial), (eb.off, eb.serial), "copied twice");
        m[2 << 20] = 1; // the copies stay as they were, and the next is another
        let (c, ec) = entry(m, VM_COPY | 3);
        let at = |e: &Entry, o: usize| unsafe { *((shm::BASE + e.off) as *const u8).add(o) };
        assert_eq!((at(&ea, 5), at(&ea, 2 << 20), at(&ec, 2 << 20)), (7, 9, 1));
        // One name left, then none but a mapping, then nothing.
        let p = unsafe { libc::mmap(std::ptr::null_mut(), 0x4000, libc::PROT_READ, libc::MAP_PRIVATE, shm::fd(), (ea.off + (1 << 20)) as i64) };
        release_send(a);
        release_send(c);
        forget_ports();
        give_back();
        assert_eq!((has(&ea), has(&ec)), (true, false));
        release_send(b);
        forget_ports();
        give_back();
        assert!(has(&ea), "its pages went while they were mapped");
        unsafe { libc::munmap(p, 0x4000) };
        give_back();
        assert!(!has(&ea));
        assert_eq!(at(&ea, 5), 0);
    }

    #[test]
    fn two_entries_of_a_shared_range_stand_for_the_same_pages() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        if no_reads() { return; }
        let m = anon(0x10000);
        m[1] = 3;
        let (_, a) = entry(m, 3);
        let (_, b) = entry(&m[0x4000..0x8000], 3);
        assert_eq!((b.serial, b.off), (a.serial, a.off + 0x4000), "the second entry cut the first off");
        assert_eq!(entry(m, 3).1.serial, a.serial);
        m[0x4002] = 5;
        assert_eq!(unsafe { *((shm::BASE + b.off + 2) as *const u8) }, 5);
        // Other memory at the address since: not those pages any more.
        unsafe { libc::mmap(m.as_mut_ptr() as _, m.len(), libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) };
        assert_ne!(entry(m, 3).1.serial, a.serial);
    }

    #[test]
    fn a_daemon_says_when_it_has_work() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let t = { let _g = lock(); new_task_locked().unwrap() };
        let was = ME.swap(t as i32, Relaxed);
        // A process that is not there: nothing real can be ended here.
        k().tasks[t].pid = i32::MAX;
        let (pid, idle) = (i32::MAX, || idle().iter().any(|p| p.pid == i32::MAX));
        assert!(!idle()); // untracked: never idle
        assert_eq!(dirty_control(pid, 1, 7), Ok(0));
        assert_eq!((dirty_control(pid, 3, 0), idle()), (Ok(3), true));
        assert_eq!(dirty_control(pid, 2, 1), Ok(0));
        assert_eq!((dirty_control(pid, 3, 0), idle(), terminate(pid)), (Ok(7), false, Ok(15)));
        assert_eq!((dirty_control(pid, 2, 0), terminate(pid)), (Err(16), Ok(15))); // it exits instead
        assert!(suspend(pid, true) && idle());
        assert_eq!((terminate(pid), dirty_control(pid - 1, 3, 0)), (Ok(9), Err(3)));
        ME.store(was, Relaxed);
        let _g = lock();
        k().tasks[t].pid = 0;
        task_gone(t);
    }

    #[test]
    fn send_dealloc_recycles_port_names() {
        // dasd logged "androk: port name space full" and crashed: received send rights took a
        // name each and mach_port_deallocate never gave them back.
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let t = me();
        for i in 0..(MAXN + 64) {
            let id = { let _g = lock(); new_id(Kobj::Fileport, 0x7f00_0000 + i as u64, -1) };
            let name = { let _g = lock(); name_in_right(t, id, false) };
            assert_ne!(name, 0, "ran out of names at right {i}");
            let slot = (name >> 8) as usize;
            assert_eq!({ let _g = lock(); id_of(t, name) }, id);
            release_send(name);
            {
                let _g = lock();
                assert_eq!((k().tasks[t].names[slot], k().tasks[t].urefs[slot]), (0, 0));
                assert_eq!(id_of(t, name), 0);
                k().ports[id as usize].used = 0;
            }
        }
    }

    /// semaphore_create over MIG: the name the reply carries.
    fn semaphore_for_test(out: &mut [u32; 32]) -> u32 {
        let reply = new_port();
        out[..11].copy_from_slice(&[19 | 21 << 8, 44, TASK, reply, 0, 3418, 0, 1, 0, 0, 0]);
        let p = out.as_mut_ptr() as u64;
        assert_eq!(mach_msg([p, 3, 44, 128, reply as u64, 0, 0, 0]), 0);
        out[7]
    }

    #[test]
    fn a_token_leads_to_its_task_and_memory_can_change_hands() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let reply = new_port();
        let mut out = [0u32; 160];
        let mut call = |words: &[u32]| {
            out[..words.len()].copy_from_slice(words);
            assert_eq!(mach_msg([out.as_mut_ptr() as u64, 3, words.len() as u64 * 4, 640, reply as u64, 0, 0, 0]), 0);
            out
        };
        let token = call(&[19 | 21 << 8, 32, TASK, reply, 0, 3457, 0, 1])[7];
        let task = call(&[19 | 21 << 8, 36, token, reply, 0, 3458, 0, 1, 1])[7];
        assert_eq!(pid_of_task(task), Some(unsafe { libc::getpid() }));
        let entry = entry(anon(0x4000), VM_COPY | 3).0;
        let mut give = |tag: i32, flags: u32| call(&[19 | 21 << 8 | 1 << 31, 56, entry, reply, 0, 4902, 1, token, 0, 19 << 16, 0, 1, tag as u32, flags])[8];
        assert_eq!([give(1, 0), give(-1, 1), give(6, 0), give(1, 4)], [0, 0, 4, 4]);
        release_send(entry);
        let role = call(&[19 | 21 << 8, 44, TASK, reply, 0, 3421, 0, 1, 1, 1, 0]);
        assert_eq!(role[8..12], [0, 1, 0, 0]);
        let old = call(&[19 | 21 << 8 | 1 << 31, 60, TASK, reply, 0, 3415, 1, reply, 0, 20 << 16, 0, 1, 2, 1, 6]);
        assert_eq!((old[6], old[7], old[6 + 1 + 3 * 32 + 2]), (32, 0, 0));
        set_dyld(0x1_0000_0002, 0x170);
        assert_eq!(call(&[19 | 21 << 8, 40, TASK, reply, 0, 3405, 0, 1, 17, 5])[8..15], [0, 5, 2, 1, 0x170, 0, 1]);
        // TASK_BASIC_INFO with its size in bytes (40) for the count: 10 words, not 40.
        let basic = call(&[19 | 21 << 8, 40, TASK, reply, 0, 3405, 0, 1, 18, 40]);
        assert_eq!((basic[1], basic[8], basic[9], basic[19]), (80, 0, 10, 1));
    }

    #[test]
    fn a_walk_over_memory_sees_what_is_mapped_meanwhile() {
        const P: usize = 0x4000;
        let map = |at: usize, n: usize, prot: i32, fixed: i32| unsafe { libc::mmap(at as _, n * P, prot, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | fixed, -1, 0) } as usize;
        let changed = || { MEMORY.fetch_add(1, SeqCst); };
        let base = map(0, 41, 0, 0) + P; // a page nobody uses before it: nothing joins on
        for i in (0..40).step_by(2) { map(base + i * P, 1, 3, libc::MAP_FIXED); }
        let mut at = base as u64;
        for i in (0..40).step_by(2) {
            let r = region_at(at).unwrap();
            if i == 30 { // its hole was filled since
                assert_eq!((r.0, r.2), ((base + 29 * P) as u64, 1));
                break;
            }
            assert_eq!(r, ((base + i * P) as u64, (base + (i + 1) * P) as u64, 3));
            at = r.1;
            if i == 28 { map(base + 29 * P, 1, 1, libc::MAP_FIXED); }
        }
        // Protected otherwise in the middle of a walk (TikTok's hooks): seen at once.
        at = base as u64;
        for i in (0..20).step_by(2) {
            let r = region_at(at).unwrap();
            assert_eq!(r.2, if i == 14 { 1 } else { 3 }, "{i}");
            at = r.1;
            if i == 12 { map(base + 14 * P, 1, 1, libc::MAP_FIXED); changed(); }
        }
        unsafe { libc::munmap((base - P) as _, 41 * P) };
    }

    #[test]
    fn the_ends_of_an_event_link_wake_each_other() {
        use std::time::Duration;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let reply = new_port();
        let mut out = [0u32; 32];
        let mut call = |words: &[u32]| {
            out[..words.len()].copy_from_slice(words);
            assert_eq!(mach_msg([out.as_mut_ptr() as u64, 3, words.len() as u64 * 4, 128, reply as u64, 0, 0, 0]), 0);
            out
        };
        let made = call(&[19 | 21 << 8, 36, TASK, reply, 0, 716200, 0, 1, 1]);
        let (a, b) = (made[7], made[10]);
        assert!(made[6] == 2 && a != 0 && b != 0 && a != b, "{made:?}");
        let mut on = |end: u32, id: u32| call(&[19 | 21 << 8, 36, end, reply, 0, id, 0, 1, 0])[8];
        let soon = Some(Duration::from_millis(20));
        assert_eq!(eventlink_wait(a, 0, false, soon).0, 4); // no thread yet
        assert_eq!([on(a, 716202), on(a, 716202), on(b, 716203), on(b, 716202)], [0, 13, 4, 0]);
        assert_eq!(eventlink_wait(a, 0, false, soon), (49, 0));
        assert_eq!((eventlink_signal(b), eventlink_signal(b)), (0, 0));
        assert_eq!([eventlink_wait(a, 0, false, None), eventlink_wait(a, 1, false, None)], [(0, 2); 2]);
        assert_eq!(eventlink_wait(a, 2, false, Some(Duration::ZERO)), (49, 2));
        // Two threads that take turns, then the end of the link while one waits.
        std::thread::scope(|s| {
            s.spawn(|| { for n in 0..500 { assert_eq!(eventlink_wait(b, n, false, None), (0, n + 1)); assert_eq!(eventlink_signal(b), 0); } });
            for n in 0..500 { assert_eq!(eventlink_wait(a, 2 + n, true, None), (0, 3 + n)); }
        });
        std::thread::scope(|s| {
            let waits = s.spawn(|| eventlink_wait(a, 502, false, None).0);
            std::thread::sleep(Duration::from_millis(20));
            assert_eq!(call(&[17 | 21 << 8, 36, b, reply, 0, 716201, 0, 1, 0])[8], 0);
            assert_eq!(waits.join().unwrap(), 37);
        });
        assert_eq!((eventlink_signal(a), eventlink_signal(b)), (37, 15)); // the call took the right to b
    }

    #[test]
    fn vm_region_tells_a_mapping_and_what_follows_a_gap() {
        // Low addresses, as the guest's: three pages with a hole in the middle.
        let at = 0x7_0000_0000u64;
        let p = unsafe { libc::mmap(at as _, 0xC000, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) };
        assert_eq!(p as u64, at);
        unsafe { libc::mprotect((at + 0x4000) as _, 0x4000, libc::PROT_NONE); libc::mprotect((at + 0x8000) as _, 0x4000, libc::PROT_READ) };
        let ask = |a: u64| {
            let mut m = vec![0u8; 32];
            m.extend(a.to_le_bytes());
            m.extend(u32s(&[9, 9]));
            let b = vm_region(&m).body; // descriptors, NDR, address, size, count, info
            assert_eq!((get32(&b, 0), get32(&b, 4), get32(&b, 40), b.len()), (1, 0, 9, 44 + 36));
            (get64(&b, 24), get64(&b, 32), get32(&b, 44))
        };
        assert_eq!(ask(at + 0x100), (at, 0x4000, 3));
        assert_eq!(ask(at + 0x4000), (at + 0x8000, 0x4000, 1));
        let deep = |a: u64, n: u32| {
            let mut m = vec![0u8; 32];
            m.extend(a.to_le_bytes());
            m.extend(u32s(&[99999, n]));
            let b = vm_region_recurse(&m).body; // NDR, return code, address, size, depth, count, info
            (get32(&b, 8), get64(&b, 12), get64(&b, 20), get32(&b, 28), get32(&b, 32), get32(&b, 36), b.len())
        };
        assert_eq!(deep(at + 0x4000, 12), (0, at + 0x8000, 0x4000, 0, 12, 1, 36 + 48));
        assert_eq!(deep(at, 19), (0, at, 0x4000, 0, 19, 3, 36 + 76));
        assert_eq!(deep(at, 4).0, KERN_INVALID_ARGUMENT as u32);
        unsafe { libc::munmap(at as _, 0xC000) };
    }

    #[test]
    fn rights_are_ref_counted_and_receive_destroy_frees_name() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        init(None);
        let port = recv_port(); // the task's receive right: one name, one ref
        let (slot, id) = { let _g = lock(); ((port >> 8) as usize, id_of(me(), port)) };
        assert_eq!({ let _g = lock(); name_in_right(me(), id, false) }, port);
        assert_eq!({ let _g = lock(); k().tasks[me()].urefs[slot] }, 2);
        release_send(port); // a send right goes; the receive right keeps the name
        {
            let _g = lock();
            assert_eq!(id_of(me(), port), id);
            assert_eq!(k().tasks[me()].urefs[slot], 1);
        }
        release_send(port);
        assert_eq!({ let _g = lock(); id_of(me(), port) }, id);
        add_send_refs(port, 1, true); // insert_right(MAKE_SEND)
        destroy_receive(port); // the receive right goes: the send right left is a dead name until deallocated
        assert_eq!({ let _g = lock(); id_of(me(), port) }, id);
        assert_eq!(port_type(port), Some(0x10_0000));
        release_send(port);
        {
            let _g = lock();
            assert_eq!((k().tasks[me()].names[slot], k().tasks[me()].urefs[slot]), (0, 0));
        }
        // With no send right the name goes with the receive right.
        let port = recv_port();
        destroy_receive(port);
        assert_eq!({ let _g = lock(); id_of(me(), port) }, 0);
        // A semaphore's name and port come back once it is destroyed.
        let mut out = [0u32; 32];
        let sem = semaphore_for_test(&mut out);
        assert_eq!({ let _g = lock(); k().tasks[me()].urefs[(sem >> 8) as usize] }, 1);
        // A plain send right lives while it has refs (mod_refs SEND) and frees when the last goes.
        let other = { let _g = lock(); new_id(Kobj::Fileport, 0xdead_beef_cafe_0001, -1) };
        let a = { let _g = lock(); name_in_right(me(), other, false) };
        let b = { let _g = lock(); name_in_right(me(), other, false) };
        assert_eq!(a, b);
        assert_eq!({ let _g = lock(); k().tasks[me()].urefs[(a >> 8) as usize] }, 2);
        release_send(a);
        assert_eq!({ let _g = lock(); id_of(me(), a) }, other);
        release_send(a);
        assert_eq!({ let _g = lock(); id_of(me(), a) }, 0);
        { let _g = lock(); k().ports[other as usize].used = 0; }
    }
}

/// struct kpersona_info (v2): id, type, gid, gmuid, name, uid.
fn persona_fill(info: &mut [u8; 348], id: u32, ty: i32, uid: u32, name: &str) {
    *info = [0; 348];
    info[0..4].copy_from_slice(&2u32.to_le_bytes());
    info[4..8].copy_from_slice(&id.to_le_bytes());
    info[8..12].copy_from_slice(&ty.to_le_bytes());
    info[12..16].copy_from_slice(&uid.to_le_bytes());
    info[84..88].copy_from_slice(&uid.to_le_bytes());
    info[88..88 + name.len()].copy_from_slice(name.as_bytes());
    info[344..348].copy_from_slice(&uid.to_le_bytes());
}

/// persona(op, flags, info, id, idlen, path), after iDroid's bsd_misc.cpp: a table every process
/// shares. launchd looks up a system proxy first; the user manager registers the others at boot
/// (18.7.2: 100 the system, 200 its proxy, 1000 the user, under names it keeps on disk). Err is an errno.
pub fn persona(a: &[u64]) -> Result<u64, i32> {
    let _g = lock();
    let k = k();
    if k.npersona == 0 {
        persona_fill(&mut k.personas[0], 1001, 6, 0, "systemproxy"); // PERSONA_SYSTEM_PROXY
        (k.npersona, k.persona_next) = (1, 2);
    }
    let n = k.npersona as usize;
    let id_of = |p: &[u8; 348]| u32::from_le_bytes(p[4..8].try_into().unwrap());
    let name_of = |p: &[u8; 348]| String::from_utf8_lossy(p[88..344].split(|b| *b == 0).next().unwrap()).into_owned();
    let rd32 = |at: u64| unsafe { *(at as *const u32) };
    match a[0] {
        1 | 2 => { // ALLOC, PALLOC
            if a[2] == 0 || n >= 64 { return Err(22); }
            let mut info = [0u8; 348];
            info.copy_from_slice(unsafe { std::slice::from_raw_parts(a[2] as *const u8, 348) });
            let mut id = id_of(&info);
            if id == 0 || id == u32::MAX { id = 1000 + k.persona_next; k.persona_next += 1; }
            info[4..8].copy_from_slice(&id.to_le_bytes());
            log(&format!("androk: persona {id} type {} {:?}", info[8], name_of(&info)));
            if k.personas[..n].iter().any(|p| id_of(p) == id || info[88] != 0 && name_of(p) == name_of(&info)) { return Err(17); }
            k.personas[n] = info;
            k.npersona += 1;
            if a[3] != 0 { unsafe { *(a[3] as *mut u32) = id } }
            Ok(0)
        }
        3 => { // DEALLOC
            let id = if a[3] != 0 { rd32(a[3]) } else { 0 };
            let i = k.personas[..n].iter().position(|p| id_of(p) == id).ok_or(3)?;
            k.personas.copy_within(i + 1..n, i);
            k.npersona -= 1;
            Ok(0)
        }
        op @ (4 | 6 | 10) => { // GET (own id), PIDINFO (pid*), PIDINFO by audit token
            let about = match op {
                4 => k.tasks[me()].pid,
                6 => if a[3] != 0 { rd32(a[3]) as i32 } else { k.tasks[me()].pid },
                _ => if a[3] != 0 { rd32(a[3] + 20) as i32 } else { k.tasks[me()].pid },
            };
            let current = k.tasks.iter().find(|t| t.used != 0 && t.pid == about).map(|t| t.persona).unwrap_or(NO_PERSONA);
            let Some(p) = k.personas[..n].iter().find(|p| id_of(p) == current) else { return Err(3); };
            if op == 4 { if a[3] != 0 { unsafe { *(a[3] as *mut u32) = current } } }
            else if a[2] != 0 { unsafe { std::ptr::copy_nonoverlapping(p.as_ptr(), a[2] as *mut u8, 348) } }
            Ok(0)
        }
        5 => { // INFO by id; 0 is the caller's own (after iDroid's bsd_misc.cpp), which YouTube asks for all the time
            let id = if a[3] != 0 { rd32(a[3]) } else { 0 };
            let id = if id == 0 { k.tasks[me()].persona } else { id };
            let p = k.personas[..n].iter().find(|p| id_of(p) == id).ok_or(3)?;
            if a[2] != 0 { unsafe { std::ptr::copy_nonoverlapping(p.as_ptr(), a[2] as *mut u8, 348) } }
            Ok(0)
        }
        7 | 9 => { // FIND (name and id, where given), FIND_BY_TYPE: ids into id[], the count into *idlen
            if a[2] == 0 { return Err(22); }
            let mut want = [0u8; 348];
            want.copy_from_slice(unsafe { std::slice::from_raw_parts(a[2] as *const u8, 348) });
            let (id, name) = (id_of(&want), name_of(&want));
            let fits = |p: &[u8; 348]| if a[0] == 9 { p[8..12] == want[8..12] } else { (id == NO_PERSONA || id_of(p) == id) && (name.is_empty() || name_of(p) == name) };
            let cap = if a[4] != 0 { unsafe { *(a[4] as *const u64) } } else { 0 };
            let mut found = 0u64;
            for p in k.personas[..n].iter().filter(|p| fits(p)) {
                if a[3] != 0 && found < cap { unsafe { *((a[3] + 4 * found) as *mut u32) = id_of(p) } }
                found += 1;
            }
            if a[4] != 0 { unsafe { *(a[4] as *mut u64) = found } }
            if found == 0 { return Err(3); }
            Ok(0)
        }
        op => { log(&format!("androk: persona op {op} missing")); Err(45) }
    }
}

/// Event links (mach_eventlink), by which Core Audio's converters work in a process of their own; after iDroid's
/// ipc.cpp (GPL-3.0). A link has two ends, each a port: a signal at one counts on the other (`count`) and wakes
/// the thread that waits there. The port's `kdata` is the other end, 0 once the link ended.
fn wake_link(end: u32) {
    let word = &k().ports[end as usize].seq;
    word.fetch_add(1, Release);
    shm::wake_all(word);
}
fn end_link(end: u32) {
    let other = std::mem::take(&mut k().ports[end as usize].kdata) as u32;
    if other == 0 { return; }
    k().ports[other as usize].kdata = 0;
    wake_link(end);
    wake_link(other);
}
/// The end a name stands for, and the other one. Err: KERN_INVALID_NAME, KERN_TERMINATED.
fn link_ends(name: u32) -> Result<(u32, u32), u64> {
    let id = id_of(me(), name);
    let p = &k().ports[id as usize];
    if id == 0 || p.kobj != Kobj::Eventlink { return Err(15); }
    if p.kdata == 0 { Err(37) } else { Ok((id, p.kdata as u32)) }
}
fn signal_link(end: u32) {
    let p = &mut k().ports[end as usize];
    p.count = p.count.wrapping_add(1);
    wake_link(end);
}

/// mach_eventlink_signal.
pub fn eventlink_signal(name: u32) -> u64 {
    let _g = lock();
    match link_ends(name) { Ok((_, other)) => { signal_link(other); 0 } Err(e) => e }
}

/// mach_eventlink_wait_until, and _signal_wait_until with `signal`: until this end counted more than `known`.
/// A kern_return_t and the count.
pub fn eventlink_wait(name: u32, known: u64, signal: bool, timeout: Option<std::time::Duration>) -> (u64, u64) {
    let until = timeout.map(|t| std::time::Instant::now() + t);
    let mut began = None;
    loop {
        let (word, seen) = {
            let _g = lock();
            let (end, other) = match link_ends(name) { Ok(l) => l, Err(e) => return (if began.is_some() { 37 } else { e }, known) };
            let p = &k().ports[end as usize];
            match began {
                None if p.limit & 1 == 0 => return (KERN_INVALID_ARGUMENT as u64, known), // no thread is associated
                None => { began = Some(p.limit); if signal { signal_link(other); } }
                Some(limit) if limit != p.limit => return (37, known), // disassociated meanwhile
                _ => {}
            }
            if p.count as u64 > known { return (0, p.count as u64); }
            (&p.seq, p.seq.load(Acquire))
        };
        let left = until.map(|u| u.saturating_duration_since(std::time::Instant::now()));
        if left.is_some_and(|l| l.is_zero()) { return (49, known); } // KERN_OPERATION_TIMED_OUT
        shm::wait(word, seen, left);
        if unsafe { shm::SIGNALLED }() { return (14, known); } // KERN_ABORTED
    }
}

/// A semaphore's count and its number of waiters (the port's seq and count words, in shared memory).
fn sem(name: u32) -> Option<(&'static AtomicU32, &'static AtomicU32)> {
    let id = { let _g = lock(); id_of(me(), name) };
    let p = &mut k().ports[id as usize];
    (id != 0 && p.kobj == Kobj::Semaphore).then(|| (unsafe { &*(&p.seq as *const AtomicU32) }, unsafe { AtomicU32::from_ptr(&mut p.count) }))
}

/// semaphore_signal (all: semaphore_signal_all, which wakes only those waiting).
pub fn sem_signal(name: u32, all: bool) -> u64 {
    let Some((c, w)) = sem(name) else { return 4 };
    let n = if all { w.load(Acquire) } else { 1 };
    if n > 0 { c.fetch_add(n, Release); shm::wake_all(c); }
    0
}

/// semaphore_wait / timedwait: KERN_OPERATION_TIMED_OUT (49) when the time runs out.
pub fn sem_wait(name: u32, timeout: Option<std::time::Duration>) -> u64 {
    let Some((c, w)) = sem(name) else { return 4 };
    let end = timeout.map(|t| std::time::Instant::now() + t);
    loop {
        let v = c.load(Acquire);
        if v > 0 { if c.compare_exchange(v, v - 1, AcqRel, Relaxed).is_ok() { return 0 } continue }
        let left = match end { Some(e) => { let n = std::time::Instant::now(); if n >= e { return 49 } Some(e - n) } None => None };
        w.fetch_add(1, AcqRel);
        shm::wait(c, 0, left);
        w.fetch_sub(1, AcqRel);
        if unsafe { shm::SIGNALLED }() { return 14; } // KERN_ABORTED
    }
}
