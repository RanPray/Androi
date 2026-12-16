<p align="center">
  <img src="assets/androi-logo.svg" alt="Androi" width="112" height="112">
</p>

<h1 align="center">Androi</h1>

<p align="center">
  <b>iOS on your Android phone, inside an ordinary app.</b><br>
  No root. No flashing. No emulator. Written in Rust.
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#progress">Progress</a> ·
  <a href="#requirements">Requirements</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="docs/faq.md">FAQ</a> ·
  <a href="#building">Building</a> ·
  <a href="#licenses">Licenses</a>
</p>

<p align="center">
  <img src="docs/images/androi-screens.png" alt="Androi: setup, device check, firmware, Home, Device, Settings" width="100%">
</p>
<p align="center"><sub>Every screen is rendered by the app itself. Example phone: Snapdragon 680, 6 GB RAM.</sub></p>

## What Androi is

Android phones and iPhones share the same CPU family (arm64). Androi runs **unmodified iOS** directly
on your phone's CPU and replaces only Apple's kernel with its own, **androk**, written in Rust. Each
iOS process is an ordinary Linux process inside the app; androk answers its system calls.

The first firmware is **iOS 18.7.2 for the iPhone XR** (`iPhone11,8`, `22H124`). The app downloads it
from Apple's servers, or you import your own copy. Androi contains no Apple software.

> **Version 1.0.0: iOS boots, the screen comes next.** Under androk about 360 iOS programs start,
> SpringBoard and backboardd among them; backboardd opens the display and starts its window server.
> **Nothing is drawn yet**: iOS draws only through Metal, and Androi's GPU driver (**androgpu**)
> is being built. Until then you see the Androi boot screen.

## Quick start

1. Download `Androi.apk` from the latest [GitHub Actions build](../../actions) (artifact `Androi-apk`).
2. Follow the setup: the app checks your phone and asks to allow background processes.
3. Get the firmware: **Download** from Apple (8.68 GB, Stop and Resume) or **Import IPSW**.
4. Tap **Prepare iOS**: the firmware is decrypted and unpacked on the phone (about 20 GB).
5. Tap **Start iOS**.

Then open **Settings › Share logs** and send the ZIP: it shows how far iOS got on your phone.
Details in [Install](docs/install.md) and [Troubleshooting](docs/troubleshooting.md).

## Progress

| | Part | State |
| --- | --- | --- |
| ✅ | **App**: setup, device check, firmware download (Stop, Resume) and import, settings, Share logs | done |
| ✅ | **Firmware preparation** on the phone: IPSW, AEA decryption, APFS, cryptexes | done |
| ✅ | **androk**: Mach-O and dyld, system calls, Mach IPC between processes, `kevent`, `posix_spawn`, XPC | done (CI) |
| ✅ | **The system**: launchd, about 360 daemons, SpringBoard, backboardd | done (CI) |
| 🟡 | **Display**: IOSurface, the framebuffer, the window server | the display opens, the window server starts |
| 🟡 | **GPU (androgpu)**: Androi's own Metal driver for iOS, run on the phone's GPU with wgpu | iOS loads the driver; drawing comes next |
| ⬜ | Touch, keyboard, sound, sensors | planned |
| ⬜ | More firmware: other iOS versions, iPadOS | later |

"CI" means tested on arm64 Linux in GitHub Actions; 1.0.0 is the first build to run it on phones.
The full list is in the [Roadmap](docs/roadmap.md).

## Requirements

| | Needed | Notes |
| --- | --- | --- |
| CPU | arm64 | ARMv8.1+ (LSE atomics) runs iOS code directly. ARMv8.0 chips (Snapdragon 680, 665, 460, Helio G35, G37) run in **compatibility mode**, slower. |
| RAM | **4 GB** minimum, **6 to 8 GB** recommended | 4 GB phones run in saver mode. 2 to 3 GB phones cannot run iOS. |
| Storage | **50 GB** free | Firmware 8.68 GB, the unpacked system about 20 GB, room for iOS. |
| GPU | Vulkan, or OpenGL ES 3 | iOS draws only through Metal; androgpu carries it out with wgpu on Vulkan, or OpenGL ES where Vulkan is missing. |
| Kernel | Linux 4.19+ | With pointer authentication: 5.13+, or 5.10 GKI with PAC key control. |
| Android | 9+ (API 28) | Android 12 and 13: lift the phantom process limit with ADB. 14+: *Disable child process restrictions* in Developer options. The app shows both. |

The **Device** screen checks all of this. Which phones fit: [Phones](docs/phones.md).

## How it works

```
 Android app (Rust, wgpu)                     androk (Rust)                   iOS 18.7.2, unmodified
 ┌───────────────────────┐   starts    ┌───────────────────────────┐  seccomp  ┌──────────────────────┐
 │ setup, firmware,      │ ──────────▶ │ answers every system call │ ◀──────── │ launchd, daemons,     │
 │ boot screen, display  │             │ Mach IPC, kevent, IOKit,  │  traps    │ SpringBoard,          │
 │ wgpu: Vulkan / GLES   │ ◀── frames ─│ IOSurface, accelerator    │ ────────▶ │ Metal + AndroiGPU     │
 └───────────────────────┘             └───────────────────────────┘  answers  └──────────────────────┘
```

- **Only the kernel is replaced.** iOS programs run on the phone's CPU as they are; there is no CPU
  emulation and no virtual machine.
- **androk** stands in for XNU: a seccomp filter traps each BSD call, Mach trap and IOKit call, and
  androk answers it. Mach ports and their queues live in memory every iOS process shares.
- **iPhone XR identity.** androk shows iOS the device tree and IOKit registry of an iPhone XR (A12).
- **Graphics: androgpu.** iOS's Metal loads `AndroiGPU.bundle`, Androi's own Metal driver, for the
  accelerator androk shows. Its commands go through androk to the app, which runs them on the
  phone's GPU with wgpu.

More: [androk](docs/androk.md) · [Firmware](docs/firmware.md) · [Roadmap](docs/roadmap.md).

## Documentation

| | |
| --- | --- |
| [Install](docs/install.md) | The APK, the setup, the firmware, the first start |
| [Phones](docs/phones.md) | Which Android phones can run iOS, by chip and RAM |
| [Firmware](docs/firmware.md) | The iOS 18.7.2 IPSW: download, check, decryption, unpacking |
| [androk](docs/androk.md) | The kernel: system calls, memory, IPC, what works |
| [FAQ](docs/faq.md) | Emulator or not, root, App Store, iCloud, speed, battery, safety |
| [Troubleshooting](docs/troubleshooting.md) | Share logs, a stopped download, failed preparation |
| [Building](docs/building.md) | Build the APK, androk and the GPU driver; screenshots; tests |
| [Roadmap](docs/roadmap.md) | Every part and what it needs |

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

The GPU driver (`androgpu/bundle`) needs Xcode and the iOS SDK: `androgpu/bundle/build.sh` on a Mac,
or the `gpu-bundle` job on GitHub's macOS runner, cached by its sources.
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
  one minor version apart. What Bergamota learned about this firmware guides part 2: the root disk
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
