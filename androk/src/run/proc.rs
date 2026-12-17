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
    while list != 0 {
        let p = unsafe { *(list as *const u64) };
        if p == 0 || v.len() > 4096 { break; }
        v.push(unsafe { CStr::from_ptr(p as *const libc::c_char) }.to_owned());
        list += 8;
    }
    v
}

/// One file action, worked out before the fork (the child only makes system calls).
enum Act { Open(i32, CString, i32, u32), Close(i32), Dup2(i32, i32), Inherit(i32), Chdir(CString) }

/// posix_spawn(pid*, path, adesc, argv, envp)
#[allow(static_mut_refs)]
pub fn posix_spawn(a: [u64; 8], host: impl Fn(&[u8]) -> Result<std::path::PathBuf, i32>) -> Result<u64, i32> {
    let Some(sp) = (unsafe { SPAWN.as_ref() }) else { return Err(45) };
    let path = unsafe { CStr::from_ptr(a[1] as *const libc::c_char) }.to_bytes().to_vec();
    let hp = host(&path)?;
    if !hp.is_file() { return Err(2); }
    let (mut flags, mut sigmask, mut fa, mut pa) = (0u16, 0u32, 0u64, 0u64);
    let mut persona = None;
    if a[2] != 0 {
        let desc = unsafe { std::slice::from_raw_parts(a[2] as *const u64, 12) };
        if desc[1] != 0 { unsafe { flags = *(desc[1] as *const u16); sigmask = *((desc[1] + 8) as *const u32); } }
        fa = desc[3];
        pa = desc[5];
        if desc[10] >= 16 && desc[11] != 0 {
            let p = unsafe { std::slice::from_raw_parts(desc[11] as *const u32, 4) };
            persona = Some([p[0], p[1], p[2], p[3]]);
            log(&format!("androk: posix_spawn {}: persona id {} flags {:#x} uid {} gid {}", String::from_utf8_lossy(&path), p[0], p[1], p[2], p[3]));
        }
    }
    // Port actions: PSPA_SPECIAL (type 0) sets the child's special port `which`; PSPA_REGISTERED_PORTS
    // (type 4) its registered ports in order, passed on as `which` 100, 101, 102.
    let mut ports = Vec::new();
    let mut reg = 100;
    if pa != 0 {
        let n = unsafe { *((pa + 4) as *const i32) }.clamp(0, 4096) as u64;
        for i in 0..n {
            let act = pa + 8 + i * 24;
            let (kind, port, which) = unsafe { (*(act as *const i32), *((act + 8) as *const u32), *((act + 20) as *const i32)) };
            if kind == 0 { ports.push((which, port)); } else if kind == 4 { ports.push((reg, port)); reg += 1; } else { log(&format!("androk: posix_spawn port action {kind} skipped")); }
        }
    }
    let mut acts = Vec::new();
    if fa != 0 {
        let n = unsafe { *((fa + 4) as *const i32) }.clamp(0, 256) as u64;
        for i in 0..n {
            let act = fa + 8 + i * 1040;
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
    let task = if setexec { crate::ipc::task() } else { crate::ipc::spawn_task(&ports).ok_or(35)? };
    if let Some(p) = persona { crate::ipc::adopt_persona(task, p); }
    // The new androk: --root, --shm, --task, the log, the environment, then the program and its arguments.
    let mut args: Vec<CString> = vec![c"androk".into(), c"--root".into(), CString::new(sp.root.as_os_str().as_encoded_bytes()).unwrap()];
    for v in ["--shm".to_string(), crate::shm::fd().to_string(), "--task".into(), task.to_string()] { args.push(CString::new(v).unwrap()); }
    if sp.trace { args.push(c"--trace".into()); }
    if let Some(l) = &sp.log { args.push(c"--log".into()); args.push(CString::new(l.as_str()).unwrap()); }
    for e in strings(a[4]) { args.push(c"-e".into()); args.push(e); }
    let argv = strings(a[3]);
    args.push(CString::new(path.clone()).unwrap()); // shortcut: the program's argv[0] becomes its path
    args.extend(argv.into_iter().skip(1));
    let mut ptrs: Vec<*const libc::c_char> = args.iter().map(|s| s.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    let exe = c"/proc/self/exe";
    log(&format!("androk: posix_spawn {} as task {task}", String::from_utf8_lossy(&path)));
    let child = if setexec { 0 } else { unsafe { libc::fork() } };
    if child < 0 { return Err(35); }
    if child > 0 {
        // Known before the child has started, as launchd checks its signature at once.
        crate::ipc::set_task(task, child, &String::from_utf8_lossy(&path));
        if a[0] != 0 { unsafe { *(a[0] as *mut i32) = child } }
        return Ok(0);
    }
    // The child (or this process with SETEXEC): system calls only from here.
    unsafe {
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
