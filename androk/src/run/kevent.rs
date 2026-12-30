//! kqueue and kevent: file descriptors, timers, Mach ports and user events. A wait sleeps on the
//! task's event word (ipc::events: a message queued by any process, or a kevent change), on its
//! knotes' descriptors, and until its next timer. Events on the
//! workqueue's queue (kq -1) go to new kevent threads, as XNU hands them to _pthread_wqthread.
//! After iDroid's ikernel kevent.cpp (GPL-3.0), much reduced.

use super::{commpage, log, thread};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::{Acquire, Release}};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const EV_ADD: u16 = 0x1;
const EV_DELETE: u16 = 0x2;
const EV_ENABLE: u16 = 0x4;
const EV_DISABLE: u16 = 0x8;
const EV_ONESHOT: u16 = 0x10;
const EV_CLEAR: u16 = 0x20;
const EV_RECEIPT: u16 = 0x40;
const EV_DISPATCH: u16 = 0x80;
const EV_UDATA_SPECIFIC: u16 = 0x100;
/// Asked for at registration ("tell me if the port vanishes"); set in an event only when it did.
const EV_VANISHED: u16 = 0x200;
const EV_ERROR: u16 = 0x4000;

const READ: i16 = -1;
const WRITE: i16 = -2;
const TIMER: i16 = -7;
const MACHPORT: i16 = -8;
const USER: i16 = -10;
const WORKLOOP: i16 = -17;
const PROC: i16 = -5;
const SOCK: i16 = -13;
const VNODE: i16 = -4;
/// What an EVFILT_SOCK knote tells (NOTE_*), once each.
const READ_CLOSED: u32 = 0x2;
const WRITE_CLOSED: u32 = 0x4;
const CONNECTED: u32 = 0x800;
const DISCONNECTED: u32 = 0x1000;
/// What an EVFILT_VNODE knote tells of its file (NOTE_*).
const DELETED: u32 = 0x1;
const WRITTEN: u32 = 0x2;
const EXTENDED: u32 = 0x4;
const ATTRIB: u32 = 0x8;
const LINK: u32 = 0x10;
const RENAMED: u32 = 0x20;
const NOTE_EXIT: u32 = 0x8000_0000;
const NOTE_EXEC: u32 = 0x2000_0000;
const EV_EOF: u16 = 0x8000;

const IMMEDIATE: u64 = 0x1;
const ERROR_EVENTS: u64 = 0x2;
const WORKQ: u64 = 0x20;

/// One event as the guest writes and reads it (the three layouts share these fields).
#[derive(Clone, Copy, Default, Debug)]
pub struct Ev { ident: u64, filter: i16, flags: u16, fflags: u32, data: i64, udata: u64, qos: i32, ext: [u64; 4] }

struct Knote {
    ev: Ev,
    id: u64,
    enabled: bool,
    inflight: bool, // handed to a kevent thread that has not returned yet
    triggered: bool,
    deadline: Option<Instant>,
    period: Option<Duration>,
    exe: Option<String>, // EVFILT_PROC: the program when last seen, for NOTE_EXEC
    pidfd: Option<std::os::fd::OwnedFd>, // EVFILT_PROC: readable once the process has exited
    edge: Option<std::os::fd::OwnedFd>, // READ and WRITE with EV_CLEAR: readable once something new came (edge)
    revents: i16, // what poll last said of its descriptor (refresh)
    sock: (u32, u32), // EVFILT_SOCK: what the socket has come to, and what of it was told
    file: Option<File>, // EVFILT_VNODE
}
/// A watched file: its length and links when last looked at, and what came to it and was not told yet.
struct File { watch: std::sync::Arc<Watch>, len: i64, links: u64, news: u32 }
/// A watch of INOTIFY's, which one file's knotes share.
struct Watch(i32);
impl Drop for Watch { fn drop(&mut self) { unsafe { libc::inotify_rm_watch(INOTIFY.load(Acquire), self.0 as _) }; } }
/// This process's inotify, once it watches a file.
static INOTIFY: AtomicI32 = AtomicI32::new(-1);

/// An IPC handoff is a passive knote attached to the port object. It carries no drain event.
#[derive(Debug)]
struct SyncIpcKnote {
    port: u32,
    value: u64,
}

#[derive(Default)]
struct State {
    kqs: HashMap<i64, Vec<Knote>>,
    next: u64,
    poller: bool,
    /// Workloops (kevent_id) and the ones a thread serves now: one thread each, as XNU.
    loops: std::collections::HashSet<i64>,
    // Port 0 while the new servicer is starting, or for the event manager.
    serving: HashMap<i64, u32>,
    owners: HashMap<i64, u32>,
    sync_ipc: HashMap<(i64, u64), SyncIpcKnote>,
    /// The kqueues something else waits for (another kqueue, poll, select), and whether their
    /// descriptor is readable now: while an event of theirs is ready (`tell`).
    nested: HashMap<i64, bool>,
    nester: bool,
    /// How often a knote of a descriptor came or a descriptor closed: a number in the poller's set may mean another file since.
    files: u64,
}

/// The descriptor of a new kqueue.
pub fn queue() -> i64 {
    let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) } as i64;
    if fd >= 0 { state().get_or_insert_with(State::default).kqs.insert(fd, Vec::new()); }
    fd
}

/// Something will wait for these descriptors: those that are kqueues are readable from now on while they have
/// an event. YouTube's network code waits so for its own queue; its events never came.
/// shortcut: a dup of a kqueue's descriptor is not known as one, until a program is seen that polls a dup.
pub fn waited(fds: impl IntoIterator<Item = i32>) {
    let mut g = state();
    let Some(s) = g.as_mut().filter(|s| !s.kqs.is_empty()) else { return };
    for fd in fds { nest(s, fd as i64); }
}
fn nest(s: &mut State, kq: i64) {
    if kq < 0 || !s.kqs.contains_key(&kq) { return; }
    if !s.nester { s.nester = std::thread::Builder::new().stack_size(128 << 10).spawn(nester).is_ok(); }
    let new = !s.nested.contains_key(&kq);
    if new {
        s.nested.insert(kq, false);
        log(&format!("androk: kqueue {kq:#x} is waited for through its descriptor"));
    }
    if tell(s, kq) || new { wake(); } // the thread watches this one too
}
/// Makes a nested kqueue's descriptor readable or not, as its events are. Whether that changed.
fn tell(s: &mut State, kq: i64) -> bool {
    let Some(&was) = s.nested.get(&kq) else { return false };
    refresh(s, &[kq]);
    let now = Instant::now();
    let is = s.kqs.get(&kq).is_some_and(|l| l.iter().any(|k| ready(k, now).is_some()));
    if is == was { return false; }
    unsafe { if is { libc::eventfd_write(kq as i32, 1) } else { libc::eventfd_read(kq as i32, &mut 0) } };
    s.nested.insert(kq, is);
    true
}
/// The thread that watches the nested kqueues.
fn nester() {
    super::thread::helper();
    let mut quiet = 0;
    loop {
        let seen = crate::ipc::events().load(Acquire);
        let mut g = state();
        let Some(s) = g.as_mut() else { return };
        let kqs: Vec<i64> = s.nested.keys().copied().collect();
        for kq in kqs { tell(s, kq); }
        // One that has an event waits for its reader, who says so (`kevent`).
        let wait = wait_on(s.nested.iter().filter(|(_, told)| !**told).filter_map(|(kq, _)| s.kqs.get(kq)), false, quiet);
        drop(g);
        sleep(seen, wait);
        quiet = if crate::ipc::events().load(Acquire) == seen { quiet + 1 } else { 0 };
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
fn state() -> MutexGuard<'static, Option<State>> { STATE.lock().unwrap_or_else(|e| e.into_inner()) }

pub fn still() -> Option<impl Sized> { Some((STATE.try_lock().ok()?, BRIDGED.try_lock().ok()?, SPARE.try_lock().ok()?, BLOCKED.try_lock().ok()?)) }
/// In a fork's child: no kqueue is inherited. shortcut: `BRIDGE`'s thread is not there either, so a wait for
/// descriptors in a child that never execs looks again only after LONGEST.
pub fn alone() {
    unsafe { libc::close(INOTIFY.swap(-1, Release)) }; // its queue is the parent's too
    *state() = None;
    BRIDGED.lock().unwrap().clear();
    SPARE.lock().unwrap().clear();
    *BLOCKED.lock().unwrap() = None;
    MINE.with(|m| m.borrow_mut().clear());
    LOOP.with(|l| l.set(0));
}

/// A message was queued, or a knote changed: waiters look again.
pub fn wake() { crate::ipc::raise_me() }

/// eventfds of the waits that poll descriptors too: the bridge writes them when the event word moves.
/// With each the event word it saw.
static BRIDGED: Mutex<Vec<(i32, u32)>> = Mutex::new(Vec::new());
static BRIDGE_WANTED: std::sync::Condvar = std::sync::Condvar::new();
static SPARE: Mutex<Vec<i32>> = Mutex::new(Vec::new());
fn bridge() {
    super::thread::helper();
    let w = crate::ipc::events();
    loop {
        // With no such wait it sleeps here: each move of the word woke it, 500 times a second in SpringBoard.
        let waits = BRIDGE_WANTED.wait_while(BRIDGED.lock().unwrap(), |b| b.is_empty()).unwrap();
        let now = w.load(Acquire);
        for (fd, _) in waits.iter().filter(|(_, seen)| *seen != now) { unsafe { libc::eventfd_write(*fd, 1) }; }
        drop(waits);
        crate::shm::wait(w, now, None);
    }
}
/// An eventfd out of the way of the guest's own numbers.
fn high_eventfd() -> i32 {
    unsafe {
        let fd = libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK);
        let up = libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 4096);
        if up >= 0 { libc::close(fd); up } else { fd }
    }
}

/// The poller's descriptors, which a thread of their own waits for: the poller sleeps on the event word alone. When it waited for both,
/// each message went through the bridge and two polls of all descriptors before a thread got it: about 1,000 more
/// waits for a CPU a second in SpringBoard and backboardd on the Poco F7 with iOS 27.
struct Fds { kick: i32, set: Mutex<(Vec<libc::pollfd>, bool)>, fired: AtomicBool, gone: AtomicBool }
impl Fds {
    fn new() -> std::sync::Arc<Fds> {
        let f = std::sync::Arc::new(Fds { kick: high_eventfd(), set: Mutex::default(), fired: AtomicBool::new(false), gone: AtomicBool::new(false) });
        let own = f.clone();
        if std::thread::Builder::new().stack_size(128 << 10).spawn(move || own.run()).is_err() { f.gone.store(true, Release); }
        f
    }
    /// From now on it waits for these. False: the guest closed `kick` (closing every descriptor it finds).
    fn arm(&self, set: Vec<libc::pollfd>) -> bool {
        *self.set.lock().unwrap() = (set, true);
        !self.gone.load(Acquire) && unsafe { libc::eventfd_write(self.kick, 1) } == 0
    }
    /// Tells of a set once: what is ready stays so until a thread has read it.
    fn run(&self) {
        super::thread::helper();
        loop {
            unsafe { libc::eventfd_read(self.kick, &mut 0) };
            let mut fds = vec![libc::pollfd { fd: self.kick, events: libc::POLLIN, revents: 0 }];
            { let s = self.set.lock().unwrap(); if s.1 { fds.extend_from_slice(&s.0); } }
            let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, longest(u32::MAX).as_millis() as _) };
            if n > 0 && fds[0].revents & libc::POLLNVAL != 0 { self.gone.store(true, Release); }
            if self.gone.load(Acquire) { return wake(); }
            if n > 0 && fds[1..].iter().any(|p| p.revents != 0) {
                self.set.lock().unwrap().1 = false; // a set given meanwhile too: the poller gives it again after `fired`
                self.fired.store(true, Release);
                wake();
            }
        }
    }
}

/// What a wait may sleep on: its descriptors, and at most how long.
type Wait = (Vec<libc::pollfd>, Duration);
/// How long a wait sleeps at most, in case something it looks at changed without a word: `quiet` sleeps
/// in a row that nobody ended make it longer, up to 8 s. Two hundred idle processes that each looked at all
/// they wait for four times a second kept a phone busy for nothing.
const LONGEST: Duration = Duration::from_millis(250);
fn longest(quiet: u32) -> Duration { LONGEST * (1 << quiet.min(5)) }

/// `managed`: the event manager's thread is out, so its knotes wait for its return.
fn wait_on<'a>(lists: impl Iterator<Item = &'a Vec<Knote>>, managed: bool, quiet: u32) -> Wait {
    let now = Instant::now();
    let (mut fds, mut most) = (Vec::new(), longest(quiet));
    for k in lists.flatten().filter(|k| k.enabled && !k.inflight && !(managed && is_manager(k))) {
        if let Some(p) = pollfd(k) { fds.push(p); }
        match k.ev.filter {
            TIMER => if let Some(d) = k.deadline { most = most.min(d.saturating_duration_since(now)); },
            // The owner leaves dq_state without telling us.
            WORKLOOP if k.triggered && k.ev.fflags & REQUEST != 0 => most = most.min(Duration::from_millis(5)),
            // An exit no pidfd tells. A changed program does (ipc::set_task).
            PROC if k.pidfd.is_none() => most = most.min(Duration::from_millis(50)),
            PROC if k.ev.fflags & NOTE_EXEC != 0 => most = most.min(LONGEST), // for one who is not told
            _ => {}
        }
    }
    (fds, most)
}

/// Sleeps until the event word leaves `seen` (read before the look that found nothing), a
/// descriptor is ready, or the time is up.
fn sleep(seen: u32, (mut fds, most): Wait) {
    let w = crate::ipc::events();
    if fds.is_empty() { crate::shm::wait(w, seen, Some(most)); return; }
    static BRIDGE: std::sync::Once = std::sync::Once::new();
    BRIDGE.call_once(|| { std::thread::spawn(bridge); });
    let spare = SPARE.lock().unwrap().pop();
    let me = spare.unwrap_or_else(high_eventfd);
    unsafe { libc::eventfd_read(me, &mut 0) };
    BRIDGED.lock().unwrap().push((me, seen));
    BRIDGE_WANTED.notify_one();
    fds.push(libc::pollfd { fd: me, events: libc::POLLIN, revents: 0 });
    if w.load(Acquire) == seen {
        let ts = libc::timespec { tv_sec: most.as_secs() as _, tv_nsec: most.subsec_nanos() as _ };
        unsafe { libc::ppoll(fds.as_mut_ptr(), fds.len() as _, &ts, std::ptr::null()) };
    }
    BRIDGED.lock().unwrap().retain(|f| f.0 != me);
    // The guest closed it (closing every descriptor it finds): the next wait makes another.
    if fds.last().is_some_and(|p| p.revents & libc::POLLNVAL == 0) { SPARE.lock().unwrap().push(me); }
}

/// EV_CLEAR on a descriptor tells of each thing that comes to it once, whether it was read or not, which poll cannot: an
/// epoll of its own does. Andarium's Linux asks until nothing is left, and never got to an end. None: epoll takes no files.
fn edge(e: &Ev) -> Option<std::os::fd::OwnedFd> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let ep = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
    if ep < 0 { return None; }
    // Out of the way of the guest's own numbers.
    let (ep, up) = unsafe { (OwnedFd::from_raw_fd(ep), libc::fcntl(ep, libc::F_DUPFD_CLOEXEC, 4096)) };
    let ep = if up < 0 { ep } else { unsafe { OwnedFd::from_raw_fd(up) } };
    let events = if e.filter == READ { libc::EPOLLIN | libc::EPOLLRDHUP } else { libc::EPOLLOUT } | libc::EPOLLET;
    let mut ev = libc::epoll_event { events: events as u32, u64: 0 };
    (unsafe { libc::epoll_ctl(ep.as_raw_fd(), libc::EPOLL_CTL_ADD, e.ident as i32, &mut ev) } == 0).then_some(ep)
}

/// The descriptor a knote waits for.
fn pollfd(k: &Knote) -> Option<libc::pollfd> {
    use std::os::fd::AsRawFd;
    let p = source(k)?;
    Some(k.edge.as_ref().map_or(p, |e| libc::pollfd { fd: e.as_raw_fd(), events: libc::POLLIN, revents: 0 }))
}
/// The one it is about.
fn source(k: &Knote) -> Option<libc::pollfd> {
    use std::os::fd::AsRawFd;
    let (fd, events) = match k.ev.filter {
        // Linux calls a stream socket that never connected nor listened writable and hung up.
        READ | WRITE | SOCK if crate::net::idle(k.ev.ident as i32) => return None,
        READ => (k.ev.ident as i32, libc::POLLIN | libc::POLLRDHUP),
        WRITE => (k.ev.ident as i32, libc::POLLOUT),
        // Only for what is still to come, or poll would answer at once for ever.
        // A datagram socket has nothing more to come, and an error it holds would answer for ever too: only the program takes that off.
        SOCK if k.sock.0 & DISCONNECTED != 0 || k.sock.0 & CONNECTED != 0 && datagram(k.ev.ident as i32) => return None,
        SOCK => (k.ev.ident as i32, if k.sock.0 & CONNECTED == 0 { libc::POLLOUT } else { 0 } | if k.sock.0 & READ_CLOSED == 0 && k.ev.fflags & READ_CLOSED != 0 { libc::POLLRDHUP } else { 0 }),
        PROC if k.ev.fflags & NOTE_EXIT != 0 => (k.pidfd.as_ref()?.as_raw_fd(), libc::POLLIN),
        VNODE if k.file.is_some() => (INOTIFY.load(Acquire), libc::POLLIN),
        _ => return None,
    };
    (fd >= 0).then_some(libc::pollfd { fd, events, revents: 0 })
}
/// Watches the file of a descriptor for what the knote wants to hear. None: Linux has no watch left, or this is no file.
fn watch(s: &State, fd: i32, wants: u32) -> Option<File> {
    if INOTIFY.load(Acquire) < 0 {
        // Out of the way of the guest's own numbers.
        let new = unsafe { let f = libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK); let up = libc::fcntl(f, libc::F_DUPFD_CLOEXEC, 4096); if up >= 0 { libc::close(f); up } else { f } };
        INOTIFY.store(new, Release);
    }
    let on = |notes: u32, mask: u32| if wants & notes != 0 { mask } else { 0 };
    let mask = libc::IN_MASK_ADD | on(WRITTEN | EXTENDED, libc::IN_MODIFY) | on(WRITTEN | LINK, ENTRIES)
        | on(DELETED | ATTRIB | LINK, libc::IN_ATTRIB) | on(RENAMED, libc::IN_MOVE_SELF);
    let at = std::ffi::CString::new(format!("/proc/self/fd/{fd}")).ok()?;
    let wd = unsafe { libc::inotify_add_watch(INOTIFY.load(Acquire), at.as_ptr(), mask) };
    if wd < 0 { return None; }
    let same = s.kqs.values().flatten().filter_map(|k| k.file.as_ref()).find(|f| f.watch.0 == wd);
    let watch = same.map_or_else(|| std::sync::Arc::new(Watch(wd)), |f| f.watch.clone());
    let (len, links) = measure(fd);
    Some(File { watch, len, links, news: 0 })
}
const ENTRIES: u32 = libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO;
fn measure(fd: i32) -> (i64, u64) {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    unsafe { libc::fstat(fd, &mut st) };
    (st.st_size, st.st_nlink as u64)
}
/// Takes what inotify has to all knotes it is about, and has every wait look again.
/// shortcut: a folder that is itself removed while watched tells only its parent's knotes.
fn news(s: &mut State) {
    let mut buf = [0u32; 1024];
    loop {
        let n = unsafe { libc::read(INOTIFY.load(Acquire), buf.as_mut_ptr() as _, 4096) };
        if n <= 0 { return; }
        let mut at = 0;
        while at + 4 <= n as usize / 4 {
            // wd, mask, cookie, the length of the name of the entry it is about
            let (wd, mask, entry) = (buf[at] as i32, buf[at + 1], buf[at + 3] != 0);
            at += 4 + buf[at + 3] as usize / 4;
            for k in s.kqs.values_mut().flatten() {
                let Some(f) = k.file.as_mut().filter(|f| f.watch.0 == wd) else { continue };
                if mask & ENTRIES != 0 { f.news |= WRITTEN | if mask & libc::IN_ISDIR != 0 { LINK } else { 0 }; }
                if entry { continue; } // an entry's own changes are not the folder's
                let (len, links) = measure(k.ev.ident as i32);
                if mask & libc::IN_MODIFY != 0 { f.news |= WRITTEN | if len > f.len { EXTENDED } else { 0 }; }
                if mask & libc::IN_ATTRIB != 0 { f.news |= if links == f.links { ATTRIB } else if links == 0 { DELETED | LINK } else { LINK }; }
                if mask & libc::IN_MOVE_SELF != 0 { f.news |= RENAMED; }
                (f.len, f.links) = (len, links);
            }
        }
        wake();
    }
}
/// Asks once for all descriptors of these queues.
fn refresh(s: &mut State, kqs: &[i64]) {
    let (mut at, mut fds) = (Vec::new(), Vec::new());
    for kq in kqs {
        let Some(list) = s.kqs.get(kq) else { continue };
        for (i, k) in list.iter().enumerate().filter(|(_, k)| k.enabled && !k.inflight) {
            if let Some(p) = pollfd(k) { at.push((*kq, i)); fds.push(p); }
        }
    }
    if fds.is_empty() { return; }
    unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, 0) };
    let mut told = false;
    for ((kq, i), p) in at.into_iter().zip(fds) {
        let Some(k) = s.kqs.get_mut(&kq).map(|l| &mut l[i]) else { continue };
        k.revents = match &k.edge {
            None => p.revents,
            Some(e) => {
                use std::os::fd::AsRawFd;
                let mut ev = libc::epoll_event { events: 0, u64: 0 };
                let new = p.revents != 0 && unsafe { libc::epoll_wait(e.as_raw_fd(), &mut ev, 1, 0) } > 0;
                // Something new, or not told yet; and still there.
                match source(k).filter(|_| new || k.revents != 0) {
                    Some(mut p) => { unsafe { libc::poll(&mut p, 1, 0) }; p.revents }
                    None => 0,
                }
            }
        };
        if k.ev.filter == SOCK { k.sock.0 |= come_to(p.revents, p.revents & libc::POLLERR != 0 && datagram(k.ev.ident as i32)); }
        told |= k.ev.filter == VNODE && p.revents != 0;
    }
    if told { news(s); }
}
fn datagram(fd: i32) -> bool {
    let (mut kind, mut len) = (0i32, 4u32);
    unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_TYPE, &mut kind as *mut i32 as _, &mut len) == 0 && kind == libc::SOCK_DGRAM }
}
/// A socket's state from what poll says of it. An error is no end for a datagram socket: a closed port is told once and the next
/// datagram comes as ever. Taken for the end, Network.framework gave up the connection (QUIC) for good. After iDroid (GPL-3.0).
fn come_to(r: i16, datagram: bool) -> u32 {
    if r & if datagram { libc::POLLHUP } else { libc::POLLHUP | libc::POLLERR } != 0 { return DISCONNECTED | READ_CLOSED | WRITE_CLOSED; }
    (if r & libc::POLLOUT != 0 { CONNECTED } else { 0 }) | if r & libc::POLLRDHUP != 0 { READ_CLOSED } else { 0 }
}
/// Whether the process a PROC knote watches has exited (refresh asked its pidfd).
fn exited(k: &Knote) -> bool { if k.pidfd.is_some() { k.revents & libc::POLLIN != 0 } else { proc_gone(k.ev.ident as i32) } }

thread_local! {
    /// The knotes this kevent thread was started with.
    static MINE: std::cell::RefCell<Vec<(i64, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The workloop this thread serves (0 for none).
    static LOOP: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

fn layout(n: u64) -> u64 { match n { 363 => 32, 369 => 64, _ => 72 } }

fn read(n: u64, at: u64) -> Ev {
    let p = |o: u64| at + o;
    unsafe {
        let mut e = Ev { ident: *(p(0) as *const u64), filter: *(p(8) as *const i16), flags: *(p(10) as *const u16), ..Default::default() };
        match n {
            363 => { e.fflags = *(p(12) as *const u32); e.data = *(p(16) as *const i64); e.udata = *(p(24) as *const u64); }
            369 => { e.fflags = *(p(12) as *const u32); e.data = *(p(16) as *const i64); e.udata = *(p(24) as *const u64); e.ext[0] = *(p(32) as *const u64); e.ext[1] = *(p(40) as *const u64); }
            _ => {
                e.qos = *(p(12) as *const i32); e.udata = *(p(16) as *const u64); e.fflags = *(p(24) as *const u32);
                e.data = *(p(32) as *const i64);
                for i in 0..4 { e.ext[i] = *(p(40 + 8 * i as u64) as *const u64); }
            }
        }
        e
    }
}

fn write(n: u64, at: u64, e: &Ev) {
    let p = |o: u64| at + o;
    unsafe {
        std::ptr::write_bytes(at as *mut u8, 0, layout(n) as usize);
        *(p(0) as *mut u64) = e.ident; *(p(8) as *mut i16) = e.filter; *(p(10) as *mut u16) = e.flags;
        match n {
            363 => { *(p(12) as *mut u32) = e.fflags; *(p(16) as *mut i64) = e.data; *(p(24) as *mut u64) = e.udata; }
            369 => { *(p(12) as *mut u32) = e.fflags; *(p(16) as *mut i64) = e.data; *(p(24) as *mut u64) = e.udata; *(p(32) as *mut u64) = e.ext[0]; *(p(40) as *mut u64) = e.ext[1]; }
            _ => {
                *(p(12) as *mut i32) = e.qos; *(p(16) as *mut u64) = e.udata; *(p(24) as *mut u32) = e.fflags;
                *(p(32) as *mut i64) = e.data;
                for i in 0..4 { *(p(40 + 8 * i as u64) as *mut u64) = e.ext[i]; }
            }
        }
    }
}

fn ns_now() -> u64 { commpage::absolute_time() * 125 / 3 }

/// When a timer fires next: (deadline, period). NOTE_ABSOLUTE deadlines past 10^18 ns are wall-clock time.
fn timer(e: &Ev) -> (Option<Instant>, Option<Duration>) {
    let f = e.fflags;
    let unit = |v: u64| if f & 0x100 != 0 { v * 125 / 3 } else if f & 1 != 0 { v * 1_000_000_000 } else if f & 2 != 0 { v * 1000 } else if f & 4 != 0 { v } else { v * 1_000_000 };
    let v = unit(e.data.max(0) as u64);
    let now = Instant::now();
    if f & 8 != 0 {
        let base = if v > 1_000_000_000_000_000_000 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64 } else { ns_now() };
        return (Some(now + Duration::from_nanos(v.saturating_sub(base))), None);
    }
    let d = Duration::from_nanos(v);
    (Some(now + d), (e.flags & EV_ONESHOT == 0).then_some(d))
}

const REQUEST: u32 = 0x1;
const IGNORE_ESTALE: u32 = 0x100;
const SYNC_IPC: u32 = 0x8000_0000;
const UPDATE_QOS: u32 = 0x10;
const DISCOVER_OWNER: u32 = 0x80;

fn sync_ipc(s: &mut State, kq: i64, e: &mut Ev) -> i32 {
    let key = (kq, e.ident);
    if e.ext[1] != 0 {
        // The guest address can disappear during handoff. Copy it without faulting the emulator.
        let mut value = 0u64;
        let local = libc::iovec { iov_base: std::ptr::from_mut(&mut value).cast(), iov_len: 8 };
        let remote = libc::iovec { iov_base: e.ext[1] as *mut libc::c_void, iov_len: 8 };
        if unsafe { libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) } != 8 {
            return 14; // EFAULT
        }
        let expected = std::mem::replace(&mut e.ext[3], value);
        if let Some(knote) = s.sync_ipc.get_mut(&key) { knote.value = value; }
        if value & e.ext[2] != expected & e.ext[2] {
            return if e.fflags & IGNORE_ESTALE != 0 { 0 } else { 70 };
        }
    }
    if e.flags & EV_DELETE != 0 {
        return if s.sync_ipc.remove(&key).is_some() { 0 } else { 2 };
    }
    let port = u32::try_from(e.ident).ok().and_then(crate::ipc::sync_ipc_port);
    if let Some(knote) = s.sync_ipc.get(&key) {
        if port == Some(knote.port) { return 0; }
        // A vanished or replaced right no longer refers to the original attachment.
        s.sync_ipc.remove(&key);
    }
    if e.flags & EV_ADD == 0 { return 2; }
    if e.flags & EV_DISABLE == 0 || e.fflags & (UPDATE_QOS | DISCOVER_OWNER) != 0 { return 22; }
    let Some(port) = port else { return 2 };
    s.sync_ipc.insert(key, SyncIpcKnote { port, value: e.ext[3] });
    0
}

fn redrive_request(list: &mut [Knote], kq: i64) {
    if let Some(k) = list.iter_mut().find(|k| k.ev.filter == WORKLOOP && k.ev.ident == kq as u64 && k.ev.fflags & REQUEST != 0 && k.enabled) {
        k.ev.ext[3] &= !0xffff_fffc;
        k.triggered = (k.ev.qos as u32 >> 8) & 0x3fff != 0;
    }
    wake();
}

/// close(fd) takes the descriptor's knotes with it: a later file of the same number would wake them
/// with a freed udata (mDNSResponder jumped through one).
pub fn closed(fd: i32) {
    crate::net::closed(fd);
    if let Some(s) = state().as_mut() { drop_fd(s, fd); }
}
fn drop_fd(s: &mut State, fd: i32) {
    s.files += 1;
    // Of a closed kqueue nothing stays, or the next one of its number would have its events.
    if fd >= 0 { s.kqs.remove(&(fd as i64)); s.nested.remove(&(fd as i64)); }
    for list in s.kqs.values_mut() { list.retain(|k| !(matches!(k.ev.filter, READ | WRITE | SOCK | VNODE) && k.ev.ident == fd as u64)); }
}

/// Release any workloop ownership before its thread port name can be reused.
pub fn thread_exited(port: u32) {
    let mut g = state();
    if let Some(s) = g.as_mut() {
        let kqs = &mut s.kqs;
        s.owners.retain(|kq, owner| {
            if *owner != port { return true; }
            if let Some(list) = kqs.get_mut(kq) {
                redrive_request(list, *kq);
            }
            false
        });
    }
    crate::ipc::drop_thread_port(port);
}

/// A workloop change (after iDroid's apply_workloop): thread requests, and the sync waits and wakes
/// of dispatch_sync. Err(ident): wait until that sync knote is woken or deleted.
fn workloop(s: &mut State, kq: i64, e: &mut Ev) -> Result<i32, u64> {
    const SYNC_WAIT: u32 = 0x4;
    const SYNC_WAKE: u32 = 0x8;
    const INTERMEDIATE: u32 = 0x200;
    const END_OWNERSHIP: u32 = 0x20;
    if e.fflags & SYNC_IPC != 0 { return Ok(sync_ipc(s, kq, e)); }
    if e.fflags & INTERMEDIATE != 0 { return Ok(0); } // a QoS hint only
    let current = (e.ext[1] != 0).then(|| unsafe { *(e.ext[1] as *const u64) });
    let stale = current.is_some_and(|cur| cur & e.ext[2] != e.ext[3] & e.ext[2]);

    let previous = s.owners.get(&kq).copied();
    let servicer = s.serving.get(&kq).copied();
    let caller = thread::port();
    let mut owner = previous;
    if !stale && e.fflags & DISCOVER_OWNER != 0 {
        if let Some(name) = current.map(|cur| (cur as u32) & !3).filter(|&name| name != 0) {
            let Some(port) = crate::ipc::workloop_owner(name) else {
                if unsafe { super::TRACE } {
                    log(&format!("  workloop {kq:#x} caller {caller:#x} invalid owner {name:#x}: EOWNERDEAD"));
                }
                return Ok(105);
            };
            owner = (servicer != Some(port)).then_some(port);
        }
    }
    let ended = e.fflags & END_OWNERSHIP != 0 && owner == Some(caller);
    if ended { owner = None; }
    if unsafe { super::TRACE } && (stale
        || e.fflags & (DISCOVER_OWNER | END_OWNERSHIP | SYNC_WAIT | SYNC_WAKE) != 0
        || (e.fflags & REQUEST != 0 && e.ext[3] & 0xffff_fffc != 0))
    {
        let tid = unsafe { libc::gettid() };
        log(&format!(
            "  workloop ownership kq {kq:#x} ident {:#x} fflags {:#x} tid {tid} caller {caller:#x} owner {previous:#x?} -> {owner:#x?} servicer {servicer:#x?} dq_state {current:#x?} expected {:#x} mask {:#x} stale {stale} ended {ended}",
            e.ident, e.fflags, e.ext[3], e.ext[2],
        ));
    }
    if let Some(port) = owner {
        s.owners.insert(kq, port);
    } else if s.owners.remove(&kq).is_some() || ended {
        if let Some(list) = s.kqs.get_mut(&kq) { redrive_request(list, kq); }
    }

    // A stale update still applies END_OWNERSHIP, even when ESTALE is suppressed.
    if stale { return Ok(if e.fflags & IGNORE_ESTALE != 0 { 0 } else { 70 }); }
    if e.fflags & (REQUEST | SYNC_WAKE | SYNC_WAIT) == 0 { return Ok(0); } // ownership updates
    let list = s.kqs.entry(kq).or_default();
    let at = list.iter().position(|k| k.ev.filter == WORKLOOP && k.ev.ident == e.ident);
    if e.flags & EV_DELETE != 0 && e.fflags & SYNC_WAIT == 0 {
        return Ok(match at { Some(i) => { list.remove(i); wake(); 0 } None if e.fflags & SYNC_WAKE != 0 => 2, None => 0 });
    }
    let i = match at {
        Some(i) => i,
        None => {
            s.next += 1;
            list.push(Knote { ev: *e, id: s.next, enabled: false, inflight: false, triggered: false, deadline: None, period: None, exe: None, pidfd: None, edge: None, revents: 0, sock: (0, 0), file: None });
            list.len() - 1
        }
    };
    let k = &mut list[i];
    if e.fflags & REQUEST != 0 {
        k.ev = *e;
        k.enabled = true;
        // Keep the request pending while owned. Delivery checks the tracked and live owners.
        // The debounce mask need not compare the owner bits in this request's snapshot.
        k.triggered = (e.qos as u32 >> 8) & 0x3fff != 0;
        return Ok(0);
    }
    if e.fflags & SYNC_WAKE != 0 { k.triggered = true; wake(); return Ok(0); }
    if k.triggered { k.triggered = false; return Ok(0); } // woken before it waited
    Err(e.ident)
}

/// Applies one change; the error code (0 for none).
fn change(s: &mut State, kq: i64, e: Ev) -> i32 {
    // libevent asks for descriptor -1 when it starts and waits, with no end, for the error: YouTube's video loader hung there.
    if matches!(e.filter, READ | WRITE | SOCK | VNODE) && e.flags & EV_ADD != 0 && unsafe { libc::fcntl(e.ident as i32, libc::F_GETFD) } < 0 { return 9; } // EBADF
    if e.filter == READ && e.flags & EV_ADD != 0 && e.ident as i64 != kq { nest(s, e.ident as i64); }
    if e.flags & EV_ADD != 0 && matches!(e.filter, READ | WRITE | SOCK | PROC) { s.files += 1; }
    let file = if e.filter == VNODE && e.flags & EV_ADD != 0 { watch(s, e.ident as i32, e.fflags) } else { None };
    let list = s.kqs.entry(kq).or_default();
    let same = |k: &Knote| k.ev.ident == e.ident && k.ev.filter == e.filter && (e.flags & EV_UDATA_SPECIFIC == 0 || k.ev.udata == e.udata);
    let at = list.iter().position(same);
    if e.flags & EV_DELETE != 0 {
        // XNU KN_DEFERDELETE: a disabled EV_DISPATCH2 knote has its event out with the owner,
        // so a plain delete answers EINPROGRESS and the owner's EV_DELETE|EV_ENABLE drops it.
        if let Some(i) = at {
            if e.flags & 0x184 == 0x180 && !list[i].enabled && e.filter != WORKLOOP { return 36; }
        }
        return match at { Some(i) => { list.remove(i); 0 } None => 2 };
    }
    let i = match (at, e.flags & EV_ADD != 0) {
        (Some(i), _) => i,
        (None, true) => {
            // Only the stored flags lose the control bits: NOTE_TRIGGER in the adding change fires below.
            let ev = if e.filter == USER { Ev { fflags: e.fflags & 0x00ff_ffff, ..e } } else { e };
            s.next += 1;
            list.push(Knote { ev, id: s.next, enabled: true, inflight: false, triggered: false, deadline: None, period: None, exe: None, pidfd: None, edge: None, revents: 0, sock: (0, 0), file: None });
            list.len() - 1
        }
        (None, false) => return 2, // ENOENT
    };
    if e.filter == MACHPORT && e.flags & EV_ADD != 0 { crate::ipc::watch(e.ident as u32); }
    let k = &mut list[i];
    if at.is_some() && e.flags & EV_ADD != 0 {
        k.ev.udata = e.udata;
        k.ev.flags = e.flags;
        if e.filter != USER { k.ev.fflags = e.fflags; k.ev.data = e.data; }
        k.ev.ext = e.ext;
    }
    if e.flags & EV_ENABLE != 0 || e.flags & EV_ADD != 0 { k.enabled = true; }
    if e.flags & EV_DISABLE != 0 { k.enabled = false; }
    if e.filter == USER {
        let low = e.fflags & 0x00ff_ffff;
        k.ev.fflags = match e.fflags & 0xc000_0000 { 0x4000_0000 => k.ev.fflags & low, 0x8000_0000 => k.ev.fflags | low, 0xc000_0000 => low, _ => k.ev.fflags };
        if e.fflags & 0x0100_0000 != 0 { k.triggered = true; } // NOTE_TRIGGER
    }
    if e.filter == TIMER && (e.flags & EV_ADD != 0) { (k.deadline, k.period) = timer(&e); }
    if e.filter == PROC && (e.flags & EV_ADD != 0) {
        k.exe = crate::ipc::exe_of(e.ident as i32);
        if k.pidfd.is_none() {
            let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, e.ident as i32, 0) } as i32;
            if fd >= 0 {
                use std::os::fd::FromRawFd;
                let up = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 4096) };
                if up >= 0 { unsafe { libc::close(fd) }; }
                k.pidfd = Some(unsafe { std::os::fd::OwnedFd::from_raw_fd(if up >= 0 { up } else { fd }) });
            }
        }
    }
    if k.file.is_none() { k.file = file; }
    // Made anew by each EV_ADD, which tells again of what is there.
    if matches!(e.filter, READ | WRITE) && e.flags & EV_ADD != 0 { k.edge = if e.flags & EV_CLEAR != 0 { edge(&e) } else { None }; k.revents = 0; }
    if ![READ, WRITE, TIMER, MACHPORT, USER, WORKLOOP, PROC, SOCK, VNODE].contains(&e.filter) && at.is_none() && unsafe { super::TRACE } {
        log(&format!("androk: kevent filter {} on {:#x}: kept, never fires", e.filter, e.ident));
    }
    if unsafe { super::TRACE } && e.filter == MACHPORT {
        // A MACHPORT knote names a port: say which port, so a queued message can be matched to it.
        let (port, head, recv) = crate::ipc::peek(e.ident as u32);
        let (count, set, set_count) = crate::ipc::queue_info(e.ident as u32);
        log(&format!("androk: knote MACHPORT kq {kq:#x} ident {:#x} port {port} recv task {recv} queue {count} set {set} set queue {set_count} head {head} flags {:#x} fflags {:#x}", e.ident, e.flags, e.fflags));
    }
    0
}

/// The events a thread had out may fire again.
fn back(s: &mut State, mine: Vec<(i64, u64)>) {
    for (kq, id) in mine {
        if let Some(k) = s.kqs.get_mut(&home(kq)).and_then(|l| l.iter_mut().find(|k| k.id == id)) { k.inflight = false; }
    }
}

/// Whether the knote has something, and its event (data filled in).
/// The event manager lane of the workqueue (after iDroid's kevent.cpp): XNU hands knotes whose
/// qos has _PTHREAD_PRIORITY_EVENT_MANAGER_FLAG to a thread with WQ_FLAG_THREAD_EVENT_MANAGER, and
/// only that thread programs libdispatch's timers.
const MGR: i64 = -2;
fn is_manager(k: &Knote) -> bool { k.ev.qos & 0x0200_0000 != 0 }
/// The queue whose list holds a lane's knotes.
fn home(kq: i64) -> i64 { if kq == MGR { -1 } else { kq } }

/// Ports already reported as holding a message their MACHPORT knote could not take.
static BLOCKED: Mutex<Option<std::collections::HashSet<u64>>> = Mutex::new(None);

fn ready(k: &Knote, now: Instant) -> Option<Ev> {
    if !k.enabled || k.inflight {
        // A knote that has a message waiting but is not enabled (or is out with a thread) never
        // fires; say so once per port, so a stuck demand message is not silent.
        if k.ev.filter == MACHPORT && crate::ipc::pending(k.ev.ident as u32) {
            let mut g = BLOCKED.lock().unwrap_or_else(|e| e.into_inner());
            if g.get_or_insert_with(Default::default).insert(k.ev.ident) {
                log(&format!("androk: knote MACHPORT ident {:#x} has a message but is {} (flags {:#x})", k.ev.ident, if k.inflight { "out with a thread" } else { "disabled" }, k.ev.flags));
            }
        }
        return None;
    }
    if k.ev.filter == MACHPORT && !crate::ipc::pending(k.ev.ident as u32) { return None; }
    let mut e = k.ev;
    e.flags &= !(EV_ADD | EV_ENABLE | EV_RECEIPT | EV_VANISHED);
    match e.filter {
        READ | WRITE => {
            if k.revents == 0 { return None; }
            let eof = k.revents & (libc::POLLHUP | libc::POLLRDHUP) != 0;
            if eof { e.flags |= EV_EOF; }
            e.data = if e.filter == READ {
                let mut n: i32 = 0;
                unsafe { libc::ioctl(e.ident as i32, libc::FIONREAD, &mut n) };
                n.max(!eof as i32) as i64 // a listening socket has no count, an ended stream nothing
            } else { crate::net::send_space(e.ident as i32) };
        }
        SOCK => {
            if k.sock.0 & !k.sock.1 & k.ev.fflags == 0 { return None; }
            e.fflags = k.sock.0 & k.ev.fflags;
            e.data = if k.sock.0 & DISCONNECTED != 0 { 2 } else { 1 };
        }
        VNODE => {
            e.fflags = k.file.as_ref()?.news & k.ev.fflags;
            if e.fflags == 0 { return None; }
            e.data = 0;
        }
        TIMER => { if k.deadline? > now { return None; } e.data = 1; }
        USER => { if !k.triggered { return None; } }
        WORKLOOP => {
            if !k.triggered || k.ev.fflags & 1 == 0 { return None; }
            // XNU binds no servicer while a thread owns the workloop (the drain lock's owner, low
            // 32 bits of dq_state); libdispatch traps "Invalid wlh state" on one. Wait for the owner.
            if k.ev.ext[1] != 0 && unsafe { *(k.ev.ext[1] as *const u64) } & 0xffff_fffc != 0 { return None; }
        }
        MACHPORT => {}
        PROC => {
            let mut fired = 0;
            if k.ev.fflags & NOTE_EXIT != 0 && exited(k) { fired |= NOTE_EXIT; e.flags |= EV_EOF | EV_ONESHOT; }
            else if k.ev.fflags & NOTE_EXEC != 0 && crate::ipc::exe_of(e.ident as i32) != k.exe { fired |= NOTE_EXEC; }
            if fired == 0 { return None; }
            e.fflags = fired;
            e.data = 0; // shortcut: NOTE_EXITSTATUS reads 0, the real status comes from wait4
        }
        _ => return None,
    }
    Some(e)
}

/// Whether a waiter has to look at this knote now: it is ready, or waits for more than a word.
fn calls(k: &Knote, now: Instant) -> bool {
    match k.ev.filter { MACHPORT => ready(k, now).is_some(), USER | WORKLOOP => k.triggered, _ => k.enabled && !k.inflight }
}

/// Whether a process has exited: gone, or a zombie waiting for wait4.
fn proc_gone(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |s| s.rsplit(") ").next().is_some_and(|r| r.starts_with('Z') || r.starts_with('X')))
}

/// After delivery: one-shot knotes go, dispatch ones are disabled, timers rearm, clear ones reset.
fn delivered(list: &mut Vec<Knote>, i: usize, now: Instant, workq: bool) -> bool {
    let k = &mut list[i];
    let f = k.ev.flags;
    if f & EV_ONESHOT != 0 || (k.ev.filter == PROC && exited(k)) {
        // EV_DISPATCH2 (dispatch + udata specific): XNU defers the delete to the owner's EV_DELETE
        // and only disables the knote; libdispatch counts on that delete succeeding.
        if f & 0x180 == 0x180 { k.enabled = false; return false; }
        list.remove(i);
        return true;
    }
    if k.ev.filter == PROC { k.exe = crate::ipc::exe_of(k.ev.ident as i32); }
    k.sock.1 |= k.sock.0 & k.ev.fflags;
    if f & EV_DISPATCH != 0 { k.enabled = false; }
    else if workq { k.inflight = true; }
    if k.ev.filter == TIMER { k.deadline = k.period.map(|p| now + p); }
    if f & EV_CLEAR != 0 || k.ev.filter == USER || k.ev.filter == WORKLOOP { k.triggered = false; }
    if let (true, Some(f)) = (f & EV_CLEAR != 0, &mut k.file) { f.news = 0; }
    if k.edge.is_some() { k.revents = 0; }
    false
}

/// Takes up to max ready events from kq. Mach messages are received into each event's own buffer or
/// into [*buf, *buf + *left).
fn collect(s: &mut State, kq: i64, max: usize, buf: &mut u64, left: &mut u64, workq: bool) -> Vec<(Ev, u64)> {
    let now = Instant::now();
    let mut out = Vec::new();
    // MGR: the workqueue's event manager knotes (qos with the manager flag), for the manager thread only.
    let lane = match kq { MGR => Some(true), -1 if workq => Some(false), _ => None };
    let kq = home(kq);
    refresh(s, &[kq]);
    let Some(list) = s.kqs.get_mut(&kq) else { return out };
    let mut i = 0;
    while i < list.len() && out.len() < max {
        if lane.is_some_and(|m| is_manager(&list[i]) != m) { i += 1; continue; }
        let Some(mut e) = ready(&list[i], now) else { i += 1; continue };
        if e.filter == MACHPORT && e.fflags & 0x2 != 0 { // MACH_RCV_MSG
            let (at, cap) = if e.ext[0] != 0 { (e.ext[0], e.ext[1]) } else { (*buf, *left) };
            let (r, used, on) = crate::ipc::receive_into(e.ident as u32, at, cap.min(u32::MAX as u64) as u32, e.fflags as u64);
            if r == 0x1000_4003 { i += 1; continue; } // taken by someone else meanwhile
            if r != 0 && r != 0x1000_4004 { log(&format!("androk: kevent receive on {:#x}: {r:#x}", e.ident)); }
            // As XNU: ext[1] is the message's own size; libdispatch finds the trailer right after it.
            // MACH_RCV_TOO_LARGE: ext[1] the size needed, data the port (MACH_RCV_LARGE_IDENTITY).
            let size = match r { 0 => unsafe { *((at + 4) as *const u32) }, 0x1000_4004 => used, _ => 0 };
            e.ext[0] = if r == 0 { at } else { 0 };
            e.ext[1] = size as u64;
            e.fflags = r as u32;
            e.data = if r == 0x1000_4004 { on as i64 } else { 0 };
            if r == 0 && at == *buf { let u = (used as u64 + 15) & !15; *buf += u; *left = left.saturating_sub(u); }
        } else if e.filter == MACHPORT {
            e.fflags = 0; // no receive asked (a peek): fflags is the receive's result, so none
        }
        if unsafe { super::TRACE } && e.filter == MACHPORT {
            let (port, head, recv) = crate::ipc::peek(e.ident as u32);
            log(&format!("androk: knote MACHPORT fires kq {kq:#x} ident {:#x} port {port} recv task {recv} head {head} sfflags {:#x}", e.ident, list[i].ev.fflags));
        }
        let id = list[i].id;
        out.push((e, id));
        if !delivered(list, i, now, workq) { i += 1; }
    }
    out
}

/// kevent(363), kevent64(369), kevent_qos(374), kevent_id(375).
pub fn kevent(n: u64, a: [u64; 8]) -> Result<u64, i32> {
    let size = layout(n);
    let flags = match n { 363 => 0, 369 => a[5], _ => a[7] };
    let workq = n == 374 && a[0] as i32 == -1 || flags & WORKQ != 0;
    let kq: i64 = if n == 375 { a[0] as i64 } else if workq { -1 } else { a[0] as i32 as i64 };
    let mut g = state();
    {
        let s = g.get_or_insert_with(State::default);
        if n == 375 { s.loops.insert(kq); }
        if (workq || n == 375) && !s.poller { s.poller = true; std::thread::spawn(poller); }
    }
    // Changes, with receipts or errors in the event list.
    let mut out = 0u64;
    let room = a[4];
    let mut look = false;
    for i in 0..a[2] {
        let mut e = read(n, a[1] + i * size);
        if unsafe { super::TRACE } { log(&format!("  change kq {kq:#x} ident {:#x} filter {} flags {:#x} fflags {:#x} qos {:#x} ext {:x?}", e.ident, e.filter, e.flags, e.fflags, e.qos, e.ext)); }
        let s = g.as_mut().unwrap();
        let err = if e.filter == WORKLOOP {
            let result = workloop(s, kq, &mut e);
            if unsafe { super::TRACE } { log(&format!("  workloop {kq:#x} ident {:#x} result {result:?}", e.ident)); }
            match result {
                Ok(err) => err,
                Err(ident) => {
                    // dispatch_sync: wait for the owner's SYNC_WAKE, or for the knote to go.
                    super::sys::WAIT.with(|c| c.set(Some(super::sys::WaitDetails::Workloop { kq, ident })));
                    drop(g);
                    let mut g2;
                    loop {
                        let seen = crate::ipc::events().load(Acquire);
                        g2 = state();
                        let s2 = g2.as_mut().unwrap();
                        let list = s2.kqs.entry(kq).or_default();
                        match list.iter().position(|k| k.ev.filter == WORKLOOP && k.ev.ident == ident) {
                            None => break,
                            // Woken: the knote stays until its thread deletes it (SYNC_WAKE | EV_DELETE).
                            Some(i) if list[i].triggered => { list[i].triggered = false; break; }
                            Some(_) => { drop(g2); crate::shm::wait(crate::ipc::events(), seen, Some(LONGEST)); }
                        }
                    }
                    if unsafe { super::TRACE } {
                        let tid = unsafe { libc::gettid() };
                        log(&format!("  workloop sync resumed kq {kq:#x} ident {ident:#x} tid {tid}"));
                    }
                    g = g2;
                    0
                }
            }
        } else {
            let err = change(s, kq, e);
            // A Mach knote is mostly put back to wait for its next message, which tells the waiters itself.
            look |= !matches!(e.filter, MACHPORT | USER) || s.kqs.get(&kq).is_some_and(|l| l.iter().any(|k| k.ev.filter == e.filter && k.ev.ident == e.ident && calls(k, Instant::now())));
            err
        };
        look |= e.filter == WORKLOOP;
        if (e.flags & EV_RECEIPT != 0 || err != 0) && out < room && !(flags & ERROR_EVENTS != 0 && err == 0) {
            let mut r = e;
            r.flags |= EV_ERROR;
            r.data = err as i64;
            write(n, a[3] + out * size, &r);
            out += 1;
        } else if err != 0 {
            return Err(err);
        }
    }
    let told = tell(g.as_mut().unwrap(), kq);
    // The poller leaves out a workloop that a thread serves, and `returned` has it look then.
    let served = n == 375 && g.as_ref().unwrap().serving.contains_key(&kq);
    drop(g);
    if look && !served || told { wake(); }
    if n == 375 {
        // As XNU's kevent_internal: with KEVENT_FLAG_ERROR_EVENTS (libdispatch's flush, 0x403) only
        // change errors come back; without it and with events and room asked for (the workloop's
        // event poll, 0x20401) the kqueue is scanned and ready events are returned at once.
        if out > 0 || flags & ERROR_EVENTS != 0 || room == 0 { return Ok(out); }
        let mut g = state();
        // No serving or ownership gate: any thread bound to this workloop may poll its events.
        let (mut buf, mut left) = (0, 0);
        let got = collect(g.as_mut().unwrap(), kq, room as usize, &mut buf, &mut left, false);
        if !got.is_empty() {
            for (i, (e, _)) in got.iter().enumerate() { write(375, a[3] + i as u64 * size, e); }
            return Ok(got.len() as u64);
        }
        return Ok(0);
    }
    if out > 0 || flags & ERROR_EVENTS != 0 || room == 0 || workq { return Ok(out); }
    // Wait for events, until the timeout (kevent, kevent64) or at once with KEVENT_FLAG_IMMEDIATE.
    let ts = match n { 363 => a[5], 369 => a[6], _ => 0 };
    let end = if flags & IMMEDIATE != 0 { Some(Instant::now()) } else if ts != 0 {
        let t = unsafe { *(ts as *const [i64; 2]) };
        Some(Instant::now() + Duration::new(t[0].max(0) as u64, t[1].clamp(0, 999_999_999) as u32))
    } else { None };
    let (mut buf, mut left) = if n == 374 && a[5] != 0 && a[6] != 0 { unsafe { (*(a[5] as *const u64), *(a[6] as *const u64)) } } else { (0, 0) };
    let mut quiet = 0;
    loop {
        let seen = crate::ipc::events().load(Acquire);
        let mut g = state();
        let got = collect(g.as_mut().unwrap(), kq, room as usize, &mut buf, &mut left, false);
        if tell(g.as_mut().unwrap(), kq) { wake(); }
        if !got.is_empty() {
            for (i, (e, _)) in got.iter().enumerate() { write(n, a[3] + i as u64 * size, e); }
            if n == 374 && a[6] != 0 { unsafe { *(a[6] as *mut u64) = left }; }
            return Ok(got.len() as u64);
        }
        let left = end.map(|e| e.saturating_duration_since(Instant::now()));
        if left == Some(Duration::ZERO) { return Ok(0); }
        let (fds, most) = wait_on(g.as_ref().unwrap().kqs.get(&kq).into_iter(), false, quiet);
        drop(g);
        sleep(seen, (fds, left.map_or(most, |l| most.min(l))));
        if super::signal::waiting() { return Err(4); }
        quiet = if crate::ipc::events().load(Acquire) == seen { quiet + 1 } else { 0 };
    }
}

/// The queues the poller may serve now.
fn free(s: &State) -> Vec<i64> {
    let mut kqs: Vec<i64> = s.loops.iter().copied().filter(|k| !s.serving.contains_key(k) && !s.owners.contains_key(k)).collect();
    kqs.push(-1);
    if !s.serving.contains_key(&MGR) { kqs.push(MGR); }
    kqs
}
/// Those of them with something ready. A workloop that waits for nothing any more is forgotten until it is named again:
/// each wake looks at all of them, and libdispatch makes a new one for every connection. `fds`: their descriptors are asked too.
fn look(s: &mut State, fds: bool) -> Vec<i64> {
    let (kqs, serving, owners) = (&mut s.kqs, &s.serving, &s.owners);
    s.loops.retain(|kq| {
        let used = serving.contains_key(kq) || owners.contains_key(kq) || kqs.get(kq).is_some_and(|l| !l.is_empty());
        if !used { kqs.remove(kq); }
        used
    });
    let mut kqs = free(s);
    if fds { refresh(s, &kqs[..kqs.iter().position(|k| *k == MGR).unwrap_or(kqs.len())]); }
    let now = Instant::now();
    kqs.retain(|&kq| {
        let lane = match kq { MGR => Some(true), -1 => Some(false), _ => None };
        s.kqs.get(&home(kq)).is_some_and(|l| l.iter().any(|k| lane.is_none_or(|m| is_manager(k) == m) && ready(k, now).is_some()))
    });
    kqs
}

/// The workqueue's queue and the workloops: ready events (or a workloop's thread request) start
/// kevent threads.
fn poller() {
    super::thread::helper();
    let (mut quiet, mut untold) = (0, false);
    let mut fds: Option<std::sync::Arc<Fds>> = None; // most programs' queues have no descriptor
    // The set given to `fds` and State::files then; whether to ask the descriptors: they told, or nothing did for long.
    let (mut set, mut files, mut ask, mut asked) = (Vec::new(), 0, true, Instant::now());
    loop {
        let seen = crate::ipc::events().load(Acquire);
        let told = fds.as_ref().is_some_and(|f| f.fired.swap(false, Acquire));
        let mut g = state();
        let s = g.as_mut().unwrap();
        if ask || told { asked = Instant::now(); }
        let kqs = look(s, ask || told);
        if told { set.clear(); files = u64::MAX; } // it waits for none until it is given them again
        // Every queue with something ready gets its turn: one whose events vanish before they are
        // collected must not keep the others (the workqueue's among them) waiting.
        let mut started = false;
        for &kq in &kqs {
            let Some((stack, list, data)) = thread::kevent_stack() else { break };
            let (mut buf, mut left) = (data, list - 16 - data);
            let got = collect(s, kq, 16, &mut buf, &mut left, true);
            if got.is_empty() {
                thread::free_stack(stack);
            } else {
                for (i, (e, _)) in got.iter().enumerate() { write(374, list + i as u64 * 72, e); }
                if unsafe { super::TRACE } { log(&format!("  thread for kq {kq:#x}: {:x?}", got.iter().map(|(e, _)| (e.ident, e.filter)).collect::<Vec<_>>())); }
                let ids: Vec<(i64, u64)> = got.iter().map(|(_, id)| (kq, *id)).collect();
                let n = got.len() as u64;
                let mut flags = 0x0008_0000; // KEVENT
                if kq == MGR {
                    flags |= 0x0010_0000; // EVENT_MANAGER: one at a time
                    s.serving.insert(kq, 0);
                } else if kq != -1 {
                    flags |= 0x0040_0000; // WORKLOOP: the workloop's id sits just before the list
                    unsafe { *((list - 8) as *mut i64) = kq };
                    s.serving.insert(kq, 0);
                }
                // The priority libdispatch asked the workloop's thread for.
                let pp = got.iter().find(|(e, _)| e.filter == WORKLOOP && e.fflags & REQUEST != 0).map_or(0, |(e, _)| e.qos as u32 as u64);
                thread::start_kevent(stack, list, n, flags, pp, Box::new(move || {
                    if kq != -1 && kq != MGR {
                        if let Some(s) = state().as_mut() { s.serving.insert(kq, thread::port()); }
                    }
                    MINE.with(|m| *m.borrow_mut() = ids);
                    LOOP.with(|l| l.set(if kq == -1 { 0 } else { kq }));
                }));
                started = true;
            }
        }
        if started {
            if untold { log(&format!("androk: found work nobody told of, {:?} at most late", longest(quiet - 1))); }
            (quiet, untold) = (0, false);
            continue;
        }
        let (want, most) = wait_on(free(s).iter().filter(|k| **k != MGR).filter_map(|k| s.kqs.get(k)), s.serving.contains_key(&MGR), quiet);
        let now: Vec<(i32, i16)> = want.iter().map(|p| (p.fd, p.events)).collect();
        let new = now != set || files != s.files;
        (set, files) = (now, s.files);
        drop(g);
        if (new && (fds.is_some() || !want.is_empty()) || fds.as_ref().is_some_and(|f| f.gone.load(Acquire))) && !fds.as_ref().is_some_and(|f| f.arm(want.clone())) {
            if let Some(f) = &fds { f.gone.store(true, Release); } // its thread ends when it looks up next
            fds.insert(Fds::new()).arm(want);
        }
        let whole = Instant::now();
        crate::shm::wait(crate::ipc::events(), seen, Some(most));
        let same = crate::ipc::events().load(Acquire) == seen;
        // Not after each short wait, a workloop's for its owner: launchd asked its hundred programs' descriptors 200 times a second.
        ask = same && asked.elapsed() >= LONGEST;
        untold = same && most == longest(quiet) && whole.elapsed() >= most;
        quiet = if same { quiet + 1 } else { 0 };
    }
}

/// Record the owners and servicers at the same time as the phone's thread dump.
pub fn dump_ownership() {
    let Ok(g) = STATE.try_lock() else { return log("androk: workloop state is locked") };
    let Some(s) = g.as_ref() else { return };
    log(&format!("androk: workloop owners {:x?}, servicers {:x?}", s.owners, s.serving));
    let now = Instant::now();
    for (kq, k) in s.kqs.iter().flat_map(|(q, l)| l.iter().map(move |k| (q, k))).filter(|(_, k)| matches!(k.ev.filter, TIMER | USER) || k.ev.filter == MACHPORT && crate::ipc::pending(k.ev.ident as u32)) {
        let due = k.deadline.map(|d| d.saturating_duration_since(now).as_millis() as i64 - now.saturating_duration_since(d).as_millis() as i64);
        log(&format!("androk:   kq {kq:#x} filter {} ident {:#x} flags {:#x} qos {:#x} due in {due:?} ms, enabled {} out {} triggered {}", k.ev.filter, k.ev.ident, k.ev.flags, k.ev.qos, k.enabled, k.inflight, k.triggered));
    }
}

/// The timeout dump: every knote, and for Mach ports what their queue holds.
pub fn dump() {
    let Ok(g) = STATE.try_lock() else { return log("androk: kevent state is locked") };
    let Some(s) = g.as_ref() else { return };
    for (kq, list) in &s.kqs {
        for k in list {
            let port = if k.ev.filter == MACHPORT { format!(" port {:?} queue {:?}", crate::ipc::peek(k.ev.ident as u32), crate::ipc::queue_info(k.ev.ident as u32)) } else { String::new() };
            log(&format!("androk: knote kq {kq:#x} ident {:#x} filter {} flags {:#x} enabled {} inflight {}{port}", k.ev.ident, k.ev.filter, k.ev.flags, k.enabled, k.inflight));
        }
    }
    for (&(kq, name), knote) in &s.sync_ipc {
        log(&format!("androk: sync IPC knote kq {kq:#x} name {name:#x} port {} value {:#x}", knote.port, knote.value));
    }
    log(&format!("androk: kevent serving {:?}, loops {:?}, poller {}", s.serving, s.loops, s.poller));
}

/// A kevent thread returns (WQOPS_THREAD_KEVENT_RETURN): its changes, then its knotes are free again.
pub fn returned(changes: u64, n: u64) {
    let mut g = state();
    let s = g.get_or_insert_with(State::default);
    let kq = LOOP.with(|l| l.replace(0));
    let serving = kq;
    let kq = if kq == 0 { -1 } else { home(kq) };
    let mut changed = false;
    for i in 0..n.min(64) {
        let mut e = read(374, changes + i * 72);
        changed |= !matches!(e.filter, MACHPORT | USER);
        if unsafe { super::TRACE } { log(&format!("  return change kq {kq:#x} ident {:#x} filter {} flags {:#x} fflags {:#x}", e.ident, e.filter, e.flags, e.fflags)); }
        // shortcut: a sync wait among a returning thread's changes does not wait (it is leaving).
        if e.filter == WORKLOOP {
            let result = workloop(s, kq, &mut e);
            if unsafe { super::TRACE } {
                log(&format!("  return workloop {kq:#x} ident {:#x} ext {:x?} result {result:?}", e.ident, e.ext));
            }
        } else {
            change(s, kq, e);
        }
    }
    s.serving.remove(&serving);
    back(s, MINE.with(|m| std::mem::take(&mut *m.borrow_mut())));
    // The poller left this queue out while the thread had it.
    let now = Instant::now();
    let look = changed || s.kqs.get(&kq).is_some_and(|l| l.iter().any(|k| calls(k, now)));
    drop(g);
    if look { wake(); }
}

#[cfg(test)]
mod proc_tests {
    /// As libevent's kq_init: one EV_ADD of descriptor -1, room for events, no timeout.
    #[test]
    fn a_descriptor_that_is_not_open_comes_back_as_an_error() {
        use super::*;
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let (kq, mut out) = (queue(), [0u64; 8]);
        let ask = [u64::MAX, READ as u16 as u64 | (EV_ADD as u64) << 16, 0, 0];
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send((kevent(363, [kq as u64, ask.as_ptr() as u64, 1, out.as_mut_ptr() as u64, 2, 0, 0, 0]), out)));
        let (n, out) = rx.recv_timeout(Duration::from_secs(5)).expect("it waits");
        assert_eq!((n, out[0], out[2]), (Ok(1), u64::MAX, 9));
        assert_ne!(out[1] as u32 >> 16 & EV_ERROR as u32, 0);
    }

    #[test]
    fn proc_gone_sees_live_and_exited() {
        assert!(!super::proc_gone(std::process::id() as i32));
        let mut c = std::process::Command::new("true").spawn().unwrap();
        let pid = c.id() as i32;
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(super::proc_gone(pid)); // a zombie until reaped
        c.wait().unwrap();
        assert!(super::proc_gone(pid));
    }

    #[test]
    fn a_wait_ends_with_its_process_or_a_raise() {
        use super::*;
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let mut c = std::process::Command::new("sleep").arg("0.05").spawn().unwrap();
        let mut s = State::default();
        assert_eq!(change(&mut s, 9, Ev { ident: c.id() as u64, filter: PROC, flags: EV_ADD, fflags: NOTE_EXIT, ..Ev::default() }), 0);
        let (mut buf, mut left) = (0, 0);
        assert!(collect(&mut s, 9, 1, &mut buf, &mut left, false).is_empty());
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(5) {
            let seen = crate::ipc::events().load(Acquire);
            if collect(&mut s, 9, 1, &mut buf, &mut left, false).len() == 1 { break; }
            sleep(seen, wait_on(s.kqs.values(), false, 0));
        }
        assert!(t.elapsed() < Duration::from_millis(1000));
        c.wait().unwrap();
        // With a descriptor in the wait, the bridge carries the raise.
        let (seen, t) = (crate::ipc::events().load(Acquire), Instant::now());
        std::thread::spawn(|| { std::thread::sleep(Duration::from_millis(50)); wake(); });
        let quiet = unsafe { libc::eventfd(0, 0) };
        sleep(seen, (vec![libc::pollfd { fd: quiet, events: libc::POLLIN, revents: 0 }], Duration::from_secs(5)));
        assert!(t.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn the_pollers_descriptors_tell_once_for_each_set() {
        use super::*;
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let told = |f: &Fds, ms: u64| { let t = Instant::now(); while t.elapsed() < Duration::from_millis(ms) { if f.fired.swap(false, Acquire) { return true; } std::thread::sleep(Duration::from_millis(1)); } false };
        let (f, data) = (Fds::new(), unsafe { libc::eventfd(0, libc::EFD_NONBLOCK) });
        let set = || vec![libc::pollfd { fd: data, events: libc::POLLIN, revents: 0 }];
        assert!(f.arm(set()));
        assert!(!told(&f, 50));
        let seen = crate::ipc::events().load(Acquire);
        unsafe { libc::eventfd_write(data, 1) };
        assert!(told(&f, 1000));
        assert_ne!(crate::ipc::events().load(Acquire), seen);
        assert!(!told(&f, 50)); // ready still, and told
        assert!(f.arm(set()));
        assert!(told(&f, 1000));
        unsafe { libc::eventfd_read(data, &mut 0) };
        assert!(f.arm(set()));
        assert!(!told(&f, 50));
        // The guest closed its descriptor: it says so at the next set.
        unsafe { libc::close(f.kick) };
        assert!(!f.arm(set()));
        f.gone.store(true, Release);
    }
}

#[cfg(test)]
mod workloop_tests {
    use super::*;

    #[test]
    fn a_kqueue_can_be_waited_for() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let (inner, outer) = (queue(), queue());
        let mut out = [0u64; 9];
        // kevent_qos(kq, changes, how many, events, room, ..); `at`: a time limit is kevent's alone.
        let add = |kq: i64, e: Ev| { let mut b = [0u64; 9]; write(374, b.as_mut_ptr() as u64, &e); assert_eq!(kevent(374, [kq as u64, b.as_ptr() as u64, 1, 0, 0, 0, 0, 0]), Ok(0)); };
        let mut wait = |kq: i64, ms: i64| { let t = [0, ms * 1_000_000]; kevent(363, [kq as u64, 0, 0, out.as_mut_ptr() as u64, 1, t.as_ptr() as u64, 0, 0]).map(|n| (n, out[0])) };
        let readable = || { waited([inner as i32]); unsafe { libc::poll(&mut libc::pollfd { fd: inner as i32, events: libc::POLLIN, revents: 0 }, 1, 0) } };
        let poke = move || add(inner, Ev { ident: 1, filter: USER, fflags: 0x0100_0000, ..Ev::default() });
        add(inner, Ev { ident: 1, filter: USER, flags: EV_ADD | EV_CLEAR, ..Ev::default() });
        add(outer, Ev { ident: inner as u64, filter: READ, flags: EV_ADD, ..Ev::default() });
        for _ in 0..3 {
            assert_eq!(wait(outer, 0).map(|r| r.0), Ok(0));
            let t = Instant::now();
            let other = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(30)); poke() });
            assert_eq!(wait(outer, 5000), Ok((1, inner as u64)));
            assert!(t.elapsed() < Duration::from_secs(1));
            other.join().unwrap();
            assert_eq!((wait(outer, 0), readable()), (Ok((1, inner as u64)), 1)); // until it is read
            assert_eq!(wait(inner, 0), Ok((1, 1)));
            assert_eq!(readable(), 0);
        }
        // A timer of the inner one, which nobody announces.
        add(inner, Ev { ident: 7, filter: TIMER, flags: EV_ADD | 0x10, data: 30, ..Ev::default() });
        assert_eq!(wait(outer, 5000), Ok((1, inner as u64)));
        // Closed: its number begins anew.
        closed(inner as i32);
        assert!(!state().as_ref().unwrap().kqs.contains_key(&inner));
        closed(outer as i32);
        unsafe { libc::close(inner as i32); libc::close(outer as i32); }
    }

    #[test]
    fn a_user_event_added_with_its_trigger_fires_once() {
        // identityservicesd stops a thread so and joins it; without the trigger it never came up.
        let mut s = State::default();
        assert_eq!(change(&mut s, 9, Ev { ident: 1, filter: USER, flags: EV_ADD | 0x20, fflags: 0x0100_0000, ..Ev::default() }), 0);
        let (mut buf, mut left) = (0, 0);
        let got = collect(&mut s, 9, 1, &mut buf, &mut left, false);
        assert_eq!(got.iter().map(|(e, _)| (e.ident, e.filter, e.fflags)).collect::<Vec<_>>(), [(1, USER, 0)]);
        assert!(collect(&mut s, 9, 1, &mut buf, &mut left, false).is_empty());
    }

    #[test]
    fn the_manager_comes_each_time_it_is_poked() {
        // libdispatch pokes it for every timer of a global queue; it came once, and dispatch_after never ran again.
        let mut s = State::default();
        change(&mut s, -1, Ev { ident: 1, filter: USER, flags: EV_ADD | EV_CLEAR, qos: 0x0200_0000, ..Ev::default() });
        for _ in 0..3 {
            change(&mut s, -1, Ev { ident: 1, filter: USER, fflags: 0x0100_0000, ..Ev::default() });
            assert!(collect(&mut s, -1, 16, &mut 0, &mut 0, true).is_empty()); // no other thread may take it
            let got = collect(&mut s, MGR, 16, &mut 0, &mut 0, true);
            assert_eq!(got.len(), 1);
            back(&mut s, got.iter().map(|(_, id)| (MGR, *id)).collect());
        }
    }

    /// Network.framework's knote on a TCP socket: nothing before the connect, then each state once.
    #[test]
    fn a_descriptor_with_ev_clear_tells_each_arrival_once() {
        use std::{io::{Read, Write}, os::fd::AsRawFd};
        let (mut a, mut b) = std::os::unix::net::UnixStream::pair().unwrap();
        let mut s = State::default();
        let add = |s: &mut State, filter| assert_eq!(change(s, 9, Ev { ident: a.as_raw_fd() as u64, filter, flags: EV_ADD | EV_CLEAR, ..Ev::default() }), 0);
        add(&mut s, READ);
        add(&mut s, WRITE);
        let got = |s: &mut State| collect(s, 9, 8, &mut 0, &mut 0, false).iter().map(|(e, _)| (e.filter, if e.filter == READ { e.data } else { 0 })).collect::<Vec<_>>();
        assert_eq!(got(&mut s), [(WRITE, 0)]);
        assert!(got(&mut s).is_empty()); // still writable, and told
        b.write_all(b"four").unwrap();
        assert_eq!(got(&mut s), [(READ, 4)]);
        assert!(got(&mut s).is_empty()); // not read, and told
        b.write_all(b"two").unwrap();
        assert_eq!(got(&mut s), [(READ, 7)]);
        b.write_all(b"x").unwrap();
        (&a).read_exact(&mut [0; 8]).unwrap();
        assert!(got(&mut s).is_empty()); // came, and is gone
        b.write_all(b"y").unwrap();
        got(&mut s);
        add(&mut s, READ);
        assert_eq!(got(&mut s), [(READ, 1)]); // added again: told again
        drop(b);
        assert_eq!(got(&mut s), [(READ, 1), (WRITE, 0)]);
        a.flush().unwrap();
    }

    #[test]
    fn a_closed_port_does_not_end_a_datagram_socket() {
        let to = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap(); // closed again
        let a = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        a.connect(to).unwrap();
        a.send(b"x").unwrap();
        use std::os::fd::AsRawFd;
        let mut p = libc::pollfd { fd: a.as_raw_fd(), events: libc::POLLIN | libc::POLLOUT, revents: 0 };
        for _ in 0..100 { unsafe { libc::poll(&mut p, 1, 0) }; if p.revents & libc::POLLERR != 0 { break; } std::thread::sleep(Duration::from_millis(10)); }
        assert!(p.revents & libc::POLLERR != 0 && datagram(p.fd));
        assert_eq!((come_to(p.revents, true), come_to(p.revents, false)), (CONNECTED, DISCONNECTED | READ_CLOSED | WRITE_CLOSED));
        // Once that is told nobody asks poll again: the error is still there, and it would answer for ever.
        let knote = |told| Knote { ev: Ev { ident: p.fd as u64, filter: SOCK, fflags: READ_CLOSED, ..Default::default() }, id: 1, enabled: true, inflight: false, triggered: false, deadline: None, period: None, exe: None, pidfd: None, edge: None, revents: 0, sock: (told, 0), file: None };
        assert_eq!((source(&knote(0)).is_some(), source(&knote(CONNECTED)).is_some()), (true, false));
    }

    #[test]
    fn a_socket_tells_each_state_once() {
        use std::io::Write;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let fd = crate::net::socket(2, libc::SOCK_STREAM, 0).unwrap() as i32;
        let mut s = State::default();
        for (filter, fflags) in [(SOCK, READ_CLOSED | CONNECTED | DISCONNECTED), (READ, 0), (WRITE, 0)] {
            assert_eq!(change(&mut s, 9, Ev { ident: fd as u64, filter, flags: EV_ADD, fflags, ..Ev::default() }), 0);
        }
        let mut got = |fd_ready: bool| {
            if fd_ready { unsafe { libc::poll(&mut libc::pollfd { fd, events: libc::POLLIN | libc::POLLRDHUP, revents: 0 }, 1, 2000) }; }
            collect(&mut s, 9, 8, &mut 0, &mut 0, false).iter().map(|(e, _)| (e.filter, e.flags & EV_EOF, e.fflags, e.data)).collect::<Vec<_>>()
        };
        assert!(got(false).is_empty()); // Linux would say: writable and hung up
        let to: libc::sockaddr_in = libc::sockaddr_in { sin_family: 2, sin_port: l.local_addr().unwrap().port().to_be(), sin_addr: libc::in_addr { s_addr: u32::from_ne_bytes([127, 0, 0, 1]) }, sin_zero: [0; 8] };
        assert_eq!(unsafe { libc::connect(fd, &to as *const _ as _, 16) }, 0);
        crate::net::started(fd);
        let (mut peer, _) = l.accept().unwrap();
        let first = got(false);
        assert_eq!((first.len(), first[0], first[1].0), (2, (SOCK, 0, CONNECTED, 1), WRITE));
        assert!(first[1].3 > 1000); // room to send
        peer.write_all(b"four").unwrap();
        assert_eq!(got(true).iter().filter(|e| e.0 != WRITE).collect::<Vec<_>>(), [&(READ, 0, 0, 4)]);
        peer.shutdown(std::net::Shutdown::Write).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(got(true)[..2], [(SOCK, 0, CONNECTED | READ_CLOSED, 1), (READ, EV_EOF, 0, 4)]);
        let mut b = [0u8; 8];
        assert_eq!(unsafe { libc::read(fd, b.as_mut_ptr() as _, 8) }, 4);
        assert_eq!(got(true)[0], (READ, EV_EOF, 0, 0)); // the end, and not once more that the peer is done
        crate::net::closed(fd);
        unsafe { libc::close(fd) };
    }

    #[test]
    fn a_file_tells_what_came_to_it() {
        use std::os::fd::AsRawFd;
        let dir = std::env::temp_dir().join(format!("androk-vnode-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a"), b"one").unwrap();
        let (file, folder) = (std::fs::File::open(dir.join("a")).unwrap(), std::fs::File::open(&dir).unwrap());
        let mut s = State::default(); // its queues' numbers are no file's here: drop_fd would drop the queue too
        for (kq, f) in [(8008, &file), (9009, &file), (9009, &folder)] {
            assert_eq!(change(&mut s, kq, Ev { ident: f.as_raw_fd() as u64, filter: VNODE, flags: EV_ADD | EV_CLEAR, fflags: 0x3f, ..Ev::default() }), 0);
        }
        let mut told = |kq: i64| collect(&mut s, kq, 8, &mut 0, &mut 0, false).iter().map(|(e, _)| (e.ident as i32, e.fflags)).collect::<Vec<_>>();
        let (a, d) = (file.as_raw_fd(), folder.as_raw_fd());
        assert!(told(9009).is_empty());
        std::fs::write(dir.join("a"), b"longer").unwrap(); // cut to nothing, then written: nothing to the folder
        assert_eq!(told(9009), [(a, WRITTEN | EXTENDED)]);
        assert!(told(9009).is_empty());
        assert_eq!(told(8008), [(a, WRITTEN | EXTENDED)]); // the other queue's knote, of the same watch
        std::fs::create_dir(dir.join("b")).unwrap();
        assert_eq!(told(9009), [(d, WRITTEN | LINK)]);
        std::fs::rename(dir.join("a"), dir.join("c")).unwrap();
        assert_eq!(told(9009), [(a, RENAMED), (d, WRITTEN)]);
        std::fs::remove_file(dir.join("c")).unwrap();
        assert_eq!(told(9009), [(a, DELETED | LINK), (d, WRITTEN)]);
        drop_fd(&mut s, a);
        assert_eq!((s.kqs[&8008].len(), s.kqs[&9009].len()), (0, 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn close_drops_the_descriptors_knotes_only() {
        let mut s = State::default();
        let k = |ident, filter| Knote { ev: Ev { ident, filter, ..Ev::default() }, id: 0, enabled: true, inflight: false, triggered: false, deadline: None, period: None, exe: None, pidfd: None, edge: None, revents: 0, sock: (0, 0), file: None };
        s.kqs.insert(9, vec![k(5, READ), k(5, WRITE), k(6, READ), k(5, TIMER)]);
        drop_fd(&mut s, 5);
        assert_eq!(s.kqs[&9].iter().map(|k| (k.ev.ident, k.ev.filter)).collect::<Vec<_>>(), [(6, READ), (5, TIMER)]);
    }

    #[test]
    fn request_with_owner_in_snapshot_stays_pending_until_live_unlock() {
        let mut state = State::default();
        let kq = 0x1000;
        let owner = u64::from(crate::ipc::THREAD);
        let dq_state = std::cell::Cell::new(owner);
        let mut request = Ev {
            ident: kq as u64,
            filter: WORKLOOP,
            flags: EV_ADD | EV_ENABLE,
            fflags: REQUEST,
            qos: 0x800,
            ext: [0, dq_state.as_ptr() as u64, 1, owner],
            ..Ev::default()
        };

        assert_eq!(workloop(&mut state, kq, &mut request), Ok(0));
        let knote = &state.kqs[&kq][0];
        assert!(ready(knote, Instant::now()).is_none());

        // The owner bits clear without a second kevent or END_OWNERSHIP notification.
        dq_state.set(owner & 3);
        assert!(ready(knote, Instant::now()).is_some());
    }
}

#[cfg(test)]
mod machport_tests {
    use super::*;

    /// launchd's demand knotes are EVFILT_MACHPORT with MACH_RCV_SYNC_PEEK: the knote must fire when
    /// a client sends the bootstrap demand message to the service port, or the job never starts.
    #[test]
    fn peek_knote_fires_when_a_message_arrives() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let mut state = State::default();
        let (kq, port) = (0x1000, crate::ipc::new_port());
        let peek = Ev {
            ident: port as u64,
            filter: MACHPORT,
            flags: EV_ADD | EV_ENABLE | EV_DISPATCH | EV_UDATA_SPECIFIC | EV_VANISHED,
            fflags: 0x8000, // MACH_RCV_SYNC_PEEK
            qos: 0x8000_08ffu32 as i32,
            ..Ev::default()
        };
        assert_eq!(change(&mut state, kq, peek), 0);
        assert!(ready(&state.kqs[&kq][0], Instant::now()).is_none()); // nothing queued yet

        // The demand message a client sends to the service port: header, then "w00t".
        let mut msg = [0u32; 13];
        msg[..6].copy_from_slice(&[19, 52, port, 0, 0, 0x7730_3074]);
        assert_eq!(crate::ipc::mach_msg([msg.as_mut_ptr() as u64, 1, 52, 0, 0, 0, 0, 0]), 0);

        let fired = ready(&state.kqs[&kq][0], Instant::now()).expect("the peek knote must fire");
        assert_eq!((fired.ident, fired.filter), (port as u64, MACHPORT));
        // A peek keeps MACH_RCV_SYNC_PEEK in its fflags; collect() is what hands the guest an event
        // with fflags 0 (nothing was received, so there is no receive result to report).
        assert_eq!(fired.fflags, 0x8000);
    }

    /// The workloop's event poll (kevent_id, flags 0x20401 = WORKLOOP|DYNAMIC_KQ_MUST_EXIST|IMMEDIATE)
    /// must scan and return ready events, as XNU's kevent_internal does when ERROR_EVENTS is clear
    /// and nevents > 0. launchd adds its demand knotes while the workloop has a servicer (a worker
    /// thread is busy in userspace); the poller skips a loop it is serving, so only this path can
    /// deliver the peek event before libdispatch deletes the source.
    #[test]
    fn kevent_id_poll_returns_ready_events() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let kq = 0x2000u64;
        let port = crate::ipc::new_port();
        {
            let mut g = state();
            let s = g.get_or_insert_with(State::default);
            s.loops.insert(kq as i64);
            // A servicer for the loop, as the poller sets while a kevent thread is out.
            s.serving.insert(kq as i64, 0);
        }
        let peek = Ev {
            ident: port as u64,
            filter: MACHPORT,
            flags: EV_ADD | EV_ENABLE | EV_DISPATCH | EV_UDATA_SPECIFIC | EV_VANISHED,
            fflags: 0x8000, // MACH_RCV_SYNC_PEEK
            qos: 0x8000_08ffu32 as i32,
            ..Ev::default()
        };
        // Add through the guest entry point (the 0x403 flush call): only changes, no events.
        let mut change_buf = [0u64; 9];
        let c = change_buf.as_mut_ptr() as u64;
        write(375, c, &peek);
        let mut ev = [0u64; 3 * 9];
        let r = kevent(375, [kq, c, 1, ev.as_mut_ptr() as u64, 2, 0, 0, 0x403]).expect("0x403 flush");
        assert_eq!(r, 0); // ERROR_EVENTS: changes only, no event returned
        // The message a client sends to the service port: header, then "w00t".
        let mut msg = [0u32; 13];
        msg[..6].copy_from_slice(&[19, 52, port, 0, 0, 0x7730_3074]);
        assert_eq!(crate::ipc::mach_msg([msg.as_mut_ptr() as u64, 1, 52, 0, 0, 0, 0, 0]), 0);
        // The poll: WORKLOOP|DYNAMIC_KQ_MUST_EXIST|IMMEDIATE, no ERROR_EVENTS, 16 events of room.
        let mut out = [0u64; 16 * 9];
        let n = kevent(375, [kq, 0, 0, out.as_mut_ptr() as u64, 16, 0, 0, 0x20401]).expect("0x20401 poll");
        assert_eq!(n, 1, "the poll must return the ready peek event");
        let e = read(375, out.as_ptr() as u64);
        assert_eq!((e.ident, e.filter), (port as u64, MACHPORT));
        // The knote fired once (EV_DISPATCH): a second poll has nothing.
        let n = kevent(375, [kq, 0, 0, out.as_mut_ptr() as u64, 16, 0, 0, 0x20401]).expect("0x20401 poll again");
        assert_eq!(n, 0);
        state().as_mut().unwrap().serving.remove(&(kq as i64));
    }

    #[test]
    fn a_workloop_with_nothing_to_wait_for_is_forgotten() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let mut s = State::default();
        for kq in [0x1000, 0x2000, 0x3000, 0x4000] { s.loops.insert(kq); s.kqs.entry(kq).or_default(); }
        change(&mut s, 0x1000, Ev { ident: 1, filter: USER, flags: EV_ADD | EV_ENABLE, fflags: 0x0100_0000, ..Ev::default() });
        s.serving.insert(0x2000, 0);
        s.owners.insert(0x3000, 7);
        assert_eq!(look(&mut s, true), [0x1000]);
        assert!(s.loops == [0x1000, 0x2000, 0x3000].into() && !s.kqs.contains_key(&0x4000));
    }

    #[test]
    fn a_change_to_a_served_workloop_wakes_nobody() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let timer = Ev { ident: 5, filter: TIMER, flags: EV_ADD | EV_ENABLE | EV_DISPATCH, data: 60_000, qos: 0x10ff, ..Ev::default() };
        let mut at = [0u64; 9];
        write(375, at.as_mut_ptr() as u64, &timer);
        let kq = 0x5000i64;
        let put = || {
            let was = crate::ipc::events().load(Acquire);
            kevent(375, [kq as u64, at.as_ptr() as u64, 1, 0, 0, 0, 0, 0x403]).unwrap();
            crate::ipc::events().load(Acquire) - was
        };
        state().get_or_insert_with(State::default).poller = true; // none of its own
        assert_eq!(put(), 1);
        state().as_mut().unwrap().serving.insert(kq, 0);
        assert_eq!(put(), 0);
        // Its thread returns: now the poller has to see the timer.
        LOOP.with(|l| l.set(kq));
        let was = crate::ipc::events().load(Acquire);
        returned(0, 0);
        assert_eq!(crate::ipc::events().load(Acquire) - was, 1);
        *state() = None;
    }

    /// What one wake of the poller costs a program like SpringBoard: hundreds of workloops, most of them empty.
    #[test]
    #[ignore]
    fn the_cost_of_a_look() {
        let _serial = crate::ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::ipc::init(None);
        let mut s = State::default();
        for q in 0..600i64 {
            let kq = 0x1000 * (q + 1);
            s.loops.insert(kq);
            s.kqs.entry(kq).or_default();
            if q % 2 == 0 { change(&mut s, kq, Ev { ident: crate::ipc::new_port() as u64, filter: MACHPORT, flags: EV_ADD | EV_ENABLE | EV_DISPATCH, ..Ev::default() }); }
            if q % 30 == 0 { change(&mut s, kq, Ev { ident: std::process::id() as u64, filter: PROC, flags: EV_ADD | EV_ENABLE, fflags: NOTE_EXIT, ..Ev::default() }); }
        }
        let t = Instant::now();
        for _ in 0..200 { std::hint::black_box(look(&mut s, true)); }
        println!("a look {:?}", t.elapsed() / 200);
        let kqs: Vec<i64> = s.loops.iter().copied().collect();
        let t = Instant::now();
        for _ in 0..200 { std::hint::black_box(wait_on(kqs.iter().filter_map(|k| s.kqs.get(k)), false, 0)); }
        println!("its wait {:?}", t.elapsed() / 200);
    }
}
