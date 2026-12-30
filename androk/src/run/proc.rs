//! posix_spawn: each guest process is an androk process of its own. The child is a fork that
//! execs androk again, joining the shared kernel memory as a task the parent made for it (with
//! the special ports, bootstrap among them, that port actions name). After iDroid's proc.cpp
//! (GPL-3.0), much reduced.

use super::log;
use std::ffi::{CStr, CString};

/// What a spawned androk needs from this one: the iOS root, the log and the trace switch.
pub struct Spawn { pub root: std::path::PathBuf, pub log: Option<String>, pub trace: bool }
pub static mut SPAWN: Option<Spawn> = None;

fn strings(mut list: u64) -> Vec<CString> {
    let mut v = Vec::new();
    while list != 0 && super::vm::inside(list, 8) {
        let p = unsafe { *(list as *const u64) };
        if p == 0 || v.len() > 4096 || !super::vm::inside(p, 1) { break; }
        v.push(unsafe { CStr::from_ptr(p as *const libc::c_char) }.to_owned());
        list += 8;
    }
    v
}

/// What a spawn descriptor (a `_posix_spawn_args_desc` in the guest's memory) says. Every field is
/// a guest pointer, and libc leaves the ones it does not fill as the stack had them: mount's
/// descriptor once held the port name 0x1a03 where the persona pointer goes, and reading that as a
/// pointer crashed the boot (mount-phase-2: signal 11, fault address 0x1a03). So a field is read
/// only when the field and what it points at lie inside the guest's memory.
struct Desc { flags: u16, sigmask: u32, kind: u32, file_actions: u64, port_actions: u64, persona: Option<[u32; 4]>, container: Vec<u8> }

fn desc_of(at: u64, inside: impl Fn(u64, u64) -> bool) -> Desc {
    let mut d = Desc { flags: 0, sigmask: 0, kind: 0, file_actions: 0, port_actions: 0, persona: None, container: vec![] };
    if at == 0 || !inside(at, 12 * 8) { return d; }
    let desc = unsafe { std::slice::from_raw_parts(at as *const u64, 12) };
    if desc[1] != 0 && inside(desc[1], 16) { unsafe { d.flags = *(desc[1] as *const u16); d.sigmask = *((desc[1] + 8) as *const u32); } }
    // psa_apptype follows psa_binprefs and psa_pcontrol; POSIX_SPAWN_PROC_TYPE_MASK.
    if desc[0] >= 40 && inside(desc[1], 40) { d.kind = unsafe { *((desc[1] + 36) as *const u32) } & 0xf00; }
    if inside(desc[3], 8) { d.file_actions = desc[3]; }
    if inside(desc[5], 8) { d.port_actions = desc[5]; }
    // _posix_spawn_mac_policy_extensions: {_, count, {policy name[128], data, length}...}. The Sandbox policy's
    // data (sandbox_spawnattrs_t) has the length of the container's path at 0xc and the path at 0x50.
    if desc[6] >= 8 && inside(desc[7], desc[6]) {
        let n = unsafe { *((desc[7] + 4) as *const u32) } as u64;
        for e in (0..n.min((desc[6] - 8) / 144)).map(|i| desc[7] + 8 + i * 144) {
            let (name, data, len) = unsafe { (&*(e as *const [u8; 8]), *((e + 128) as *const u64), *((e + 136) as *const u64)) };
            if name != b"Sandbox\0" || len < 0x50 || !inside(data, len) { continue; }
            let c = unsafe { *((data + 0xc) as *const u32) } as u64;
            if 0x50 + c <= len { d.container = unsafe { std::slice::from_raw_parts((data + 0x50) as *const u8, c as usize) }.to_vec(); }
        }
    }
    // persona_size 16 and up: a `posix_spawn_persona_info` (id, flags, uid, gid).
    if desc[10] >= 16 {
        if inside(desc[11], 16) {
            let p = unsafe { std::slice::from_raw_parts(desc[11] as *const u32, 4) };
            d.persona = Some([p[0], p[1], p[2], p[3]]);
        } else if desc[11] != 0 {
            log(&format!("androk: posix_spawn descriptor: persona pointer {:#x} (size {}) is not in guest memory; ignored", desc[11], desc[10]));
        }
    }
    d
}

/// The data container a new program gets: launchd's, or the home folder in a container it starts with (after
/// iDroid's proc.cpp). PlugInKit ends an extension that has none.
/// shortcut: for an extension with neither the Sandbox policy asks containermanagerd; this names the user's
/// home, until one needs a folder of its own
fn container<'a>(d: &'a Desc, env: &'a [CString], path: &[u8]) -> Option<&'a [u8]> {
    if !d.container.is_empty() { return Some(&d.container); }
    let home = |name: &[u8]| env.iter().find_map(|e| e.to_bytes().strip_prefix(name)).filter(|h| h.starts_with(b"/private/var/mobile/Containers/Data/") || h.starts_with(b"/var/mobile/Containers/Data/"));
    home(b"CFFIXED_USER_HOME=").or_else(|| home(b"HOME=")).or_else(|| path.windows(7).any(|w| w == b".appex/").then_some(&b"/private/var/mobile"[..]))
}

/// What this process has used so far: when, CPU time in its own code and in the host's kernel (us), pages mapped, pages
/// read from storage, waits, and the time it was ready but had no CPU (us).
struct Used { at: std::time::Instant, n: [i64; 6] }
static MARKS: std::sync::Mutex<Vec<Used>> = std::sync::Mutex::new(Vec::new());
fn used() -> Used {
    let mut r: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut r) };
    let us = |t: libc::timeval| t.tv_sec as i64 * 1_000_000 + t.tv_usec as i64;
    let queued = std::fs::read_to_string("/proc/self/schedstat").ok().and_then(|s| s.split(' ').nth(1)?.parse::<i64>().ok()).unwrap_or(0) / 1000;
    Used { at: std::time::Instant::now(), n: [us(r.ru_utime), us(r.ru_stime), r.ru_minflt as i64, r.ru_majflt as i64, r.ru_nvcsw as i64, queued] }
}
/// Called as androk starts and just before the program's first instruction.
pub fn mark() { MARKS.lock().unwrap().push(used()); }
/// What the start of this program cost. xpcproxy tells it as it becomes a daemon: every daemon pays it, and on a
/// phone it was 0.17 to 0.25 s at the least where a test machine takes 0.02.
fn cost() -> String {
    let m = MARKS.lock().unwrap();
    let [a, b] = &m[..] else { return String::new() };
    let c = used();
    let part = |x: &Used, y: &Used| {
        let d: Vec<i64> = (0..6).map(|i| y.n[i] - x.n[i]).collect();
        format!("{} ms (CPU {}+{}, {} pages, {} read, {} waits, {} ms without a CPU)", (y.at - x.at).as_millis(), d[0] / 1000, d[1] / 1000, d[2], d[3], d[4], d[5] / 1000)
    };
    format!("; cost: before androk CPU {}+{} and {} pages, androk {}, program {}", a.n[0] / 1000, a.n[1] / 1000, a.n[2], part(a, b), part(b, &c))
}

/// execve has no spawn descriptor: syscall 59 only carries path, argv and envp, and always turns
/// the calling process into the new program (SETEXEC, 0x40). The old code handed posix_spawn a
/// descriptor on androk's own stack; after desc_of started checking that every word lies in guest
/// memory that descriptor was ignored, so mount -P 2 forked apfs_boot_util as a new task instead
/// of exec'ing it, kept running after execv returned, and exited 66.
fn exec_desc() -> Desc {
    Desc { flags: 0x40, sigmask: 0, kind: 0, file_actions: 0, port_actions: 0, persona: None, container: vec![] }
}

/// The words of a script's first line, its interpreter first (XNU's exec_shell_imgact); None for a file that is no script.
fn interpreter(head: &[u8]) -> Option<Vec<Vec<u8>>> {
    let line = head.strip_prefix(b"#!")?.split(|c| matches!(c, b'\n' | b'#')).next()?;
    let words: Vec<_> = line.split(|c| matches!(c, b' ' | b'\t')).filter(|w| !w.is_empty()).map(<[u8]>::to_vec).collect();
    (!words.is_empty()).then_some(words)
}

/// One more library for dyld to load first.
fn insert(env: &mut Vec<CString>, lib: &str) {
    let mut value = b"DYLD_INSERT_LIBRARIES=".to_vec();
    if let Some(i) = env.iter().position(|e| e.to_bytes().starts_with(&value)) { value = [&env.remove(i).into_bytes()[..], b":"].concat(); }
    value.extend(lib.bytes());
    env.push(CString::new(value).unwrap());
}

/// Tweaks (Settings, "Enable tweak injection"), after iDroid's proc.cpp (GPL-3.0): dyld is told to load the injector that a
/// package put into /var/jb, in SpringBoard, in apps and in the daemons that a tweak's filter names. It picks the tweaks.
/// Not where a tweak ended SpringBoard: the hooking library's own guard leaves a file then, or says so in the environment.
fn inject(path: &str, env: &mut Vec<CString>, root: &std::path::Path) {
    // Why YouTube loads for ever: tools/apptell tells the steps of its player. Goes away once that is known.
    if path.ends_with("/YouTube.app/YouTube") && root.join("usr/lib/androi-tell.dylib").exists() {
        insert(env, "/usr/lib/androi-tell.dylib");
        // In CI (phones have YouTube:12): something writes to memory that YouTube gave back. libmalloc's guard ends the program at that very write.
        if std::env::var("ANDROK_DUMP_FOR").is_ok_and(|v| v.contains("YouTube:20")) {
            env.extend(["MallocProbGuard=1", "MallocProbGuardSampleRate=20", "MallocProbGuardMemoryBudgetInKB=250000", "MallocProbGuardDebug=1"].map(|e| CString::new(e).unwrap()));
        }
    }
    if std::env::var_os("ANDROI_TWEAKS").is_none_or(|v| v != "1") { return; }
    let jb = root.join("private/var/jb");
    let Some(injector) = ["usr/lib/TweakInject.dylib", "usr/lib/ellekit/libinjector.dylib"].iter().find(|p| jb.join(p).exists()) else { return };
    let unsafe_now = ["private/var/mobile/.eksafemode", "private/var/jb/var/mobile/.eksafemode", "private/var/jb/usr/lib/ellekit/.safemode"].iter().any(|p| root.join(p).exists());
    if unsafe_now || env.iter().any(|e| matches!(e.to_bytes(), b"_SafeMode=1" | b"_MSSafeMode=1")) { return; }
    let tweaks: Vec<_> = std::fs::read_dir(jb.join("usr/lib/TweakInject")).into_iter().flatten().flatten().map(|e| e.path()).collect();
    if !tweaks.iter().any(|p| p.extension().is_some_and(|x| x == "dylib")) { return; }
    let app = path == "/System/Library/CoreServices/SpringBoard.app/SpringBoard"
        || ["/Applications/", "/System/Applications/", "/private/var/containers/Bundle/Application/", "/var/containers/Bundle/Application/", "/var/jb/Applications/", "/private/var/jb/Applications/"].iter().any(|d| path.starts_with(d));
    // A filter is a property list of any kind: the name in it is enough, the injector reads it rightly.
    let named = || {
        let name = path.rsplit('/').next().unwrap_or("").as_bytes();
        let has = |b: &[u8], w: &[u8]| b.windows(w.len()).any(|x| x == w);
        tweaks.iter().filter(|p| p.extension().is_some_and(|x| x == "plist")).any(|p| std::fs::read(p).is_ok_and(|b| has(&b, b"Executables") && has(&b, name)))
    };
    if path == "/sbin/launchd" || !(app || named()) { return; }
    insert(env, &format!("/var/jb/{injector}"));
    log(&format!("androk: tweaks go into {path}"));
}

/// One file action, worked out before the fork (the child only makes system calls).
enum Act { Open(i32, CString, i32, u32), Close(i32), Dup2(i32, i32), Inherit(i32), Chdir(CString) }

/// fork: a copy of this process with the calling thread alone, as a new task that has only the special
/// ports; the second result tells the child from its parent. After iDroid's proc.cpp (GPL-3.0).
pub fn fork() -> Result<(u64, u64), i32> {
    let task = crate::ipc::spawn_task(&[]).ok_or(35)?; // EAGAIN
    crate::ipc::set_task(task, 0, &crate::ipc::my_exe());
    // No other thread is in the middle of a table now: in the child it would never come out.
    let all = || Some((super::vm::still()?, super::signal::still()?, super::kevent::still()?, super::thread::still()?, super::sys::still()?, crate::ipc::still()?, crate::net::still()?, crate::gpu::still()?));
    let still = loop {
        if let Some(all) = all() { break all; }
        std::thread::sleep(std::time::Duration::from_micros(200));
    };
    let child = unsafe { libc::fork() };
    drop(still);
    if child < 0 { crate::ipc::drop_task(task); return Err(35); }
    if child > 0 { crate::ipc::set_pid(task, child); return Ok((child as u64, 0)); }
    crate::ipc::become_task(task);
    super::thread::alone();
    super::kevent::alone();
    super::sys::alone();
    unsafe { libc::prctl(libc::PR_SET_PTRACER, libc::PR_SET_PTRACER_ANY, 0, 0, 0) };
    Ok((unsafe { libc::getppid() } as u64, 1))
}

/// posix_spawn(pid*, path, adesc, argv, envp)
#[allow(static_mut_refs)]
pub fn posix_spawn(a: [u64; 8], host: impl Fn(&[u8]) -> Result<std::path::PathBuf, i32>) -> Result<u64, i32> {
    spawn(a, host, false)
}

/// execve(path, argv, envp): the same as posix_spawn with SETEXEC and no descriptor.
pub fn execve(a: [u64; 8], host: impl Fn(&[u8]) -> Result<std::path::PathBuf, i32>) -> Result<u64, i32> {
    spawn(a, host, true)
}

#[allow(static_mut_refs)]
fn spawn(a: [u64; 8], host: impl Fn(&[u8]) -> Result<std::path::PathBuf, i32>, force_exec: bool) -> Result<u64, i32> {
    let Some(sp) = (unsafe { SPAWN.as_ref() }) else { return Err(45) };
    if !super::vm::inside(a[1], 1) { return Err(14); } // EFAULT: the path pointer is not the guest's
    // A program that iOS does not have (/bin/sh, which scripts name) may be among the tools in /var/jb.
    let find = |p: &[u8]| -> Result<(Vec<u8>, Vec<u8>), i32> {
        let (p, hp) = [p.to_vec(), [b"/var/jb", p].concat()].into_iter().find_map(|p| Some((p.clone(), host(&p).ok().filter(|h| h.is_file())?))).ok_or(2)?;
        let mut head = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(hp).map_err(|_| 13)?, 512), &mut head).map_err(|_| 5)?;
        Ok((p, head))
    };
    let (mut path, mut head) = find(unsafe { CStr::from_ptr(a[1] as *const libc::c_char) }.to_bytes())?;
    let mut argv: Vec<CString> = strings(a[3]);
    if let Some(words) = interpreter(&head) {
        let script = std::mem::take(&mut path);
        (path, head) = find(&words[0])?;
        let own = argv.into_iter().skip(1);
        argv = words.into_iter().chain([script]).filter_map(|w| CString::new(w).ok()).chain(own).collect();
    }
    if !matches!(head.get(..4), Some([0xCF, 0xFA, 0xED, 0xFE] | [0xCA, 0xFE, 0xBA, 0xBE | 0xBF])) { return Err(8); } // ENOEXEC
    let d = if force_exec { exec_desc() } else { desc_of(a[2], super::vm::inside) };
    let (flags, sigmask, fa, pa, persona) = (d.flags, d.sigmask, d.file_actions, d.port_actions, d.persona);
    if let Some(p) = persona {
        log(&format!("androk: posix_spawn {}: persona id {} flags {:#x} uid {} gid {}", String::from_utf8_lossy(&path), p[0], p[1], p[2], p[3]));
    }
    // Port actions: PSPA_SPECIAL (type 0) sets the child's special port `which`; PSPA_REGISTERED_PORTS
    // (type 4) its registered ports in order, passed on as `which` 100, 101, 102.
    let mut ports = Vec::new();
    let mut reg = 100;
    if pa != 0 {
        let n = unsafe { *((pa + 4) as *const i32) }.clamp(0, 4096) as u64;
        for i in 0..n {
            let act = pa + 8 + i * 24;
            if !super::vm::inside(act, 24) { break; }
            let (kind, port, which) = unsafe { (*(act as *const i32), *((act + 8) as *const u32), *((act + 20) as *const i32)) };
            if kind == 0 { ports.push((which, port)); } else if kind == 4 { ports.push((reg, port)); reg += 1; } else { log(&format!("androk: posix_spawn port action {kind} skipped")); }
        }
    }
    let mut acts = Vec::new();
    if fa != 0 {
        let n = unsafe { *((fa + 4) as *const i32) }.clamp(0, 256) as u64;
        for i in 0..n {
            let act = fa + 8 + i * 1040;
            if !super::vm::inside(act, 1040) { break; }
            let (kind, fd) = unsafe { (*(act as *const i32), *((act + 4) as *const i32)) };
            let text = |at: u64| unsafe { CStr::from_ptr((act + at) as *const libc::c_char) }.to_bytes().to_vec();
            acts.push(match kind {
                0 => {
                    let (oflag, mode) = unsafe { (*((act + 8) as *const i32), *((act + 12) as *const u16)) };
                    let p = host(&text(14))?;
                    Act::Open(fd, CString::new(p.as_os_str().as_encoded_bytes()).map_err(|_| 22)?, crate::darwin::open_flags(oflag as u64), mode as u32)
                }
                1 => Act::Close(fd),
                2 => Act::Dup2(fd, unsafe { *((act + 8) as *const i32) }),
                3 => Act::Inherit(fd),
                5 => Act::Chdir(CString::new(host(&text(8))?.as_os_str().as_encoded_bytes()).map_err(|_| 22)?),
                k => { log(&format!("androk: posix_spawn file action {k} skipped")); continue; }
            });
        }
    }
    let setexec = flags & 0x40 != 0;
    if setexec { crate::ipc::exec_ports(&ports); }
    let task = if setexec { crate::ipc::task() } else { crate::ipc::spawn_task(&ports).ok_or_else(|| { log("androk: task table full: nothing more starts"); 35 })? };
    if let Some(p) = persona { crate::ipc::adopt_persona(task, p); }
    let mut env = strings(a[4]);
    inject(&String::from_utf8_lossy(&path), &mut env, &sp.root);
    if let Some(c) = container(&d, &env, &path) { crate::ipc::set_container(task, c); }
    // The new androk: --root, --shm, --task, the log, the environment, then the program and its arguments.
    let mut args: Vec<CString> = vec![c"androk".into(), c"--root".into(), CString::new(sp.root.as_os_str().as_encoded_bytes()).unwrap()];
    for v in ["--shm".to_string(), crate::shm::fd().to_string(), "--task".into(), task.to_string()] { args.push(CString::new(v).unwrap()); }
    // A spawn that names no type keeps this process's, as XNU keeps a task's.
    let kind = if d.kind != 0 { d.kind } else { super::thread::kind() };
    for v in ["--kind".to_string(), kind.to_string()] { args.push(CString::new(v).unwrap()); }
    if sp.trace { args.push(c"--trace".into()); }
    if let Some(l) = &sp.log { args.push(c"--log".into()); args.push(CString::new(l.as_str()).unwrap()); }
    for e in env { args.push(c"-e".into()); args.push(e); }
    if let Some(name) = argv.first().filter(|n| n.to_bytes() != path) { args.push(c"--argv0".into()); args.push(name.clone()); }
    args.push(CString::new(path.clone()).unwrap());
    args.extend(argv.into_iter().skip(1));
    let mut ptrs: Vec<*const libc::c_char> = args.iter().map(|s| s.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    let exe = c"/proc/self/exe";
    let dir = CString::new(host(b".")?.as_os_str().as_encoded_bytes()).map_err(|_| 22)?; // where Fs::new starts
    log(&format!("androk: posix_spawn {} as task {task}, type {kind:#x}{}", String::from_utf8_lossy(&path), if setexec { cost() } else { String::new() }));
    let child = if setexec { 0 } else { unsafe { libc::fork() } };
    if child < 0 { return Err(35); }
    if child > 0 {
        // Known before the child has started, as launchd checks its signature at once.
        crate::ipc::set_task(task, child, &String::from_utf8_lossy(&path));
        if a[0] != 0 && super::vm::inside(a[0], 4) { unsafe { *(a[0] as *mut i32) = child } }
        return Ok(0);
    }
    // The child (or this process with SETEXEC): system calls only from here.
    super::thread::unpin();
    unsafe {
        libc::chdir(dir.as_ptr());
        for act in &acts {
            match act {
                Act::Open(fd, p, fl, mode) => { let n = libc::open(p.as_ptr(), *fl, *mode); if n >= 0 && n != *fd { libc::dup2(n, *fd); libc::close(n); } }
                Act::Close(fd) => { libc::close(*fd); }
                Act::Dup2(fd, to) => { libc::dup2(*fd, *to); }
                Act::Inherit(fd) => { let f = libc::fcntl(*fd, libc::F_GETFD); if f >= 0 { libc::fcntl(*fd, libc::F_SETFD, f & !libc::FD_CLOEXEC); } }
                Act::Chdir(p) => { libc::chdir(p.as_ptr()); }
            }
        }
        if flags & 0x400 != 0 { libc::setsid(); }
        let _ = sigmask; // shortcut: the child starts with every signal open, whatever psa_sigmask says
        let mut none: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
        libc::execv(exe.as_ptr(), ptrs.as_ptr());
        libc::_exit(127);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stands in for androk's guest range: the tests run on the host, so their stack is "the guest"
    /// and anything below 4 GiB is a pointer the guest never had (the port name 0x1a03 among them).
    fn inside(a: u64, len: u64) -> bool { a >= 0x1_0000_0000 && a.checked_add(len).is_some() }

    #[test]
    fn tweaks_load_into_apps_and_the_daemons_they_name() {
        let root = std::env::temp_dir().join(format!("androk-tweaks-{}", std::process::id()));
        let lib = root.join("private/var/jb/usr/lib");
        std::fs::create_dir_all(lib.join("TweakInject")).unwrap();
        std::fs::create_dir_all(root.join("private/var/mobile")).unwrap();
        std::fs::write(lib.join("TweakInject.dylib"), "").unwrap();
        let ask = |path: &str, env: &[&str]| {
            let mut v: Vec<CString> = env.iter().map(|e| CString::new(*e).unwrap()).collect();
            inject(path, &mut v, &root);
            v.last().map(|e| e.to_str().unwrap().to_string()).unwrap_or_default()
        };
        let (app, daemon) = ("/Applications/MobileSafari.app/MobileSafari", "/usr/libexec/locationd");
        std::env::set_var("ANDROI_TWEAKS", "1");
        assert_eq!(ask(app, &["A=1"]), "A=1"); // no tweak yet
        std::fs::write(lib.join("TweakInject/a.dylib"), "").unwrap();
        std::fs::write(lib.join("TweakInject/a.plist"), "Filter = { Executables = ( \"locationd\" ); };").unwrap();
        let loads = "DYLD_INSERT_LIBRARIES=/var/jb/usr/lib/TweakInject.dylib";
        assert_eq!([ask(app, &["A=1"]), ask(daemon, &[]), ask("/usr/libexec/lsd", &[]), ask("/sbin/launchd", &[])], [loads, loads, "", ""]);
        assert_eq!(ask(app, &["DYLD_INSERT_LIBRARIES=/x"]), "DYLD_INSERT_LIBRARIES=/x:/var/jb/usr/lib/TweakInject.dylib");
        assert_eq!(ask(app, &["_SafeMode=1"]), "_SafeMode=1");
        std::fs::write(root.join("private/var/mobile/.eksafemode"), "").unwrap();
        assert_eq!(ask(app, &[]), "");
        std::fs::remove_file(root.join("private/var/mobile/.eksafemode")).unwrap();
        std::env::remove_var("ANDROI_TWEAKS");
        assert_eq!(ask(app, &[]), ""); // switched off
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_script_names_its_interpreter() {
        let words = |head: &[u8]| interpreter(head).map(|w| w.iter().map(|w| String::from_utf8(w.clone()).unwrap()).collect::<Vec<_>>().join("|"));
        assert_eq!(words(b"#!/bin/sh\necho #!x").as_deref(), Some("/bin/sh"));
        assert_eq!(words(b"#! /usr/bin/env  sh\t-e # why\n").as_deref(), Some("/usr/bin/env|sh|-e"));
        assert_eq!((words(b"#!\n/bin/sh"), words(b"echo"), words(b"")), (None, None, None));
    }

    #[test]
    fn a_descriptor_word_that_is_not_a_guest_pointer_is_ignored() {
        // An unfilled descriptor word once held the port name 0x1a03; reading it as the persona
        // pointer crashed mount-phase-2 (signal 11, fault address 0x1a03). Such a word is skipped.
        let mut desc = [0u64; 12];
        desc[10] = 50; // a persona size, as a real descriptor has
        desc[11] = 0x1a03; // ...but a port name where the pointer goes
        let d = desc_of(desc.as_ptr() as u64, inside);
        assert_eq!(d.persona, None);
        assert_eq!((d.flags, d.sigmask, d.file_actions, d.port_actions), (0, 0, 0, 0));
    }

    #[test]
    fn execve_has_setexec_without_a_guest_descriptor() {
        // execve (syscall 59) carries no spawn descriptor; its attributes live on androk's own
        // stack, which is not guest memory. SETEXEC must still be set, or mount -P 2 forks
        // apfs_boot_util instead of becoming it and exits 66.
        let d = exec_desc();
        assert_eq!(d.flags & 0x40, 0x40);
        assert_eq!((d.sigmask, d.file_actions, d.port_actions), (0, 0, 0));
        assert_eq!(d.persona, None);
    }

    #[test]
    fn a_filled_descriptor_is_read_back() {
        let mut attr = [0u32; 10];
        attr[0] = 0x1c0; // posix_spawn flags
        attr[2] = 0x1234; // sigmask, 8 bytes in
        attr[9] = 0x8000_0100; // psa_apptype: an app
        let persona = [501u32, 0, 501, 20];
        let actions = [0u64; 3];
        let mut desc = [0u64; 12];
        (desc[0], desc[1]) = (40, attr.as_ptr() as u64);
        desc[3] = actions.as_ptr() as u64;
        desc[10] = 16;
        desc[11] = persona.as_ptr() as u64;
        let (mut mac, mut sandbox) = (vec![0u8; 8 + 144], vec![0u8; 0x450]);
        sandbox[0xc] = 4;
        sandbox[0x50..0x54].copy_from_slice(b"/a/b");
        mac[4] = 1;
        mac[8..15].copy_from_slice(b"Sandbox");
        mac[136..144].copy_from_slice(&(sandbox.as_ptr() as u64).to_le_bytes());
        mac[144..152].copy_from_slice(&0x450u64.to_le_bytes());
        (desc[6], desc[7]) = (mac.len() as u64, mac.as_ptr() as u64);
        let d = desc_of(desc.as_ptr() as u64, inside);
        assert_eq!((d.flags, d.sigmask, d.kind), (0x1c0, 0x1234, 0x100));
        assert_eq!(d.file_actions, actions.as_ptr() as u64);
        assert_eq!(d.port_actions, 0);
        assert_eq!(d.persona, Some([501, 0, 501, 20]));
        assert_eq!(d.container, b"/a/b");
        // Without one in the descriptor: the container the program's home is in; the user's home for an extension.
        let none = exec_desc();
        let env = |home: &str| vec![c"A=1".into(), CString::new(format!("HOME={home}")).unwrap()];
        let (there, user) = (env("/var/mobile/Containers/Data/PluginKitPlugin/X"), env("/var/mobile"));
        assert_eq!(container(&d, &there, b"/x"), Some(&b"/a/b"[..]));
        assert_eq!(container(&none, &there, b"/x"), Some(&b"/var/mobile/Containers/Data/PluginKitPlugin/X"[..]));
        assert_eq!(container(&none, &user, b"/A.app/PlugIns/B.appex/B"), Some(&b"/private/var/mobile"[..]));
        assert_eq!(container(&none, &user, b"/usr/libexec/lsd"), None);
    }
}
