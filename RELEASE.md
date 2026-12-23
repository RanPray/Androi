# Androi 0.1

**iOS on your Android phone, inside an ordinary app. No root. No flashing. No emulator.**

This is the first release. iOS 18.7.2 starts on an Android phone, unlocks and runs its own apps, drawn by the
phone's GPU at up to 120 Hz, with touch, the keyboard, sound, the battery, the volume keys, the internet, photos
from the camera and your own wallpaper. It imports IPA files and runs Sileo.

<p align="center">
  <img src="https://raw.githubusercontent.com/RanPray/Androi/main/docs/images/ios-screens.webp" alt="iOS 18.7.2 on a Poco F7: the Lock Screen and the Home Screen with a photo as wallpaper" width="640">
</p>
<p align="center"><sub>iOS 18.7.2 on a Poco F7 (Snapdragon 8s Gen 4). Both pictures are screenshots from the phone.</sub></p>

> **Read this first.** Version 0.1 is early. It is made and tested on one phone, the Poco F7. Other phones may run
> it well, slowly or not at all. Do not keep anything in this iOS that you cannot lose, and do not sign in with
> your main Apple Account.

## What Androi is

Android phones and iPhones share the same kind of CPU, arm64. An iOS program is arm64 code, so an Android phone's
CPU can run it as it is. What is missing is everything around it: Apple's kernel, the iPhone's GPU, its sound,
its touch screen, its sensors.

Androi supplies exactly that. It takes the **unmodified iOS** that Apple publishes for the iPhone XR and replaces
only the kernel, with one of its own: **androk**, written in Rust. Every iOS process is an ordinary Linux process
inside the app. When iOS asks its kernel for something, androk answers.

- **Not an emulator.** iOS runs on your CPU directly, at its speed. Nothing is translated but the kernel calls and,
  on older CPUs, a few instructions.
- **Not a virtual machine.** There is no second machine and no reserved memory; Android's own kernel runs it all.
- **Not a launcher or a theme.** It is iOS itself: SpringBoard, Settings, Safari, Photos, the keyboard.
- **Not a flash or a mod.** Nothing outside the app changes. Uninstall Androi and everything is gone.
- **No Apple software inside.** The app downloads the firmware from Apple's servers, or you import your own copy.

## What works

"Phone" means seen on the Poco F7. "Test" means that every build does it on an arm64 Linux machine in GitHub
Actions, where iOS boots, is touched and photographed; on phones it is new. "New" means built, and not yet seen in
either place.

### The system

| | |
| --- | --- |
| iOS 18.7.2 (22H124) for the iPhone XR boots to its Lock Screen and Home Screen | Phone |
| launchd, SpringBoard and the daemons: about 360 programs | Phone |
| The setup of a new iPhone is skipped: iOS starts at the Lock Screen | Phone |
| Later starts are faster: iOS's data and the GPU's caches stay, also after an update of Androi | Phone |
| Lock Screen, Home Screen, widgets | Phone |
| App switcher, Control Center, Search | Test |
| iOS's own apps: Settings, Safari, Photos, Camera | Phone |
| iOS's own apps: Notes, Clock, Messages, Music, Files | Test |

### The screen

| | |
| --- | --- |
| iOS draws with Metal, which Androi carries out on the phone's Vulkan driver | Phone |
| Refresh rate 30, 60 or 120 Hz. A real iPhone XR has 60 | Phone |
| Finished frames go to the screen without a copy | Phone |
| **Smooth frames**: holds 1 or 2 frames and shows them evenly, for slower phones | New |
| Driver: the phone's own, Turnip (included) or one you import | Phone |
| A small line with the frame rate and the driver over iOS, off by default | New |
| The CPU can draw when there is no Vulkan. It is slow | New |
| **Your photo as wallpaper**, on the Lock Screen and the Home Screen | Phone |

### Touch, keys and sound

| | |
| --- | --- |
| Touch, up to five fingers, and iOS's gestures | Phone |
| iOS's keyboard, emoji included | Phone and test |
| Sound | Phone |
| The volume keys belong to iOS while it is in front; its volume and the phone's media volume stay the same | Phone |
| The power button is iOS's side button: iOS goes dark and locks together with the phone | New |
| Vibration and iOS's haptics | Test |
| The microphone | Test |
| Turning the phone turns iOS; accelerometer and gyroscope | Test |

### The phone's hardware

| | |
| --- | --- |
| Battery level and charging, as the phone has them | Phone |
| iOS shows the phone's Wi-Fi | Phone |
| Internet over the phone's connection. iOS always sees a Wi-Fi network, also on mobile data | Phone |
| The Wi-Fi's real name, once you allow it. Android asks for the location permission for that | Test |
| Camera: photos | Phone |
| Flashlight, from the Lock Screen and Control Center | Test |

### Apps

| | |
| --- | --- |
| **Import IPA**: apps that are not encrypted. Quick, no signing, no computer | Phone |
| Opened in each build: PPSSPP, VLC, iSH, RetroArch, UTM SE, Feather, LiveContainer | Test |
| **Sileo** with the rootless Procursus bootstrap, dpkg and apt | Phone |
| **Tweaks** through ElleKit, switched on and off in Settings. Rootless tweaks for iOS 18 | Test |
| Files opens and shows "On My iPhone" | Test |

### The Androi app

- **Setup** in four steps, with a check of the phone: CPU, LSE atomics, pointer authentication, RAM, storage,
  kernel, GPU.
- **Firmware**: download from Apple with Stop and Resume, in the background, or import an IPSW.
- **Preparation** on the phone itself: decryption and unpacking, with the screen off too.
- **Settings while iOS runs**: hold the Androi icon and tap **Settings**.
- **Share logs**: one ZIP with everything needed to find a fault.
- **Updates**: Androi looks for a newer release at its start and once a day, and tells you with a notification.
- The interface uses Liquid Glass and is in English.

## What does not work

| | Why |
| --- | --- |
| The App Store's pages, and apps from it | The App Store opens and says "Cannot Connect". Apple's servers ask for a token that only a real device can make, and the apps are encrypted for such a device's chip. Androi does not break that protection |
| Apple Account, iCloud, iMessage, FaceTime | Signing in needs the same proof. Androi does not pretend to be a real, signed iPhone |
| Data in the Weather and News widgets | None so far on the phone |
| Phone calls, SMS, mobile network inside iOS | There is no modem for iOS. Mobile data still reaches it as Wi-Fi |
| Bluetooth inside iOS | Android gives an app no access to the chip. Connect headphones to Android instead: iOS's sound comes from the app like any other |
| New folders in the Files app | A new folder does not show up yet. Planned for 0.2 |
| Video recording | The Camera's timer stays at 0: iOS has no video encoder here yet. Photos work, without the flash |
| Passcode, Face ID | "Turn Passcode On" does nothing. Your phone's own lock protects Androi |
| Software Update in iOS | Switched off: the firmware belongs to this version of Androi |
| Other iOS versions, iPadOS | Later |

## What your phone needs

| | Minimum | Better |
| --- | --- | --- |
| CPU | arm64 (ARMv8.0) | ARMv8.1 or newer with LSE atomics |
| RAM | 4 GB, in saver mode | 6 to 8 GB or more |
| Free storage | 50 GB | 64 GB |
| Android | 9 | 12 or newer |
| Kernel | Linux 4.19; 5.13 on CPUs with pointer authentication, or a 5.10 GKI kernel that can switch its keys off | 5.15 or newer |
| GPU | Vulkan | Adreno with Turnip |

Phones with 2 or 3 GB of RAM, 32-bit phones and x86 devices cannot run it. The app checks your phone before you
download anything. More: [Phones](https://github.com/RanPray/Androi/blob/main/docs/phones.md).

## Install

1. Download **Androi.apk** below, under *Assets*, and open it on the phone. Allow installs from your browser or
   file manager when Android asks.
2. Go through the setup. Red in the check means that this phone cannot run iOS; yellow means that it works with
   limits.
3. Allow background processes. iOS is many processes, and Android may stop them otherwise:
   - Android 14 and newer: *Developer options › Disable child process restrictions*.
   - Android 12 and 13: the ADB command that the page shows, once, from a computer.
4. Get the firmware: **Download** (8.68 GB, from Apple) or **Import IPSW**
   (`iPhone11,8_18.7.2_22H124_Restore.ipsw`). Use Wi-Fi.
5. Tap **Prepare iOS**. It decrypts and unpacks the system, about 210,000 files and 20 GB. A Poco F7 needs about
   8 minutes. You can leave the app or switch the screen off.
6. Tap **Start iOS**.

**If an older build of Androi is installed** and Android says *App not installed* or *conflicts with an existing
package*: builds from before 23 December 2026 each had their own signature. Uninstall Androi once, which removes
iOS too, and install this one. From now on updates go over the old version and keep iOS.

## The first start

- The first start after **Prepare iOS** takes longer than the later ones: iOS builds its caches and the GPU
  driver its programs.
- You see a boot screen, then iOS's Lock Screen.
- **Swipe up from the bottom** to unlock, and again to leave an app. Swipe up and hold for the app switcher.
- **Swipe down from the top right** for Control Center.
- To leave iOS, use Android's navigation bar below it. If you switched that bar off in Settings, a swipe from the edge
  shows it for a moment. iOS goes on in the background.

## Settings, one by one

| Setting | What it does |
| --- | --- |
| Serial number | The iPhone's serial number iOS sees. Tap for a new one |
| Import IPA | Installs an app file into iOS |
| Wi-Fi name in iOS | *Hidden*: iOS shows "Android Wi-Fi". *Real*: the network's name |
| Refresh rate | 30 for slow phones, 60 as on the iPhone XR, 120 for fast screens. From the next start of iOS |
| Smooth frames | Off, 1 or 2 frames held back. Fewer stutters on slow phones, but touch feels later |
| Android navigation bar | Keeps it on the screen |
| Picture-in-picture | A small iOS window when you leave the app |
| Camera | Off saves memory |
| Frame rate and GPU driver | A small line over iOS, such as *60 FPS · Turnip* |
| Renderer | GPU, or CPU for phones without Vulkan |
| Driver | *Auto*, *System*, *Turnip* or *Imported* |
| Import driver | A Vulkan driver package, as used by emulators for Windows games |
| Sileo and bootstrap | Installs or removes Sileo, dpkg, apt and ElleKit |
| Enable tweak injection | Loads the tweaks at the next start of iOS |
| Import IPSW, Remove firmware | The firmware file |
| Share logs | One ZIP with every log |
| Check for updates | Asks GitHub at once |
| Run setup again | The check and the setup |

## Your own apps: Import IPA

**Settings › Import IPA**, pick the file, and its icon appears on iOS's Home Screen. It works while iOS runs, or
before its next start.

- The IPA must not be encrypted. Those that open source projects publish themselves are not.
- No signing, no account, no limit of seven days.
- An app's code is adapted once at the import, so that it opens quickly later.
- An app that asks Apple's servers whether the device is real can refuse to work.

## Sileo and tweaks

**Settings › Sileo and bootstrap** downloads Procursus's rootless tools, Sileo and ElleKit (24 MB) from their own
sites. Then switch on **Enable tweak injection** and start iOS again.

- Use rootless tweaks for iOS 18. Others do not load.
- When a tweak ends the Home Screen again and again, ElleKit goes into its safe mode. Switching the injection off
  starts iOS without any tweak.
- Packages can break iOS in Androi. Install only what you trust.

## How it works

```
 Android app (Rust)                    androk (Rust)                  iOS 18.7.2, unmodified
 setup, firmware, settings   starts    answers every system call      launchd and the daemons
 display, sound, camera    --------->  Mach messages, kevent     <--- SpringBoard and the apps
 gpu-host: Metal on Vulkan <---------  IOKit, IOSurface, files        Metal and its driver bundle
                             commands
```

1. **The firmware.** Androi reads Apple's IPSW, gets the decryption key from Apple once, decrypts the system image
   (AEA), reads its file system (APFS) and unpacks the two cryptexes that hold most of iOS's libraries.
2. **Starting a program.** androk loads the iOS program and Apple's own `dyld` into an ordinary Linux process, at the
   addresses iOS expects.
3. **System calls.** iOS calls its kernel with `svc #0x80`. A seccomp filter sees that the call comes from iOS code
   and hands it to androk, which answers as Apple's kernel would. The most frequent calls take a shorter way
   without a signal.
4. **Processes that talk.** iOS is hundreds of programs that send each other Mach messages. Their ports and queues
   live in memory that every iOS process shares.
5. **An iPhone XR.** androk shows iOS the device tree and the hardware registry of an iPhone XR (`iPhone11,8`, A12).
   Pointer authentication is switched off, or its instructions are rewritten on CPUs that lack it.
6. **The picture.** iOS's Metal loads a driver bundle for a GPU that androk shows it. Its commands go to `gpu-host`, a
   process of the app, which carries them out with Vulkan. A finished frame is an Android hardware buffer and goes
   straight to the screen; the time it appeared goes back to iOS, so that animations keep their pace.
7. **Sound, camera, sensors.** iOS loads drivers that Androi adds to it. They speak to the app over sockets, and the
   app uses Android's own interfaces: AAudio, Camera2, the vibration motor, the sensors, the battery.
8. **The network.** iOS sees one network card. Its connections are the phone's own.

More: [androk](https://github.com/RanPray/Androi/blob/main/docs/androk.md) ·
[Firmware](https://github.com/RanPray/Androi/blob/main/docs/firmware.md).

## From nothing to 0.1

| | |
| --- | --- |
| **The app** | Setup, the check of the phone, the firmware's download with Stop and Resume, and the whole preparation on the phone: IPSW, AEA, APFS, cryptexes |
| **The first program** | `expr 6 '*' 7` from Apple's own ramdisk printed `42` |
| **launchd** | iOS's first process started as number 1, then its children, their messages, and the daemons |
| **The GPU** | Metal through a driver bundle to Vulkan; frames in the app |
| **16 to 21 December** | An Apple logo on the phone, and a long hunt behind it: locks, workloops, shared memory, the GPU |
| **22 December, morning** | The Lock Screen and the Home Screen on the phone, with touch. It lagged, and apps closed at once |
| **22 December** | The causes one by one: sleeping processes that never slept, timers that never came, a screen thread that waited behind daemons. Then 120 Hz, battery, volume, keyboard, network, camera |
| **23 December** | IPA import, Sileo and tweaks, flashlight, microphone, vibration, motion, wallpaper, Files, the power button, updates. This release |

## How it is tested

- Over 110 tests of the kernel and the app run for each build.
- Each build then boots iOS on an arm64 Linux machine with a software GPU, at 60 and at 120 Hz. A script unlocks it,
  opens the apps, types, takes a photo, imports apps, installs Sileo and loads a tweak, and keeps a picture and the
  delay of every step.
- Three parts only a phone can show: the way of a finished frame to the glass, the phone's own GPU driver, and its
  camera, motor and sensors.

## Known problems

- Tested on one phone. On others expect surprises, above all with GPUs other than Adreno.
- When the GPU's process ends unexpectedly, it starts again; the screen can stay black for a moment.
- Battery use is not measured. iOS runs many processes: it takes more than an ordinary app.
- Now and then one of iOS's background programs ends and is started again. You normally do not notice.
- Android can stop iOS when memory is short, above all on 4 GB phones.
- No video recording and no flash with photos.

## Report a problem

1. Hold the Androi icon, tap **Settings**, then **Share logs**. It works while iOS runs or after it ended.
2. Open an [issue](https://github.com/RanPray/Androi/issues) with the ZIP, your phone's name, and what you did at what
   time.

The ZIP holds the logs of the app and the kernel, the check of your phone and the names and sizes of Androi's own
files. It holds none of your files. The kernel's log can name apps you opened and servers they asked for, so look at it first if
that matters to you.

More: [Troubleshooting](https://github.com/RanPray/Androi/blob/main/docs/troubleshooting.md) ·
[FAQ](https://github.com/RanPray/Androi/blob/main/docs/faq.md).

## Privacy

- No account, no advertising, no analytics.
- Androi itself contacts Apple (the firmware and its key), GitHub (the look for updates) and, only when you install
  Sileo, Procursus and ElleKit. What iOS and your apps contact is theirs.
- Android asks you before Androi uses the camera or the microphone. The location is asked for only when you want the
  Wi-Fi's real name.
- Everything lies in the app's private storage.

## Build it yourself

GitHub Actions builds the APK from this repository; the workflow is `.github/workflows/build.yml`. On a computer:

```sh
cd rust
cargo test --release     # the tests
cargo run --release      # the app in a window
```

More: [Building](https://github.com/RanPray/Androi/blob/main/docs/building.md).

## Thanks

- **[iDroid](https://github.com/tiann/iDroid)** (GPL-3.0) showed that iOS can live in an Android app. androk follows its
  design, and many parts are ported from it to Rust.
- **[Bergamota](https://github.com/ry-diffusion/Bergamota)** (MIT) documented this iPhone XR firmware.
- **[reims-vgpu](https://github.com/steelbrain/reims-vgpu)** and
  **[metal2vulkan](https://github.com/steelbrain/metal2vulkan)** (GPL-2.0-or-later or LGPL-3.0-or-later) turn Metal into
  Vulkan.
- **[Mesa](https://gitlab.freedesktop.org/mesa/mesa)** (MIT) for Turnip, and
  **[libadrenotools](https://github.com/bylaws/libadrenotools)** (BSD-2-Clause) for loading it.
- **[blacktop/ipsw and go-apfs](https://github.com/blacktop)** (MIT, Apache-2.0) for the firmware's formats.
- **[Glasmio](https://github.com/NEORUAA/Glasmio)** (Apache-2.0) and
  **[Liquid-Glass-Android](https://github.com/QWEA0/Liquid-Glass-Android)** (MIT) for the look and the motion of the app.
- Procursus, Sileo and ElleKit, for everything rootless.

Every part and its licence is in the
[README](https://github.com/RanPray/Androi/blob/main/README.md#licenses).

## Licence

Androi is free software under the GNU General Public License, version 3. Copyright (C) 2026 RanPray and the Androi
contributors. It comes without any warranty.

iOS, iPhone, iPadOS, Metal, App Store, iCloud, iMessage and FaceTime are trademarks of Apple Inc. Android is a
trademark of Google LLC. Androi is not affiliated with or endorsed by Apple, Google or iDroid. iOS is Apple's software and
subject to Apple's licence; Androi neither contains nor distributes it.
