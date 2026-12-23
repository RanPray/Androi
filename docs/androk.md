# androk, the kernel

androk is a small kernel written in Rust. It stands in for Apple's XNU, so iOS programs can run as
normal Linux processes inside the Androi app. It does not boot a machine: Linux stays the real
kernel. androk loads iOS programs, traps the system calls they make and answers them the way XNU
would.

> **State:** iOS 18.7.2 runs under androk, from launchd to the Home Screen and its apps: about 360
> programs. On every push CI runs androk's tests and boots iOS on an arm64 Linux machine; on phones it is
> tested on a Poco F7. What is missing is under [What works](#what-works), last points, and
> [Next](#next).

androk follows the design of iDroid's kernel, `ikernel` (GPL-3.0), ported to Rust. See
[Licenses](../README.md#licenses).

## Why no emulation is needed

Android phones and iPhones both use arm64 CPUs. An iOS program is arm64 machine code. The CPU can
run it as it is. Only two things differ:

1. **The kernel.** iOS asks XNU for files, memory, threads and messages. Linux does not understand
   these calls.
2. **A few instructions.** iOS code for the A12 is arm64e. It reads its thread pointer from
   `tpidrro_el0` and signs pointers with PAC.

androk handles both.

## How a system call is answered

iOS calls the kernel with `svc #0x80`. The call number is in `x16`:

| `x16` | Kind |
| --- | --- |
| positive | BSD system call (`open`, `read`, `mmap`, ...) |
| negative | Mach trap (`mach_msg`, `task_self_trap`, ...) |
| `0x80000000` | platform call (set or read the thread pointer) |

1. androk loads the iOS program into a fixed address range: `0x1_0000_0000` to `0x10_0000_0000`.
2. It installs a seccomp filter. The filter looks at the address of each system call. A call from
   inside the iOS range goes to `SECCOMP_RET_TRAP`; androk's own calls pass.
3. The trap raises `SIGSYS`. androk's handler runs on its own signal stack.
4. It reads `x16` and the arguments, does the work with Linux calls, and writes the result to `x0`
   and `x1`. The carry flag (bit 29 of `pstate`) marks an error, as on XNU.
5. The iOS code goes on at the next instruction. It cannot tell that the kernel is not XNU.

## Memory layout

| Address | What |
| --- | --- |
| `0x1_0000_0000` | Start of the iOS range (reserved, `PROT_NONE`) |
| `0x1_7000_0000` | Top of the main stack, 8 MiB |
| `0x2_0000_0000` | Start of androk's allocations (`vm_allocate`, `mmap`) |
| `0xF_FFFF_4000` | Commpage, read-only copy |
| `0xF_FFFF_C000` | Commpage |
| `0x10_0000_0000` | End of the iOS range |

The commpage holds what iOS reads without a system call: CPU family (`0x07d34b9f`, A12), CPU count,
page size and a 24 MHz `mach_absolute_time` base.

## Starting a program

1. Parse the Mach-O (thin or fat, arm64 or arm64e) and map its segments.
2. Load `dyld` from `LC_LOAD_DYLINKER`.
3. Build the stack as XNU does: Mach header, `argc`, `argv`, `envp` and the `apple[]` strings
   (`executable_path`, `ptr_munge`, `main_stack`, `arm64e_abi=os`, `stack_guard`,
   `malloc_entropy`, ...).
4. Rewrite code as it is mapped: `mrs xN, tpidrro_el0` becomes `mov xN, x18` (androk keeps the iOS
   thread pointer in `x18`). On CPUs with PAC, the PAC keys are turned off with `prctl`; on CPUs
   without PAC, PAC instructions are rewritten (from Bergamota's pacstrip).
5. Jump to dyld's entry point (`LC_UNIXTHREAD`).

## Files and paths

androk gives iOS its own root folder (`--root`, for example `ios/ramdisk`). A path like `/usr/lib`
is resolved inside that folder, symbolic links included. `/dev` goes to the real `/dev`.

## What works

- **Files:** `open`/`openat`, `read`, `write`, `pread`, `pwrite`, `lseek`, `close`, `dup`, `pipe`,
  `stat`/`lstat`/`fstat`/`fstatat`, `statfs64`, `access`, `readlink`(`at`), `mkdir`(`at`), `rmdir`,
  `unlink`(`at`), `rename`(`at`), `symlink`(`at`), `chdir`, `fchdir`, `chmod`, `truncate`,
  `getdirentries64`, `fcntl` (with `F_GETPATH`). Paths relative to a directory descriptor work.
- **Process:** `exit`, `getpid` (launchd gets pid 1), `setsid`, `kill` of itself, `proc_info`, `csops`, `gettimeofday`, signal masks, `__pthread_kill`,
  `sysctl`, `sysctlbyname`, `getentropy`, `getrlimit`, `thread_selfid`, `ulock`,
  `abort_with_payload`, `__mac_syscall` (AMFI and Sandbox allow everything), `iopolicysys`, `fsctl`,
  `shm_open`, `sigsuspend`, policy calls (`memorystatus_control`, `persona`, ...) answered with 0.
- **Threads:** `bsdthread_create`, `bsdthread_terminate`, the workqueue (`workq_kernreturn` starts
  `_pthread_wqthread`), `ulock_wait`/`ulock_wake` on Linux futexes. Each guest thread is a host thread.
- **Memory:** `mmap`, `munmap`, `mprotect`, `madvise`.
- **Sockets:** `socket`, `connect`, `bind` (unix paths go under the iOS root).
- **Mach:** ports, `task_self`, `host_self`, `vm_allocate`, `vm_map`, `vm_deallocate`, `vm_protect`,
  `mach_timebase_info`, `mach_absolute_time`.
- **Mach messages** (`mach_msg`, `mach_msg2`), one task: messages between the task's own ports (with
  out-of-line memory), and the kernel's answers on the task, host and thread ports: `host_info`,
  `host_page_size`, `host_get_clock_service`, `host_get_special_port`, `task_info`,
  `task_get_special_port`, `task_set_special_port`, `mach_port_allocate` and more.
- **Mach messages between processes:** a shared memory arena holds every port and queue; port
  sets, send-once rights, dead ports with their notifications, port guards and contexts.
- **Events:** `kevent`, `kevent64`, `kevent_qos`, `kevent_id`: file descriptors, timers, Mach
  ports (with receive into the event), processes, `EVFILT_USER`, workloops, and the event manager
  thread that arms libdispatch's timers.
- **Processes:** `posix_spawn` (with port actions and SETEXEC), `wait4`, `proc_info`, xpcproxy.
- **launchd** starts as pid 1 and starts the system: about 360 programs, XPC services among them,
  SpringBoard and backboardd running.
- **IOKit:** a registry from the device tree, matching, properties, user clients for the
  framebuffer (IOMobileFramebuffer), IOSurface, HID, and the GPU accelerator.
- **Devices:** the framebuffer's swaps and the GPU's commands go to the app, touches, buttons and the
  battery come from it (`panel.rs`, `gpu.rs`), sound and volume pass both ways (`audio.rs`).
- **Network:** iOS sees the phone's Wi-Fi or mobile data as `en0` (`net.rs`, `config.rs`, `wifi.rs`); its sockets are the phone's.
- **Hardware:** camera, flashlight, microphone, vibration motor and motion sensors come from the app over sockets (`camera.rs`, `audio.rs`, `hid.rs`).
- **File events:** androk writes changes in the folders the Files app shows to fseventsd (`fsevents.rs`). The
  Files app does not show a new folder yet all the same.
- **Not yet:** video recording, Bluetooth, telephony, `kevent` for signals, Mach exception ports.
  Every missing call is written to the log with its name.

## Running androk

```sh
androk --selftest --log androk.log                         # a built-in Mach-O: write, exit 7
androk --root ios/ramdisk --log androk.log /bin/expr 6 '*' 7
androk --root ios/ramdisk --trace --log androk.log /bin/ls  # log every call
```

androk runs only on arm64 Linux (an Android phone, or an arm64 computer). In the APK it is
`lib/arm64-v8a/libandrok.so`, an executable started from the app's native library folder.

## Next

- `kevent` for signals, Mach exception ports.
- Video recording, through Android's encoder.
- More is in the [Roadmap](roadmap.md).
