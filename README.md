<p align="center">
  <img src="assets/androi-logo.svg" alt="Androi" width="112" height="112">
</p>

<h1 align="center">Androi</h1>

<p align="center">
  <b>iOS on your Android phone, inside an ordinary app.</b><br>
  No root. No flashing. No emulator. Written in Rust.
</p>

<p align="center">
  <a href="#what-androi-is">What it is</a> ·
  <a href="#two-versions-of-ios">iOS 27 and 18</a> ·
  <a href="#what-works">What works</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#requirements">Requirements</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="docs/faq.md">FAQ</a> ·
  <a href="#licenses">Licenses</a>
</p>

<p align="center">
  <img src="docs/images/ios27-screens.webp" alt="iOS 27.3 on a Poco F7: the Lock Screen with a glass clock, and the Home Screen with the Dynamic Island" width="62%">
</p>
<p align="center"><sub>iOS 27.3 on a Poco F7. Both pictures are screenshots from the phone.</sub></p>

## New in 0.4

- **MediaTek phones with a Mali GPU**, such as the Helio G99, draw iOS with the GPU: Androi brings the PanVK driver.
- **iOS 27.3 starts on more phones**: older processors, and those without pointer authentication.
- **Animated wallpapers** (`.tendies`), found and applied in Androi's Settings.
- **Sileo on iOS 27.3**, Safari on older processors, no more frozen picture after a few screen locks.
- **Raise the home bar**: iOS's swipe up no longer meets Samsung's.

Coming from 0.3? Install 0.4 over it: iOS, your apps and settings stay. All of it is in the [release notes](RELEASE.md).

## What Androi is

Androi is an Android app that runs iOS. You install the APK, give it Apple's firmware file, and iOS
starts in a window: the Lock Screen, the Home Screen, Settings, Safari, the camera, and apps you import.
Android stays as it is, and you can go back to it at any time.

Android phones and iPhones share the same CPU family (arm64), so iOS's programs can run directly on
your phone's CPU. What they lack there is Apple's kernel. Androi puts its own in that place, **androk**,
written in Rust. Each iOS process is an ordinary Linux process inside the app, and androk answers what
it asks of the system. So there is no emulator and no virtual machine.

Androi contains no Apple software. The firmware comes from Apple's servers, or from your own copy.

It is an experiment, free and open source. It is not a replacement for an iPhone: there is no App
Store, no iCloud and no calls.

## Two versions of iOS

| | iOS 27.3 | iOS 18.7.2 |
| --- | --- | --- |
| iPhone that iOS sees | iPhone 18 Pro (`iPhone19,2`) | iPhone XR (`iPhone11,8`) |
| Build | `24C69` | `22H124` |
| Firmware file | 14.1 GB | 8.68 GB |
| Look | Liquid Glass, Dynamic Island | the classic look; a Dynamic Island if you switch it on |
| On the Poco F7 | smooth at 2× without Liquid Glass | about 120 fps |
| Sileo and tweaks | yes | yes |
| Good for | fast phones | every phone that fits, and slower ones |

You can have both: the one you do not have yet waits in a card under the other. Each keeps its own apps, data and settings, and **Change** on the start page picks
the one that starts.

<table>
  <tr>
    <td width="50%" align="center"><img src="docs/images/ios27-about.webp" alt="Settings, General, About on iOS 27.3: iPhone 18 Pro"><br><sub>iOS 27.3 on the Poco F7: Settings › General › About</sub></td>
    <td width="50%" align="center"><img src="docs/images/ios-screens.webp" alt="iOS 18.7.2 on a Poco F7: the Lock Screen and the Home Screen with a photo as wallpaper"><br><sub>iOS 18.7.2 on the Poco F7, with a photo as wallpaper</sub></td>
  </tr>
</table>

## What works

Tested most on a Poco F7 (Snapdragon 8s Gen 4). iOS also runs for testers on Snapdragon 720G and 6 Gen 3, and on MediaTek's
Helio G99. Other phones can differ: see [Chips](#chips).

| | Part | Notes |
| --- | --- | --- |
| ✅ | **Screen and GPU** | Drawn by the phone's GPU through Vulkan, at 30, 60 or 120 Hz |
| ✅ | **Touch, keyboard, sound, volume keys, battery** | |
| ✅ | **Internet** | Over the phone's own connection, Wi-Fi or mobile |
| ✅ | **Camera and flashlight** | Photos on both versions, without the flash |
| ✅ | **Video recording and microphone** | iOS 18. On iOS 27 they have problems, planned for 0.5 |
| ✅ | **Your photo as wallpaper** | Lock Screen and Home Screen |
| ✅ | **Animated wallpapers** | `.tendies` files, searched for in Androi or your own |
| ✅ | **Import IPA** | Apps that are not encrypted, such as open source ones |
| 🟡 | **Androi Store** | New: an app in iOS that searches AltStore sources and installs what you download, in 15 languages |
| ✅ | **Sileo and tweaks** | With the rootless bootstrap and ElleKit |
| ✅ | **Files** | With new folders |
| ✅ | **Languages** | Androi in 15, iOS in 39. Both follow the phone's, or your choice in Settings |
| 🟡 | **Videos in imported apps** | Most play. The YouTube app loads forever in 0.4 (its website in Safari plays); fixed for the next version |
| 🟡 | **Vibration, motion sensors, turning the screen** | New, little tested on phones |
| 🟡 | **The power button** as iOS's side button | New |
| ⬜ | **Bluetooth, calls, SMS** | Missing |
| ⬜ | **iPadOS on tablets** | Planned for 0.5 |
| ❌ | **App Store, Apple Account, iCloud, iMessage, FaceTime** | They ask for the chip of a real device |

Known issues are in the [release notes](RELEASE.md), every part in the [Roadmap](docs/roadmap.md).

## Quick start

1. Download `Androi.apk` from the [latest release](../../releases/latest) and open it.
2. Follow the setup. The app checks your phone and asks to allow background processes.
3. Get a firmware. iOS 18.7.2 and iOS 27.3 each have a card on the start page: tap **Download** (from
   Apple, with Stop and Resume), or **Import IPSW** if you have [the file](docs/firmware.md).
4. Tap **Prepare iOS**. The firmware is decrypted and unpacked on the phone. This is needed once.
5. Tap **Start iOS**, and swipe up to unlock. If the first swipe does nothing, swipe again.

<p align="center">
  <img src="docs/images/androi-app.webp" alt="The Androi app: the check of the phone, Home, Settings" width="100%">
</p>
<p align="center"><sub>The Androi app: the check of the phone, Home and Settings.</sub></p>

The first start takes longer than later ones, and iOS works in the background for some minutes after it.

### Make it smoother

These are in Androi's **Settings**:

- **Rendering quality.** 3× is the sharpest, 2× is lighter. On iOS 27 choose **2× · no liquid glass** if
  frames drop. On iOS 18 there is also 1×, blurry but the lightest for the GPU.
- **Refresh rate.** 60 Hz asks less of the phone than 120 Hz. iOS 27 has a choice of its own, 60 at first.
- **Root** (rooted phones only): higher clocks and no process limit. Androi does not need root.

### Something does not work?

Open **Settings › Share logs** and send the ZIP in an [issue](../../issues). It shows how far iOS got on
your phone. More in [Install](docs/install.md) and [Troubleshooting](docs/troubleshooting.md).

## Requirements

| | Needed | Notes |
| --- | --- | --- |
| CPU | arm64 with LSE atomics (ARMv8.1+) | The **Device** screen checks it. Not ARMv8.0 chips, such as the Snapdragon 680. |
| RAM | **4 GB** minimum, **6 to 8 GB** recommended | 4 GB phones run in saver mode. 2 to 3 GB phones cannot run iOS. |
| Storage | **50 GB** free | Firmware 8.68 GB, the unpacked system about 20 GB, room for iOS. More for iOS 27, whose firmware is 14.1 GB. |
| GPU | Vulkan | iOS draws only through Metal, which Androi carries out on Vulkan. Androi brings two drivers: Turnip for Adreno and PanVK for Mali. Where none works, the CPU draws. |
| Kernel | Linux 4.19+ | With pointer authentication: 5.13+, or 5.10 GKI with PAC key control. |
| Android | 9+ (API 28) | Android 12 and 13: lift the phantom process limit with ADB. 14+: *Disable child process restrictions* in Developer options. The app shows both. |

The **Device** screen checks all of this. Which phones fit: [Phones](docs/phones.md).

### Chips

| Chip | GPU | Works? |
| --- | --- | --- |
| **Snapdragon** | Adreno | ✅ The best tested, with the phone's own driver or Turnip |
| **MediaTek** Helio G99 | Mali | ✅ With PanVK. iOS 18.7.2 is the better choice there, slower than on a Snapdragon 8 |
| Other **MediaTek**, **Exynos** and **Google Tensor** | Mali | 🟡 Should work with the phone's own driver or PanVK, little tested |
| **MediaTek** and others with PowerVR, such as the Moto G54 | PowerVR | 🟡 iOS runs, but the CPU draws it: no Safari pages and no camera. Planned for 0.5 |
| Any chip with ARMv8.0, such as Snapdragon 680 and Helio G35 or G37 | any | ❌ The CPU lacks instructions that iOS needs |

## How it works

```
 Android app (Rust)                           androk (Rust)                   iOS, unmodified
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
- **An iPhone's identity.** androk shows iOS the device tree and IOKit registry of the iPhone its firmware
  is for: an iPhone XR for 18.7.2, an iPhone 18 Pro for 27.3.
- **Newer instructions.** iOS 27.3 is built for the newest iPhone CPU. Androi replaces the instructions a
  phone's CPU does not have as it prepares and loads the programs ([iOS 27](docs/ios27.md)).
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
| [Release notes](RELEASE.md) | Version 0.4: new, fixed, known issues |
| [Install](docs/install.md) | The APK, the setup, the firmware, the first start |
| [Phones](docs/phones.md) | Which Android phones can run iOS, by chip and RAM |
| [Firmware](docs/firmware.md) | The iOS IPSW files: download, check, decryption, unpacking |
| [iOS 27](docs/ios27.md) | What iOS 27.3 needed: CPU, screen, camera, frame rate |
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
| Ending daemons that had no work for a minute | `androk/src/jetsam.rs` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `kernel/proc.cpp` |
| Bringing a program's memory back from swap in one go | `androk/src/jetsam.rs` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `kernel/swap_warm.h` |
| A program's own HID device: AssistiveTouch's Home button (`IOHIDResource`) | `androk/src/hid.rs`, `androk/src/iokit.rs` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `kernel/iokit.cpp` |
| androgpu's accelerator service and device client sizes (IOGPU device info 0x218 bytes, configuration 0x40) | `androk/src/iokit.rs` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `kernel/gpu.cpp` |
| The GPU path: the Metal bundle, Metal on Vulkan, and iDroid's patches, `gpu-host` and build scripts for them | `androgpu/reims/`, `rust/ios-drivers/System/Library/Extensions/`; fetched when the app is built | GPL-2.0-or-later or LGPL-3.0-or-later, [reims-vgpu](https://github.com/steelbrain/reims-vgpu) and [metal2vulkan](https://github.com/steelbrain/metal2vulkan); GPL-3.0 (iDroid) |
| Turnip, the Vulkan driver for Adreno GPUs | fetched when the app is built | MIT, [Mesa](https://gitlab.freedesktop.org/mesa/mesa) |
| PanVK, the Vulkan driver for Mali GPUs | fetched when the app is built | MIT, [Mesa](https://gitlab.freedesktop.org/mesa/mesa), as [mali-panvk](https://github.com/JimVulkan/mali-panvk) with a fix of Androi's |
| The loader of Vulkan drivers | fetched when the app is built | BSD-2-Clause, [libadrenotools](https://github.com/bylaws/libadrenotools) by Billy Laws |
| iOS's brightness slider for its own window: the backlight service and what is read from it | `androk/src/iokit.rs`, `MainActivity.brightness` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `tools/fwprep/registry.go`, `kernel/iokit.cpp`, `WindowBrightness` |
| The sound driver, its records and the volume link | `androaudio/`, `androk/src/audio.rs`, `rust/src/sound.rs` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `guest/audio/`, `kernel/hostlink.cpp`, `VolumeLink` |
| The network iOS sees (NECP answers, interface and route calls, DNS through Android, the lease for configd) and the Wi-Fi card for wifid | `androk/src/net.rs`, `config.rs`, `wifi.rs` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `kernel/bsd_net.cpp`, `bsd_if.cpp`, `wifi.cpp`, `tools/fwprep/wifi.go` |
| IPA import: what an app needs to be registered with iOS | `rust/src/ipa.rs`, `rust/guest/lsrebuild.c` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `Installer`, `IpaPayload`, `guest/installer/` |
| Androi Store: the format of its servers' lists | `androstore/` (GPL-3.0; the icon has Lucide's `download`, ISC) | [AltStore](https://faq.altstore.io/developers/make-a-source) defined it; no code of AltStore's is used. The servers and their apps belong to their makers |
| Androi Store: a list of open-source apps | read from the network, not part of Androi | [AltGallery](https://github.com/bebound/AltGallery) (MIT) by bebound |
| The camera: iOS's camera plug-in, the capture profile, the phone's lenses | `androcam/`, `androk/src/camera.rs`, `rust/src/camera.rs`, `phone_camera.rs` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `guest/camera/`, `tools/fwprep/camera.go`, `CameraLink` |
| What a finished first setup looks like, and the screen recorder's H.264 switch | `rust/src/ios.rs`, `first_boot_done` | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `tools/fwprep/data.go` |
| Web pages in 8 bits a colour, and events of a socket that was connected elsewhere | `androk/src/run/cache.rs`, `androk/src/net.rs` (`idle`) | GPL-3.0, [iDroid](https://github.com/tiann/iDroid) `tools/fwprep/cache.go`, `kernel/kevent.cpp` |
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
