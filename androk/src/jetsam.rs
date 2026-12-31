//! What runs when the phone is short of memory, as iOS's kernel decides it (jetsam). A daemon tells the kernel
//! whether it has work (proc_track_dirty, proc_set_dirty), runningboardd which apps and extensions nothing needs
//! (pid_suspend): those end, and launchd starts one again when something asks for it. The levels and the doubling
//! wait are after iDroid's kernel/proc.cpp (GPL-3.0), which goes by the programs' names instead.
//! It runs in launchd's process, once a second, and tells the log every half minute how the phone does.

use crate::ipc::{self, Idle};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

/// /proc/meminfo, in MB.
#[derive(Clone, Copy, Default, Debug)]
pub struct Memory { pub total: u64, pub free: u64, pub swap: u64, pub swap_free: u64 }

impl Memory {
    pub fn now() -> Memory { Memory::of(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default()) }
    fn of(s: &str) -> Memory {
        let mb = |name: &str| s.lines().find_map(|l| l.strip_prefix(name)?.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) / 1024;
        Memory { total: mb("MemTotal:"), free: mb("MemAvailable:"), swap: mb("SwapTotal:"), swap_free: mb("SwapFree:") }
    }
    fn swapped(&self) -> u64 { self.swap.saturating_sub(self.swap_free) }
    /// Under 700 MB, or under 1.2 GB with nearly all of the swap used. Swap in use says nothing: Android fills it on a phone
    /// that has enough. A Poco F5 never had less than 1 GB and, with 1.2 GB as the limit, ended 200 programs in four
    /// minutes; 122 came back, and each start costs over a second of CPU time.
    fn short(&self) -> bool { self.total != 0 && (self.free < 700 || self.free < 1200 && self.swap_free * 10 < self.swap) }
    /// Android pushes iOS's pages to swap and SpringBoard waits for them: a Poco F7 with 1.6 of 11.2 GB free and 8 GB in
    /// swap read 1,800 pages back a second. iDroid's limits (35 % free, a quarter of the RAM in swap).
    /// ANDROK_CROWDED: the CI's machines never come to it.
    fn crowded(&self) -> bool { self.free * 100 < self.total * 35 && self.swapped() * 100 >= self.total * 25 || std::env::var_os("ANDROK_CROWDED").is_some_and(|v| !v.is_empty()) }
}

/// When each program was ended last (seconds), and how often in a row it came back within minutes.
#[derive(Default)]
struct Waits(HashMap<String, (u64, u32)>);

impl Waits {
    /// One that came back is in use: its memory is gone again and its start cost CPU time. With 1.9 GB left, ending
    /// such ones every minute doubled the starts of a boot (533 to 935) and freed nothing.
    fn over(&self, exe: &str, now: u64) -> bool { self.0.get(exe).map_or(true, |&(at, again)| now - at >= if again == 0 { 20 } else { 300 << again }) }
    /// `since`: when it had no more work.
    fn ended(&mut self, exe: &str, now: u64, since: u64) {
        let again = self.0.get(exe).map_or(0, |&(at, again)| if since.saturating_sub(at) >= 300 { 0 } else { (again + 1).min(3) });
        self.0.insert(exe.into(), (now, again));
    }
}

/// Which idle programs end now. Suspended ones past the 16 (8 while Android swaps, 4 while memory is short) used last always do: with none
/// ending, every widget and intents extension of a boot stayed until the task table was full. Daemons without work
/// only while memory is short, the largest first. None within its first 10 s: it may be wanted again.
/// WebKit's helpers are extensions too, but a browser that lost them shows an error page (Safari did, with
/// twenty widgets around it and the network process the oldest): they go last, the network's after all others.
/// The wallpaper's program goes late too: each look at the Lock Screen wants it, and it is slow to start.
/// What draws the widgets goes last: they are on the Home Screen as long as it lives, suspended or not (iOS 27.3's stayed white).
fn ending(mut idle: Vec<Idle>, now: u64, short: bool, crowded: bool, waits: &Waits, size: impl Fn(i32) -> u64) -> Vec<Idle> {
    let kept = if short { 4 } else if crowded { 8 } else { 16 };
    let extra = idle.iter().filter(|p| p.suspended).count().saturating_sub(kept);
    idle.retain(|p| now.saturating_sub(p.since) >= 10);
    let (mut out, mut daemons): (Vec<_>, Vec<_>) = idle.into_iter().partition(|p| p.suspended);
    let rank = |exe: &str| if exe.ends_with("/com.apple.WebKit.Networking") || exe.contains("/WidgetRenderer_") { 3 } else if exe.contains("/com.apple.WebKit.") || exe.ends_with("PosterExtension") { 2 } else if exe.contains(".appex/") { 0 } else { 1 };
    out.sort_by_key(|p| (rank(&p.exe), p.since));
    out.truncate(extra);
    if short {
        daemons.retain(|p| waits.over(&p.exe, now) && !CORE.contains(&p.exe.rsplit('/').next().unwrap_or("")));
        daemons.sort_by_cached_key(|p| std::cmp::Reverse(size(p.pid)));
        out.extend(daemons);
    }
    out
}

/// Programs from which on daemons end that had no work for long, though memory is not short, and how many in one second.
const MANY: usize = 80;
const SPARED: u32 = 2;
/// Those daemons, the longest without work first. iOS 27.3 had 200 programs on the Poco F7, 130 of them without work, and Android
/// swapped them in and out all the time (9.6 GB). After two minutes, or four where it asked for longer: after one, a Dimensity
/// 8300 ended 300 in half an hour, and each start costs over a second of CPU time. One that came back within minutes is in use and
/// stays for good (`kept`), and so do those iOS cannot run without: with the icon service ended again and again, no icon was
/// ever drawn. After iDroid's idle_exit_policy, is_reapable_idle_exit and IdleExitHistory (kernel/proc.cpp, GPL-3.0).
fn needless(idle: &[Idle], now: u64, waits: &Waits, kept: &mut HashSet<String>) -> Vec<Idle> {
    const PEERS: [&str; 6] = ["chronod", "usernotificationsd", "mediaremoted", "liveactivitiesd", "systemstatusd", "sleepd"];
    let mut out: Vec<Idle> = idle.iter().filter(|p| {
        let (e, name) = (&p.exe, p.exe.rsplit('/').next().unwrap_or(""));
        if p.suspended || !(e.starts_with("/usr/libexec/") || e.starts_with("/System/Library/")) || e.contains(".app/") || e.contains(".appex/") || PEERS.contains(&name) || CORE.contains(&name) { return false; }
        // `since` before its last end: another of the same program, not one that came back.
        if waits.0.get(e.as_str()).is_some_and(|&(at, _)| p.since > at && p.since - at < 300) { kept.insert(e.clone()); }
        now.saturating_sub(p.since) >= if p.defers { 240 } else { 120 } && !kept.contains(e)
    }).cloned().collect();
    out.sort_by_key(|p| p.since);
    out
}

/// A process's own memory: in RAM and in swap, in MB.
fn own(pid: i32) -> (u64, u64) {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let mb = |name: &str| s.lines().find_map(|l| l.strip_prefix(name)?.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0);
    (mb("RssAnon:") / 1024, mb("VmSwap:") / 1024)
}
/// The name of a process or a thread (its folder in /proc), the CPU time it used, in hundredths of a second, how much of that in the host's kernel, how often
/// it waited for a page from swap or a file, and how often it got one without a wait.
fn ticks(of: &std::path::Path) -> Option<(String, [u64; 4])> {
    let s = std::fs::read_to_string(of.join("stat")).ok()?;
    let (head, tail) = s.rsplit_once(')')?;
    let f: Vec<&str> = tail.split_whitespace().collect();
    let n = |i: usize| f.get(i)?.parse::<u64>().ok();
    Some((head.split_once('(')?.1.into(), [n(11)? + n(12)?, n(12)?, n(9)?, n(7)?]))
}

/// The mappings of a program (`/proc/pid/smaps`) with 64 kB or more of its own memory in swap, the most first. Shared ones
/// are left out: Linux forgets there which pages were in use.
fn swapped_maps(smaps: &str) -> Vec<(u64, u64)> {
    let (mut out, mut at) = (vec![], None);
    for l in smaps.lines() {
        if let Some(kb) = l.strip_prefix("Swap:") {
            let kb: u64 = kb.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
            if let Some((lo, hi)) = at.take().filter(|_| kb >= 64) { out.push((kb, lo, hi)); }
        } else if let Some(((lo, hi), rest)) = l.split_once(' ').and_then(|(range, rest)| Some((range.split_once('-')?, rest))) {
            let range = u64::from_str_radix(lo, 16).ok().zip(u64::from_str_radix(hi, 16).ok());
            at = range.filter(|_| rest.starts_with('r') && rest.as_bytes().get(3) == Some(&b'p') && !rest.contains(" /dev/"));
        }
    }
    out.sort_by_key(|m| std::cmp::Reverse(m.0));
    out.into_iter().map(|m| (m.1, m.2)).collect()
}
/// Reads one byte of each page of another program, which brings it back to RAM; how many could be read.
fn touch(pid: i32, pages: &[u64]) -> usize {
    let (mut buf, mut done, mut at) = ([0u8; 512], 0, 0);
    while at < pages.len() {
        let there: Vec<libc::iovec> = pages[at..].iter().take(buf.len()).map(|&p| libc::iovec { iov_base: p as _, iov_len: 1 }).collect();
        let here = libc::iovec { iov_base: buf.as_mut_ptr() as _, iov_len: there.len() };
        let got = unsafe { libc::process_vm_readv(pid, &here, 1, there.as_ptr(), there.len() as _, 0) }.max(0) as usize;
        done += got;
        at += if got < there.len() { got + 1 } else { got }; // past one that is gone
    }
    done
}
/// Brings back up to `most` pages of a program that are in swap, in one go; how many came. After iDroid's swap_warm.h (GPL-3.0).
fn warm(pid: i32, most: usize) -> usize {
    use std::os::unix::fs::FileExt;
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    let Ok(map) = std::fs::File::open(format!("/proc/{pid}/pagemap")) else { return 0 };
    let (mut done, mut buf) = (0, [0u8; 4096]);
    for (lo, hi) in swapped_maps(&std::fs::read_to_string(format!("/proc/{pid}/smaps")).unwrap_or_default()) {
        let mut at = lo;
        while at < hi && done < most {
            let want = (((hi - at) / size) as usize * 8).min(buf.len());
            let Ok(got @ 8..) = map.read_at(&mut buf[..want], at / size * 8) else { break };
            // Bit 62: in swap; bit 63: in RAM.
            let pages: Vec<u64> = buf[..got / 8 * 8].chunks_exact(8).enumerate()
                .filter(|(_, e)| u64::from_le_bytes((*e).try_into().unwrap()) >> 62 == 1).map(|(i, _)| at + i as u64 * size).collect();
            done += touch(pid, &pages);
            at += (got / 8) as u64 * size;
        }
    }
    done
}
/// Whether the screen waits for a program: the one in front, what draws iOS, and Androi's own (the GPU host), which has no band.
/// How readily Android ends a program where memory runs out before we act (oom_score_adj). All had the app's own score, which leaves
/// the largest to go, SpringBoard or the GPU's host, and iOS with it. After iDroid's proc.cpp (GPL-3.0).
fn oom_score(exe: &str, suspended: bool) -> u32 {
    let name = exe.rsplit('/').next().unwrap_or("");
    if CORE.contains(&name) { 0 }
    else if exe.contains("com.apple.WebKit.") { 200 }
    else if exe.contains(".appex/") { 500 }
    else if !exe.contains(".app/") { 300 }
    else if ["PosterBoard", "InputUI", "Spotlight"].contains(&name) { 200 }
    else if exe.starts_with("/System/Library/") { 300 }
    else if suspended { 600 } else { 200 }
}
/// What iOS cannot run without.
const CORE: [&str; 32] = [
    "launchd", "SpringBoard", "backboardd", "runningboardd", "configd", "logd", "tccd", "securityd",
    "notifyd", "distnoted", "fseventsd", "containermanagerd", "cfprefsd", "lsd", "trustd", "timed",
    "powerd", "UserEventAgent", "mDNSResponder", "audiomxd", "mediaserverd", "iconservicesagent", "pkd", "fontservicesd",
    "keybagd", "usermanagerd", "MobileFileIntegrity", "syslogd", "bluetoothd", "wifid", "cameracaptured", "xpcproxy",
];
/// Any program may raise its score, and lower it again as far as the app's own.
pub fn tell_android(pid: i32, exe: &str, suspended: bool) { let _ = std::fs::write(format!("/proc/{pid}/oom_score_adj"), oom_score(exe, suspended).to_string()); }

fn seen_on_screen(band: Option<i32>, name: &str) -> bool { band.is_none_or(|b| b >= 80) || ["SpringBoard", "backboardd"].contains(&name) }
/// Pages read back in a second from which on a program is warmed, how long it is then left alone (twice as long each time), and the most that comes back.
const STORM: u64 = 100;
const REST: u64 = 10;
const LONGEST: u64 = 160;
const WARM: usize = 128 << 20;
/// What a finger waits for. The phone's system swaps these out as well, the keyboard first, which rests between two uses (Dimensity 8300
/// and 8350, with 1.7 to 3 GB free): from this many MB in swap on they come back before anybody asks, every so many seconds at most.
const TOUCHED: [&str; 4] = ["SpringBoard", "backboardd", "kbd", "InputUI"];
const AWAY: u64 = 12;
const TOUCHED_REST: u64 = 20;
/// Whether one of them comes back now.
fn comes_back(name: &str, now: u64, until: u64, away: impl FnOnce() -> u64) -> bool { TOUCHED.contains(&name) && now >= until && away() >= AWAY }

/// HyperOS pushes iOS to swap although there is room (a Poco F7 with 2 GB free had 8 MB of iOS in RAM and 2.1 GB in swap), and each
/// page comes back on its own while the program waits: opening Spotify fell from 120 to 32 pictures a second. So who begins to
/// read many back gets the rest at once, if the screen waits for
/// it: iOS 27.3 with its 200 programs had 4.9 GB brought back in three minutes, which Android swapped out again.
/// `seen`: for each program the pages it had read, until when it is left alone, and how long the last time was.
fn warm_the_waiting(now: u64, idle: &[Idle], seen: &mut HashMap<i32, (u64, u64, u64)>) {
    let (mine, me) = (unsafe { libc::getuid() }, std::process::id() as i32); // what this program brings back for others counts as its own
    let was = std::mem::take(seen);
    let touched: HashMap<i32, String> = ipc::tasks().into_iter().filter_map(|t| Some((t.0, TOUCHED.iter().find(|n| t.3.rsplit('/').next() == Some(n))?.to_string()))).collect();
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
        let first = touched.get(&pid);
        if pid == me || first.is_none() && idle.iter().any(|p| p.pid == pid) || !e.metadata().is_ok_and(|d| std::os::unix::fs::MetadataExt::uid(&d) == mine) { continue; }
        let Some((name, t)) = ticks(&e.path()) else { continue };
        let (read, mut until, mut rest) = was.get(&pid).copied().unwrap_or((t[2], 0, 0));
        if first.is_some_and(|n| comes_back(n, now, until, || own(pid).1)) {
            until = now + TOUCHED_REST;
            warm(pid, WARM / unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize);
        } else if first.is_none() && t[2].saturating_sub(read) >= STORM && now >= until {
            let name = ipc::tasks().into_iter().find(|t| t.0 == pid).map_or(name, |t| t.3.rsplit('/').next().unwrap_or("").to_string());
            if !seen_on_screen(ipc::band(pid), &name) { seen.insert(pid, (t[2], until, rest)); continue; }
            // One that was calm for long begins anew.
            rest = if now > until + LONGEST { REST } else { (rest * 2).clamp(REST, LONGEST) };
            until = now + rest;
            let start = std::time::Instant::now();
            let kb = warm(pid, WARM / unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize) as u64 * unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64 >> 10;
            if kb >= 1024 { ipc::say(&format!("androk: {name} ({pid}) read {} pages back in a second: {} MB more from swap in {} ms", t[2] - read, kb >> 10, start.elapsed().as_millis())); }
        }
        seen.insert(pid, (t[2], until, rest));
    }
}

/// One call in so many is measured.
pub const EVERY: u32 = 64;
/// The calls by number (Mach's from 640), then Mach messages by their id's remainder.
pub const COSTS: usize = 768 + 1024;
/// The measured calls of one kind since the last report: how many, their CPU time in ns, the message's id.
#[repr(C)]
pub struct Cost { n: AtomicU32, id: AtomicU32, ns: AtomicU64 }

/// A call by its x16 and x0; `message`: the id of the one it sends.
pub fn kind(x16: i64, x0: u64, message: Option<u32>) -> (usize, u32) {
    if let Some(id) = message { return (768 + id as usize % 1024, id); }
    let i = if x16 < 0 { 640 + x16.unsigned_abs() as usize } else if x16 == 0 { x0 as usize } else { x16 as usize };
    (i.min(767), 0)
}
/// This thread's latest io_connect_method, told apart by the service's place in the registry and the method.
pub fn method(service: usize, method: u32) { METHOD.with(|m| m.set(3 << 30 | (service as u32 & 0xffff) << 12 | method & 0xfff)); }
thread_local!(static METHOD: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
pub fn cost((i, id): (usize, u32), ns: u64) {
    let (i, id) = match METHOD.with(|m| m.replace(0)) { m if id == 2865 && m != 0 => (768 + (m >> 12).wrapping_mul(61).wrapping_add(m) as usize % 1024, m), _ => (i, id) };
    let c = &ipc::costs()[i];
    c.n.fetch_add(1, Relaxed);
    c.id.store(id, Relaxed);
    c.ns.fetch_add(ns, Relaxed);
}
/// The dearest kinds of the last `secs` seconds, and all together.
fn costs(secs: u64) -> String {
    let (mut all, mut calls, mut ns) = (vec![], 0, 0);
    for (i, c) in ipc::costs().iter().enumerate() {
        let (n, t) = (c.n.swap(0, Relaxed) as u64, c.ns.swap(0, Relaxed));
        if n == 0 { continue; }
        (calls, ns) = (calls + n, ns + t);
        let name = match i { 767 => "the clock".into(), 0..640 => crate::names::bsd(i as u64).to_string(), 640..768 => crate::names::mach(i as u64 - 640).to_string(), _ => { let id = c.id.load(Relaxed); if id >> 30 == 3 { format!("{} method {:#x}", crate::iokit::reg().get((id >> 12 & 0xffff) as usize).map_or("?", |n| &n.cls), id & 0xfff) } else { format!("message {id:#x} {}", crate::names::mig(id)) } } };
        all.push((t, n, name));
    }
    all.sort_by_key(|c| std::cmp::Reverse(c.0));
    let (every, secs) = (EVERY as u64, secs.max(1));
    let percent = |ns: u64| (ns * every) as f64 / secs as f64 / 1e7;
    let most: Vec<String> = all.iter().take(14).map(|(t, n, name)| format!("{name} {:.1} % {}/s", percent(*t), n * every / secs)).collect();
    format!("{} calls a second, CPU {:.0} %: {}", calls * every / secs, percent(ns), most.join(", "))
}

/// Daemons that end in one second at most: what they were for may start others.
const AT_ONCE: u32 = 8;

pub fn run() {
    let (mut waits, mut used, mut told) = (Waits::default(), HashMap::new(), ipc::monotonic().as_secs());
    let (mut seen, mut kept, began) = (HashMap::new(), HashSet::new(), told);
    let mut held: HashMap<(i32, u64), u64> = HashMap::new(); // since when one is kept for a message it has not read
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let (now, m) = (ipc::monotonic().as_secs(), Memory::now());
        let idle = ipc::idle();
        held.retain(|k, _| idle.iter().any(|p| (p.pid, p.since) == *k));
        let mut daemons = 0;
        let (mut end, mut most) = (ending(idle.clone(), now, m.short(), m.crowded(), &waits, |pid| { let (ram, swap) = own(pid); ram + swap }), AT_ONCE);
        // Not in the first minutes: a boot asks for most of them again.
        if !m.short() && m.crowded() && now - began >= 90 && ipc::tasks().len() > MANY { end.extend(needless(&idle, now, &waits, &mut kept)); most = SPARED; }
        for p in end {
            // One that leaves a message for 10 s never reads it: launchd starts it again for that if it matters.
            let force = held.get(&(p.pid, p.since)).is_some_and(|t| now - t >= 10);
            if !ipc::end_idle(&p, force) { held.entry((p.pid, p.since)).or_insert(now); continue; }
            if !p.suspended {
                waits.ended(&p.exe, now, p.since);
                daemons += 1;
            }
            ipc::say(&format!("androk: jetsam: pid {}, {} for {} s, ends with {} MB free: {}", p.pid, if p.suspended { "suspended" } else { "without work" }, now - p.since, m.free, p.exe));
            if daemons == most { break; }
        }
        // Not while memory is short: what comes back would push others out.
        if m.free >= 1200 { warm_the_waiting(now, &idle, &mut seen); }
        if now - told >= 30 { report(&m, now - told, &mut used); told = now; }
    }
}

/// How long each thread of `pid` ran and waited for a CPU although it had work, in ms, how often it ran, and how many pages it
/// had to wait for that were in swap or a file.
fn queued(pid: i32) -> HashMap<i32, [u64; 4]> {
    std::fs::read_dir(format!("/proc/{pid}/task")).into_iter().flatten().flatten().filter_map(|t| {
        let s = std::fs::read_to_string(t.path().join("schedstat")).ok()?;
        let mut n = s.split_whitespace().filter_map(|n| n.parse::<u64>().ok());
        let read = ticks(&t.path())?.1[2];
        Some((t.file_name().to_str()?.parse().ok()?, [n.next()? / 1_000_000, n.next()? / 1_000_000, n.next()?, read]))
    }).collect()
}
/// A thread's name in brackets, where it has one of its own.
fn named(t: i32) -> String { std::fs::read_to_string(format!("/proc/{t}/comm")).map_or(String::new(), |n| format!(" ({})", n.trim())) }
/// What the threads did in `secs` seconds: how long all of them waited, the three that waited most and the three that read most.
fn waits_told(was: &HashMap<i32, [u64; 4]>, now: &HashMap<i32, [u64; 4]>, secs: u64) -> String {
    let mut v: Vec<(i32, [u64; 4])> = now.iter().map(|(&t, n)| { let w = was.get(&t).copied().unwrap_or_default(); (t, [0, 1, 2, 3].map(|i| n[i].saturating_sub(w[i]) / secs.max(1))) }).collect();
    let mut most = |by: usize| {
        v.sort_by_key(|t| std::cmp::Reverse(t.1[by]));
        v.iter().take(3).map(|(t, [ran, waited, times, read])| format!("{t}{} ran {ran} ms, waited {waited} ms, {times} times, read {read} pages, nice {}", named(*t), unsafe { libc::getpriority(libc::PRIO_PROCESS, *t as libc::id_t) })).collect::<Vec<_>>().join("; ")
    };
    let (ran, waited, read) = (most(0), most(1), most(3));
    let sum = |i: usize| v.iter().map(|t| t.1[i]).sum::<u64>();
    format!("{} ms a second, all its threads together; {waited}. They ran {} ms; {ran}. Pages read back: {} a second; {read}", sum(1), sum(0), sum(3))
}

/// One line on what the phone has left and who uses it: without it a slow phone's log said that all was late, not why.
fn report(m: &Memory, secs: u64, used: &mut HashMap<i32, [u64; 4]>) {
    let names: HashMap<i32, String> = ipc::tasks().into_iter().map(|t| (t.0, t.3.rsplit('/').next().unwrap_or("").to_string())).collect();
    let mine = unsafe { libc::getuid() };
    let me = std::fs::read_link("/proc/self/exe").ok();
    let (mut memory, mut cpu, mut read, mut now, mut left, mut all) = (vec![], vec![], vec![], HashMap::new(), 0, [0u64; 4]);
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
        if !e.metadata().is_ok_and(|d| std::os::unix::fs::MetadataExt::uid(&d) == mine) { continue; }
        let Some((name, t)) = ticks(&e.path()) else { continue };
        if !names.contains_key(&pid) && me.is_some() && std::fs::read_link(e.path().join("exe")).ok() == me { left += 1; }
        let name = names.get(&pid).cloned().unwrap_or(name);
        let (ram, swap) = own(pid);
        memory.push((ram, swap, name.clone()));
        let was = used.get(&pid).copied().unwrap_or_default();
        let new = [0, 1, 2, 3].map(|i| t[i].saturating_sub(was[i]));
        for i in 0..4 { all[i] += new[i]; }
        read.push((new[2], name.clone()));
        cpu.push((new[0], name));
        now.insert(pid, t);
    }
    let first = used.is_empty();
    *used = now;
    memory.sort_by_key(|p| std::cmp::Reverse(p.0 + p.1));
    cpu.sort_by_key(|p| std::cmp::Reverse(p.0));
    read.sort_by_key(|p| std::cmp::Reverse(p.0));
    let top = |v: Vec<String>| v.into_iter().take(12).collect::<Vec<_>>().join(", ");
    let percent = |t: u64| t / secs.max(1);
    let clocks: Vec<String> = clocks().iter().map(|(c, most)| format!("{:.1} of {:.1}", *c as f32 / 1e6, *most as f32 / 1e6)).collect();
    ipc::say(&format!("androk: health: {} of {} MB free, {} MB swapped; {} programs, {} idle, {left} left over; {} MB, {} more in swap: {}; CPU {}: {}; GHz {}",
        m.free, m.total, m.swapped(), names.len(), ipc::idle().len(), memory.iter().map(|p| p.0).sum::<u64>(), memory.iter().map(|p| p.1).sum::<u64>(),
        top(memory.iter().map(|p| format!("{} {}+{}", p.2, p.0, p.1)).collect()),
        if first { "?".into() } else { format!("{} % ({} % in the kernel, {} pages a second read back, {} others)", percent(all[0]), percent(all[1]), percent(all[2]), percent(all[3])) },
        top(cpu.iter().filter(|_| !first).map(|p| format!("{} {}", p.1, percent(p.0))).collect()), clocks.join(", ")));
    if !first { ipc::say(&format!("androk: health, pages read back a second: {}", top(read.iter().map(|p| format!("{} {}", p.1, percent(p.0))).collect()))); }
    static WAITED: std::sync::Mutex<Vec<(i32, HashMap<i32, [u64; 4]>)>> = std::sync::Mutex::new(vec![]);
    let mut waited = WAITED.lock().unwrap();
    waited.resize(3, Default::default());
    for (was, who) in waited.iter_mut().zip(["SpringBoard", "backboardd", "launchd"]) {
        let Some(&pid) = names.iter().find(|n| n.1 == who).map(|n| n.0) else { continue };
        let ms = queued(pid);
        if was.0 == pid { ipc::say(&format!("androk: health, {who} waited for a CPU {}", waits_told(&was.1, &ms, secs))); }
        *was = (pid, ms);
    }
    drop(waited);
    let calls = costs(secs);
    if !first { ipc::say(&format!("androk: health, calls: {calls}")); }
    // Android's group for this process and all it starts, and the CPUs that gives them. Told when it changes.
    static GROUP: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let read = |f: &str| std::fs::read_to_string(f).unwrap_or_default();
    let group = format!("{}, CPUs {}", read("/proc/self/cpuset").trim(), read("/proc/self/status").lines().find_map(|l| l.strip_prefix("Cpus_allowed_list:")).unwrap_or("?").trim());
    let mut was = GROUP.lock().unwrap();
    if *was != group { ipc::say(&format!("androk: Android's CPU group for iOS: {group}")); *was = group; }
}

/// What each cluster of CPUs may run at now (heat and power saving lower it), and at most: kHz.
fn clocks() -> Vec<(u64, u64)> {
    let mut dirs: Vec<_> = std::fs::read_dir("/sys/devices/system/cpu/cpufreq").into_iter().flatten().flatten().map(|e| e.path()).collect();
    dirs.sort();
    let khz = |d: &std::path::Path, f: &str| std::fs::read_to_string(d.join(f)).ok()?.trim().parse::<u64>().ok();
    dirs.iter().filter_map(|d| khz(d, "scaling_max_freq").zip(khz(d, "cpuinfo_max_freq"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_ends_suspended_apps_first_and_the_screen_last() {
        let score = |exe, suspended| super::oom_score(exe, suspended);
        let app = "/private/var/containers/Bundle/Application/X/YouTube.app/YouTube";
        assert_eq!([score("/System/Library/CoreServices/SpringBoard.app/SpringBoard", false), score("/usr/libexec/backboardd", false)], [0, 0]);
        assert_eq!([score(app, false), score(app, true)], [200, 600]);
        assert_eq!(score("/private/var/containers/Bundle/Application/X/A.app/PlugIns/W.appex/W", true), 500);
        assert_eq!(score("/usr/libexec/routined", false), 300);
        super::tell_android(unsafe { libc::getpid() }, app, false);
        assert_eq!(std::fs::read_to_string("/proc/self/oom_score_adj").unwrap().trim(), "200");
    }

    #[test]
    fn only_what_the_screen_waits_for_is_warmed() {
        assert_eq!([(Some(100), "Spotify"), (Some(-1), "SpringBoard"), (Some(-1), "backboardd"), (None, "libgpuhost.so")].map(|(b, n)| seen_on_screen(b, n)), [true; 4]);
        assert_eq!([(Some(40), "StocksWidget"), (Some(-1), "homed"), (Some(0), "Spotify")].map(|(b, n)| seen_on_screen(b, n)), [false; 3]);
    }

    #[test]
    fn a_program_tells_how_long_it_waited() {
        let me = queued(unsafe { libc::getpid() });
        assert!(!me.is_empty() && me.values().all(|t| t[1] < 86_400_000));
        assert!(queued(-1).is_empty());
        let (was, now) = (HashMap::from([(0, [10, 20, 30, 4])]), HashMap::from([(0, [30, 40, 50, 24]), (1, [2, 90, 8, 0])]));
        let told = waits_told(&was, &now, 2);
        assert!(told.starts_with("55 ms a second, all its threads together; 1") && told.contains(" ran 1 ms, waited 45 ms, 4 times, read 0 pages, nice "), "{told}");
        assert!(told.contains("Pages read back: 10 a second; 0 ran 10 ms, waited 10 ms, 10 times, read 10 pages"), "{told}");
    }

    fn p(pid: i32, since: u64, exe: &str, suspended: bool) -> Idle { Idle { pid, since, exe: exe.into(), suspended, defers: false } }
    fn pids(idle: &[Idle], short: bool, waits: &Waits) -> Vec<i32> { ending(idle.to_vec(), 100, short, false, waits, |pid| pid as u64).iter().map(|p| p.pid).collect() }

    #[test]
    fn the_longest_suspended_extensions_end_first() {
        let mut idle: Vec<Idle> = (0..13).map(|i| p(20 + i, 40, "/K.app/K", true)).collect();
        idle.extend([p(1, 5, "/A.app/A", true), p(2, 30, "/A.app/PlugIns/W.appex/W", true), p(3, 20, "/B.appex/B", true), p(4, 95, "/C.appex/C", true)]);
        assert_eq!(pids(&idle, false, &Waits::default()), [3]);
        assert_eq!(pids(&idle[13..], true, &Waits::default()), Vec::<i32>::new());
        let web = |pid, since, name: &str| p(pid, since, &format!("/System/Library/ExtensionKit/Extensions/{name}Extension.appex/com.apple.WebKit.{name}"), true);
        let mut idle = vec![web(5, 1, "Networking"), web(6, 2, "WebContent"), p(7, 60, "/Safari.app/Safari", true), p(8, 70, "/W.appex/W", true), p(9, 3, "/Applications/WidgetRenderer_Default.app/WidgetRenderer_Default", true)];
        idle.extend((0..4).map(|i| p(20 + i, 95, "/N.app/N", true)));
        assert_eq!(pids(&idle, true, &Waits::default()), [8, 7, 6, 5, 9]);
    }

    #[test]
    fn fewer_stay_while_android_swaps() {
        let idle: Vec<Idle> = (0..12).map(|i| p(20 + i, i as u64, "/W.appex/W", true)).collect();
        let ends = |crowded| ending(idle.clone(), 100, false, crowded, &Waits::default(), |_| 1).len();
        assert_eq!((ends(false), ends(true)), (0, 4));
        let f7 = |free| Memory { total: 11_233, free, swap: 16_384, swap_free: 8_000 };
        assert_eq!((f7(1_600).crowded(), f7(5_000).crowded()), (true, false));
    }

    #[test]
    fn the_keyboard_comes_back_from_swap_before_it_is_asked_for() {
        assert!(comes_back("kbd", 5, 0, || 12) && comes_back("InputUI", 20, 20, || 80));
        assert!(!comes_back("kbd", 5, 0, || 11) && !comes_back("kbd", 5, 20, || 80) && !comes_back("chronod", 5, 0, || 80));
    }

    #[test]
    fn memory_in_swap_is_found_and_read() {
        let smaps = "1000-9000 rw-p 00000000 00:00 0  [anon:a]\nSwap:  32 kB\nSwapPss: 32 kB\n10000-90000 rw-p 00000000 00:00 0\nSwap: 64 kB\n\
            a0000-b0000 rw-s 00000000 00:01 7 /memfd:x\nSwap: 900 kB\nb0000-c0000 ---p 00000000 00:00 0\nSwap: 900 kB\n\
            c0000-d0000 r--p 00000000 fe:01 7 /usr/lib/x y\nSwap: 80 kB\nd0000-e0000 rw-p 00000000 00:05 7 /dev/kgsl\nSwap: 80 kB\n";
        assert_eq!(swapped_maps(smaps), [(0xc0000, 0xd0000), (0x10000, 0x90000)]);
        // 600 pages, one of which cannot be read: the others still are.
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
        let at = unsafe { libc::mmap(std::ptr::null_mut(), 600 * size as usize, libc::PROT_READ, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) } as u64;
        unsafe { libc::mprotect((at + 7 * size) as _, size as usize, libc::PROT_NONE) };
        let pages: Vec<u64> = (0..600).map(|i| at + i * size).collect();
        assert_eq!(touch(std::process::id() as i32, &pages), 599);
        unsafe { libc::munmap(at as _, 600 * size as usize) };
        // Real swap, where the computer has some: another program's pages leave and come back.
        if Memory::now().swap_free < 64 { return; }
        let len = 16 << 20;
        let at = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) } as *mut u8;
        for i in 0..len / 8 { unsafe { (at as *mut u64).add(i).write((i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)) }; }
        let child = unsafe { libc::fork() };
        if child == 0 { loop { unsafe { libc::pause() }; } }
        unsafe { libc::madvise(at as _, len, libc::MADV_DONTNEED) };
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, child, 0) };
        let v = libc::iovec { iov_base: at as _, iov_len: len };
        unsafe { libc::syscall(libc::SYS_process_madvise, fd, &v, 1usize, 21, 0) }; // MADV_PAGEOUT
        let before = own(child).1;
        let came = warm(child, len / size as usize);
        let after = own(child).1;
        unsafe { libc::kill(child, libc::SIGKILL); libc::waitpid(child, std::ptr::null_mut(), 0); libc::close(fd as i32); libc::munmap(at as _, len) };
        println!("{before} MB in swap, {came} pages came back, {after} MB left");
        assert!(before == 0 || (came > 0 && after < before / 4), "{before} {came} {after}");
    }

    #[test]
    fn the_dearest_calls_come_first() {
        let _serial = ipc::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        ipc::init(None);
        costs(1);
        for _ in 0..10 { cost(kind(3, 0, None), 1_000); }
        cost(kind(-47, 0, Some(2865)), 1_000_000);
        assert_eq!((kind(0, 5, None), kind(-31, 0, None), kind(9999, 0, None)), ((5, 0), (671, 0), (767, 0)));
        assert_eq!(costs(2), "352 calls a second, CPU 3 %: message 0xb31 io_connect_method 3.2 % 32/s, read 0.0 % 320/s");
        assert_eq!(costs(2), "0 calls a second, CPU 0 %: ");
        method(0, 0x107);
        cost(kind(-47, 0, Some(2865)), 1_000_000);
        assert_eq!(costs(1), format!("64 calls a second, CPU 6 %: {} method 0x107 6.4 % 64/s", crate::iokit::reg()[0].cls));
    }

    #[test]
    fn daemons_without_work_end_only_while_memory_is_short() {
        let idle: Vec<Idle> = (1..=10).map(|i| p(i, 50, &format!("/usr/libexec/d{i}"), false)).chain([p(99, 95, "/usr/libexec/new", false)]).collect();
        let mut waits = Waits::default();
        assert_eq!(pids(&idle, false, &waits), Vec::<i32>::new());
        assert_eq!(pids(&idle, true, &waits), [10, 9, 8, 7, 6, 5, 4, 3, 2, 1]); // the largest first
        waits.ended("/usr/libexec/d10", 85, 70);
        assert_eq!(pids(&idle, true, &waits)[0], 9);
    }

    #[test]
    fn daemons_long_without_work_end_where_there_are_many() {
        let (mut waits, mut kept) = (Waits::default(), HashSet::new());
        let idle = [p(1, 270, "/usr/libexec/b", false), p(2, 100, "/usr/libexec/a", false), p(3, 290, "/usr/libexec/new", false), p(4, 1, "/System/Library/X/chronod", false),
            p(5, 1, "/Applications/A.app/A", false), p(6, 1, "/usr/libexec/s", true), p(7, 200, "/usr/libexec/back", false), p(8, 1, "/System/Library/CoreServices/iconservicesagent", false),
            Idle { defers: true, ..p(9, 200, "/usr/libexec/slow", false) }];
        waits.ended("/usr/libexec/back", 150, 90);
        assert_eq!(needless(&idle, 400, &waits, &mut kept).iter().map(|p| p.pid).collect::<Vec<_>>(), [2, 1]);
        // It is in use: it stays, however long it has no work later.
        assert!(needless(&[p(7, 900, "/usr/libexec/back", false)], 2000, &waits, &mut kept).is_empty());
    }

    #[test]
    fn a_daemon_that_is_soon_back_stays_longer_each_time() {
        let mut w = Waits::default();
        let over = |w: &Waits, now| w.over("/d", now);
        assert!(over(&w, 0));
        w.ended("/d", 100, 90);
        assert_eq!((over(&w, 119), over(&w, 120)), (false, true));
        w.ended("/d", 121, 105);
        assert_eq!((over(&w, 720), over(&w, 721)), (false, true));
        w.ended("/d", 730, 130);
        assert_eq!((over(&w, 1929), over(&w, 1930)), (false, true));
        w.ended("/d", 2000, 1500); // away long: as the first time
        assert!(over(&w, 2020));
    }

    #[test]
    fn a_phone_is_short_of_memory_sooner_when_its_swap_is_full() {
        let of = |free: u64, swap_free: u64| Memory::of(&format!("MemTotal: {} kB\nMemFree: 1 kB\nMemAvailable: {} kB\nSwapTotal: {} kB\nSwapFree: {} kB\n", 7400 << 10, free << 10, 4096 << 10, swap_free << 10)).short();
        assert_eq!([of(1900, 300), of(1100, 300), of(1100, 1000), of(650, 4096)], [false, true, false, true]);
        assert!(!Memory::of("").short());
    }
}
