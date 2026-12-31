//! The network iOS sees: lo0 and en0, which stands for whatever network Android uses now (Wi-Fi,
//! mobile data, a cable). The sockets themselves are the host's. Here is what iOS asks around them: the
//! interfaces and their addresses, NECP (how Network.framework learns that there is a way out, and when
//! it changed), socket options, control messages, and names through Android's resolver.
//! After iDroid's kernel/bsd_net.cpp, bsd_if.cpp and network_route.h (GPL-3.0).

use crate::darwin::{errno, EBADF, EINVAL, ENOENT, ENOTSUP, ENOTTY};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU16, AtomicU32, AtomicUsize, Ordering::*};
use std::sync::{Mutex, MutexGuard, OnceLock};

/// en0's index; lo0's is 1.
pub const EN0: u32 = 4;
const ERANGE: i32 = 34;
const ENOPROTOOPT: i32 = 42;
const EADDRNOTAVAIL: i32 = 49;
const ENXIO: i32 = 6;

fn host_errno() -> i32 { errno(std::io::Error::last_os_error().raw_os_error().unwrap_or(5)) }
fn done(r: i32) -> Result<u64, i32> { if r < 0 { Err(host_errno()) } else { Ok(r as u64) } }
/// The guest's memory at `at`.
pub fn guest<'a>(at: u64, n: usize) -> &'a mut [u8] { if at == 0 || n == 0 { &mut [] } else { unsafe { std::slice::from_raw_parts_mut(at as *mut u8, n) } } }

// ---- The network Android uses ----

pub const WIFI: u32 = 3;
const MTU: u32 = 1500;

/// What Android says of its network. `kind` as XNU's IFRTYPE_FUNCTIONAL_* (2 cable, 3 Wi-Fi, 5 mobile
/// data), 0 for none; `metered`: 1 if it costs, 2 if it is a Wi-Fi without a password; the rest of the
/// Wi-Fi: dBm, MHz, Mbit/s and its name.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Link { pub kind: u32, pub metered: u32, pub addr: [u8; 4], pub prefix: u32, pub router: [u8; 4], pub rssi: i32, pub mhz: u32, pub mbps: u32, pub name_len: u32, pub name: [u8; 32] }
/// The bytes of a Link, as the panel socket carries it after 'IDNT'.
pub const LINK_BYTES: usize = std::mem::size_of::<Link>();

impl Link {
    pub fn up(&self) -> bool { self.kind != 0 && self.addr != [0; 4] }
    pub fn costs(&self) -> bool { self.metered & 1 != 0 }
    pub fn open(&self) -> bool { self.metered & 2 != 0 }
    pub fn mask(&self) -> [u8; 4] { (!0u32).checked_shl(32 - self.prefix.min(32)).unwrap_or(0).to_be_bytes() }
    fn broadcast(&self) -> [u8; 4] { (u32::from_be_bytes(self.addr) | !u32::from_be_bytes(self.mask())).to_be_bytes() }
    pub fn from_bytes(b: &[u8; LINK_BYTES]) -> Link {
        let w = |i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        Link { kind: w(0), metered: w(1), addr: w(2).to_le_bytes(), prefix: w(3).min(32), router: w(4).to_le_bytes(), rssi: w(5) as i32, mhz: w(6), mbps: w(7), name_len: w(8).min(32), name: b[36..68].try_into().unwrap() }
    }
    /// "kind metered address/prefix router dBm MHz Mbit/s name", as the app writes it.
    pub fn parse(s: &str) -> Option<Link> {
        let mut p = s.splitn(8, ' ');
        let mut next = || p.next();
        let ip = |s: &str| s.parse::<std::net::Ipv4Addr>().ok().map(|a| a.octets());
        let (kind, metered) = (next()?.parse().ok()?, next()?.parse().ok()?);
        let (addr, prefix) = next()?.split_once('/')?;
        let (addr, prefix, router) = (ip(addr)?, prefix.parse::<u32>().ok()?.min(32), ip(next()?)?);
        let (rssi, mhz, mbps) = (next()?.parse().ok()?, next()?.parse().ok()?, next()?.parse().ok()?);
        let text = next().unwrap_or("").as_bytes();
        let mut l = Link { kind, metered, addr, prefix, router, rssi, mhz, mbps, name_len: text.len().min(32) as u32, name: [0; 32] };
        l.name[..l.name_len as usize].copy_from_slice(&text[..l.name_len as usize]);
        Some(l)
    }
}

/// In the shared arena: the app's last word on the network, what iOS did to its Wi-Fi, and the futex word
/// that moves with both.
#[repr(C)]
pub struct Shared { pub word: AtomicU32, pub told: u32, pub link: Link, pub radio: crate::wifi::Radio }

/// The network now, and how often it has changed. iOS has none while its Wi-Fi is off.
pub fn now() -> (u32, Link) {
    static FIRST: OnceLock<Option<Link>> = OnceLock::new();
    let (changes, told) = crate::ipc::network();
    if crate::ipc::radio().off != 0 { return (changes, Link::default()); }
    (changes, told.or_else(|| *FIRST.get_or_init(|| Link::parse(&std::env::var("ANDROI_NET").ok()?))).unwrap_or_else(probe))
}

/// Without the app (the CI): the way out as the host routes it, shown as Wi-Fi. A UDP connect sends nothing.
fn probe() -> Link {
    let source = || {
        let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        s.connect("192.0.2.1:80").ok()?;
        match s.local_addr().ok()?.ip() { std::net::IpAddr::V4(a) if !a.is_loopback() && !a.is_unspecified() => Some(a.octets()), _ => None }
    };
    let Some(addr) = source() else { return Link::default() };
    let gateway = std::fs::read_to_string("/proc/net/route").ok().and_then(|t| t.lines().filter_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.get(1) == Some(&"00000000")).then(|| u32::from_str_radix(f.get(2)?, 16).ok()).flatten()
    }).next());
    let router = gateway.map_or([addr[0], addr[1], addr[2], 1], |g| g.to_le_bytes());
    let mut l = Link { kind: WIFI, addr, prefix: 24, router, rssi: -45, mhz: 5180, mbps: 866, name_len: 6, ..Default::default() };
    l.name[..6].copy_from_slice(b"Androi");
    l
}

// ---- What a descriptor is, for the few that need more than the host knows ----

#[derive(Default)]
struct Meta {
    /// A stream socket nobody connected or listens on: Linux calls it writable and hung up, XNU neither.
    idle: bool,
    /// PF_ROUTE: what is written comes back, done.
    route: bool,
    /// The control messages the guest asked a datagram socket for (GOT_*).
    got: u8,
    necp: Option<Necp>,
    events: Option<Events>,
}
/// A PF_SYSTEM socket: the other end of its pair, and the vendor, class and subclass it asked for.
struct Events { to: std::os::fd::OwnedFd, want: Option<[u32; 3]> }
impl Events {
    fn tell(&self, m: &[u8]) { unsafe { libc::send(std::os::fd::AsRawFd::as_raw_fd(&self.to), m.as_ptr() as _, m.len(), libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL) }; }
}
static META: Mutex<BTreeMap<i32, Meta>> = Mutex::new(BTreeMap::new());
/// How many entries META has: most processes and most descriptors have none.
pub fn still() -> Option<impl Sized> { META.try_lock().ok() }
static KNOWN: AtomicUsize = AtomicUsize::new(0);

fn meta() -> MutexGuard<'static, BTreeMap<i32, Meta>> { META.lock().unwrap_or_else(|e| e.into_inner()) }
fn known<T>(fd: i32, f: impl FnOnce(&mut Meta) -> T) -> Option<T> {
    if KNOWN.load(Relaxed) == 0 { return None; }
    meta().get_mut(&fd).map(f)
}
fn note(fd: i32, f: impl FnOnce(&mut Meta)) {
    let mut g = meta();
    f(g.entry(fd).or_default());
    KNOWN.store(g.len(), Relaxed);
}
/// The descriptor was closed, or is about to become another file.
pub fn closed(fd: i32) {
    if KNOWN.load(Relaxed) == 0 { return; }
    let mut g = meta();
    g.remove(&fd);
    KNOWN.store(g.len(), Relaxed);
}
pub fn idle(fd: i32) -> bool {
    if !known(fd, |m| m.idle).unwrap_or(false) { return false; }
    // Connected through another descriptor of the same socket, or by another process. After iDroid's kevent.cpp (still_waiting_for_connect).
    let (mut a, mut n) = ([0u8; 128], 128);
    let has_peer = unsafe { libc::getpeername(fd, a.as_mut_ptr() as _, &mut n) } == 0;
    if has_peer { started(fd); }
    !has_peer
}
/// connect or listen: from now on the socket has events.
pub fn started(fd: i32) { known(fd, |m| m.idle = false); }
/// A PF_SYSTEM socket.
pub fn is_system(fd: i32) -> bool { known(fd, |m| m.events.is_some()).unwrap_or(false) }
pub fn is_route(fd: i32) -> bool { known(fd, |m| m.route).unwrap_or(false) }

/// How many SYNs Linux may send again so that a connect ends no sooner than after `limit` seconds: the first goes after 1 s, each
/// next after twice the time, at most 120 s. After iDroid's bsd_net.cpp (GPL-3.0).
fn syn_retries(limit: i32) -> i32 { (1..127).find(|&r| if r <= 6 { (2 << r) - 1 } else { 127 + (r - 6) * 120 } >= limit).unwrap_or(127) }
fn int_option(fd: i32, level: i32, opt: i32) -> Option<i32> {
    let (mut v, mut n) = (0i32, 4u32);
    (unsafe { libc::getsockopt(fd, level, opt, &mut v as *mut i32 as _, &mut n) } == 0).then_some(v)
}
fn is_stream(fd: i32) -> bool { int_option(fd, libc::SOL_SOCKET, libc::SO_TYPE) == Some(libc::SOCK_STREAM) }

/// socket(2), families and types as XNU numbers them.
pub fn socket(domain: i32, ty: i32, proto: i32) -> Result<u64, i32> {
    match domain {
        // PF_SYSTEM: kernel events, once event_filter has said which; a control socket never speaks.
        // configd's KernelEventMonitor gets no queue without one and its prime() crashes.
        32 => {
            let mut sv = [0i32; 2];
            done(unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_DGRAM, 0, sv.as_mut_ptr()) })?;
            let to = out_of_the_way(unsafe { <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(sv[1]) });
            note(sv[0], |m| m.events = Some(Events { to, want: None }));
            Ok(sv[0] as u64)
        }
        // PF_ROUTE: a datagram socket connected to itself, so that a route message written there comes back.
        17 => unsafe {
            let fd = libc::socket(libc::AF_UNIX, libc::SOCK_DGRAM, 0);
            if fd < 0 { return Err(host_errno()); }
            let mut a: libc::sockaddr_un = std::mem::zeroed();
            a.sun_family = libc::AF_UNIX as _;
            let mut n = std::mem::size_of_val(&a) as u32;
            let p = &mut a as *mut _ as *mut libc::sockaddr;
            if libc::bind(fd, p, 2) != 0 || libc::getsockname(fd, p, &mut n) != 0 || libc::connect(fd, p, n) != 0 {
                let e = host_errno();
                libc::close(fd);
                return Err(e);
            }
            note(fd, |m| m.route = true);
            Ok(fd as u64)
        },
        _ => {
            let r = done(unsafe { libc::socket(if domain == 30 { libc::AF_INET6 } else { domain }, ty, proto) })?;
            if ty == libc::SOCK_STREAM && (domain == 2 || domain == 30) { note(r as i32, |m| m.idle = true); }
            Ok(r)
        }
    }
}

/// SIOCSKEVFILT: which kernel events a socket wants (vendor, class, subclass). Others of that group say nothing.
pub fn event_filter(fd: i32, cmd: u32, at: u64) -> Result<u64, i32> {
    if cmd != 0x800c_6502 { return Ok(0); }
    let want: Vec<u32> = guest(at, 12).chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    let want: [u32; 3] = want.try_into().map_err(|_| EINVAL)?;
    watch();
    let first = crate::wifi::greeting(&want);
    known(fd, |m| if let Some(e) = &mut m.events {
        e.want = Some(want);
        if let Some(m) = first { e.tell(&m); }
    });
    Ok(0)
}

/// configd's IPMonitor writes the routes it wants. They are Android's to make: each message comes back
/// as the kernel's word that it was done.
pub fn route_write(fd: i32, msg: &[u8]) -> Result<u64, i32> {
    if msg.len() < 92 || msg[2] != 5 { return Err(EINVAL); }
    let mut m = msg.to_vec();
    m[8] |= 0x40; // RTF_DONE
    m[16..20].copy_from_slice(&(unsafe { libc::getpid() }).to_le_bytes());
    m[24..28].fill(0); // rtm_errno
    // Nobody reads it: then the queue is full, and the answer is not missed either.
    unsafe { libc::send(fd, m.as_ptr() as _, m.len(), libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL) };
    Ok(msg.len() as u64)
}

/// Only this phone's own programs may connect to what iOS listens on, whatever network it is on.
pub fn listen(fd: i32, backlog: i32) -> Result<u64, i32> {
    if matches!(int_option(fd, libc::SOL_SOCKET, libc::SO_DOMAIN), Some(libc::AF_INET | libc::AF_INET6)) {
        unsafe { libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_BINDTODEVICE, c"lo".as_ptr() as _, 3) };
    }
    let r = done(unsafe { libc::listen(fd, backlog) });
    if r.is_ok() { started(fd); }
    r
}

// ---- Addresses ----

/// iOS's resolver asks 127.0.0.1:53 (the server configd is told of, config.rs). No app may listen there, so it
/// leads to a socket of this process whose thread asks Android. `a`: a Linux sockaddr on its way to the host.
pub fn to_host(fd: i32, a: &mut [u8]) {
    if a.len() >= 8 && a[..2] == [2, 0] && a[2..8] == [0, 53, 127, 0, 0, 1] && !is_stream(fd) {
        a[2..4].copy_from_slice(&resolver().to_be_bytes());
    }
}
/// A Linux sockaddr on its way to the guest.
pub fn to_guest(a: &mut [u8]) {
    let port = RESOLVER.load(Relaxed);
    if port != 0 && a.len() >= 8 && a[..2] == [2, 0] && a[2..4] == port.to_be_bytes() && a[4..8] == [127, 0, 0, 1] { a[2..4].copy_from_slice(&[0, 53]); }
}
/// QUIC is refused to Safari's network process, so its HTTPS goes over TCP: without NECP's flows WebKit moves a
/// QUIC connection to another path again and again (iDroid's finding). Other apps keep it. `a`: a Linux sockaddr.
pub fn refused(fd: i32, a: &[u8], exe: &str) -> bool {
    exe.ends_with("/com.apple.WebKit.Networking") && a.len() >= 4 && matches!(a[0], 2 | 10) && a[1] == 0 && a[2..4] == [1, 187] && !is_stream(fd)
}

static RESOLVER: AtomicU16 = AtomicU16::new(0);

fn resolver() -> u16 {
    static ONCE: Mutex<()> = Mutex::new(());
    let _g = ONCE.lock().unwrap_or_else(|e| e.into_inner());
    let port = RESOLVER.load(Relaxed);
    if port != 0 { return port; }
    let Ok(s) = std::net::UdpSocket::bind("127.0.0.1:0") else { return 53 };
    let port = s.local_addr().map_or(53, |a| a.port());
    let s: &'static std::net::UdpSocket = Box::leak(Box::new(out_of_the_way(s)));
    let small = || std::thread::Builder::new().stack_size(128 << 10);
    let _ = small().spawn(move || {
        let mut q = [0u8; 4096];
        while let Ok((n, from)) = s.recv_from(&mut q) {
            let q = q[..n].to_vec();
            let _ = small().spawn(move || {
                // No answer: "server failure", which the asker may ask again after, instead of waiting for nothing.
                let a = ask(&q).unwrap_or_else(|| { let mut a = q.clone(); if a.len() >= 12 { a[2] |= 0x80; a[3] = 0x82; } a });
                // The only name that is told, without its first part: did YouTube come as far as to ask for a video?
                if asks_for_video(&q) && a.len() >= 12 {
                    crate::ipc::log(&format!("androk: a server of googlevideo.com was looked up: code {}, {} answers", a[3] & 15, u16::from_be_bytes([a[6], a[7]])));
                }
                let _ = s.send_to(&a, from);
            });
        }
    });
    RESOLVER.store(port, Relaxed);
    port
}

fn asks_for_video(q: &[u8]) -> bool { q.windows(17).any(|w| w == b"\x0bgooglevideo\x03com\0") }

/// The same file under a number the guest does not come across.
fn out_of_the_way<T: From<std::os::fd::OwnedFd> + Into<std::os::fd::OwnedFd>>(f: T) -> T {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let fd: OwnedFd = f.into();
    let up = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 4096) };
    if up < 0 { fd.into() } else { unsafe { OwnedFd::from_raw_fd(up) }.into() }
}

/// One DNS question (a whole packet) to Android's resolver, which knows the network's servers, its private
/// DNS and its VPN; on another Linux, to the servers of resolv.conf.
fn ask(q: &[u8]) -> Option<Vec<u8>> {
    use std::io::{Read, Write};
    let wait = Some(std::time::Duration::from_secs(12));
    if let Ok(mut c) = std::os::unix::net::UnixStream::connect("/dev/socket/dnsproxyd") {
        let _ = c.set_read_timeout(wait);
        // Network 0 is the app's default one.
        c.write_all(format!("resnsend 0 0 {}\0", base64(q)).as_bytes()).ok()?;
        let mut word = || { let mut b = [0u8; 4]; c.read_exact(&mut b).ok()?; Some(i32::from_be_bytes(b)) };
        if word()? < 0 { return None; } // -errno, or the answer's code
        let n = word()?;
        if !(12..=65535).contains(&n) { return None; }
        let mut a = vec![0u8; n as usize];
        c.read_exact(&mut a).ok()?;
        return Some(a);
    }
    let servers = std::fs::read_to_string("/etc/resolv.conf").ok()?;
    servers.lines().filter_map(|l| l.strip_prefix("nameserver")?.trim().parse::<std::net::Ipv4Addr>().ok()).find_map(|ip| {
        let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        s.set_read_timeout(Some(std::time::Duration::from_secs(if cfg!(test) { 1 } else { 5 }))).ok()?;
        s.connect((ip, 53)).ok()?;
        s.send(q).ok()?;
        let mut a = vec![0u8; 65535];
        let n = s.recv(&mut a).ok()?;
        a.truncate(n);
        Some(a)
    })
}

fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    b.chunks(3).flat_map(|c| {
        let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        (0..4).map(move |i| if i <= c.len() { T[(v >> (18 - 6 * i)) as usize & 63] as char } else { '=' })
    }).collect()
}

// ---- NECP ----

struct Client { id: [u8; 16], params: Vec<u8>, read: bool }
/// One necp_open descriptor: an eventfd that is readable while a client has a result nobody read.
#[derive(Default)]
struct Necp { clients: Vec<Client>, flows: Vec<([u8; 16], [u8; 16])>, told: bool, seen: Option<Link>, generation: u32 }

impl Necp {
    fn find(&mut self, id: &[u8; 16]) -> Option<&mut Client> {
        let id = self.flows.iter().find(|f| f.0 == *id).map_or(*id, |f| f.1);
        self.clients.iter_mut().find(|c| c.id == id)
    }
    fn tell(&mut self, fd: i32) {
        let unread = self.clients.iter().any(|c| !c.read);
        if unread == self.told { return; }
        self.told = unread;
        unsafe { if unread { libc::eventfd_write(fd, 1); } else { libc::eventfd_read(fd, &mut 0); } }
    }
    /// The network as it is: another one is news to every client.
    fn look(&mut self) -> Link {
        let l = now().1;
        if self.seen != Some(l) {
            // The signal alone is no news.
            if self.seen.is_none_or(|s| Link { rssi: 0, mbps: 0, mhz: 0, ..s } != Link { rssi: 0, mbps: 0, mhz: 0, ..l }) {
                self.generation += 1;
                for c in &mut self.clients { c.read = false; }
            }
            self.seen = Some(l);
        }
        l
    }
}

pub fn necp_open() -> Result<u64, i32> {
    let fd = done(unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) })?;
    note(fd as i32, |m| m.necp = Some(Necp::default()));
    watch();
    Ok(fd)
}

/// One thread per process that wants to know: it sleeps until the network changes, and tells the process's
/// NECP clients and those who listen for kernel events.
fn watch() {
    static WATCH: std::sync::Once = std::sync::Once::new();
    WATCH.call_once(|| {
        let mut was = crate::wifi::Air::now();
        let _ = std::thread::Builder::new().stack_size(64 << 10).spawn(move || {
            let word = crate::ipc::link_word();
            loop {
                let seen = word.load(Acquire);
                let now = crate::wifi::Air::now();
                let news = crate::wifi::events(&was, &now);
                was = now;
                for (fd, m) in meta().iter_mut() {
                    if let Some(n) = &mut m.necp { n.look(); n.tell(*fd); }
                    if let Some(Events { want: Some(w), .. }) = &m.events {
                        for e in news.iter().filter(|e| crate::wifi::wanted(w, e)) { m.events.as_ref().unwrap().tell(e); }
                    }
                }
                crate::shm::wait(word, seen, None);
            }
        });
    });
}

fn random() -> [u8; 16] { let mut b = [0u8; 16]; unsafe { libc::getrandom(b.as_mut_ptr() as _, 16, 0) }; b }

/// A client's result, in XNU's order (necp_update_client_result): type, length, value.
fn result(id: &[u8; 16], l: &Link, generation: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut put = |ty: u8, v: &[u8]| { out.push(ty); out.extend((v.len() as u32).to_le_bytes()); out.extend(v); };
    put(7, &(if l.up() { 0x10_0024u32 } else { 0 }).to_le_bytes()); // flags: IPv4, satisfied, leads to the Internet
    put(1, id);
    put(2, &1u32.to_le_bytes()); // policy: pass
    if l.up() {
        put(5, &EN0.to_le_bytes()); // the interface
        put(10, &MTU.to_le_bytes());
        put(8, &[generation.to_le_bytes(), EN0.to_le_bytes()].concat());
    }
    out
}

pub fn necp_action(fd: i32, action: u64, id: Option<&mut [u8]>, buf: &mut [u8]) -> Result<u64, i32> {
    let mut g = meta();
    let Some(n) = g.get_mut(&fd).and_then(|m| m.necp.as_mut()) else { return Err(EBADF) };
    let len = id.as_ref().map_or(0, |i| i.len());
    if action == 9 { // COPY_INTERFACE: name[24], index, generation, functional type, delegate, flags, MTU
        if len != 4 || buf.len() < 48 { return Err(EINVAL); }
        let l = n.look();
        let (name, words) = match u32::from_le_bytes(id.unwrap()[..4].try_into().unwrap()) {
            EN0 => ("en0", [EN0, n.generation, if l.up() { l.kind } else { WIFI }, 0, if l.up() { 0x1400 | l.costs() as u32 } else { 0 }, MTU]),
            1 => ("lo0", [1, 1, 1, 0, 0, 16384]),
            _ => return Err(ENOENT),
        };
        buf.fill(0);
        buf[..name.len()].copy_from_slice(name.as_bytes());
        for (i, w) in words.iter().enumerate() { buf[24 + i * 4..28 + i * 4].copy_from_slice(&w.to_le_bytes()); }
        return Ok(0);
    }
    let copy = matches!(action, 4 | 16 | 26); // COPY_RESULT, COPY_UPDATED_RESULT, .._FINAL
    if len != 16 && (len != 0 || !copy) { return Err(if copy { ERANGE } else { EINVAL }); }
    let want: [u8; 16] = id.as_ref().filter(|_| len == 16).map_or([0; 16], |i| i[..].try_into().unwrap());
    let r = match action {
        1 => { // ADD
            if buf.is_empty() || buf.len() > 2048 { return Err(EINVAL); }
            n.look();
            let mut c = Client { id: random(), params: buf.to_vec(), read: false };
            c.id[9] &= !1; // a flow's has the bit
            id.unwrap().copy_from_slice(&c.id);
            n.clients.push(c);
            Ok(0)
        }
        2 => { // REMOVE
            let before = n.clients.len();
            n.clients.retain(|c| c.id != want);
            n.flows.retain(|f| f.1 != want);
            if n.clients.len() == before { Err(ENOENT) } else { Ok(0) }
        }
        3 => match n.find(&want) { // COPY_PARAMETERS
            Some(c) if c.params.len() <= buf.len() => { buf[..c.params.len()].copy_from_slice(&c.params); Ok(c.params.len() as u64) }
            Some(_) => Err(EINVAL),
            None => Err(ENOENT),
        },
        4 | 16 | 26 => {
            let l = n.look();
            let generation = n.generation;
            let c = if want == [0; 16] { n.clients.iter_mut().find(|c| !c.read) } else { n.find(&want) };
            match c {
                None => Err(ENOENT),
                Some(c) if action != 4 && c.read => Ok(0), // nothing new
                Some(c) => {
                    let out = result(&c.id, &l, generation);
                    if buf.len() < out.len() { Err(EINVAL) } else { buf[..out.len()].copy_from_slice(&out); c.read = true; Ok(out.len() as u64) }
                }
            }
        }
        17 => { // ADD_FLOW: the flow's id goes behind the buffer's first 16 bytes
            if buf.len() < 36 { return Err(EINVAL); }
            let Some(c) = n.find(&want) else { return Err(ENOENT) };
            let client = c.id;
            let mut flow = random();
            flow[9] |= 1;
            buf[16..32].copy_from_slice(&flow);
            n.flows.push((flow, client));
            Ok(0)
        }
        18 => { n.flows.retain(|f| f.0 != want); Ok(0) } // REMOVE_FLOW
        _ => {
            static TOLD: AtomicU32 = AtomicU32::new(0);
            let bit = 1 << (action & 31);
            if TOLD.fetch_or(bit, Relaxed) & bit == 0 { crate::ipc::log(&format!("androk: NECP action {action} missing")); }
            Err(ENOTSUP)
        }
    };
    n.tell(fd);
    r
}

// ---- The interfaces ----

const UP: i32 = 0x8863; // UP, BROADCAST, NOTRAILERS, RUNNING, SIMPLEX, MULTICAST
const DOWN: i32 = 0x8822;
const LOOPBACK: i32 = 0x8049;
fn flags(l: &Link, lo: bool) -> i32 { if lo { LOOPBACK } else if l.up() { UP } else { DOWN } }
fn sin(ip: [u8; 4]) -> [u8; 16] { let mut s = [0; 16]; s[..2].copy_from_slice(&[16, 2]); s[4..8].copy_from_slice(&ip); s }

/// sysctl CTL_NET, PF_ROUTE, 0, family, op, argument: the interfaces (3, 6) or the routes (1, 2, 7, 10).
pub fn route_sysctl(l: &Link, family: i32, op: i32, arg: i32) -> Option<Vec<u8>> {
    match op { 3 | 6 => Some(interfaces(l, family, op == 6, arg)), 1 | 2 | 7 | 10 => Some(routes(l, family, op, arg)), _ => None }
}

/// NET_RT_IFLIST and IFLIST2, what getifaddrs reads: an if_msghdr(2) with its sockaddr_dl for each
/// interface, and an ifa_msghdr for its address.
fn interfaces(l: &Link, family: i32, wide: bool, only: i32) -> Vec<u8> {
    let mut out = Vec::new();
    for (index, name, ty, mtu, mac) in [(1u16, "lo0", 0x18u8, 16384u32, &[][..]), (EN0 as u16, "en0", 6, MTU, &crate::iokit::MAC[..])] {
        if only != 0 && only != index as i32 { continue; }
        let lo = index == 1;
        let head = if wide { 160 } else { 112 };
        let mut m = vec![0u8; head + 24];
        let len = m.len() as u16;
        m[..2].copy_from_slice(&len.to_le_bytes());
        m[2..4].copy_from_slice(&[5, if wide { 0x12 } else { 0x0e }]); // RTM_VERSION; RTM_IFINFO2 or RTM_IFINFO
        m[4..8].copy_from_slice(&0x10i32.to_le_bytes()); // RTA_IFP
        m[8..12].copy_from_slice(&flags(l, lo).to_le_bytes());
        m[12..14].copy_from_slice(&index.to_le_bytes());
        let data = if wide { 32 } else { 16 }; // if_data
        m[data] = ty;
        m[data + 3] = mac.len() as u8;
        m[data + 4] = if lo { 0 } else { 14 };
        m[data + 8..data + 12].copy_from_slice(&mtu.to_le_bytes());
        m[head..head + 2].copy_from_slice(&[24, 18]); // sockaddr_dl, AF_LINK
        m[head + 2..head + 4].copy_from_slice(&index.to_le_bytes());
        m[head + 4..head + 7].copy_from_slice(&[ty, 3, mac.len() as u8]);
        m[head + 8..head + 11].copy_from_slice(name.as_bytes());
        m[head + 11..head + 11 + mac.len()].copy_from_slice(mac);
        out.extend(m);
        if (family == 0 || family == 2) && (lo || l.up()) {
            let (addr, mask, other) = if lo { ([127, 0, 0, 1], [255, 0, 0, 0], [127, 0, 0, 1]) } else { (l.addr, l.mask(), l.broadcast()) };
            let mut a = vec![0u8; 20];
            a[..4].copy_from_slice(&[68, 0, 5, 0x0c]); // RTM_NEWADDR
            a[4..8].copy_from_slice(&0xa4i32.to_le_bytes()); // RTA_NETMASK, RTA_IFA, RTA_BRD
            a[12..14].copy_from_slice(&index.to_le_bytes());
            for s in [mask, addr, other] { a.extend(sin(s)); }
            out.extend(a);
        }
    }
    out
}

/// NET_RT_DUMP(2), NET_RT_FLAGS: the default route through en0.
fn routes(l: &Link, family: i32, op: i32, arg: i32) -> Vec<u8> {
    const FLAGS: i32 = 0x1 | 0x2 | 0x40 | 0x800; // UP, GATEWAY, DONE, STATIC
    if !l.up() || !matches!(family, 0 | 2) || matches!(op, 2 | 10) && FLAGS & arg == 0 { return vec![]; }
    let mut m = vec![0u8; 92];
    m[..4].copy_from_slice(&[92 + 48, 0, 5, if op == 7 { 0x14 } else { 4 }]); // RTM_GET2 or RTM_GET
    m[4..6].copy_from_slice(&(EN0 as u16).to_le_bytes());
    m[8..12].copy_from_slice(&FLAGS.to_le_bytes());
    m[12] = 7; // RTA_DST, RTA_GATEWAY, RTA_NETMASK
    if op == 7 { m[16] = 1; }
    for s in [[0; 4], l.router, [0; 4]] { m.extend(sin(s)); }
    m
}

/// sysctl CTL_NET, PF_LINK, 0, ..: how many interfaces, and an ifmibdata of one or of both.
pub fn link_sysctl(l: &Link, mib: &[i32]) -> Option<Vec<u8>> {
    let one = |lo: bool| {
        let mut m = vec![0u8; 180];
        m[..3].copy_from_slice(if lo { b"lo0" } else { b"en0" });
        m[20..24].copy_from_slice(&flags(l, lo).to_le_bytes());
        (m[52], m[55], m[56]) = if lo { (0x18, 0, 0) } else { (6, 6, 14) };
        m[60..64].copy_from_slice(&(if lo { 16384 } else { MTU }).to_le_bytes());
        m
    };
    match *mib {
        [1, 1] => Some(EN0.to_le_bytes().to_vec()),
        [2, i @ (1 | 4), 1] => Some(one(i == 1)),
        [3, 0, 1] => Some([one(true), one(false)].concat()),
        _ => None,
    }
}

/// The interface ioctls ('i') and SIOCGCONNINFO64. None: not one of them.
pub fn ioctl(fd: i32, cmd: u32, at: u64) -> Option<Result<u64, i32>> {
    if cmd == 0xc040_7398 { return Some(connection_info(fd, at)); }
    if cmd == 0xc064_4e03 { // CTLIOCGINFO: the id of a kernel control, by its name
        // Network agents register there with setsockopt and hear nothing back. wifid crashes without them.
        let info = guest(at, 100);
        if !info[4..].starts_with(b"com.apple.net.netagent\0") { return Some(Err(2)); } // ENOENT
        info[..4].copy_from_slice(&1u32.to_le_bytes());
        return Some(Ok(0));
    }
    if cmd >> 8 & 0xff != b'i' as u32 { return None; }
    let l = now().1;
    let arg = guest(at, (cmd >> 16 & 0x1fff) as usize);
    if cmd == 0xc00c_6924 { // SIOCGIFCONF: length, buffer (4-byte packed)
        let all: Vec<u8> = [("lo0", Some([127, 0, 0, 1])), ("en0", l.up().then_some(l.addr))].iter().filter_map(|(n, a)| {
            let mut e = [0u8; 32];
            e[..3].copy_from_slice(n.as_bytes());
            e[16..].copy_from_slice(&sin((*a)?));
            Some(e)
        }).flatten().collect();
        let (room, buf) = (i32::from_le_bytes(arg[..4].try_into().unwrap()).max(0) as usize, u64::from_le_bytes(arg[4..12].try_into().unwrap()));
        let n = if buf == 0 { all.len() } else { all.len().min(room / 32 * 32) };
        if buf != 0 { guest(buf, n).copy_from_slice(&all[..n]); }
        arg[..4].copy_from_slice(&(n as i32).to_le_bytes());
        return Some(Ok(0));
    }
    if arg.len() < 32 { return Some(Err(EINVAL)); }
    let lo = arg.starts_with(b"lo0\0");
    if !lo && !arg.starts_with(b"en0\0") { return Some(Err(ENXIO)); }
    if !lo && matches!(cmd, 0xc028_69c9 | 0x8028_69c8) { return Some(crate::wifi::ioctl(cmd == 0xc028_69c9, arg)); }
    let mtu = if lo { 16384 } else { MTU };
    let words = |w: &[u32]| w.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let answer = match cmd {
        0xc020_6911 => (flags(&l, lo) as u16).to_le_bytes().to_vec(), // SIOCGIFFLAGS
        0xc020_6922 if lo => sin([127, 0, 0, 1]).to_vec(), // SIOCGIFDSTADDR
        0xc030_694c => words(&[mtu, mtu, 30000, 30000, 1000, 1, 0, 64]), // SIOCGIFINFO_IN6
        0xc120_6949 => vec![0; 4], // SIOCGIFAFLAG_IN6
        // Android's to do: SIOCPROTOATTACH, SIOCAUTOADDR, SIOCARPIPLL, SIOCPROTOATTACH_IN6_64, SIOCLL_START_64
        0xc020_6950 | 0xc020_6926 | 0xc020_6928 | 0xc080_696e | 0xc080_6982 => return Some(Ok(0)),
        0xc020_6921 | 0xc020_6923 | 0xc020_6925 => { // SIOCGIFADDR, SIOCGIFBRDADDR, SIOCGIFNETMASK
            if lo && cmd == 0xc020_6923 || !lo && !l.up() { return Some(Err(EADDRNOTAVAIL)); }
            sin(match (cmd, lo) { (0xc020_6925, true) => [255, 0, 0, 0], (0xc020_6925, _) => l.mask(), (0xc020_6923, _) => l.broadcast(), (_, true) => [127, 0, 0, 1], _ => l.addr }).to_vec()
        }
        0xc020_6922 => return Some(Err(EADDRNOTAVAIL)),
        0xc020_6933 => words(&[mtu]), // SIOCGIFMTU
        0xc020_6944 => words(&[mtu, 68, mtu]), // SIOCGIFDEVMTU
        0xc020_695b | 0xc020_698e => vec![0; 8], // SIOCGIFCAP, SIOCGIFEFLAGS
        0xc020_698a => words(&[if lo || l.up() { 100 } else { -2i32 as u32 }]), // SIOCGIFLINKQUALITYMETRIC
        0xc020_69d9 => 1u64.to_le_bytes().to_vec(), // SIOCGIFGENERATIONID
        0xc020_69a0 => words(&[(!lo && l.costs()) as u32]), // SIOCGIFEXPENSIVE
        0xc020_699f => words(&if lo { [24, 1, 0] } else { [6, 2, if l.kind == WIFI { 3 } else { 0 }] }), // SIOCGIFTYPE: type, family, subfamily
        0xc020_69ad => words(&[if lo { 1 } else if l.up() { l.kind } else { WIFI }]), // SIOCGIFFUNCTIONALTYPE
        0xc02c_6938 | 0xc02c_6948 if !lo => { // SIOCGIFMEDIA, SIOCGIFXMEDIA: Wi-Fi (0x80) or Ethernet (0x20), and whether it is on
            let media = if matches!(l.kind, 0 | WIFI) { 0x80 } else { 0x20 };
            let (count, list) = (i32::from_le_bytes(arg[32..36].try_into().unwrap()), u64::from_le_bytes(arg[36..44].try_into().unwrap()));
            if count > 0 && list != 0 { guest(list, 4).copy_from_slice(&i32::to_le_bytes(media)); }
            words(&[media as u32, 0, if l.up() { 3 } else { 1 }, if l.up() { media as u32 } else { 0 }, 1])
        }
        _ => {
            crate::ipc::log(&format!("androk: interface ioctl {cmd:#x} missing"));
            return Some(Err(ENOTTY));
        }
    };
    arg[16..16 + answer.len()].copy_from_slice(&answer);
    Some(Ok(0))
}

/// An address as getsockname or getpeername tells it, in XNU's form.
fn name_of(fd: i32, peer: bool) -> Result<Vec<u8>, i32> {
    let mut b = vec![0u8; 128];
    let mut n = 128u32;
    done(unsafe { if peer { libc::getpeername(fd, b.as_mut_ptr() as _, &mut n) } else { libc::getsockname(fd, b.as_mut_ptr() as _, &mut n) } })?;
    b.truncate(n as usize);
    if b.len() < 16 || !matches!(b[0], 2 | 10) { return Err(ENOTSUP); }
    to_guest(&mut b);
    let family = if b[0] == 10 { 30 } else { 2 };
    b[..2].copy_from_slice(&[n as u8, family]);
    Ok(b)
}
fn loopback(sa: &[u8]) -> bool { if sa[1] == 2 { sa[4] == 127 } else { sa.get(8..24) == Some(&std::net::Ipv6Addr::LOCALHOST.octets()[..]) || sa.get(8..21) == Some(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 127]) } }

/// SIOCGCONNINFO64 (so_cinforeq64): a connected socket's interface and both its addresses.
fn connection_info(fd: i32, at: u64) -> Result<u64, i32> {
    let r = guest(at, 64);
    let (src, dst) = (name_of(fd, false)?, name_of(fd, true)?);
    let mut p = libc::pollfd { fd, events: 0, revents: 0 };
    unsafe { libc::poll(&mut p, 1, 0) };
    if p.revents & libc::POLLERR != 0 { return Err(ENOTSUP); } // its error is the guest's to read
    for (i, w) in [0x82, if loopback(&dst) { 1 } else { EN0 }, 0].into_iter().enumerate() { r[4 + i * 4..8 + i * 4].copy_from_slice(&u32::to_le_bytes(w)); } // CONNECTED, PREFERRED
    for (o, a) in [(16, &src), (32, &dst)] {
        let (to, room) = (u64::from_le_bytes(r[o..o + 8].try_into().unwrap()), u32::from_le_bytes(r[o + 8..o + 12].try_into().unwrap()) as usize);
        let n = a.len().min(room);
        if to != 0 { guest(to, n).copy_from_slice(&a[..n]); }
        r[o + 8..o + 12].copy_from_slice(&(a.len() as u32).to_le_bytes());
    }
    r[44..48].fill(0); // no auxiliary data
    r[56..60].fill(0);
    Ok(0)
}

// ---- Socket options ----

const GOT_DSTADDR: u8 = 1;
const GOT_IF: u8 = 2;
const GOT_PKTINFO: u8 = 4;
const GOT_PKTINFO6: u8 = 8;
const GOT_PKTINFO6_OLD: u8 = 16;
const GOT_HOPS: u8 = 32;
const GOT_HOPS_OLD: u8 = 64;

enum How {
    /// The host has the same one: its level and number.
    Host(i32, i32),
    /// Only tunes or labels the traffic: accepted; reads 0.
    Accept,
    /// 16 bytes that name a client or a process: accepted; reads zeroes.
    Id,
    /// Any bytes: accepted; reads none.
    Blob,
    Time(i32),
    Buffer(i32),
    /// Control messages: the host's option, the one this asks for, and all that need that host option.
    Got(i32, i32, u8, u8),
    /// An interface's index: the host's option and its form (4 bytes, or an ip_mreqn).
    Index(i32, i32, bool),
    /// Join or leave a group: the host's option, with an ip_mreq, ipv6_mreq or group_req.
    Group(i32, i32, i32),
}

fn how(level: i32, opt: i32) -> Option<How> {
    use How::*;
    const S: i32 = libc::SOL_SOCKET;
    Some(match (level, opt) {
        (0xffff, 0x2) => Host(S, libc::SO_ACCEPTCONN),
        (0xffff, 0x4) => Host(S, libc::SO_REUSEADDR),
        (0xffff, 0x8) => Host(S, libc::SO_KEEPALIVE),
        (0xffff, 0x10) => Host(S, libc::SO_DONTROUTE),
        (0xffff, 0x20) => Host(S, libc::SO_BROADCAST),
        (0xffff, 0x100) => Host(S, libc::SO_OOBINLINE),
        (0xffff, 0x200) => Host(S, libc::SO_REUSEPORT),
        (0xffff, 0x1001) => Buffer(libc::SO_SNDBUF),
        (0xffff, 0x1002) => Buffer(libc::SO_RCVBUF),
        (0xffff, 0x1004) => Host(S, libc::SO_RCVLOWAT),
        (0xffff, 0x1005) => Time(libc::SO_SNDTIMEO),
        (0xffff, 0x1006) => Time(libc::SO_RCVTIMEO),
        (0xffff, 0x1008) => Host(S, libc::SO_TYPE),
        // SO_TIMESTAMP and kin, SNDLOWAT, NOADDRERR, RESTRICTIONS, RANDOMPORT, TRAFFIC_CLASS, RECV_TRAFFIC_CLASS, OPPORTUNISTIC,
        // RECV_ANYIF, TRAFFIC_MGT_BACKGROUND, DELEGATED, EXTENDED_BK_IDLE, NET_SERVICE_TYPE, NETSVC_MARKING_LEVEL, MARK_KNOWN_TRACKER,
        // WANTOOBFLAG, NOWAKEFROMSLEEP, NOAPNFALLBK
        (0xffff, 0x400 | 0x800 | 0x111f | 0x4_0000 | 0x1003 | 0x1023 | 0x1081 | 0x1082 | 0x1086 | 0x1087 | 0x1102 | 0x1104 | 0x1105 | 0x1107 | 0x1114 | 0x1116 | 0x1119 | 0x111c | 0x8000 | 0x1_0000 | 0x2_0000) => Accept,
        (0xffff, 0x1108 | 0x1111 | 0x1120) => Id, // DELEGATED_UUID, NECP_CLIENTUUID, NECP_LISTENUUID
        (0xffff, 0x1083 | 0x1109) => Blob, // NP_EXTENSIONS, NECP_ATTRIBUTES
        (0, 3) => Host(0, libc::IP_TOS),
        (0, 4) => Host(0, libc::IP_TTL),
        (0, 24) => Host(0, libc::IP_RECVTTL),
        (0, 27) => Host(0, libc::IP_RECVTOS),
        (0, 10) => Host(0, libc::IP_MULTICAST_TTL),
        (0, 11) => Host(0, libc::IP_MULTICAST_LOOP),
        (0, 9 | 66) => Index(0, libc::IP_MULTICAST_IF, true),
        (0, 12 | 80) => Group(0, libc::IP_ADD_MEMBERSHIP, opt),
        (0, 13 | 81) => Group(0, libc::IP_DROP_MEMBERSHIP, opt),
        (0, 7) => Got(0, libc::IP_PKTINFO, GOT_DSTADDR, 7),
        (0, 20) => Got(0, libc::IP_PKTINFO, GOT_IF, 7),
        (0, 26) => Got(0, libc::IP_PKTINFO, GOT_PKTINFO, 7),
        (0, 2 | 23 | 25 | 69) => Accept, // HDRINCL, STRIPHDR, BOUND_IF (there is one interface), NO_IFT_CELLULAR
        (6, 1) => Host(6, libc::TCP_NODELAY),
        (6, 2) => Host(6, libc::TCP_MAXSEG),
        (6, 0x10) => Host(6, libc::TCP_KEEPIDLE),
        (6, 0x101) => Host(6, libc::TCP_KEEPINTVL),
        (6, 0x102) => Host(6, libc::TCP_KEEPCNT),
        (6, 0x201) => Host(6, 25), // TCP_NOTSENT_LOWAT
        // NOPUSH, NOOPT, RXT_CONNDROPTIME, RXT_FINDROP, KEEPALIVE_OFFLOAD, SENDMOREACKS, ENABLE_ECN, FASTOPEN, ..
        (6, 0x4 | 0x8 | 0x80 | 0x81 | 0x100 | 0x103 | 0x104 | 0x105 | 0x108 | 0x202 | 0x203) => Accept,
        (41, 4) => Host(41, libc::IPV6_UNICAST_HOPS),
        (41, 10) => Host(41, libc::IPV6_MULTICAST_HOPS),
        (41, 11) => Host(41, libc::IPV6_MULTICAST_LOOP),
        (41, 27) => Host(41, libc::IPV6_V6ONLY),
        (41, 35) => Host(41, libc::IPV6_RECVTCLASS),
        (41, 36) => Host(41, libc::IPV6_TCLASS),
        (41, 47) => Host(41, 52), // IPV6_HOPLIMIT
        (41, 9) => Index(41, libc::IPV6_MULTICAST_IF, false),
        (41, 12 | 80) => Group(41, libc::IPV6_ADD_MEMBERSHIP, opt),
        (41, 13 | 81) => Group(41, libc::IPV6_DROP_MEMBERSHIP, opt),
        (41, 61) => Got(41, libc::IPV6_RECVPKTINFO, GOT_PKTINFO6, 24),
        (41, 19) => Got(41, libc::IPV6_RECVPKTINFO, GOT_PKTINFO6_OLD, 24),
        (41, 37) => Got(41, 51, GOT_HOPS, 96), // IPV6_RECVHOPLIMIT
        (41, 20) => Got(41, 51, GOT_HOPS_OLD, 96),
        (41, 62) => Host(41, libc::IPV6_DONTFRAG),
        (41, 42 | 63 | 76 | 125) => Accept, // USE_MIN_MTU, PREFER_TEMPADDR, UNICAST_IF, BOUND_IF
        _ => return None,
    })
}

/// The host's index of the interface en0 stands for (0: let the host choose).
fn host_index(guest: u32) -> u32 {
    if guest == 1 { return 1; }
    if guest != EN0 { return 0; }
    let (want, mut found) = (now().1.addr, 0);
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 { return 0; }
        let mut i = list;
        while !i.is_null() {
            let a = (*i).ifa_addr;
            if !a.is_null() && (*a).sa_family as i32 == libc::AF_INET && (*(a as *const libc::sockaddr_in)).sin_addr.s_addr.to_ne_bytes() == want { found = libc::if_nametoindex((*i).ifa_name); break; }
            i = (*i).ifa_next;
        }
        libc::freeifaddrs(list);
    }
    found
}
fn guest_index(host: u32) -> u32 { match host { 0 => 0, 1 => 1, _ => EN0 } }

/// setsockopt (`len` is the size) and getsockopt (`len` points at it).
pub fn option(fd: i32, level: i32, opt: i32, val: u64, len: u64, get: bool) -> Result<u64, i32> {
    let room = if !get { len as usize } else if len == 0 { 0 } else { u32::from_le_bytes(guest(len, 4).try_into().unwrap()) as usize };
    let answer = |v: &[u8]| {
        let n = v.len().min(room);
        if val != 0 { guest(val, n).copy_from_slice(&v[..n]); }
        if len != 0 { guest(len, 4).copy_from_slice(&(n as u32).to_le_bytes()); }
        Ok(0)
    };
    let int = |v: i32| answer(&v.to_le_bytes());
    let set = |level: i32, opt: i32, v: &[u8]| done(unsafe { libc::setsockopt(fd, level, opt, v.as_ptr() as _, v.len() as u32) });
    let given = || guest(val, room);
    let word = || match room { 0 => Err(EINVAL), 1..=3 => Ok(given()[0] as i32), _ => Ok(i32::from_le_bytes(given()[..4].try_into().unwrap())) };
    let Some(domain) = int_option(fd, libc::SOL_SOCKET, libc::SO_DOMAIN) else {
        if get { guest(val, room.min(4096)).fill(0); }
        return Ok(0);
    };
    if get && level == 0xffff && opt == 0x1007 { // SO_ERROR
        let e = int_option(fd, libc::SOL_SOCKET, libc::SO_ERROR).ok_or_else(host_errno)?;
        #[cfg(target_arch = "aarch64")]
        if e != 0 { crate::run::sys::failed(118, errno(e)); }
        return int(if e == 0 { 0 } else { errno(e) });
    }
    if domain != libc::AF_INET && domain != libc::AF_INET6 {
        if get && domain == libc::AF_UNIX && level == 0 && (1..=6).contains(&opt) { return answer(&peer(fd, opt)?); }
        let real = level == 0xffff && matches!(opt, 0x1001 | 0x1002 | 0x1005 | 0x1006 | 0x1008);
        if !real {
            if get { guest(val, room.min(4096)).fill(0); }
            return Ok(0);
        }
        if get && opt == 0x1008 && is_route(fd) { return int(libc::SOCK_RAW); }
    }
    match (level, opt, get) {
        (0xffff, 0x1020 | 0x1024, true) => { // SO_NREAD, SO_NWRITE
            let mut n = 0i32;
            unsafe { libc::ioctl(fd, if opt == 0x1020 { libc::FIONREAD } else { libc::TIOCOUTQ } as _, &mut n) };
            return int(n);
        }
        (0, 28, _) => { // IP_DONTFRAG: a datagram larger than the path takes is EMSGSIZE, never cut into fragments
            if get {
                let (mut v, mut n) = (0i32, 4u32);
                done(unsafe { libc::getsockopt(fd, 0, libc::IP_MTU_DISCOVER, &mut v as *mut i32 as _, &mut n) })?;
                return int((v == libc::IP_PMTUDISC_DO) as i32);
            }
            if room < 4 { return Err(EINVAL); }
            let how = if given()[..4] == [0; 4] { libc::IP_PMTUDISC_WANT } else { libc::IP_PMTUDISC_DO };
            return set(0, libc::IP_MTU_DISCOVER, &how.to_le_bytes());
        }
        (0xffff, 0x1022, _) => return if get { int(1) } else { Ok(0) }, // SO_NOSIGPIPE: always so
        (0xffff, 0x80 | 0x1080, _) => { // SO_LINGER in ticks of 10 ms, SO_LINGER_SEC
            let unit = if opt == 0x80 { 100 } else { 1 };
            if get {
                let (mut v, mut n) = ([0i32; 2], 8u32);
                done(unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_LINGER, v.as_mut_ptr() as _, &mut n) })?;
                return answer(&[v[0].to_le_bytes(), (v[1] * unit).to_le_bytes()].concat());
            }
            if room < 8 { return Err(EINVAL); }
            let t = i32::from_le_bytes(given()[4..8].try_into().unwrap()).clamp(0, 32767);
            return set(libc::SOL_SOCKET, libc::SO_LINGER, &[&given()[..4], &((t + unit - 1) / unit).to_le_bytes()].concat());
        }
        (0, 0x25e0, true) => return int(if name_of(fd, true).is_ok() { EN0 as i32 } else { 0 }), // IP_OUT_IF: ties a socket to its path
        (6, 0x106 | 0x200, true) => return answer(&tcp_info(fd, opt == 0x106)?),
        // TCP_CONNECTIONTIMEOUT, which an app's own time limit becomes: without it a server that is not there took two minutes.
        // shortcut: reads 0, and 0 leaves the limit as it is; keep the seconds when an app asks for them back
        (6, 0x20, true) => return int(0),
        (6, 0x20, false) => return match word()? { ..=0 => Ok(0), s => set(6, libc::TCP_SYNCNT, &syn_retries(s).to_le_bytes()) },
        _ => {}
    }
    match how(level, opt) {
        Some(How::Host(l, o)) => {
            if get {
                let mut v = 0i32;
                let mut n = 4u32;
                done(unsafe { libc::getsockopt(fd, l, o, &mut v as *mut i32 as _, &mut n) })?;
                return int(v);
            }
            let v = word()?.to_le_bytes();
            // Two programs on one multicast port, Android's own among them, need Linux's REUSEADDR as well.
            if o == libc::SO_REUSEPORT && l == libc::SOL_SOCKET && !is_stream(fd) { let _ = set(l, libc::SO_REUSEADDR, &v); }
            set(l, o, &v)
        }
        Some(How::Accept) => if get { int(0) } else { Ok(0) },
        Some(How::Id) => if get { answer(&[0; 16]) } else if room == 16 { Ok(0) } else { Err(EINVAL) },
        Some(How::Blob) => if get { answer(&[]) } else { Ok(0) },
        Some(How::Buffer(o)) => {
            if get { return int(int_option(fd, libc::SOL_SOCKET, o).ok_or_else(host_errno)? / 2); } // Linux counts its own bookkeeping in
            set(libc::SOL_SOCKET, o, &word()?.clamp(1, 8 << 20).to_le_bytes())
        }
        Some(How::Time(o)) => { // {i64 seconds, i32 microseconds}
            if get {
                let (mut v, mut n) = ([0i64; 2], 16u32);
                done(unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, o, v.as_mut_ptr() as _, &mut n) })?;
                return answer(&[v[0].to_le_bytes(), v[1].to_le_bytes()].concat());
            }
            if room < 16 { return Err(EINVAL); }
            let us = i32::from_le_bytes(given()[8..12].try_into().unwrap()) as i64;
            set(libc::SOL_SOCKET, o, &[&given()[..8], &us.to_le_bytes()].concat())
        }
        Some(How::Got(l, o, bit, group)) => {
            let got = known(fd, |m| m.got).unwrap_or(0);
            if get { return int((got & bit != 0) as i32); }
            let next = if word()? != 0 { got | bit } else { got & !bit };
            set(l, o, &((next & group != 0) as i32).to_le_bytes())?;
            note(fd, |m| m.got = next);
            Ok(0)
        }
        Some(How::Index(l, o, mreqn)) => {
            if get { return int(0); }
            let v = given();
            if v.len() < 4 { return Err(EINVAL); }
            let at = |i: usize| u32::from_le_bytes(v[i..i + 4].try_into().unwrap());
            if !mreqn { return set(l, o, &host_index(at(0)).to_le_bytes()); }
            // IP_MULTICAST_IF takes an address or an ip_mreqn, IP_MULTICAST_IFINDEX the index alone.
            let mut m = [0u8; 12];
            if opt == 66 { m[8..].copy_from_slice(&host_index(at(0)).to_le_bytes()); }
            else if v.len() >= 12 { m[..8].copy_from_slice(&v[..8]); m[8..].copy_from_slice(&host_index(at(8)).to_le_bytes()); }
            else { m[4..8].copy_from_slice(&v[..4]); }
            set(l, o, &m)
        }
        Some(How::Group(l, o, form)) => {
            let v = given();
            // The group and, by address or index, the interface.
            let (group, by): (Vec<u8>, Vec<u8>) = match (l, form) {
                (_, 80 | 81) => { // group_req: the index, then a sockaddr
                    if v.len() < 32 { return Err(EINVAL); }
                    let sa = if v.len() >= 136 && matches!(v[9], 2 | 30) { 8 } else { 4 };
                    let index = host_index(u32::from_le_bytes(v[..4].try_into().unwrap())).to_le_bytes();
                    if v[sa + 1] == 2 { (v[sa + 4..sa + 8].to_vec(), [[0; 4], index].concat()) } else if v.len() >= sa + 24 { (v[sa + 8..sa + 24].to_vec(), index.to_vec()) } else { return Err(EINVAL) }
                }
                (0, _) => { if v.len() < 8 { return Err(EINVAL); } (v[..4].to_vec(), [&v[4..8], &[0; 4]].concat()) }
                _ => { if v.len() < 20 { return Err(EINVAL); } (v[..16].to_vec(), host_index(u32::from_le_bytes(v[16..20].try_into().unwrap())).to_le_bytes().to_vec()) }
            };
            set(l, o, &[unscoped(&group), by].concat())
        }
        None => {
            crate::ipc::log(&format!("androk: {}sockopt level {level:#x} option {opt:#x} missing", if get { "get" } else { "set" }));
            Err(ENOPROTOOPT)
        }
    }
}

/// XNU keeps a link-local address's interface in its third and fourth byte.
fn unscoped(a: &[u8]) -> Vec<u8> {
    let mut a = a.to_vec();
    if a.len() == 16 && (a[0] == 0xfe && a[1] & 0xc0 == 0x80 || a[0] == 0xff && matches!(a[1] & 15, 1 | 2)) { a[2..4].fill(0); }
    a
}

/// Who is at the other end of a unix socket: LOCAL_PEERCRED (an xucred), PEERPID, PEEREPID, PEERUUID, PEEREUUID, PEERTOKEN.
fn peer(fd: i32, opt: i32) -> Result<Vec<u8>, i32> {
    let mut c = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut n = std::mem::size_of_val(&c) as u32;
    done(unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, &mut c as *mut _ as _, &mut n) })?;
    let (pid, uid, gid) = crate::ipc::who(c.pid);
    let words = |w: &[u32]| w.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    Ok(match opt {
        1 => { let mut v = words(&[0, uid, 1, gid]); v.resize(76, 0); v }
        2 | 3 => words(&[pid]),
        6 => words(&[uid, uid, gid, uid, gid, pid, 100000, 1]),
        _ => vec![0; 16],
    })
}

/// Bytes in and out of an app's descriptors by recvmsg, recvfrom and their like: Linux counts them only for TCP.
/// shortcut: a descriptor used again goes on counting; note the socket's inode if that misleads.
static DATAGRAMS: Mutex<BTreeMap<i32, [u64; 2]>> = Mutex::new(BTreeMap::new());
#[cfg(target_arch = "aarch64")]
pub fn datagram(fd: i32, n: u64, out: bool) {
    if !crate::run::sys::is_app() { return; }
    if let Ok(mut all) = DATAGRAMS.try_lock() { all.entry(fd).or_default()[out as usize] += n; }
}

/// A connection about to be closed that the server answered with next to nothing: the network or the server cut it. The first
/// 8 of an app go into the log.
pub fn cut_short(fd: i32) {
    static TOLD: AtomicU32 = AtomicU32::new(0);
    if TOLD.load(Relaxed) >= 8 || known(fd, |_| ()).is_none() || !is_stream(fd) { return; }
    let (mut a, mut n, mut t, mut l) = ([0u8; 28], 28u32, [0u8; 256], 256u32);
    // The peer's address is gone from a connection that ended: only one the server closed (8, CLOSE_WAIT) still has it.
    if unsafe { libc::getpeername(fd, a.as_mut_ptr() as _, &mut n) } != 0
        || unsafe { libc::getsockopt(fd, libc::IPPROTO_TCP, libc::TCP_INFO, t.as_mut_ptr() as _, &mut l) } != 0 { return; }
    let q = |at: usize| u64::from_le_bytes(t[at..at + 8].try_into().unwrap());
    if t[0] != 8 || q(128) > 100 || q(200) == 0 { return; }
    let ip: std::net::IpAddr = match a[0] as i32 {
        libc::AF_INET => <[u8; 4]>::try_from(&a[4..8]).unwrap().into(),
        libc::AF_INET6 => <[u8; 16]>::try_from(&a[8..24]).unwrap().into(),
        _ => return,
    };
    if ip.is_loopback() { return; }
    TOLD.fetch_add(1, Relaxed);
    crate::ipc::log(&format!("androk: {ip}:{} ended the connection after {} bytes, sent {}", u16::from_be_bytes([a[2], a[3]]), q(128), q(200)));
}

/// The program's connections to the Internet, for the log: where to, bytes in and out, and Linux's state if it is not open (1).
pub fn connections() -> String {
    let mut all: Vec<(u64, String)> = Vec::new();
    let mut datagrams = 0;
    for fd in std::fs::read_dir("/proc/self/fd").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok()) {
        let (mut a, mut n) = ([0u8; 28], 28u32);
        if unsafe { libc::getpeername(fd, a.as_mut_ptr() as _, &mut n) } != 0 { continue; }
        let port = u16::from_be_bytes([a[2], a[3]]);
        let ip: std::net::IpAddr = match a[0] as i32 {
            libc::AF_INET => <[u8; 4]>::try_from(&a[4..8]).unwrap().into(),
            libc::AF_INET6 => <[u8; 16]>::try_from(&a[8..24]).unwrap().into(),
            _ => continue,
        };
        if ip.is_loopback() { continue; }
        if !is_stream(fd) {
            datagrams += 1;
            let [i, o] = DATAGRAMS.lock().unwrap_or_else(|e| e.into_inner()).get(&fd).copied().unwrap_or_default();
            all.push((i, format!("{ip}:{port} UDP in {i} out {o}")));
            continue;
        }
        let (mut t, mut l) = ([0u8; 256], 256u32);
        if unsafe { libc::getsockopt(fd, libc::IPPROTO_TCP, libc::TCP_INFO, t.as_mut_ptr() as _, &mut l) } != 0 { continue; }
        let q = |at: usize| u64::from_le_bytes(t[at..at + 8].try_into().unwrap());
        all.push((q(128), format!("{ip}:{port} in {} out {}{}", q(128), q(200), if t[0] == 1 { String::new() } else { format!(" state {}", t[0]) })));
    }
    all.sort_by_key(|c| std::cmp::Reverse(c.0));
    let rest = all.len().saturating_sub(16);
    format!("{} TCP, {datagrams} UDP: {}{}", all.len() - datagrams, all.iter().take(16).map(|c| &c.1[..]).collect::<Vec<_>>().join(", "), if rest > 0 { format!(" and {rest} more") } else { String::new() })
}

/// TCP_CONNECTION_INFO (`public`, 112 bytes) or TCP_INFO (424).
fn tcp_info(fd: i32, public: bool) -> Result<Vec<u8>, i32> {
    let mut t = [0u8; 256];
    let mut n = t.len() as u32;
    done(unsafe { libc::getsockopt(fd, libc::IPPROTO_TCP, libc::TCP_INFO, t.as_mut_ptr() as _, &mut n) })?;
    // struct tcp_info of Linux: 8 bytes, 24 words, then counters of 8 bytes; what an older kernel lacks reads 0.
    let w = |i: usize| u32::from_le_bytes(t[8 + i * 4..12 + i * 4].try_into().unwrap());
    let q = |at: usize| u64::from_le_bytes(t[at..at + 8].try_into().unwrap());
    let state = [0u8, 4, 2, 3, 6, 9, 10, 0, 5, 8, 1, 7, 3].get(t[0] as usize).copied().unwrap_or(0);
    let ms = |us: u32| us.div_ceil(1000);
    let (mss, lost) = (w(2), matches!(t[1], 3 | 4) as u32);
    let bytes = |segments: u32| segments.saturating_mul(mss);
    let mut queued = 0i32;
    if state >= 4 { unsafe { libc::ioctl(fd, libc::TIOCOUTQ as _, &mut queued) }; }
    let queued = queued.max(0) as u32;
    let (rto, srtt, var, threshold, cwnd, retransmits) = (ms(w(0)), ms(w(15)), ms(w(16)), bytes(w(17)), bytes(w(18)), w(23) as u64);
    // bytes_received 128, notsent_bytes 144, min_rtt 148, data_segs_in 152, data_segs_out 156, bytes_sent 200, bytes_retrans 208, snd_wnd 228, rcv_wnd 232
    let (received, sent, resent) = (q(128), q(200), q(208));
    let at = |o: usize| u32::from_le_bytes(t[o..o + 4].try_into().unwrap());
    let (packets_in, packets_out, window, room) = (at(152) as u64, at(156) as u64, at(228), at(232));
    let scale = [t[6] & 15, t[6] >> 4];
    let mut v = Vec::with_capacity(424);
    let words = |v: &mut Vec<u8>, w: &[u32]| w.iter().for_each(|x| v.extend(x.to_le_bytes()));
    if public {
        v.extend([state, scale[0], scale[1], 0]);
        words(&mut v, &[t[5] as u32 & 15, lost, rto, mss, threshold, cwnd, window, queued, room, 0, srtt, var, 0]);
        for x in [packets_out, sent, resent, packets_in, received, 0, retransmits] { v.extend(x.to_le_bytes()); }
        return Ok(v);
    }
    let through = name_of(fd, true).map_or(0, |p| if loopback(&p) { 1 } else { EN0 });
    v.extend([state, t[5] & 15, scale[0], scale[1]]);
    words(&mut v, &[lost, rto, mss, w(3), 0, srtt, var, ms(at(148)), threshold, cwnd, room, window, 0, 0, through, queued]);
    for x in [packets_out, sent, resent, queued.saturating_sub(at(144)) as u64, packets_in, received] { v.extend(x.to_le_bytes()); }
    v.resize(284, 0);
    v.extend(retransmits.to_le_bytes());
    v.resize(424, 0);
    Ok(v)
}

/// What a write knote tells: the room left in the send buffer (Linux doubles SO_SNDBUF). At least 1: poll said there is some.
pub fn send_space(fd: i32) -> i64 {
    let Some(buf) = int_option(fd, libc::SOL_SOCKET, libc::SO_SNDBUF) else { return 1 };
    let mut queued = 0i32;
    if unsafe { libc::ioctl(fd, libc::TIOCOUTQ as _, &mut queued) } != 0 { queued = 0; }
    (buf / 2 - queued).max(1) as i64
}

// ---- Control messages ----

/// XNU's: u32 length (with these 12 bytes), level, type, then the data, 4-byte aligned.
const CMSG: usize = 12;

/// The guest's control data as the host's: passed descriptors, and what a datagram may say about its way.
pub fn control_to_host(fd: i32, mut c: &[u8]) -> Result<Vec<u8>, i32> {
    let mut out: Vec<u8> = Vec::new();
    let mut put = |level: i32, ty: i32, v: &[u8]| {
        out.extend((16 + v.len() as u64).to_le_bytes());
        out.extend(level.to_le_bytes());
        out.extend(ty.to_le_bytes());
        out.extend(v);
        out.resize((out.len() + 7) & !7, 0);
    };
    while c.len() >= CMSG {
        let w = |i: usize| u32::from_le_bytes(c[i * 4..i * 4 + 4].try_into().unwrap());
        let (len, level, ty) = (w(0) as usize, w(1) as i32, w(2) as i32);
        if len < CMSG || len > c.len() { return Err(EINVAL); }
        let v = &c[CMSG..len];
        let index = |at: usize| host_index(u32::from_le_bytes(v[at..at + 4].try_into().unwrap())).to_le_bytes();
        match (level, ty) {
            (0xffff, 1) => put(libc::SOL_SOCKET, libc::SCM_RIGHTS, &v[..v.len() & !3]),
            (0, 26) if v.len() >= 12 => put(0, libc::IP_PKTINFO, &[&index(0)[..], &v[4..12]].concat()),
            (0, 3 | 4) if !v.is_empty() => put(0, if ty == 3 { libc::IP_TOS } else { libc::IP_TTL }, &(v[0] as i32).to_le_bytes()),
            (41, 46 | 19) if v.len() >= 20 => put(41, libc::IPV6_PKTINFO, &[&unscoped(&v[..16])[..], &index(16)].concat()),
            (41, 47 | 20) if v.len() == 4 => put(41, 52, v), // IPV6_HOPLIMIT
            (41, 36) if v.len() == 4 => put(41, libc::IPV6_TCLASS, v),
            // Labels (a traffic class): a datagram goes without them.
            _ if !is_stream(fd) => {}
            _ => return Err(ENOTSUP),
        }
        c = &c[((len + 3) & !3).min(c.len())..];
    }
    Ok(out)
}

/// What the host received with a message, in the guest's form: the bytes, and whether some did not fit.
pub fn control_to_guest(fd: i32, h: &libc::msghdr, room: usize) -> (Vec<u8>, bool) {
    let got = known(fd, |m| m.got).unwrap_or(0);
    let mut out: Vec<u8> = Vec::new();
    let mut cut = h.msg_flags & libc::MSG_CTRUNC != 0;
    let mut put = |level: u32, ty: u32, v: &[u8]| {
        if out.len() + CMSG + v.len() > room { cut = true; return false; }
        for w in [(CMSG + v.len()) as u32, level, ty] { out.extend(w.to_le_bytes()); }
        out.extend(v);
        out.resize(((out.len() + 3) & !3).min(room), 0);
        true
    };
    let mut c = unsafe { libc::CMSG_FIRSTHDR(h) };
    while !c.is_null() {
        let (level, ty, v) = unsafe { ((*c).cmsg_level, (*c).cmsg_type, std::slice::from_raw_parts(libc::CMSG_DATA(c), ((*c).cmsg_len as usize).saturating_sub(libc::CMSG_LEN(0) as usize))) };
        let index = |at: usize| guest_index(u32::from_le_bytes(v[at..at + 4].try_into().unwrap())).to_le_bytes();
        match (level, ty) {
            (libc::SOL_SOCKET, libc::SCM_RIGHTS) => if !put(0xffff, 1, v) {
                for f in v.chunks_exact(4) { unsafe { libc::close(i32::from_le_bytes(f.try_into().unwrap())) }; }
            },
            (0, libc::IP_PKTINFO) if v.len() >= 12 => {
                if got & GOT_DSTADDR != 0 { put(0, 7, &v[8..12]); }
                if got & GOT_IF != 0 { // a sockaddr_dl
                    let i = index(0);
                    let mut dl = [0u8; 20];
                    dl[..6].copy_from_slice(&[20, 18, i[0], 0, if i[0] == 1 { 0x18 } else { 6 }, 3]);
                    dl[8..11].copy_from_slice(if i[0] == 1 { b"lo0" } else { b"en0" });
                    put(0, 20, &dl);
                }
                if got & GOT_PKTINFO != 0 { put(0, 26, &[&index(0)[..], &v[4..12]].concat()); }
            }
            (0, libc::IP_TTL) if !v.is_empty() => { put(0, 24, &v[..1]); }
            (0, libc::IP_TOS) if !v.is_empty() => { put(0, 27, &v[..1]); }
            (41, libc::IPV6_PKTINFO) if v.len() >= 20 => for (bit, ty) in [(GOT_PKTINFO6, 46), (GOT_PKTINFO6_OLD, 19)] {
                if got & bit != 0 { put(41, ty, &[&v[..16], &index(16)[..]].concat()); }
            },
            (41, 52) if v.len() >= 4 => for (bit, ty) in [(GOT_HOPS, 47), (GOT_HOPS_OLD, 20)] {
                if got & bit != 0 { put(41, ty, &v[..4]); }
            },
            (41, libc::IPV6_TCLASS) if v.len() >= 4 => { put(41, 36, &v[..4]); }
            _ => {}
        }
        c = unsafe { libc::CMSG_NXTHDR(h, c) };
    }
    (out, cut)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_socket_connected_through_another_descriptor_has_events() {
        use std::os::fd::FromRawFd;
        let to = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let fd = socket(2, 1, 0).unwrap() as i32;
        assert!(idle(fd));
        let other = unsafe { std::net::TcpStream::from_raw_fd(libc::dup(fd)) };
        let std::net::SocketAddr::V4(at) = to.local_addr().unwrap() else { panic!() };
        let a = libc::sockaddr_in { sin_family: libc::AF_INET as _, sin_port: at.port().to_be(), sin_addr: libc::in_addr { s_addr: u32::from(*at.ip()).to_be() }, sin_zero: [0; 8] };
        assert_eq!(unsafe { libc::connect(std::os::fd::AsRawFd::as_raw_fd(&other), &a as *const _ as _, 16) }, 0);
        assert!(!idle(fd));
        closed(fd);
        unsafe { libc::close(fd) };
    }
    #[test]
    fn a_question_for_a_video_is_known() {
        let q = |n: &[u8]| [&[0, 1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0][..], n, &[0, 1, 0, 1]].concat();
        assert!(super::asks_for_video(&q(b"\x02r3\x0bgooglevideo\x03com\0")));
        assert!(!super::asks_for_video(&q(b"\x03www\x06google\x03com\0")));
    }

    #[test]
    fn connections_to_this_host_are_not_told() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let _c = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
        assert!(!super::connections().contains("127.0.0.1"));
    }

    use super::*;

    const HOME: &str = "3 0 192.168.1.20/24 192.168.1.1 -50 5180 866 Rumah Kita";

    #[test]
    fn the_apps_words_become_a_link() {
        let l = Link::parse(HOME).unwrap();
        assert_eq!((l.kind, l.addr, l.mask(), l.broadcast(), l.router), (WIFI, [192, 168, 1, 20], [255, 255, 255, 0], [192, 168, 1, 255], [192, 168, 1, 1]));
        assert_eq!(&l.name[..l.name_len as usize], b"Rumah Kita");
        // The panel socket's form is the same words, little-endian.
        let mut b = [0u8; LINK_BYTES];
        for (i, w) in [3, 0, u32::from_le_bytes(l.addr), 24, u32::from_le_bytes(l.router), -50i32 as u32, 5180, 866, 10].into_iter().enumerate() { b[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes()); }
        b[36..68].copy_from_slice(&l.name);
        assert_eq!(Link::from_bytes(&b), l);
        assert!(!Link::parse("0 0 0.0.0.0/0 0.0.0.0 0 0 0 ").unwrap().up());
        assert_eq!(Link::parse("3 0 nowhere"), None);
        assert_eq!(Link { prefix: 0, ..l }.mask(), [0; 4]);
        assert_eq!(Link { prefix: 32, ..l }.broadcast(), l.addr);
    }

    #[test]
    fn interfaces_and_routes_have_xnus_layout() {
        let l = Link::parse(HOME).unwrap();
        // Walks the messages as getifaddrs does.
        let walk = |b: &[u8]| { let (mut v, mut at) = (vec![], 0); while at < b.len() { let n = u16::from_le_bytes([b[at], b[at + 1]]) as usize; v.push(b[at..at + n].to_vec()); at += n; } v };
        let m = walk(&route_sysctl(&l, 0, 3, 0).unwrap());
        assert_eq!(m.iter().map(|m| m[3]).collect::<Vec<_>>(), [0x0e, 0x0c, 0x0e, 0x0c]);
        assert_eq!(&m[2][112 + 8..112 + 11], b"en0");
        assert_eq!(&m[3][36 + 4..36 + 8], &l.addr);
        assert_eq!(walk(&route_sysctl(&l, 0, 6, EN0 as i32).unwrap()).len(), 2);
        assert_eq!(walk(&route_sysctl(&Link::default(), 0, 3, 0).unwrap()).len(), 3); // en0 is there, without an address
        let r = walk(&route_sysctl(&l, 2, 1, 0).unwrap());
        assert_eq!((r.len(), r[0].len(), &r[0][92 + 16 + 4..92 + 16 + 8]), (1, 140, &l.router[..]));
        assert!(route_sysctl(&Link::default(), 0, 1, 0).unwrap().is_empty());
        assert_eq!(link_sysctl(&l, &[3, 0, 1]).unwrap().len(), 360);
    }

    #[test]
    fn a_result_is_new_once() {
        crate::shm::init(None).unwrap();
        crate::ipc::set_link(Link::parse(HOME).unwrap());
        let fd = necp_open().unwrap() as i32;
        let readable = || { let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 }; unsafe { libc::poll(&mut p, 1, 0) == 1 } };
        let (mut id, mut buf) = ([0u8; 16], [0u8; 256]);
        assert_eq!(necp_action(fd, 1, Some(&mut id), &mut [1, 0, 0, 0, 0]), Ok(0));
        assert!(readable());
        let n = necp_action(fd, 16, None, &mut buf).unwrap() as usize;
        assert_eq!((buf[0], &buf[5..9]), (7, &0x10_0024u32.to_le_bytes()[..]));
        assert_eq!(n, 9 + 21 + 9 + 9 + 9 + 13);
        assert!(!readable());
        assert_eq!(necp_action(fd, 16, Some(&mut id), &mut buf), Ok(0));
        let mut i = EN0.to_le_bytes();
        assert_eq!(necp_action(fd, 9, Some(&mut i), &mut buf[..48]), Ok(0));
        assert_eq!((&buf[..4], buf[32]), (&b"en0\0"[..], WIFI as u8));
        // A flow leads to its client.
        assert_eq!(necp_action(fd, 17, Some(&mut id), &mut buf[..64]), Ok(0));
        let mut flow: [u8; 16] = buf[16..32].try_into().unwrap();
        assert_eq!(necp_action(fd, 4, Some(&mut flow), &mut buf).unwrap() as usize, n);
        // The network goes: news.
        crate::ipc::set_link(Link::default());
        for _ in 0..200 { if readable() { break; } std::thread::sleep(std::time::Duration::from_millis(10)); }
        assert!(readable());
        assert_eq!(necp_action(fd, 16, Some(&mut id), &mut buf).unwrap(), 9 + 21 + 9);
        assert_eq!(&buf[5..9], &[0; 4]);
        assert_eq!(necp_action(fd, 2, Some(&mut id), &mut []), Ok(0));
        assert_eq!(necp_action(fd, 2, Some(&mut id), &mut []), Err(ENOENT));
        closed(fd);
        assert_eq!(necp_action(fd, 1, Some(&mut id), &mut [1]), Err(EBADF));
        unsafe { libc::close(fd) };
    }

    #[test]
    fn a_connect_ends_no_sooner_than_its_limit() {
        assert_eq!([1, 3, 4, 30, 60, 75, 127, 128, i32::MAX].map(super::syn_retries), [1, 1, 2, 4, 5, 6, 6, 7, 127]);
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap(); // no TCP: an error, no panic
        let v = 10i32;
        assert!(super::option(std::os::fd::AsRawFd::as_raw_fd(&s), 6, 0x20, &v as *const i32 as u64, 4, false).is_err());
    }

    #[test]
    fn options_and_names_are_translated() {
        let fd = socket(2, libc::SOCK_STREAM, 0).unwrap() as i32;
        assert!(idle(fd));
        let one = 1i32;
        let (at, len) = (&one as *const i32 as u64, 4);
        assert_eq!(option(fd, 6, 1, at, len, false), Ok(0));
        let (mut v, mut n) = (0i32, 4u32);
        let read = |level, opt, v: &mut i32, n: &mut u32| option(fd, level, opt, v as *mut i32 as u64, n as *mut u32 as u64, true);
        read(6, 1, &mut v, &mut n).unwrap();
        assert_eq!((v, n), (1, 4));
        read(0xffff, 0x1008, &mut v, &mut n).unwrap();
        assert_eq!(v, libc::SOCK_STREAM);
        for (level, opt) in [(0, 28), (41, 62)] { // never in fragments
            let fd = socket(if level == 0 { 2 } else { 30 }, libc::SOCK_DGRAM, 0);
            if level == 41 && fd.is_err() { continue; } // a machine without IPv6
            let fd = fd.unwrap() as i32;
            let mut ask = || { option(fd, level, opt, &mut v as *mut i32 as u64, &mut n as *mut u32 as u64, true).unwrap(); v };
            assert_eq!(ask(), 0);
            assert_eq!(option(fd, level, opt, at, len, false), Ok(0));
            assert_eq!(ask(), 1);
            closed(fd);
            unsafe { libc::close(fd) };
        }
        assert_eq!(read(0xffff, 0x7777, &mut v, &mut n), Err(ENOPROTOOPT));
        // Nobody listens there: XNU's number for it.
        let sa: libc::sockaddr_in = unsafe { let mut s: libc::sockaddr_in = std::mem::zeroed(); s.sin_family = 2; s.sin_port = 1u16.to_be(); s.sin_addr.s_addr = u32::from_ne_bytes([127, 0, 0, 1]); s };
        assert_eq!(done(unsafe { libc::connect(fd, &sa as *const _ as _, 16) }), Err(61));
        closed(fd);
        assert!(!idle(fd));
        unsafe { libc::close(fd) };
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man!"), "TWFuIQ==");
    }

    /// 127.0.0.1:53 leads to this process's own socket and answers from there look as if from port 53.
    #[test]
    fn the_name_server_is_here() {
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let fd = std::os::fd::AsRawFd::as_raw_fd(&s);
        let mut a = [2u8, 0, 0, 53, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
        to_host(fd, &mut a);
        let port = u16::from_be_bytes([a[2], a[3]]);
        assert!(port > 1023);
        s.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
        // A packet that is no question: a failure comes back, or a server's own word for that.
        s.send_to(&[7, 7, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0], ("127.0.0.1", port)).unwrap();
        let mut b = [0u8; 512];
        let (n, from) = s.recv_from(&mut b).unwrap();
        assert!(n >= 12 && b[..2] == [7, 7] && b[2] & 0x80 != 0);
        assert_eq!(from.port(), port);
        to_guest(&mut a);
        assert_eq!(a[2..4], [0, 53]);
        let web = "/System/Library/ExtensionKit/Extensions/NetworkingExtension.appex/com.apple.WebKit.Networking";
        assert!(refused(fd, &[2, 0, 1, 187, 1, 1, 1, 1], web) && !refused(fd, &[2, 0, 0, 80, 1, 1, 1, 1], web));
        assert!(!refused(fd, &[2, 0, 1, 187, 1, 1, 1, 1], "/var/containers/Bundle/Application/X/Chrome.app/Chrome"));
        assert!(!refused(fd, &[2, 0, 1, 187, 1, 1, 1, 1], "/var/containers/Bundle/Application/X/YouTube.app/YouTube"));
    }

    #[test]
    fn descriptors_travel_in_control_messages() {
        let mut p = [0i32; 2];
        assert_eq!(unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, p.as_mut_ptr()) }, 0);
        let guest: Vec<u8> = [16u32, 0xffff, 1, p[0] as u32].iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut c = control_to_host(p[0], &guest).unwrap();
        let mut b = [1u8];
        let mut iov = libc::iovec { iov_base: b.as_mut_ptr() as _, iov_len: 1 };
        let mut h: libc::msghdr = unsafe { std::mem::zeroed() };
        (h.msg_iov, h.msg_iovlen, h.msg_control, h.msg_controllen) = (&mut iov, 1, c.as_mut_ptr() as _, c.len() as _);
        assert_eq!(unsafe { libc::sendmsg(p[0], &h, 0) }, 1);
        let mut room = [0u64; 8];
        (h.msg_control, h.msg_controllen) = (room.as_mut_ptr() as _, 64);
        assert_eq!(unsafe { libc::recvmsg(p[1], &mut h, 0) }, 1);
        let (out, cut) = control_to_guest(p[1], &h, 64);
        assert_eq!((out.len(), &out[..12], cut), (16, &guest[..12], false));
        let new = i32::from_le_bytes(out[12..].try_into().unwrap());
        assert!(new != p[0] && new != p[1] && unsafe { libc::fcntl(new, libc::F_GETFD) } >= 0);
        for f in [p[0], p[1], new] { unsafe { libc::close(f) }; }
    }
}
