# Roadmap

| Part | What | State |
| --- | --- | --- |
| 1 | The app: Liquid Glass UI, setup, device check, firmware download and import, settings | done |
| 2 | Stop and Resume download; firmware preparation (AEA, APFS, cryptexes); androk loads iOS programs and answers first system calls; boot screen; Share logs ZIP | done |
| 3 | dyld and launchd: Mach messages between processes, `kevent`, `posix_spawn`, XPC | done (CI) |
| 4 | The daemons and SpringBoard | done (CI): about 360 programs, SpringBoard and backboardd running |
| 5 | Display: IOSurface, IOMobileFramebuffer, the window server | in progress: the display opens, the window server starts |
| 6 | GPU: androgpu (Metal driver for iOS, wgpu on the phone) | started: Metal loads `AndroiGPU.bundle` |
| 7 | Touch, keyboard, sound, sensors | planned |
| 8 | More firmware: other iOS versions, iPadOS | later |

## Part 2, in detail

- [x] Download with Stop and Resume (HTTP ranges), Cancel with a question
- [x] IPSW reader, CRC check
- [x] AEA decryption, key from Apple
- [x] APFS reader: sealed volumes, decmpfs (zlib, LZVN, LZFSE, LZBITMAP)
- [x] Cryptex layout
- [x] Boot screen with the Androi logo
- [x] Share logs ZIP
- [x] androk: Mach-O and dyld loading, seccomp traps, commpage, first BSD calls and Mach traps
- [ ] androk tested on a phone (first with 1.0.0)
- [x] A ramdisk program runs to its end (`expr 6 '*' 7` prints 42)
- [ ] Preparation as a background service

## Part 3 needs

- [x] Mach ports and `mach_msg` in one task, kernel answers for host and task ports.
- [x] Threads, the workqueue and `ulock`.
- [x] launchd starts as pid 1 and waits for events.
- [x] `kevent` that delivers events (fd, timer, Mach port, workloop, the event manager lane).
- [x] `posix_spawn` and Mach messages between processes.
- [x] launchd, `bootstrap_look_up`, XPC.
- [x] Enough IOKit for the daemons to start.

## Parts 5 and 6 need

- IOSurface in androk: picture memory every iOS process shares, and the framebuffer's swaps
  shown in the app.
- **androgpu**, Androi's own GPU path, written in Rust:
  - `androgpu.bundle`: a Metal driver for iOS (the `MTLDevice` family of classes), which iOS's
    Metal loads for the accelerator androk shows in IOKit.
  - Its own user client in androk (not IOGPU's command submission): a ring of commands the
    bundle writes and the app reads.
  - The phone side: the app carries out the commands with [wgpu](https://wgpu.rs), on Vulkan, or on
    OpenGL ES where Vulkan is missing, so every supported phone draws with its GPU.
  - Shaders: Metal's AIR (the bitcode in `.metallib` files) translated to SPIR-V for wgpu.
    metal2vulkan's translator (GPL-2.0-or-later or LGPL-3.0-or-later) may be used for this.
  - Built on GitHub Actions' macOS runner (Xcode, the iOS SDK), cached by its sources.
  - Status: iOS 18's Metal finds the accelerator and loads `AndroiGPU.bundle`; its
    `IOGPUMetalDevice` subclass is a skeleton. Target: the phone's display rate (60, 90, 120 or
    144 Hz).
- Touch, keyboard, audio, sensors from Android.

## After boot works

- **Boot caches:** keep the Data volume after the first boot (app migration, LaunchServices
  database), optionally ship that seed in the APK, and keep a Vulkan pipeline cache for GPU
  shaders. Turn off debug traces in release builds.
- **Smooth frames** (Settings, off by default): holds 1 to 3 finished frames in a buffer and
  shows them at an even pace, so a late frame from iOS does not show as a stutter. Meant for
  slow phones (4 GB RAM, older GPUs, CPU rendering). Cost: touch feels 8 to 25 ms late at
  120 Hz. Options: Off (recommended), 1 frame, 2 frames, Auto (buffers only while frames come
  late). Settings text says it is not recommended because of the delay.
