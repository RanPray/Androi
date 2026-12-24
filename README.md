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
  <img src="docs/images/ios-screens.webp" alt="iOS 18.7.2 on a Poco F7: the Lock Screen and the Home Screen with a photo as wallpaper" width="62%">
</p>
<p align="center"><sub>iOS 18.7.2 on a Poco F7. Both pictures are screenshots from the phone.</sub></p>

<p align="center">
  <img src="docs/images/androi-app.webp" alt="The Androi app: the check of the phone, Home, Settings" width="100%">
</p>
<p align="center"><sub>The Androi app: the check of the phone, Home and Settings.</sub></p>

## What Androi is

Android phones and iPhones share the same CPU family (arm64). Androi runs **unmodified iOS** directly
on your phone's CPU and replaces only Apple's kernel with its own, **androk**, written in Rust. Each
iOS process is an ordinary Linux process inside the app; androk answers its system calls.

It runs **iOS 18.7.2 for the iPhone XR** (`iPhone11,8`, `22H124`) and, since 0.3, **iOS 27.3 for the
iPhone 18 Pro** (`iPhone19,2`, `24C69`), one beside the other. The app downloads iOS 18.7.2
from Apple's servers, or you import your own copy. Androi contains no Apple software.

> **Version 0.3: iOS 27 joins iOS 18.** iOS boots to its Home Screen and uses the phone's hardware. On a
> Poco F7 iOS starts, unlocks and runs its own apps, drawn by the phone's GPU at up to 120 Hz, with
> touch, the keyboard, sound, the battery, the volume keys, the internet, the camera with photos and videos, and
> your own wallpaper. It imports IPA files, and runs Sileo and tweaks. What works and what does not is under
> [Progress](#progress); fixes and known issues are in the [release notes](RELEASE.md).

## Quick start

1. Download `Androi.apk` from the [latest release](../../releases/latest).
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
| ✅ | **androk**: Mach-O and dyld, system calls, Mach IPC between processes, `kevent`, `posix_spawn`, XPC | done |
| ✅ | **The system**: launchd, about 360 programs, SpringBoard, backboardd | done |
| ✅ | **Display and GPU**: IOSurface, the framebuffer, Metal on the phone's Vulkan, 30, 60 or 120 Hz | done (Poco F7) |
| ✅ | **Touch, keyboard, sound, volume, battery** | done (Poco F7) |
| ✅ | **Your photo as wallpaper**, on the Lock Screen and the Home Screen | done (Poco F7) |
| ✅ | **Internet** over the phone's connection | done (Poco F7) |
| ✅ | **Camera**: photos; the **flashlight** | done (Poco F7) |
| ✅ | **Video recording** | done, with sound (Poco F7) |
| ✅ | **Import IPA**: apps that are not encrypted, such as open source ones | done (Poco F7) |
| ✅ | **Sileo**, the rootless bootstrap, tweaks with ElleKit | done (Poco F7) |
| ✅ | **Microphone** | done (Poco F7) |
| 🟡 | **Vibration, motion sensors**, turning the screen with the phone | works in CI, new on phones |
| ✅ | **Files**, with new folders | done (Poco F7) |
| 🟡 | **The power button** as iOS's side button | new |
| ✅ | **Languages**: Androi in 15, iOS in 39, by itself the phone's; Settings › Language | done (Poco F7) |
| 🟡 | **Videos in imported apps** | most play (Poco F7); the YouTube app loads forever, its site in Safari plays |
| 🟡 | **Updates**: a look for a newer release once a day, with a notification, and in Settings | new |
| ⬜ | Bluetooth, telephony | planned |
| ❌ | The App Store's pages and apps, Apple Account, iCloud: they ask for the chip of a real device | cannot work |
| ✅ | **iOS 27.3** of the iPhone 18 Pro, next to iOS 18.7.2 | done (Poco F7); smoothest without Liquid Glass |
| ⬜ | Other iOS versions and iPadOS | planned |

"CI" means tested on arm64 Linux in GitHub Actions, where every build boots iOS, touches it and keeps pictures.
The full list is in the [Roadmap](docs/roadmap.md).

## Requirements

| | Needed | Notes |
| --- | --- | --- |
| CPU | arm64 with LSE atomics (ARMv8.1+) | The **Device** screen checks it. Not ARMv8.0 chips, such as the Snapdragon 680. |
| RAM | **4 GB** minimum, **6 to 8 GB** recommended | 4 GB phones run in saver mode. 2 to 3 GB phones cannot run iOS. |
| Storage | **50 GB** free | Firmware 8.68 GB, the unpacked system about 20 GB, room for iOS. More for iOS 27, whose firmware is 14.1 GB. |
| GPU | Vulkan | iOS draws only through Metal, which Androi carries out on Vulkan. Adreno phones can use Turnip or an imported driver. Without Vulkan the CPU draws, slowly. |
| Kernel | Linux 4.19+ | With pointer authentication: 5.13+, or 5.10 GKI with PAC key control. |
| Android | 9+ (API 28) | Android 12 and 13: lift the phantom process limit with ADB. 14+: *Disable child process restrictions* in Developer options. The app shows both. |

The **Device** screen checks all of this. Which phones fit: [Phones](docs/phones.md).

## How it works

```
 Android app (Rust)                           androk (Rust)                   iOS 18.7.2, unmodified
 ┌───────────────────────┐   starts    ┌───────────────────────────┐  seccomp  ┌──────────────────────┐
 │ setup, firmware,      │ ──────────▶ │ answers every system call │ ◀──────── │ launchd, daemons,     │
 │ display, gpu-host     │             │ Mach IPC, kevent, IOKit,  │  traps    │ SpringBoard,          │
 │ (Metal on Vulkan)     │ ◀─ commands │ IOSurface, accelerator    │ ────────▶ │ Metal + its driver    │
 └───────────────────────┘             └───────────────────────────┘  answers  └──────────────────────┘
```

- **Only the kernel is replaced.** iOS programs run on the phone's CPU as they are; there is no CPU
  emulation and no virtual machine.
- **androk** stands in for XNU: a seccomp filter traps each BSD call, Mach trap and IOKit call, and
  androk answers it. Mach ports and their queues live in memory every iOS process shares.
- **iPhone XR identity.** androk shows iOS the device tree and IOKit registry of an iPhone XR (A12).
- **Graphics.** iOS's Metal loads a driver bundle for the accelerator androk shows. Its commands go
  through androk to `gpu-host`, a process of the app, which carries them out on the phone's Vulkan
  driver. A finished frame is an Android hardware buffer and goes to the screen without a copy. The
  bundle and the translation are [reims-vgpu](https://github.com/steelbrain/reims-vgpu) and
  [metal2vulkan](https://github.com/steelbrain/metal2vulkan) with iDroid's patches; Androi's own
  driver (`androgpu/bundle`) is a skeleton.
- **Sound.** iOS's audio server loads `AndroiAudio.driver`; the app plays its samples with AAudio and
  keeps iOS's volume and the phone's media volume the same.

More: [androk](docs/androk.md) · [Firmware](docs/firmware.md) · [Roadmap](docs/roadmap.md).

## Documentation

| | |
| --- | --- |
| [Release notes](RELEASE.md) | Version 0.3: new, better, known issues |
| [Install](docs/install.md) | The APK, the setup, the firmware, the first start |
| [Phones](docs/phones.md) | Which Android phones can run iOS, by chip and RAM |
| [Firmware](docs/firmware.md) | The iOS IPSW files: download, check, decryption, unpacking |
| [androk](docs/androk.md) | The kernel: system calls, memory, IPC, what works |
| [FAQ](docs/faq.md) | Emulator or not, root, App Store, iCloud, speed, battery, safety |
| [Troubleshooting](docs/troubleshooting.md) | Share logs, a stopped download, failed preparation |
| [Building](docs/building.md) | Build the APK, androk and the GPU driver; screenshots; tests |
| [Roadmap](docs/roadmap.md) | Every part and what it needs |

## Building

The APK is built by GitHub Actions on every push (`.github/workflows/build.yml`: Rust tests,
`cargo ndk` for `arm64-v8a`, then Gradle). Artifact: `Androi-apk-<commit>`.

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
  iPhone XR) and support for phones with 4 GB of RAM. The name "iDroid" and its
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
| The GPU path: the Metal bundle, Metal on Vulkan, and iDroid's patches, `gpu-host` and build scripts for them | `androgpu/reims/`, `rust/ios-drivers/System/Library/Extensions/`; fetched when the app is built | GPL-2.0-or-later or LGPL-3.0-or-later, [reims-vgpu](https://github.com/steelbrain/reims-vgpu) and [metal2vulkan](https://github.com/steelbrain/metal2vulkan); GPL-3.0 (iDroid) |
| Turnip, the Vulkan driver for Adreno GPUs | fetched when the app is built | MIT, [Mesa](https://gitlab.freedesktop.org/mesa/mesa) |
| The loader of Vulkan drivers | fetched when the app is built | BSD-2-Clause, [libadrenotools](https://github.com/bylaws/libadrenotools) by Billy Laws |
| The sound driver, its records and the volume link | `androaudio/`, `androk/src/audio.rs`, `rust/src/sound.rs` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `guest/audio/`, `kernel/hostlink.cpp`, `VolumeLink` |
| The network iOS sees (NECP answers, interface and route calls, DNS through Android, the lease for configd) and the Wi-Fi card for wifid | `androk/src/net.rs`, `config.rs`, `wifi.rs` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `kernel/bsd_net.cpp`, `bsd_if.cpp`, `wifi.cpp`, `tools/fwprep/wifi.go` |
| IPA import: what an app needs to be registered with iOS | `rust/src/ipa.rs`, `rust/guest/lsrebuild.c` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `Installer`, `IpaPayload`, `guest/installer/` |
| The camera: iOS's camera plug-in, the capture profile, the phone's lenses | `androcam/`, `androk/src/camera.rs`, `rust/src/camera.rs`, `phone_camera.rs` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `guest/camera/`, `tools/fwprep/camera.go`, `CameraLink` |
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
