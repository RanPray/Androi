//! task_info and host_statistics: what a program or the phone uses. Each answer is as long as XNU's for that
//! question, never as long as the caller says: many apps count their structure in bytes instead of words, and more
//! would run over their stack (TikTok). Layouts from osfmk/mach/{task_info,vm_statistics}.h and iDroid's mig.cpp (GPL-3.0).

fn wide(v: u64) -> [u32; 2] { [v as u32, (v >> 32) as u32] }

/// A line of /proc/<pid>/status or /proc/meminfo, in bytes.
fn bytes_of(text: &str, name: &str) -> u64 {
    text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(':')?.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) << 10
}

/// CPU time in user and kernel, as time_value_t. Of this process only.
fn cpu(mine: bool) -> [u32; 4] {
    let mut r: libc::rusage = unsafe { std::mem::zeroed() };
    if mine { unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut r) }; }
    [r.ru_utime.tv_sec as u32, r.ru_utime.tv_usec as u32, r.ru_stime.tv_sec as u32, r.ru_stime.tv_usec as u32]
}

/// task_info of the process with this host pid; None for a flavor XNU has not. TASK_AUDIT_TOKEN and TASK_DYLD_INFO are ipc.rs's.
pub fn task(flavor: u32, pid: i32) -> Option<Vec<u32>> {
    let mine = pid == std::process::id() as i32;
    let status = || std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    Some(match flavor {
        1 | 2 | 7 | 25 => vec![0; 8], // TASK_ABSOLUTETIME, EVENTS, KERNELMEMORY, WAIT_STATE_INFO
        3 => cpu(mine).to_vec(),
        4 => { // TASK_BASIC_INFO_32
            let s = status();
            let small = |n: &str| bytes_of(&s, n).min(u32::MAX as u64) as u32;
            [&[0, small("VmSize"), small("VmRSS")][..], &cpu(mine), &[1]].concat()
        }
        5 | 18 => { // TASK_BASIC_INFO_64, _64_2
            let s = status();
            [&[0][..], &wide(bytes_of(&s, "VmSize")), &wide(bytes_of(&s, "VmRSS")), &cpu(mine), &[1]].concat()
        }
        16 => vec![0; 4], // TASK_AFFINITY_TAG_INFO
        19 => vec![0; 16], // TASK_EXTMOD_INFO
        20 => { // MACH_TASK_BASIC_INFO
            let s = status();
            [&wide(bytes_of(&s, "VmSize"))[..], &wide(bytes_of(&s, "VmRSS")), &wide(bytes_of(&s, "VmHWM")), &cpu(mine), &[1, 0]].concat()
        }
        21 => vec![0; 12], // TASK_POWER_INFO
        22 | 23 => { // TASK_VM_INFO, _PURGEABLE
            let s = status();
            let own = bytes_of(&s, "RssAnon") + bytes_of(&s, "VmSwap"); // phys_footprint: without files' pages
            let mut v = vec![0; 93];
            let mut put = |at: usize, n: u64| v[at / 4..at / 4 + 2].copy_from_slice(&wide(n));
            for (at, n) in [(0, bytes_of(&s, "VmSize")), (8, 256 | 0x4000 << 32), (16, bytes_of(&s, "VmRSS")), (24, bytes_of(&s, "VmHWM")), (48, own), (56, own),
                (144, own), (168, own), (336, if mine { crate::ipc::available_memory() } else { 0 })] { put(at, n); }
            v
        }
        26 => vec![0; 26], // TASK_POWER_INFO_V2
        28 => vec![3], // TASK_FLAGS_INFO: 64-bit
        _ => return None,
    })
}

/// host_statistics (`wide`: host_statistics64); None for a flavor XNU has not. Pages are iOS's, of 16 KB.
pub fn host(flavor: u32, wide: bool) -> Option<Vec<u32>> {
    let vm = |words: usize| {
        let m = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let pages = |n: &str| (bytes_of(&m, n) >> 14) as u32;
        let mut v = vec![0; words];
        v[..4].copy_from_slice(&[pages("MemFree"), pages("Active"), pages("Inactive"), pages("Unevictable") + pages("SUnreclaim")]);
        if words == 40 { v[34] = pages("Active(file)") + pages("Inactive(file)"); v[35] = pages("Active(anon)") + pages("Inactive(anon)"); }
        v
    };
    Some(match flavor {
        1 => vec![0; 6], // HOST_LOAD_INFO
        2 => vm(15), // HOST_VM_INFO
        3 => vec![0; 4], // HOST_CPU_LOAD_INFO
        4 if wide => vm(40), // HOST_VM_INFO64
        5 | 6 => vec![0; 12], // HOST_EXTMOD_INFO64, HOST_EXPIRED_TASK_INFO
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn answers_are_as_long_as_xnus() {
        let me = std::process::id() as i32;
        for (flavor, words) in [(1, 8), (2, 8), (3, 4), (4, 8), (5, 10), (7, 8), (16, 4), (18, 10), (19, 16), (20, 12), (21, 12), (22, 93), (25, 8), (26, 26), (28, 1)] {
            assert_eq!(super::task(flavor, me).unwrap().len(), words, "task_info {flavor}");
        }
        assert_eq!((super::task(99, me), super::host(4, false), super::host(99, true)), (None, None, None));
        for (flavor, words) in [(1, 6), (2, 15), (3, 4), (4, 40)] { assert_eq!(super::host(flavor, true).unwrap().len(), words, "host_statistics {flavor}"); }
    }

    #[test]
    fn a_program_sees_its_memory_and_the_phones() {
        let v = super::task(18, std::process::id() as i32).unwrap();
        let word = |i: usize| v[i] as u64 | (v[i + 1] as u64) << 32;
        assert!(word(3) > 100 << 10 && word(1) >= word(3), "{v:?}");
        assert!(super::host(4, true).unwrap()[0] > 0);
        assert_eq!(super::bytes_of("VmRSS:\t   12 kB\nRssAnon:\t 4 kB\n", "RssAnon"), 4096);
    }
}
