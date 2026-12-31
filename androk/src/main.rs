#![cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
//! androk: Androi's kernel. Runs one iOS program from a prepared firmware root, with this process
//! as its kernel: guest code runs natively, its XNU system calls are trapped and answered here.
//!
//!   androk --root DIR [--trace] [--log FILE] [-e KEY=VALUE]... /guest/path [args...]
//!   androk --selftest      a tiny built-in Mach-O prints a line through `svc #0x80`

mod battery;
mod passcode;
mod net;
mod wifi;
mod config;
mod darwin;
mod macho;
mod ipc;
mod shm;
mod codesign;
mod identity;
mod iokit;
mod iosurface;
mod scaler;
mod jetsam;
mod usage;
mod panel;
mod hid;
mod audio;
mod camera;
mod gpu;
mod display;
mod names;
mod path;
mod attrlist;
mod fsevents;
#[cfg(target_arch = "aarch64")]
mod isa;
mod rewrite;
#[cfg(target_arch = "aarch64")]
mod run;
#[cfg(target_arch = "aarch64")]
#[global_allocator]
static MEMORY: run::Counted = run::Counted;

/// A static arm64 Mach-O that writes `msg` and exits 7 (for --selftest and the tests).
pub fn hello(msg: &[u8]) -> Vec<u8> {
    let base = 0x1_0000_0000u64;
    let code: [u32; 8] = [
        0xD2800020,                                 // mov x0, #1
        0x10000000 | (7 << 5) | 1,                  // adr x1, msg (right after the code)
        0xD2800002 | ((msg.len() as u32) << 5),     // mov x2, #len
        0xD2800090,                                 // mov x16, #4 (write)
        0xD4001001,                                 // svc #0x80
        0xD28000E0,                                 // mov x0, #7
        0xD2800030,                                 // mov x16, #1 (exit)
        0xD4001001,                                 // svc #0x80
    ];
    let mut text: Vec<u8> = code.iter().flat_map(|w| w.to_le_bytes()).collect();
    text.extend_from_slice(msg);
    let name16 = |name: &str| { let mut n = [0u8; 16]; n[..name.len()].copy_from_slice(name.as_bytes()); n };
    let mut cmds = Vec::new();
    let mut seg = |name: &str, vm: u64, vms: u64, fs: u64, prot: u32, code: Option<u64>| {
        cmds.extend(0x19u32.to_le_bytes());
        cmds.extend((72 + 80 * code.is_some() as u32).to_le_bytes());
        cmds.extend(name16(name));
        for v in [vm, vms, 0, fs] { cmds.extend(v.to_le_bytes()); }
        cmds.extend(prot.to_le_bytes());
        cmds.extend(prot.to_le_bytes());
        cmds.extend((code.is_some() as u32).to_le_bytes());
        cmds.extend(0u32.to_le_bytes());
        if let Some(size) = code {
            cmds.extend(name16("__text"));
            cmds.extend(name16(name));
            cmds.extend((vm + 0x1000).to_le_bytes());
            cmds.extend(size.to_le_bytes());
            for v in [0x1000u32, 2, 0, 0, 0x8000_0400, 0, 0, 0] { cmds.extend(v.to_le_bytes()); }
        }
    };
    seg("__PAGEZERO", 0, base, 0, 0, None);
    seg("__TEXT", base, 0x4000, (0x1000 + text.len()) as u64, 5, Some(32));
    cmds.extend(5u32.to_le_bytes());
    cmds.extend((16 + 34 * 8u32).to_le_bytes());
    cmds.extend(6u32.to_le_bytes());
    cmds.extend(68u32.to_le_bytes());
    let mut regs = [0u64; 34];
    regs[32] = base + 0x1000;
    for r in regs { cmds.extend(r.to_le_bytes()); }
    let mut f = Vec::new();
    for v in [0xfeed_facfu32, 0x0100_000c, 0, macho::MH_EXECUTE, 3, cmds.len() as u32, 0, 0] { f.extend(v.to_le_bytes()); }
    f.extend(cmds);
    f.resize(0x1000, 0);
    f.extend(text);
    f
}

fn main() {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let mut root = None;
    let (mut trace, mut log, mut env, mut rest) = (false, None, Vec::new(), Vec::new());
    let (mut shm, mut task, mut kind, mut argv0): (Option<i32>, Option<i32>, u32, Option<String>) = (None, None, 0, None);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => { root = args.get(i + 1).cloned(); i += 1; }
            "--log" => { log = args.get(i + 1).cloned(); i += 1; }
            "-e" => { if let Some(e) = args.get(i + 1) { env.push(e.clone()); } i += 1; }
            "--trace" => trace = true,
            // A process androk spawned: the shared kernel memory it inherits, and its task there.
            "--shm" => { shm = args.get(i + 1).and_then(|v| v.parse().ok()); i += 1; }
            "--task" => { task = args.get(i + 1).and_then(|v| v.parse().ok()); i += 1; }
            "--kind" => { kind = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(0); i += 1; }
            "--argv0" => { argv0 = args.get(i + 1).cloned(); i += 1; }
            "--selftest" => {
                let dir = std::env::temp_dir().join(format!("androk-selftest-{}", std::process::id()));
                let _ = std::fs::create_dir_all(dir.join("bin"));
                std::fs::write(dir.join("bin/hello"), hello(b"androk: hello from iOS code\n")).unwrap_or_else(|e| panic!("selftest file in {}: {e}", dir.display()));
                root = Some(dir.to_string_lossy().into_owned());
                rest = vec!["/bin/hello".to_string()];
                break;
            }
            _ => { rest = args[i..].to_vec(); break; }
        }
        i += 1;
    }
    let (Some(root), false) = (root, rest.is_empty()) else {
        eprintln!("usage: androk --root DIR [--trace] [--log FILE] [-e KEY=VALUE]... /guest/path [args...] | --selftest");
        std::process::exit(2);
    };
    #[cfg(target_arch = "aarch64")]
    {
        // ANDROI_SYSTEM_ENV ("NAME=value;..."): added to every program's environment where it has
        // no value of that name (iDroid's --system-env), so launchd's daemons get it too.
        for e in std::env::var("ANDROI_SYSTEM_ENV").unwrap_or_default().split(';').filter(|e| e.contains('=')) {
            let name = &e[..=e.find('=').unwrap()];
            if !env.iter().any(|v: &String| v.starts_with(name)) { env.push(e.to_string()); }
        }
        // iOS keeps the icons this one draws for good, the bad ones of a poor GPU driver too (rust/src/ios.rs, `icons`).
        if std::env::var("ANDROI_CPU_ICONS").is_ok_and(|v| v == "1") && rest.first().is_some_and(|p| p.ends_with("/iconservicesagent")) { std::env::remove_var("ANDROI_GPU"); }
        // Ask the GPU host for its device now, outside the kernel lock (IOKit asks under it).
        let _ = gpu::present();
        let r = run::run(run::Options { root: root.into(), trace, log, argv: rest, argv0, env, shm, task, kind });
        if let Err(e) = r { use std::io::Write; let _ = writeln!(std::io::stderr(), "androk: {e}"); std::process::exit(1); }
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = (root, trace, log, env, kind, argv0);
        eprintln!("androk runs iOS code natively, so only on arm64");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hello_parses() {
        let img = crate::macho::parse(&crate::hello(b"hi\n")).unwrap();
        assert_eq!(img.filetype, crate::macho::MH_EXECUTE);
        assert_eq!(img.thread_pc, Some(0x1_0000_1000));
        assert_eq!(img.code, vec![(0x1_0000_1000, 32)]);
        assert_eq!(img.span(0x1_0000_0000), (0x1_0000_0000, 0x1_0000_4000));
    }

    #[test]
    fn a_mapping_finds_its_slice() {
        let h = crate::hello(b"hi\n");
        let (one, two) = (0x4000usize, 0x4000 + h.len().next_multiple_of(0x4000));
        let words = [0xcafe_babe, 2, 0x100_000c, 0, one as u32, h.len() as u32, 14, 0x100_000c, 0x8000_0002, two as u32, h.len() as u32, 14];
        let mut fat: Vec<u8> = words.iter().flat_map(|w: &u32| w.to_be_bytes()).collect();
        for at in [one, two] { fat.resize(at, 0); fat.extend(&h); }
        let base = |at| crate::macho::parse_at(&fat, at).map(|i| i.base as usize).ok();
        assert_eq!((base(None), base(Some(one as u64)), base(Some(two as u64 + 64)), base(Some(0))), (Some(one), Some(one), Some(two), None));
    }
}
