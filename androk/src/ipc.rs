//! Mach IPC for one task: port names, the message queues of receive rights, and the kernel's MIG
//! answers for the task, host and thread ports. Follows iDroid's kernel (ipc.cpp, mig.cpp, mach.cpp;
//! GPL-3.0): the reply to a kernel port is built at once and received like any other message.
//! shortcut: one task; a receive waits on a condition variable. Upgrade
//! with threads (stage 3) and with processes (launchd).

use std::collections::{HashMap, VecDeque};

/// Where messages go (androk's log) and how out-of-line memory is mapped (androk's guest memory):
/// set by `run`, so the IPC itself has no guest and is tested on any machine.
pub static mut LOG: fn(&str) = |s| eprintln!("{s}");
pub static mut MAP: fn(u64) -> Option<u64> = |size| {
    let p = unsafe { libc::mmap(std::ptr::null_mut(), size as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) };
    (p != libc::MAP_FAILED).then_some(p as u64)
};
fn log(s: &str) { unsafe { LOG(s) } }

pub const TASK: u32 = 0x103;
pub const HOST: u32 = 0x203;
pub const HOST_PRIV: u32 = 0x303;
pub const THREAD: u32 = 0x403;
pub const CLOCK: u32 = 0x503;

const SEND_INVALID_DEST: u64 = 0x1000_0003;
const SEND_INVALID_HEADER: u64 = 0x1000_0010;
const RCV_INVALID_NAME: u64 = 0x1000_4002;
const RCV_TIMED_OUT: u64 = 0x1000_4003;
const RCV_TOO_LARGE: u64 = 0x1000_4004;
const COMPLEX: u32 = 0x8000_0000;
const MIG_BAD_ID: i32 = -303;
const KERN_INVALID_ARGUMENT: i32 = 4;
const PORT_SEND: u32 = 17;
const PORT_SEND_ONCE: u32 = 18;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kobj { Task, Host, HostPriv, Thread, Clock, Semaphore }

enum Port { Kernel(Kobj), Recv(VecDeque<Vec<u8>>) }

struct Table { ports: HashMap<u32, Port>, next: u32, special: HashMap<i32, u32>, host_special: HashMap<i32, u32> }

static mut T: Option<Table> = None;

#[allow(static_mut_refs)]
fn t() -> &'static mut Table {
    unsafe {
        T.get_or_insert_with(|| {
            let mut ports = HashMap::new();
            for (n, k) in [(TASK, Kobj::Task), (HOST, Kobj::Host), (HOST_PRIV, Kobj::HostPriv), (THREAD, Kobj::Thread), (CLOCK, Kobj::Clock)] {
                ports.insert(n, Port::Kernel(k));
            }
            Table { ports, next: 0x1003, special: HashMap::new(), host_special: HashMap::new() }
        })
    }
}

/// A new receive right (with a send right under the same name), as XNU names them: index << 8 | 3.
/// A new kernel-object port (a semaphore), with a send right in the task's space.
fn kernel_port(k: Kobj) -> u32 {
    let t = t();
    t.next += 0x100;
    t.ports.insert(t.next, Port::Kernel(k));
    t.next
}

/// Guest threads share the table: every entry point takes this lock first.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
type Guard = std::sync::MutexGuard<'static, ()>;
fn lock() -> Guard { LOCK.lock().unwrap_or_else(|e| e.into_inner()) }
/// Woken whenever a message is queued: receivers waiting on the table.
static QUEUED: std::sync::Condvar = std::sync::Condvar::new();
/// Called (outside the lock) when a message is queued, so kevent can deliver it.
pub static mut ON_QUEUE: fn() = || {};

/// A new thread's port.
pub fn thread_port() -> u32 { let _g = lock(); kernel_port(Kobj::Thread) }

/// _kernelrpc_mach_port_type: receive and send rights for a port of ours, send for a kernel one.
pub fn port_type(name: u32) -> Option<u32> {
    let _g = lock();
    t().ports.get(&name).map(|p| if matches!(p, Port::Recv(_)) { 0x3_0000 } else { 0x1_0000 })
}

pub fn new_port() -> u32 { let _g = lock(); recv_port() }

fn recv_port() -> u32 {
    let t = t();
    t.next += 0x100;
    t.ports.insert(t.next, Port::Recv(VecDeque::new()));
    t.next
}

/// mach_msg_trap / mach_msg_overwrite_trap: (msg, option, send_size, rcv_size, rcv_name, timeout).
pub fn mach_msg(a: [u64; 8]) -> u64 {
    let h = unsafe { *(a[0] as *const [u32; 6]) };
    let m = Msg { options: a[1], buf: a[0], send_size: a[2] as u32, rcv_size: a[3] as u32, rcv_name: a[4] as u32, header: h, timeout_ms: a[5] };
    run(&m)
}

/// mach_msg2_trap: the header in registers, the rest in the buffer (iDroid mach.cpp, mach_msg2).
pub fn mach_msg2(a: [u64; 8]) -> u64 {
    let options = a[1];
    if options & (1 << 32) != 0 {
        // MACH64_MSG_VECTOR: a[0] points at {data, rcv_addr, send_size | rcv_size << 32}.
        let v = unsafe { *(a[0] as *const [u64; 3]) };
        let header = [a[2] as u32, (v[2] as u32), a[3] as u32, (a[3] >> 32) as u32, a[4] as u32, (a[4] >> 32) as u32];
        if v[1] != 0 {
            let send = Msg { options: options & !2, buf: v[0], send_size: v[2] as u32, rcv_size: 0, rcv_name: 0, header, timeout_ms: 0 };
            if options & 1 != 0 { let r = run(&send); if r != 0 { return r; } }
            if options & 2 == 0 { return 0; }
            let rcv = Msg { options: options & !1, buf: v[1], send_size: 0, rcv_size: (v[2] >> 32) as u32, rcv_name: (a[5] >> 32) as u32, header, timeout_ms: 0 };
            return run(&rcv);
        }
        let m = Msg { options, buf: v[0], send_size: v[2] as u32, rcv_size: (v[2] >> 32) as u32, rcv_name: (a[5] >> 32) as u32, header, timeout_ms: 0 };
        return run(&m);
    }
    let header = [a[2] as u32, (a[2] >> 32) as u32, a[3] as u32, (a[3] >> 32) as u32, a[4] as u32, (a[4] >> 32) as u32];
    let m = Msg { options, buf: a[0], send_size: (a[2] >> 32) as u32, rcv_size: a[6] as u32, rcv_name: (a[5] >> 32) as u32, header, timeout_ms: 0 };
    run(&m)
}

/// timeout_ms counts only with MACH_RCV_TIMEOUT (0x100).
/// shortcut: mach_msg2's timeout (its ninth argument, on the stack) is read as 0.
struct Msg { options: u64, buf: u64, send_size: u32, rcv_size: u32, rcv_name: u32, header: [u32; 6], timeout_ms: u64 }

fn run(m: &Msg) -> u64 {
    let mut g = lock();
    if m.options & 1 != 0 {
        let r = send(m);
        if r != 0 { return r; }
    }
    if m.options & 2 == 0 { return 0; }
    // A receive waits until a message comes, or for the timeout with MACH_RCV_TIMEOUT.
    let end = (m.options & 0x100 != 0).then(|| std::time::Instant::now() + std::time::Duration::from_millis(m.timeout_ms));
    loop {
        if !matches!(t().ports.get(&m.rcv_name), Some(Port::Recv(q)) if q.is_empty()) { return receive(m); }
        match end {
            Some(e) => {
                let now = std::time::Instant::now();
                if now >= e { return RCV_TIMED_OUT; }
                g = QUEUED.wait_timeout(g, e - now).unwrap_or_else(|e| e.into_inner()).0;
            }
            None => g = QUEUED.wait(g).unwrap_or_else(|e| e.into_inner()),
        }
    }
}

/// The message as it is received: header, then the body from the buffer (descriptors and data).
fn send(m: &Msg) -> u64 {
    let [bits, _, remote, local, _, id] = m.header;
    let size = m.send_size.max(24);
    if size % 4 != 0 { return SEND_INVALID_HEADER; }
    let mut msg = unsafe { std::slice::from_raw_parts(m.buf as *const u8, size as usize) }.to_vec();
    match t().ports.get(&remote) {
        Some(Port::Kernel(k)) => {
            let k = *k;
            let reply = serve(k, bits, local, id, &msg);
            queue(local, reply);
            0
        }
        Some(Port::Recv(_)) => {
            // Received header: remote = the sender's reply port, local = this port.
            let (rd, ld) = (bits & 0x1f, (bits >> 8) & 0x1f);
            let as_rcv = |d: u32| match d { 18 | 21 => PORT_SEND_ONCE, 0 => 0, _ => PORT_SEND };
            let h = [(bits & !0x1f1f) | as_rcv(rd) | (as_rcv(ld) << 8), size, local, remote, 0, id];
            msg[..24].copy_from_slice(bytemuck(&h));
            if bits & COMPLEX != 0 { copy_ool(&mut msg); }
            queue(remote, msg);
            0
        }
        None => {
            log(&format!("androk: mach_msg id {id} ({}) to port {remote:#x}: no such port", crate::names::mig(id)));
            SEND_INVALID_DEST
        }
    }
}

fn queue(name: u32, msg: Vec<u8>) {
    match t().ports.get_mut(&name) {
        Some(Port::Recv(q)) => {
            q.push_back(msg);
            QUEUED.notify_all();
            // Under the table lock: kevent only notes that something came.
            unsafe { ON_QUEUE() };
        }
        _ => log(&format!("androk: reply to {name:#x} dropped (not a receive right)")),
    }
}

fn receive(m: &Msg) -> u64 {
    let name = m.rcv_name;
    let Some(Port::Recv(q)) = t().ports.get_mut(&name) else {
        log(&format!("androk: receive on {name:#x}: not a receive right"));
        return RCV_INVALID_NAME;
    };
    let Some(msg) = q.front() else {
        log(&format!("androk: receive on {name:#x}: nothing queued (would block)"));
        return RCV_TIMED_OUT;
    };
    let tsize = [8u32, 12, 20, 52, 60, 68, 68, 68][((m.options >> 24) & 7) as usize];
    if msg.len() as u32 + tsize > m.rcv_size {
        if m.options & 4 != 0 { q.pop_front(); } // without MACH_RCV_LARGE the message is lost
        return RCV_TOO_LARGE;
    }
    let msg = q.pop_front().unwrap();
    let out = unsafe { std::slice::from_raw_parts_mut(m.buf as *mut u8, (msg.len() as u32 + tsize) as usize) };
    out[..msg.len()].copy_from_slice(&msg);
    // Trailer: type 0, size, seqno, sender token, audit token (pid 1, uid 0), context.
    let mut tr = [0u32; 17];
    tr[1] = tsize;
    tr[10] = 1; // audit token pid
    tr[11] = 100000;
    out[msg.len()..].copy_from_slice(&bytemuck(&tr)[..tsize as usize]);
    0
}

/// Whether a message waits on this receive right (for kevent).
pub fn pending(name: u32) -> bool {
    let _g = lock();
    matches!(t().ports.get(&name), Some(Port::Recv(q)) if !q.is_empty())
}

/// Receives the first message into buf (kevent's MACH_RCV_MSG): the result code and the size used.
pub fn receive_into(name: u32, buf: u64, size: u32, options: u64) -> (u64, u32) {
    let _g = lock();
    let m = Msg { options, buf, send_size: 0, rcv_size: size, rcv_name: name, header: [0; 6], timeout_ms: 0 };
    let r = receive(&m);
    let used = if r == 0 { (unsafe { *((buf + 4) as *const u32) }) + [8u32, 12, 20, 52, 60, 68, 68, 68][((options >> 24) & 7) as usize] } else { 0 };
    (r, used)
}

/// Out-of-line memory in a message: the receiver gets a copy at a new address.
fn copy_ool(msg: &mut [u8]) {
    let n = u32::from_le_bytes(msg[24..28].try_into().unwrap());
    let mut p = 28usize;
    for _ in 0..n {
        if p + 12 > msg.len() { return; }
        let kind = msg[p + 11];
        if kind == 0 { p += 12; continue; }
        if kind == 1 || kind == 3 {
            let addr = u64::from_le_bytes(msg[p..p + 8].try_into().unwrap());
            let size = u32::from_le_bytes(msg[p + 12..p + 16].try_into().unwrap()) as u64;
            if size > 0 {
                if let Some(at) = unsafe { MAP(size) } {
                    unsafe { std::ptr::copy_nonoverlapping(addr as *const u8, at as *mut u8, size as usize) };
                    msg[p..p + 8].copy_from_slice(&at.to_le_bytes());
                }
            }
        }
        p += 16;
    }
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
fn serve(k: Kobj, _bits: u32, reply_port: u32, id: u32, msg: &[u8]) -> Vec<u8> {
    let ncpu = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_CONF) } as u32;
    let mem = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) as u64 * libc::sysconf(libc::_SC_PAGESIZE) as u64 };
    let counted = |words: Vec<u32>, cap: u32| { let n = (words.len() as u32).min(cap); let mut v = vec![n]; v.extend_from_slice(&words[..n as usize]); u32s(&v) };
    let r = match (k, id) {
        // host_info(flavor, count): HOST_BASIC_INFO, SCHED, PRIORITY, CAN_HAS_DEBUGGER, PREFERRED_USER_ARCH.
        (Kobj::Host | Kobj::HostPriv, 200) => {
            let (flavor, cap) = (arg(msg, 0), arg(msg, 1));
            let mm = mem.min(0x8000_0000) as u32;
            let w = match flavor {
                1 => vec![ncpu, ncpu, mm, 0x0100_000c, 2, 0, ncpu, ncpu, ncpu, ncpu, mem as u32, (mem >> 32) as u32],
                3 => vec![1, 1],
                5 => vec![31, 47, 31, 0, 4, 63, 80, 127],
                11 => vec![0],
                12 => vec![0x0100_000c, 2],
                _ => { log(&format!("androk: host_info flavor {flavor}: zeroes")); vec![0; cap.min(64) as usize] }
            };
            Reply::simple(0, &counted(w, cap))
        }
        (Kobj::Host | Kobj::HostPriv, 202) => Reply::simple(0, &16384u64.to_le_bytes()), // host_page_size
        (Kobj::Host | Kobj::HostPriv, 206) => Reply::port(CLOCK, PORT_SEND),          // host_get_clock_service
        (Kobj::Host | Kobj::HostPriv, 216 | 219) => { let cap = arg(msg, 1); Reply::simple(0, &counted(vec![0; cap.min(64) as usize], cap)) }
        (Kobj::Host | Kobj::HostPriv, 412) => {
            // host_get_special_port(node, which): 1 host, 2 host_priv, others as set (launchd sets them).
            let which = arg(msg, 1) as i32;
            let name = match which { 1 => HOST, 2 => HOST_PRIV, w => *t().host_special.get(&w).unwrap_or(&0) };
            Reply::port(name, PORT_SEND)
        }
        // task_info(flavor, count): zeroes of the asked size, with what dyld and libc read.
        (Kobj::Task, 3405) => {
            let (flavor, cap) = (arg(msg, 0), arg(msg, 1));
            if flavor != 17 && flavor != 20 { log(&format!("androk: task_info flavor {flavor}: zeroes")); }
            Reply::simple(0, &counted(vec![0; cap.min(128) as usize], cap))
        }
        (Kobj::Host | Kobj::HostPriv, 225) => Reply::simple(0, &[]), // host_set_atm_diagnostic_flag
        (Kobj::Task, 3403) => Reply::simple(0, &[]), // mach_ports_register (shortcut: not kept for lookup)
        // No exception handlers: 32 null port descriptors, NDR, masksCnt 0 (after iDroid).
        (Kobj::Host | Kobj::HostPriv, 415) | (Kobj::Task, 3414) | (Kobj::Thread, 3614) => {
            let mut r = Reply::ports(&[0; 32], PORT_SEND);
            r.body.extend(u32s(&[0, 1, 0]));
            r
        }
        (Kobj::Host | Kobj::HostPriv, 414) | (Kobj::Task, 3413) | (Kobj::Thread, 3613) => Reply::simple(0, &[]), // set_exception_ports: kept nowhere
        (Kobj::Task, 3404) => Reply::ports(&[0, 0, 0], PORT_SEND), // mach_ports_lookup3: none registered
        (Kobj::Task, 3409) => Reply::port(*t().special.get(&(arg(msg, 0) as i32)).unwrap_or(&0), PORT_SEND), // task_get_special_port
        (Kobj::Task, 3410) => {
            // task_set_special_port(which, port): the port arrives as a descriptor.
            let name = u32::from_le_bytes(msg.get(28..32).unwrap_or(&[0; 4]).try_into().unwrap());
            let which = u32::from_le_bytes(msg.get(48..52).unwrap_or(&[0; 4]).try_into().unwrap()) as i32;
            t().special.insert(which, name);
            Reply::simple(0, &[])
        }
        (Kobj::Host | Kobj::HostPriv, 413) => {
            // host_set_special_port(which, port): kept for host_get_special_port.
            let name = u32::from_le_bytes(msg.get(28..32).unwrap_or(&[0; 4]).try_into().unwrap());
            let which = u32::from_le_bytes(msg.get(48..52).unwrap_or(&[0; 4]).try_into().unwrap()) as i32;
            t().host_special.insert(which, name);
            Reply::simple(0, &[])
        }
        (Kobj::Clock, 1000) => { // clock_get_time: {sec, nsec} of the realtime clock
            let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            Reply::simple(0, &u32s(&[d.as_secs() as u32, d.subsec_nanos()]))
        }
        (Kobj::Task, 3204) => Reply::simple(0, &recv_port().to_le_bytes()), // mach_port_allocate
        (Kobj::Task, 3206 | 3208 | 3214 | 3218) => Reply::simple(0, &[]), // deallocate, mod_refs, insert_right, set_attributes
        (Kobj::Task, 3213) => Reply::port(0, PORT_SEND_ONCE), // mach_port_request_notification: no previous
        (Kobj::Task, 3217) => { let cap = arg(msg, 2); Reply::simple(0, &counted(vec![0; cap.min(32) as usize], cap)) }
        // semaphore_create(policy, value): the semaphore traps need no state with one thread.
        (Kobj::Task, 3418) => Reply::port(kernel_port(Kobj::Semaphore), PORT_SEND),
        (Kobj::Task, 3419) => Reply::simple(0, &[]), // semaphore_destroy
        (Kobj::Task, 8000 | 8001) => Reply::simple(0, &[]), // task_restartable_ranges_register, _synchronize
        (Kobj::Thread, 3612) => { let cap = arg(msg, 1); Reply::simple(0, &counted(vec![0; cap.min(32) as usize], cap)) } // thread_info
        _ => {
            log(&format!("androk: MIG {id} ({}) on {k:?} port missing", crate::names::mig(id)));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_info_round_trip() {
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
    }
}
