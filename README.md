<p align="center">
  <img src="assets/androi-icon.svg" alt="Androi" width="112" height="112">
</p>

<h1 align="center">Androi</h1>

<p align="center">
  Run iOS on your Android phone, inside an ordinary app.<br>
  No root. No flashing. Written in Rust.
</p>

<p align="center">
  <a href="docs/install.md">Install</a> ·
  <a href="docs/phones.md">Phones</a> ·
  <a href="docs/faq.md">FAQ</a> ·
  <a href="docs/androk.md">androk</a> ·
  <a href="#status">Status</a> ·
  <a href="#requirements">Requirements</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#building">Building</a> ·
  <a href="#licenses">Licenses</a>
</p>

---

Androi aims to run unmodified iOS on an arm64 Android phone. The first supported firmware is iOS
18.7.2 for the iPhone XR (`iPhone11,8`, build `22H124`); other iOS versions, and iPadOS, can follow
once the kernel works. The phone's CPU runs iOS code directly: there is no CPU
emulation and no virtual machine. A small kernel written in Rust, **androk**, will answer the system
calls iOS makes, in the place of Apple's XNU kernel.

> **Version 1.0.0. iOS boots, but draws nothing yet.** The app downloads the firmware (with Stop
> and Resume), decrypts and unpacks it on the phone, and starts **androk**. Under androk, launchd
> starts about 360 iOS programs: the system daemons, backboardd, SpringBoard. backboardd opens the
> display and starts its window server. **Nothing appears on screen yet**, because iOS draws only
> with Metal, the GPU, and Androi's own GPU driver (**androgpu**) is at its start. Until then you
> see the Androi boot screen. Androi contains no Apple software: the app downloads the firmware
> from Apple's servers, or you import your own copy.

<p align="center">
  <img src="docs/images/screens.png" alt="Androi screens: setup, device check, firmware, home, settings" width="100%">
</p>
<p align="center">
  <img src="docs/images/stage2.png" alt="Androi stage 2: download Stop and Resume, Prepare iOS, the boot screen" width="100%">
</p>
<p align="center"><sub>Every screen above is rendered by the app itself (its headless screenshot mode). The example phone has a Snapdragon 680 and 6 GB of RAM.</sub></p>

## Documentation

| | |
| --- | --- |
| [Install](docs/install.md) | Get the APK, the setup, the firmware, the first start |
| [Phones](docs/phones.md) | Which Android phones can run iOS with Androi, by chip and RAM |
| [Firmware](docs/firmware.md) | The iOS 18.7.2 IPSW, how Androi downloads, checks, decrypts and unpacks it |
| [androk](docs/androk.md) | The kernel: how iOS code runs on Linux, system calls, memory, what works |
| [FAQ](docs/faq.md) | Emulator or not, root, App Store, iCloud, speed, battery, safety |
| [Troubleshooting](docs/troubleshooting.md) | Share logs, a stopped download, failed preparation, a start that ends |
| [Building](docs/building.md) | Build the APK and androk, screenshots, tests on arm64 Linux |
| [Roadmap](docs/roadmap.md) | Stages 1 to 8 and what each needs |

## Status

| Stage | What | State |
| --- | --- | --- |
| 1 | Native app: Liquid Glass UI, setup, device check, firmware download and IPSW import, settings, Share logs | **done** |
| 2 | Download with Stop and Resume; unpack the IPSW on the phone (AEA decryption, APFS, cryptexes); androk: Mach-O loader, seccomp traps, first system calls; boot screen; Share logs as a ZIP | **done** |
| 3 | dyld and launchd: Mach messages between processes, `kevent`, `posix_spawn`, XPC | **done** (tested on arm64 Linux in CI) |
| 4 | The daemons and SpringBoard: IOKit, notifyd, cfprefsd, MobileGestalt, runningboardd | **done** in CI: about 360 programs run, SpringBoard and backboardd stay running |
| 5 | Display: IOSurface, the framebuffer (IOMobileFramebuffer), backboardd's window server | **in progress**: backboardd opens the display (828 x 1792) and starts its window server |
| 6 | GPU: **androgpu**, Androi's own Metal driver for iOS, carried out on the phone's GPU with wgpu | **started**: iOS's Metal finds Androi's accelerator and loads the `AndroiGPU.bundle` driver |
| 7 | Touch, keyboard, sound, sensors | planned |
| 8 | More firmware: other iOS versions, iPadOS | later |

androk has run in CI (arm64 Linux) so far. Version 1.0.0 is the first build to run it on phones:
use **Share logs** after a start and send the ZIP, it shows how far iOS got.

## Requirements

| | Needed | Notes |
| --- | --- | --- |
| CPU | arm64 | With LSE atomics (ARMv8.1+) iOS code runs directly. Older ARMv8.0 CPUs (for example Snapdragon 680, 665 or 460, Helio G35 or G37) run in **compatibility mode**: iOS for the iPhone XR is built for the A12 and uses LSE and pointer-authentication instructions, which androk has to rewrite or emulate, so it is slower. |
| RAM | **4 GB** minimum, **6–8 GB** recommended | 4 GB phones run in saver mode (smaller iOS screen, fewer background daemons). 2–3 GB phones cannot run iOS. |
| Storage | **50 GB** free | The firmware is 8.68 GB; the unpacked system takes the rest. |
| Kernel | Linux 4.19+ | On CPUs with pointer authentication: 5.13+, or 5.10 GKI with PAC key control. |
| GPU | optional | Vulkan (Android 11+) for Metal later; without it the screen is drawn by the CPU. |
| Android | 9+ (API 28) | On Android 12 and 13, lift the phantom process limit with ADB; on 14+, turn on *Disable child process restrictions* in Developer options. The app shows both steps. |

The app checks all of this on its **Device** screen and tells you what fits.

## Install

1. Download `Androi.apk` from the latest [GitHub Actions build](../../actions) (artifact `Androi-apk`).
2. Open it and follow the setup: check your phone, allow background processes, get the firmware.
3. Get the firmware in one of two ways:
   - **Download**: straight from Apple's servers (`updates.cdn-apple.com`, 8.68 GB). It keeps going in the background with a notification. **Stop** pauses it and keeps what is downloaded; **Resume** goes on from the same byte. **Cancel** deletes it (after a question).
   - **Import IPSW**: pick `iPhone11,8_18.7.2_22H124_Restore.ipsw` from your phone's storage. The app checks its name and exact size (8,683,872,901 bytes).

4. Tap **Prepare iOS**. Androi decrypts and unpacks the firmware into its own storage (about 20 GB,
   about 8 minutes on a Poco F7, under 100 MB of RAM; the app shows the time left).
5. Tap **Start iOS** on Home.

Something wrong? **Settings › Share logs** sends one ZIP: the device check, Androi's log, the
preparation and androk logs, logcat and iOS crash reports. More in [Install](docs/install.md).

### The firmware

| | |
| --- | --- |
| Device | iPhone XR (`iPhone11,8`) |
| iOS | 18.7.2 (`22H124`), released 2025-11-05 |
| File | `iPhone11,8_18.7.2_22H124_Restore.ipsw` |
| Size | 8,683,872,901 bytes |
| SHA-256 | `5c0d2aed5451fa1871a1b2822eeedcbc323a082d616b8453dfebb99edf5caecb` |
| Source | Apple: `https://updates.cdn-apple.com/2025FallFCS/fullrestores/089-20598/F931AA9E-D08B-48D9-BA00-E52F26A230D2/iPhone11,8_18.7.2_22H124_Restore.ipsw` |

iOS is Apple's software. By downloading it you agree to use it under Apple's license.

## How it works

Androi is planned the way iDroid works (see [Research](#research)), with its own code:

- **Only the kernel is replaced.** Android phones and iPhones are both arm64, so iOS programs run
  on the phone's CPU as they are. Each iOS process is a normal Linux process inside the app.
- **androk** stands in for XNU. A seccomp filter traps every iOS system call (BSD calls, Mach
  traps, Mach IPC, IOKit) and androk answers it. It is written in Rust; the few parts that need
  assembly use `core::arch::asm!`.
- **iPhone XR identity.** iOS asks the hardware what it is. androk answers as an iPhone XR (A12),
  the device this firmware is made for.
- **Graphics.** iOS draws with Metal; Androi will translate it to Vulkan, with a CPU fallback.

More in [androk](docs/androk.md) and [Firmware](docs/firmware.md).

### The app

The app is a Rust `cdylib` (`rust/`) loaded by a small `NativeActivity` subclass
(`app/src/main/java/com/androi/MainActivity.java`), which only does what Rust cannot reach
directly: the file picker, the download manager, the share sheet and opening system settings.

| File | What |
| --- | --- |
| `rust/src/lib.rs` | App, input, lifecycle, `android_main` |
| `rust/src/gfx.rs`, `rust/src/shaders/` | wgpu renderer: scene, quarter-size blur, Liquid Glass pass (`glass.wgsl`), a second glass layer for the tab bar, present |
| `rust/src/ui.rs` | Screens (setup, Home, Device, Settings), glass tab bar, springs, scrolling |
| `rust/src/device.rs` | Device check from `/proc/cpuinfo`, `/proc/meminfo`, the kernel release and `statvfs` |
| `rust/src/firmware.rs` | The firmware (URL, size, SHA-256) and its download/import state |
| `rust/src/logs.rs` | Log to logcat and to `androi.log` for Share logs |
| `rust/src/android.rs` | JNI calls into `MainActivity` |
| `rust/src/prep/` | Firmware preparation: IPSW (ZIP64) reader, AEA decryption, APFS reader and extractor, LZBITMAP |
| `rust/src/ios.rs` | Preparation and start jobs on their own threads, read by the UI |
| `app/.../DownloadService.java` | Resumable firmware download (HTTP ranges, foreground service) |
| `app/.../LogShare.java`, `LogProvider.java` | Share logs as one ZIP |
| `androk/` | The kernel, a separate Rust program shipped in the APK as `libandrok.so` |

The **Liquid Glass** pass is a WGSL port of the AGSL lens of
[Liquid-Glass-Android](https://github.com/QWEA0/Liquid-Glass-Android): a rounded-rectangle SDF with
an inverse-power bevel, refraction towards the inside (the rim shows a compressed mirror of what is
inside, as on iOS), per-channel dispersion, vibrancy, per-pixel adaptive tint and a two-lobe rim
light. Glass panels refract the frame drawn under them; the tab bar and toasts sit on a second glass
layer that refracts the finished frame, so cards scroll under them.

## Building

The APK is built by GitHub Actions on every push (`.github/workflows/build.yml`: Rust tests,
`cargo ndk` for `arm64-v8a`, then Gradle). Artifact: `Androi-apk`.

On a computer:

```sh
cd rust
cargo test --release                # tests
cargo run --release                 # the app in a desktop window
cargo check --release --lib --target aarch64-linux-android
```

Screenshots without a window (works with a software Vulkan driver such as lavapipe):

```sh
ANDROI_FAKE_DEVICE=sd680 cargo run --release -- --shot out.png --setup 1
cargo run --release -- --shot out.png --tab 0 --fw dl     # --tab 0..2, --setup 0..3, --fw none|dl|done|import|bad
```

`ANDROI_FAKE_DEVICE` (`sd680`, `sd8g2`, `old`) fakes the phone for the device check.
More flags and androk's build in [Building](docs/building.md).

## Research

Androi studies two projects to learn how iOS can run outside an iPhone. Androi is written in Rust.
Both licenses allow reuse (iDroid GPL-3.0 like Androi, Bergamota MIT); every adapted part is listed
under [Licenses](#licenses).

- **[iDroid](https://github.com/tiann/iDroid)** (GPL-3.0) runs iOS 27.2.1 for the iPhone 14 inside an
  Android app. Its kernel, `ikernel`, is about 43 files of C++ plus an assembly entry point; it traps
  iOS system calls with seccomp. Androi follows the same idea (replace only the kernel, run iOS
  processes as Linux processes), with its own kernel in Rust, another first firmware (iOS 18.7.2 for the
  iPhone XR) and support for lower-end phones (4 GB RAM, ARMv8.0 CPUs). The name "iDroid" and its
  picture are iDroid's trademarks under its `TRADEMARKS.md`; Androi uses neither and is not
  affiliated with iDroid.
- **[Bergamota](https://github.com/ry-diffusion/Bergamota)** (MIT; its XNU patches are APSL 2.0)
  boots the unmodified iOS 18.7.8 (`22H352`) userland of the same iPhone XR on a Poco F1, with
  Apple's own XNU kernel flashed to the phone. Androi uses the same device identity
  (`iPhone11,8`) with iOS 18.7.2 (`22H124`): the same device and the same iOS 18 generation (xnu-11215),
  one minor version apart. What Bergamota learned about this firmware guides stage 2: the root disk
  image plus the SystemOS and AppOS cryptexes, their AEA encryption, and rewriting arm64e code for
  CPUs without pointer authentication.

## Licenses

**Androi** is free software under the **GNU General Public License, version 3** ([LICENSE](LICENSE)).
Copyright (C) 2026 RanPray and the Androi contributors.

Parts and works Androi includes or builds on:

| Part | Where | License |
| --- | --- | --- |
| iOS 27 motion: alert timing (0.404 s, scale 1.2), page push and fade springs, tab bar lens, lift and minimise, switch size and springs, press growth. Constants and formulas ported to Rust | `rust/src/ui.rs` | Apache-2.0 (`licenses/Glasmio-LICENSE.txt`), [Glasmio](https://github.com/NEORUAA/Glasmio) by NEORUAA |
| Liquid Glass lens (WGSL port of the AGSL shader) | `rust/src/shaders/glass.wgsl` | MIT, Copyright (c) 2025-2026 pandadog ([Liquid-Glass-Android](https://github.com/QWEA0/Liquid-Glass-Android)) |
| Inter font | `rust/assets/fonts/` | SIL Open Font License 1.1 (`rust/assets/fonts/inter.LICENSE`) |
| Lucide icons | `rust/assets/icons/` | ISC (`rust/assets/icons/LICENSE`), parts MIT (Feather) |
| Rust crates: wgpu, winit, ab_glyph, resvg, bytemuck, pollster, png, libc, log, jni, android_logger | `rust/Cargo.toml` | MIT or Apache-2.0 (each crate's own license) |
| Renderer base (scene, blur, present passes) | `rust/src/gfx.rs` | GPL-3.0, from the same author's [EditFly](https://github.com/RanPray/EditFly) |
| Device check rules (kernel version from `uname`, CPU features from `AT_HWCAP`, the PAC key probe, which CPU features are required or emulated), ported to Rust from iDroid's setup code | `rust/src/device.rs` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) |
| androk's design (seccomp filter by calling address, SIGSYS answers, guest thread pointer in x18, `tpidrro_el0` rewrite, stack and `apple[]` strings, commpage fields, system call behaviour); XNU call names from its `gen/trap_names.inc` | `androk/src/` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `kernel/` |
| AEA decryption (port of iDroid's `tools/fwprep/aea`, itself from blacktop/ipsw) | `rust/src/prep/aea.rs` | GPL-3.0 (iDroid); MIT, Copyright (c) 2018-2026 blacktop (`licenses/blacktop-ipsw-LICENSE.txt`) |
| APFS reader (port of `reader.go` and decmpfs of go-apfs v1.0.34, with iDroid's fixes) | `rust/src/prep/apfs.rs` | Apache-2.0, blacktop/go-apfs (`licenses/go-apfs-LICENSE.txt`); GPL-3.0 (iDroid) |
| LZBITMAP decoder (copied) and the PAC instruction rewrites (from pacstrip) | `rust/src/prep/lzbitmap.rs`, `androk/src/rewrite.rs` | MIT, Copyright (c) 2026 Moizes Sousa and the Bergamota contributors (`licenses/Bergamota-LICENSE.txt`) |
| androk's Mach IPC, `kevent` and workloops (the event manager lane included), `ulock` waiter counts, port guards as contexts, IOKit registry and user clients, IOSurface (lock results, state page layout), `mach_vm_remap`, NECP and file locks: behaviour and layouts studied and ported | `androk/src/` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `kernel/` |
| androgpu's accelerator service and device client sizes (IOGPU device info 0x218 bytes, configuration 0x40) | `androk/src/iokit.rs` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `kernel/gpu.cpp` |
| Share logs ZIP and its content provider (adapted from `LogShare`, `LogProvider`) | `app/src/main/java/com/androi/LogShare.java`, `LogProvider.java` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) |
| Rust crates for preparation: sha2, hmac, hkdf, aes, ctr, aes-gcm, p256, base64, lzfse_rust, flate2 | `rust/Cargo.toml` | MIT or Apache-2.0 (each crate's own license) |

Projects studied:

| Project | License | Used for |
| --- | --- | --- |
| [iDroid](https://github.com/tiann/iDroid) | GPL-3.0; name and picture reserved (`TRADEMARKS.md`) | How iOS runs in an Android app: kernel replacement, seccomp traps, setup flow; device check ported (above) |
| [Bergamota](https://github.com/ry-diffusion/Bergamota) | MIT; XNU patches APSL 2.0 | iPhone XR / iOS 18 firmware layout (the restore ramdisk is a whole userland), cryptexes, AMFI and dyld notes, arm64e on CPUs without PAC; LZBITMAP and pacstrip code (above) |

**Apple's software** is not part of this repository and is not distributed by it. The iOS firmware is
Apple's; the app downloads it from Apple or uses a copy you provide, under Apple's license. iOS,
iPhone, iPadOS and Metal are trademarks of Apple Inc. Android is a trademark of Google LLC. Androi is not
affiliated with or endorsed by Apple or Google.
