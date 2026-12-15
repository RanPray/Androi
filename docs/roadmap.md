# Roadmap

| Stage | What | State |
| --- | --- | --- |
| 1 | The app: Liquid Glass UI, setup, device check, firmware download and import, settings | done |
| 2 | Stop and Resume download; firmware preparation (AEA, APFS, cryptexes); androk loads iOS programs and answers first system calls; boot screen; Share logs ZIP | in progress |
| 3 | dyld and launchd: Mach messages, threads, the first iOS processes and daemons | started: command-line programs run to their end |
| 4 | SpringBoard: the iOS Home Screen | planned |
| 5 | Display, touch, sound, sensors; Metal through Vulkan | planned |
| 6 | More firmware: other iOS versions, iPadOS | later |

## Stage 2, in detail

- [x] Download with Stop and Resume (HTTP ranges), Cancel with a question
- [x] IPSW reader, CRC check
- [x] AEA decryption, key from Apple
- [x] APFS reader: sealed volumes, decmpfs (zlib, LZVN, LZFSE, LZBITMAP)
- [x] Cryptex layout
- [x] Boot screen with the Androi logo
- [x] Share logs ZIP
- [x] androk: Mach-O and dyld loading, seccomp traps, commpage, first BSD calls and Mach traps
- [ ] androk tested on a phone
- [x] A ramdisk program runs to its end (`expr 6 '*' 7` prints 42)
- [ ] Preparation as a background service

## Stage 3 needs

- [x] Mach ports and `mach_msg` in one task, kernel answers for host and task ports.
- [x] Threads, the workqueue and `ulock`.
- [x] launchd starts as pid 1 and waits for events.
- `kevent` that delivers events.
- `posix_spawn` and Mach messages between processes.
- launchd, `bootstrap_look_up`, XPC.
- Enough IOKit for the daemons to start.

## Stage 5 needs

- IOSurface in androk: picture memory every iOS process shares, and the framebuffer's swaps
  shown in the app.
- **androgpu**, Androi's own GPU path, written in Rust:
  - `androgpu.bundle`: a Metal driver for iOS (the `MTLDevice` family of classes), which iOS's
    Metal loads for the accelerator androk shows in IOKit.
  - `androgpu-host`: carries out the bundle's commands on the phone's GPU, in two ways:
    - Vulkan phones: [metal2vulkan](https://github.com/steelbrain/metal2vulkan)
      (GPL-2.0-or-later) turns Metal's commands and its shaders (AIR, the bitcode in `.metallib`
      files) into Vulkan and SPIR-V.
    - Phones with no usable Vulkan: [wgpu](https://wgpu.rs) on OpenGL ES, with the same SPIR-V
      shaders translated by naga.
    So every supported phone draws with its GPU.
  - Studied from iDroid's GPU path (reims-vgpu and metal2vulkan); Androi's own code aims to be
    steadier and to work on more GPUs (Adreno, Mali, PowerVR, Xclipse).
- Touch, keyboard, audio, sensors from Android.
