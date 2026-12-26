# Handoff: how Androi stands, and how to go on

For any AI or person picking up Androi. Read `CLAUDE.md` first, then this. The day-by-day notes of the
boot (December 13 to 21) are in this file's git history.

## How to work (the method that got this far)

Follow these rules exactly. Most wasted days came from guessing.

1. **Evidence first, then code.** Never change code on a hunch. Find the exact log line,
   crash address or syscall that proves the cause, and quote it before you edit.
2. **One cause per push.** Fix the one thing the log proves, push, and ask the owner for a new
   log. Do not bundle five speculative fixes: when the boot changes you cannot tell which one did it.
3. **Read the log with grep, never whole.** `androk.log` is up to 64 MB. Start from:
   `grep -a 'guest crashed'`, `grep -a '\[BootUI\]'`, the last unique lines of one pid
   (`grep -a '^\[PID\]   stderr' | awk '!s[substr($0,60,80)]++' | tail -30`).
4. **Crash recipe.** Crash pc goes into `tools/re/dsc.py` (which library). If it is a `brk` trap,
   disassemble 0x60 bytes before it with `mcdis.py`, follow the ADRP+ADD to the message string,
   read the string. The message almost always names the real cause.
5. **Hang recipe.** Add the process to `ANDROK_DUMP_FOR` (rust/src/ios.rs). In the dump,
   the main thread's `guest call N` is the syscall it waits in; symbolize its `frames:`
   to see who waits for whom. No guest call on the main thread means it is idle and waiting for
   another process: find that process.
6. **Check iDroid and Bergamota before inventing.** grep their source and notes for the same
   symptom, error string or syscall. They hit most problems first. Port their fix to Rust.
7. **Match XNU, not what seems reasonable.** Mach rights, port types, message layouts and
   sysctl answers must be exactly what real iOS returns. A "close enough" answer makes a
   framework assert later in a place that looks unrelated.
8. **Smallest change.** Touch the narrowest place (one syscall arm, one table entry).
   No refactors, no new abstractions, no cleanup of unrelated code.
9. **Never break what works.** Before every push run the checks at the end of this file.
   Keep existing comments. Add a comment only for a why the code cannot show.
10. **Say what is not tested.** Every report to the owner ends with what was not checked on the
    phone. Do not claim a fix works until a phone log shows it.
11. **Owner rules:** answer the owner in Indonesian, short. Push only to `androk-dev`.
    No `main`, no version bump, no Releases or tags without the owner's OK.
12. **When you finish a session**, update this file: commits, what the phone log proved,
    what is still broken.

## State (December 23)

iOS 18.7.2 boots to its Home Screen on the owner's Poco F7 in well under a minute, drawn by the GPU at up to
120 Hz. The owner tests on the phone; CI boots the same iOS on a software GPU and touches it.

| Works on the phone | Works in CI, new on the phone | Missing |
|---|---|---|
| Touch, typing, sound, volume keys, battery, 30/60/120 Hz, the system apps, a photo as wallpaper, internet, photos from the camera, IPA import, Sileo with ElleKit, flashlight, microphone, video recording with sound, video decoding by the phone | New folders in Files, vibration, motion, the power button, the look for updates | Bluetooth, telephony, photo flash; App Store programs (FairPlay) and the Apple Account sign-in (FairPlay's kernel driver) stay out |

What is open: `docs/roadmap.md`. The owner decides versions, Releases and pushes to `main`.

## Reading a phone log

The app's "Share logs" gives a ZIP. Inside, `androk.log` has every guest process:
- `[pid] androk 0.3.0: <path>` names the process.
- `[pid]   stderr: ...` lines are the os_log of the processes listed in `ANDROK_OSLOG_FOR` (set in `rust/src/ios.rs`).
- `androk: guest crashed: signal N at pc ...` plus registers and `frames:`.
- `ANDROK_DUMP_FOR=SpringBoard:90` dumps every thread after 90 s (`guest call N` = last syscall).

## Reverse-engineering tools (`tools/re/`)

Need the firmware's dyld shared cache (from the IPSW, `.../com.apple.dyld/dyld_shared_cache_arm64e*`) and `llvm-mc`.
- `dsc.py <cache> addr...`: which library and subcache file an address is in.
- `sym.py <cache> <Image> <symbol-part>`: exported symbol to address.
- `sect.py <cache> <Image>`: section addresses and file offsets.
- `xref.py <subcache> textoff textvm textsize target`: code that builds an address (ADRP+ADD).
- `mcdis.py <raw.bin> <vmaddr>`: disassemble bytes cut from a subcache.

Shared-cache code patches go in the `CODE` table in `androk/src/run/cache.rs`.

## References (both may be copied with credit)

- iDroid (GPL-3.0): https://github.com/tiann/iDroid (C++ kernel `kernel/`, `KNOWN-ISSUES.md`)
- Bergamota (MIT): https://github.com/ry-diffusion/Bergamota (`NOTES.md`, `docs/IOS18_PORT.md`)

## Checks before a push

- `cd androk && cargo test --release` and `cargo check --release --target aarch64-linux-android`
- The tests of `androk/src/run/` need arm64: `cargo test --release --target aarch64-unknown-linux-musl --no-run`, then
  start the program it names with `QEMU_CPU=cortex-a76` and `qemu-aarch64-static` (CI runs them on real arm64)
- `cd rust && cargo test --release` and `cargo check --release --lib --target aarch64-linux-android`
- iOS programs run here too: `qemu-aarch64-static androk --root <an unpacked iOS> [--trace] <program>`

## CI

- iOS's GPU driver (`reims-graphics.bundle`) is built on a Mac by `.github/workflows/gpu-bundle.yml` alone; `build.yml` never
  builds it. After a change in `androgpu/reims/gpu/bundle`, its patches or `sources.lock`: run that workflow, take the artifact and
  copy it to `rust/ios-drivers/System/Library/Extensions/`. A forgotten copy is silent: until Dec 24 the APKs held a driver older
  than its sources. GitHub drops a job that found no Mac after 15 minutes; the Intel labels have the shortest queue.

Commits carry `[skip ci]`; start the workflow by hand on `androk-dev`: without inputs it builds the APK and runs every
test. With `only=1` (or `2`: two boots) just the UI jobs run, about ten minutes: `jobs` picks them (JSON), `do` gives your
own steps after unlocking (`name x,y[>x,y] [hold=] [quiet=] [limit=] [key=] [turn=] [boot=]; ...`), `oslog=a,+b` logs a
process (`+`: its debug lines too), `trace=a` its calls, `dump=name:secs` its threads. Artifacts `<job>-test`:
`steps.txt`, a picture for each step, `boot<n>.log`, and `boot<n>-files.txt`, the files each boot leaves. The UI jobs never
fail the run: read `steps.txt` and look for `guest crashed` before an APK goes to the owner.

## Dec 22: from "boots but lags and freezes" to smooth in CI

The phone (Poco F7) reached the Home Screen, but it lagged, froze and closed apps. Since then CI boots
iOS to the Home Screen on the GPU path and touches it, so most causes were found without the phone.

**The UI test** (`tools/ui_test.py`, jobs `ui` at 60 Hz and `ui-120`, artifacts `ui-test`, `ui-test-120`).
It plays the app's part: GPU host on lavapipe (`tools/gpu-linux`), panel socket for touches (`IDTC`) and
buttons (`IDKY`). Each step keeps a picture, a strip of the first frames and, in `steps.txt`, how long the
first picture took and the longest gap. The jobs may fail without failing the run: read `steps.txt`. Its GPU is
software: one frame of a big blur takes 1 to 2 s there, so gaps of about a second while an app opens are its limit.
`sched-*.txt.gz` holds every sleep and wake-up of a window (unlock, pages, home) with stacks;
`ANDROK_DUMP_FOR=name:secs` prints a process's threads, `ANDROK_OSLOG_FOR=a,b` its os_log lines.

**What it was**, in the order found:

| Seen | Cause | Commit |
|---|---|---|
| Every frame late | iOS surfaces copied by the CPU; SwapEnd waited for the GPU; no glass times | 826dc13, 8e42696 |
| Screen stands still while touches come in | a port could be in one port set only, so a run loop with a second mode was never woken again; each message also woke the event poller | f1b6f94, a1d0134, 06ccbfd |
| Compositor restarts | big layer commits aborted backboardd; memory entries never gave pages back | e8d19fe |
| Apps do not open | 256 processes were not enough for iOS's widgets; idle extensions never ended | 78eb0ea |
| Widgets and other extensions abort | `sandbox_container_path_for_pid` failed for them | 78eb0ea, e3db70f |
| Web pages die (signal 4) | `MAP_JIT` memory was private to the mapping, WebKit maps it twice | e3db70f |
| Animations start 0.5 s late | QuartzCore's fences end with MACH_NOTIFY_NO_SENDERS, which was never sent | 0596105 |
| CPU busy when idle | 200 quiet processes each looked at everything they wait for four times a second; the commpage's quiescent counter stood still, so every `dispatch_once` stayed slow; no CPU features told | 4318b37 |
| Control Center and volume freeze | libMobileGestalt waited for ever for a network card with `local-mac-address`; mediaremoted never checked in | 060db13 |
| cfprefsd 10 s late, each time | fseventsd without `/dev/fsevents` sleeps and never says it is ready | 8ec1966 |
| Widgets stay grey | our own fallback failed nine of SpringBoard's requests to chronod | a401ea1 |
| No time in the status bar | SpringBoard hides it until lockdownState is "activated" | 06c414e |
| Screen threads wait behind daemons | every thread ran at the same niceness; now it follows QoS, scheduling policy and process type | 47e32a4; threads that draw frames keep -8 since 89d9c68 |
| Image caches refused (`_dirhelper_relative`, errno 19) | getattrlist told no mount flags, so the volume was not a local one | 94266ba |
| Timers never fire; PosterBoard killed once a minute | libdispatch's manager came once per process: its event stayed "out with a thread" because it was looked for in queue -2, not -1. `dispatch_after` and timers on global queues never ran again. Broken since 24d6efb | 90d2f13 |

**Refresh rate**: Settings, Display (file `data/refresh`, 30, 60 or 120) becomes `ANDROI_HZ` at the next start of
iOS; `iokit.rs` tells QuartzCore the interval and `display.rs` asks Android for twice that rate, at most 120.

**Root** (Settings, Performance; `root.rs`; files `data/root_cpu`, `data/root_gpu`, switch `fast_cores`): one `su` shell with
functions for the clocks, told once a second by `root::keep` while iOS runs. It notes each file's value before the first write
and puts it back on `undo`, on `cool` (45 °C, or Android's heat 3; from 41 °C `share` lowers the clock 1 % for each 0.1 °C, to 60 %; `cool` also writes Android's last cap again) and when its
input closes, so also when the app is killed. The tests run it on a folder with copies of the files. Not yet seen on a rooted
phone: the form that Xiaomi's `cpu_limits` takes is not checked on HyperOS. The log's "root:" lines tell the limit before and after.

**Language** (Settings, Display; file `data/language`, empty for the phone's; `rust/src/i18n.rs`): the code holds English, and
`Draw::text`, `measure`, `fit` and `wrap` look it up in `rust/assets/i18n/<code>.txt`, which has the same lines as `en.txt`. A new
text goes into all 15 files, or it stays English; the test `every_language_has_every_text` counts them. iOS gets it at its
next start as `AppleLanguages` and `AppleLocale`, only when language or country changed (`private/var/androi/region`), so a
language chosen inside iOS stays. In CI and on the desktop `ANDROI_LANGUAGE="id ID"` stands for the phone's.

**Interface size, rendering quality, Dynamic Island** (Settings, Display; files `data/size`, `data/quality`, `data/island`):
`ios.rs::sizes` makes one string of them, `ANDROI_SCREEN` ("1080x2400@3 island"), for androk (`display.rs::screen`: the
framebuffer and the device tree's `/product`) and the GPU host. MobileGestalt keeps its answers, so a change drops its cache
(`screen_changed`). It holds the names of device tree properties as hashes, the first 22 letters of
base64(md5("MGCopyAnswer" + name)): a string like `Zg7DduDoSCy6vY6mhy3n2w` in the code is not a name. UIKit has a status bar
beside a notch only for the pixel widths of real iPhones; any other size takes the layout around an island.

**Memory** (`androk/src/jetsam.rs`): while the phone is short of it, daemons that told the kernel they have no work end, as on
an iPhone; launchd starts them again when somebody asks. `androk: health:` lines, every 30 s, say what is free, what
is in swap, who uses memory and CPU, and what the CPUs are clocked at. CI's `ui-ram` job leaves iOS 1.9 GB
(`tools/balloon.py`).

**Events** (`androk/src/run/kevent.rs`): one thread per program looks at all its queues at each wake, holding the lock every kevent call
needs; on a Poco F7 SpringBoard's took 15 to 21 % of a CPU. So `look` asks poll once for all, forgets workloops that wait for nothing, and a change to
a workloop that is being served wakes nobody. `the_cost_of_a_look` (ignored) measures it.

**Two windows**: `MainActivity` (winit) has the app's pages and the boot screen; at iOS's first picture `ui.rs::hand_over` opens
`IosActivity`, a task of its own (`ios_window.rs`: surface, touches, keys), and `display.rs::put_on` moves the layer there.
Back in it is iOS's Home key (0x0C/0x40). Closing its card in Recents stops iOS. Without the layer (CPU drawing) iOS stays in the app's own window.

**App side of a frame** (`rust/src/display.rs`): the GPU host hands over an AHardwareBuffer, the app puts it on a
SurfaceControl layer, SurfaceFlinger's present fence gives the glass time, which goes back to iOS as the swap's
time. CI cannot run this part; only the phone does.

### Typing, volume, Camera (Dec 22, afternoon)

The phone was smooth with 7880616. Its owner then found three bugs:

| Seen | Cause | Commit |
|---|---|---|
| Keys do nothing | `AFDictationConnection` remembers its languages only if `Offline Dictation Status` (`com.apple.assistant.support`) is a dictionary. Without it the microphone button asks again for ever on the app's main thread, and no key press is handled. The app writes an empty one before iOS starts | 718b0d1 |
| No volume bar | iOS had no speaker, so the route "has no volume". `AndroiAudio.driver` was only built on macOS and was in no APK | 427bf5d |
| Camera closes | `CAMLiquidShutterRenderer` puts the archive of `ShutterLiquid.metallib` into an array unchecked, and the Metal bundle reads that file (a thin GPU Mach-O, cputype 0x1000013) as nil. The app replaces it with an empty archive (`RGFXBAR1` and four zero bytes); Camera then compiles its shutter. A bundle that takes thin GPU Mach-Os as kind Metal (`RgfxBinaryArchiveFile.cpp`) would be the real fix | 40fc0ac |

**Sound driver without a Mac**: `androaudio/build.sh` uses clang and lld, `arm64e.py` turns the arm64 bundle into an
arm64e one (subtype, chained fixups, signed data pointers); function pointers given to iOS are signed with `paciza`.
After a change: `./build.sh && cp -R out/AndroiAudio.driver ../rust/ios-drivers/Library/Audio/Plug-Ins/HAL/`, then
`git add -f` (the folder is ignored).

**Volume**: `/dev/androi-volume` carries `IDVL` records both ways, `audio.sock` passes them to the app, which sets
Android's media volume and tells iOS when the phone's changes (`rust/src/sound.rs`, once a second).

**Test**: `only` as an input of the workflow runs the UI jobs alone (one boot; unlock, typing, camera, volume) in
about ten minutes. `steps.txt` also tells the seconds of sound, their peak and the volumes iOS sent. The test's GPU
has no ASTC, so app snapshots, and whole frames that use them, are missing there; the phone has them.

### Internet, Wi-Fi, IPA import (Dec 22, evening)

**Network** (`androk/src/net.rs`, `config.rs`): iOS sees lo0 and en0. en0 stands for whatever network Android uses, with
its address; IPv4 only. The app sends Android's network over the panel socket (`IDNT` and 17 words, from
`MainActivity.network()`) when it changes; CI's test has `ANDROI_NET` or what the machine has. NECP clients get en0
as their path and an eventfd wakes them on a change. DNS goes to an address on lo0 where a helper in each process asks Android
(`/dev/socket/dnsproxyd`) or `/etc/resolv.conf`. configd is told of the lease over its own MIG calls. UDP port 443
is refused, so Safari uses TCP.

**Wi-Fi** (`androk/src/wifi.rs`): wifid finds the card through the "wlan" node and asks it with SIOCGA80211 and
SIOCSA80211; the one network in range is Android's. Android tells its name only to apps with the location permission. (Settings, "Wi-Fi name in iOS"). While wifid crashes, everything that looks for its Mach service waits: mDNSResponder
first, so no app resolves a name and Safari's page stays white. It crashed because it could not register a network
agent: `com.apple.net.netagent` has to exist as a kernel control (`net.rs::ioctl`, CTLIOCGINFO).

**Safari's "WebKit encountered an internal error"** had three causes, each on its own enough: no network at all; the
network process ended by jetsam while the page waited (it is kept now); and the lesson below.

**A worker's memory is released once.** `_pthread_wqthread_setup` makes the guard page part of `freeaddr`, so what
libpthread gives to `bsdthread_terminate` is all of a worker's memory. Releasing the guard page a second time took the
first page of whatever another thread had just mapped there: signal 11 at page boundaries in SpringBoard, WebKit,
searchd, cfprefsd, at random. Read what a library frees before freeing for it, and look for `guest crashed` in
every boot log of CI before an APK goes out.

**IPA import** (`rust/src/ipa.rs`, `rust/guest/lsrebuild.c`): the app unpacks the IPA into
`private/var/db/androi-inbox/<bundle id>` and writes the record; the guest's tool (it runs as `peakpowermanagerd`,
polls once a second) registers it with `registerApplicationDictionary:` and answers in `<bundle id>.said`. Without
entitlements in the signature androk makes the identity (`codesign::of`, `.androi-id`). Only decrypted IPAs run.

**FPS line** (Settings, Display; off by default): `ios.rs::meter` counts frames and `MainActivity.overlay` shows them with
the driver's name.

**Camera** (`androcam/`, `androk/src/camera.rs`, `rust/src/camera.rs`, `phone_camera.rs`): CMCapture looks for the IOKit
classes AppleH16CamIn, H13, H10, H9, H6 and loads the plug-in of the first one that exists. `H10ISP.mediacapture` is in
the shared cache, so androk publishes AppleH16CamIn and `H16ISP.mediacapture` is ours. It reads the capture profile (the
app rewrites Apple's for the phone's lenses at every start) and opens `/dev/androi-camera`, a connection to the app, for
each lens iOS runs. After a change in `androcam/`: `./build.sh && cp out/H16ISP.mediacapture
../rust/ios-drivers/System/Library/MediaCapture/`, then `git add -f`.

### Kept between starts, Files, wallpaper, lock (Dec 23)

| Seen | Cause | Where |
|---|---|---|
| iOS draws all its icons at every start | `iconservicesagent` empties its store unless `com.apple.IconsCache` belongs to `_iconservices` (276); androk said root | `sys.rs`, `icon_store` |
| Widgets' icons drawn at every start; "Unable to Save Wallpaper" | they are written as HEIC and nothing here encodes HEVC (-12782) | `cache.rs`, `CODE`: PNG or JPEG |
| Files: "On My iPhone" stays empty | `openbyid_np` (479) was missing: a file by its number | `attrlist.rs`, `find` |
| A video is black, "a texture over an IOSurface's plane is not built" in `gpu-host.log` | The GPU bundle makes no texture with a YCbCr matrix it has no name for; Android's encoders write 5 (`YCbCrMatrix#5`) | `iosurface.rs`, `change_bulk`: 5 becomes 6 |
| An app's own video or photo picture is black, or never comes, and the log has `IOServiceMatching failed for: AppleM2ScalerCSCDriver` | Apps' players copy and convert pictures with the scaler (IOSurfaceAccelerator) | `scaler.rs` does it on the CPU; `androk: the scaler: …` in the log tells sizes, formats, time, and what it refused |
| A recording has no sound, Camera says -11814 | AVFoundation takes its audio device from `AVCaptureSession.plist`, whose `soun` entry must stay | `rust/src/camera.rs`, `profile` |
| An app finds no hardware decoder and does not play | `VTIsHardwareDecodeSupported` makes one to see; `VideoDecoders/Slim.videodecoder` is ours (`androvideo/`), its other end `rust/src/decoder.rs` | after a change: `androvideo/build.sh`, copy both files to `rust/ios-drivers/System/Library/Video{En,De}coders/`, `git add -f` |
| Videos of apps go through the CPU or do not start, and `androi.log` has no `decoder:` line | The decoder was behind the Camera switch: off, `/dev/androi-decoder` did not open. Now ANDROI_LENSES=0 closes the lenses and the LED alone | `camera.rs`, `ios.rs` |
| An app waits for ever and nothing fails | With `ANDROK_DUMP_FOR=name:secs` the log has "no answer:" lines: its requests nobody answered, and who has them | `ipc.rs`, `unanswered` |
| Files: a new folder fails, "Couldn't communicate with a helper application" | iOS gives a document an id: `UF_TRACKED` by `FSIOC_CAS_BSDFLAGS`, then `ATTR_CMN_DOCUMENT_ID`; androk had none | `attrlist.rs`, `make_document` |
| Black screen after a slow start | iOS turns its display off 10 s after the Lock Screen, before the wallpaper came | `ios.rs`, `SBMinimumLockscreenIdleTime` |

**No passcode in iOS**: the owner does not want one. "Turn Passcode On" does nothing, as LocalAuthentication finds no
AppleCredentialManager. `androk/src/passcode.rs` answers keybagd's AppleKeyStore calls as a phone without a passcode.

**Power button** (`ios.rs::follow_screen`, `android.rs::front`): the phone's button is iOS's while iOS is in front. iOS's Lock
Screen stands before Android's only if iOS has a passcode or Android has no lock, never when the phone's screen went off
and iOS did not lock with it, and never for Androi's own pages. Keep these conditions: without them a locked phone opens.

**Tweaks**: ElleKit's injector goes into SpringBoard, apps and the daemons a tweak names (`proc.rs::inject`), only while the
switch in Settings is on. Procursus's bootstrap has `libkrw0` without the plugin it depends on; until `libkrw0-tfp0` is in,
apt refuses every package that needs another ("Depends preferenceloader" in Sileo). `sileo.rs` installs both, and
`sileo::complete` adds them to a set-up by 0.1.

**CPUs without pointer authentication** (`LSE true, PAC false` in the log; Snapdragon 6 Gen 1): `cache.rs::prepare` writes plain
instructions over the authenticating ones, in the libraries' code sections alone. Until 0.2 it went over whole mappings, and
one constant in a thousand reads as LDRAA: ECDSA failed, and with it `cc_fips_test`, which ends the boot. That test is left
out there, as its sum is of Apple's own code. `ANDROK_FIPS=1` runs it anyway: only `fipspost_post_integrity` may fail.
`ANDROK_NOPAC=1` makes any CPU such a one; the CI's ui-ram runs with it.

**Changing code**: Android refuses an app to make a changed page of a file executable again (SELinux, `execmod`). `vm::mprotect`
puts memory of the process's own in the place of such a page; every hook of a C function by a tweak needs that. The CI's
machines do not refuse it by themselves: `ANDROK_SELINUX` makes them, as in the UI test. A build of 0.2 stopped on a phone
in its first second for this.

**Memory** (`tools/ui_test.py::memory`, `b1-memory.txt`): a thread of the guest ends as one of the host
(`thread.rs`, `androk_thread_run` and `androk_thread_back`). Until 0.2 it left two stacks of 256 KB behind. A function
that never returns (`-> !`) frees nothing it still holds: `park` kept 3 KB each time a worker rested, and notifyd, logd and
launchd grew all the time (`wait_for_a_job`). `jetsam.rs` ends idle programs when memory is short, and leaves one that comes straight back alone.

**Status bar**: UIKit and SystemStatusUI (SpringBoard's copy) know the widths of iPhones only and drew a red band for others;
`cache.rs::CODE` gives them the iPhone 13's.

## Dec 26: fixes from 0.3 testers

- **Import IPSW by size, not by the file's name** (`rust/src/firmware.rs::matching`): files renamed by the phone or
  download manager (e.g. `iPhone118_18.7.2_22H124_Restore.ipsw`) were refused although their exact byte size was one of
  `ALL`. Exact size alone now identifies the firmware; the name only separates two firmwares if their sizes ever match.
  Unpacking still checks every member. Unit test covers the renamed files and a wrong size.
- **PanVK for ARM Mali on kbase** (`rust/src/ios.rs`, `rust/src/ui.rs`, `androgpu/reims/scripts/build-gpu.sh`):
  Helio G100 / Mali-G57 phones whose vendor Vulkan is below metal2vulkan's floor reported "GPU not available". Settings'
  Driver row now offers PanVK when the APK carries `libvulkan_panfrost.so`; Auto tries it on `/dev/mali0` or `/dev/mali`
  after system/Turnip/adapter, first full then with `M2V_SMALL_FLOOR=1`; explicit PanVK tries it first. Its GPU host
  args are `IDROID_VULKAN_DRIVER_NAME=libvulkan_panfrost.so`, `PAN_I_WANT_A_BROKEN_VULKAN_DRIVER=1`,
  `MESA_VK_ENABLE_SUBMIT_THREAD=1`. `build-gpu.sh driver` now clones `panvk` itself and (under CI) installs the LLVM /
  SPIR-V tools the workflow does not, because `.github/workflows/build.yml` cannot be edited from the phone (token lacks
  workflow scope). CI's ubuntu-latest runner now ships LLVM 22, which Meson picks over any symlinked llvm-config-20 and
  then refuses `libllvmspirvlib-20-dev` (`need LLVMSPIRVLib >= 22.1, found 20.1.0.0`); the script therefore installs the
  clang/LLVM/libclc/LLVMSPIRVLib packages matching the runner's llvm-config major (22 today). On resolute, `spirv-tools`
  no longer ships `SPIRV-Tools.pc`, so meson's PanVK stage failed; `build_panvk` now also installs `spirv-tools-dev`
  when apt has it (older releases keep only `spirv-tools`). Not tested on a Mali phone yet; CI must build
  `libvulkan_panfrost.so`.
- **Roadmap**: iPadOS on tablets and the iOS 27 microphone/video issues are 0.5, not 0.4 (`docs/roadmap.md`, `README.md`,
  `docs/faq.md`, `RELEASE.md`).
- **Exynos 990 (Galaxy S20/S20+/Note20): keep iOS off the Mongoose-M5 cores** (`rust/src/device.rs::mongoose_m5`,
  `rust/src/ios.rs::boot`): iDroid's tiann/iDroid#1961 found CPU 6-7 (MIDR implementer 0x53, part 0x004) fault the
  guest (`signal 11` / SIGILL; exit 132) and panic the stock kernel. iDroid wraps its native helpers with
  `taskset 3f`; Androi cannot exec taskset around libandrok.so, so `boot` sets a `pre_exec` `sched_setaffinity` mask
  0-5 on the androk child when `/proc/cpuinfo` has an M5 (everything it spawns inherits it) and logs
  "keeping iOS off the Mongoose-M5 cores". Unit test covers Exynos 990, Snapdragon, M4 and split blocks. Not tested
  on an Exynos 990 phone yet.
- Still open, waiting for tester logs/ZIPs: Moto G54/G84 Safari endless loading; Moto G54 missing wallpaper/icons
  (PowerVR); G100 GPU host log. Samsung S20+ black screen may be the Exynos 990 M5 fault above (needs a user to test).
