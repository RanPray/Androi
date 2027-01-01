# Handoff: how Androi stands, and how to go on

## 0.5 iPadOS bring-up on andarium

- Apple's `22H401` restore contains both iPad7,11 (J171AP, Wi-Fi) and iPad7,12 (J172AP, Cellular).
  Androi prepares the Wi-Fi identity and keeps it in its own data folder.
- The iPad display setting offers the original 3:4 portrait canvas or the shape of the Android window.
  Run [53102239172](https://github.com/RanPray/Androi/actions/runs/53102239172) reached the Home
  Screen at both 1620×2160 and 1620×3600. Both iPad modes must show app labels for the smoke test
  to pass. The regular APK job requires both firmware jobs. For internal Android testing, the owner
  requested a signed APK from the manual `test_apk` workflow on `andarium`, first built in run
  [53102320901](https://github.com/RanPray/Androi/actions/runs/53102320901).
- On the owner's phone, preparation advanced from ramdisk unpacking to system decryption while
  the percentage appeared stuck at 0%. Commit `b639a09` shows an animated bar for the ramdisk stage
  and restores the overall percentage at the next stage. The signed update is in run
  [53104228802](https://github.com/RanPray/Androi/actions/runs/53104228802).
- The owner's iPadOS run on the Snapdragon 8s Gen 4 used the Adreno 825 Vulkan driver. The GPU host
  reported a 7.5 ms median swap-to-picture time against a 6.25 ms budget during one busy second.
  iPadOS now defaults to 1× rendering and 60 Hz with its own settings. The iPad layout stays the
  same size in points, and 2× is still available. Run [53105448342](https://github.com/RanPray/Androi/actions/runs/53105448342)
  reached the Home Screen at 810×1080 and 810×1800. Phone performance needs another measurement.
- Five Store sources are added by the app's usual migration. Their feeds were checked as JSON.
  Verification of app installs and iPadOS display and touches on a phone is still pending.
- On iPadOS, the app installer never started under the iPhone's daemon label. Commit `7253355`
  adds an iPadOS startup job and refreshes the launchd cache at the next boot, including on existing
  installations. In [53108491532](https://github.com/RanPray/Androi/actions/runs/53108491532),
  iPadOS confirmed Androi Store registration in both display modes. Run
  [53109178853](https://github.com/RanPray/Androi/actions/runs/53109178853) also imported the test
  IPA while iPadOS was running and received a successful registration in both display modes.

### iPhone Duo on iOS 27.3

- The profile uses `iPhone19,4_27.3_24C69_Restore.ipsw`, board `V68AP`, and its own firmware and
  data folder. It shares version and build `24C69` with the iPhone 18 Pro profile.
- Firmware preparation finished on the owner's phone and in [ARM64 CI](https://github.com/RanPray/Androi/actions/runs/53109178853/job/164459051386).
  Both reached `/sbin/launchd` and rebooted after the firmware's FIPS self-test exited with code 230.
  CI captured zero frames. The cause of the self-test failure, Lock Screen, Home Screen, and rotation
  remain unverified.
- Commit `606d244` added **Inner display aspect ratio** and **Full screen** under **iPhone Duo
  display**. The setting is saved separately from iPadOS. The native inner display is 1878×2670
  in portrait, and the rotation test expects 2670×1878 in landscape. The Android build and display
  sizing tests passed in the [signed test APK run](https://github.com/RanPray/Androi/actions/runs/53115880400).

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
5. **Hang recipe.** Set `ANDROK_DUMP_FOR=name:secs` where rust/src/ios.rs starts androk, in a test build only: the dump stops every
   thread of the process, and once ended SpringBoard on a phone (iOS 27.3, Dimensity 8350: it read the stack of a thread that had just ended; fixed). In the dump,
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

**Refresh rate**: Settings, Display (file `data/refresh`, for iOS 27 `data/refresh-27`; 30, 60 or 120) becomes `ANDROI_HZ` at the next start of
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

**Spotify heavy** (Poco F7, iOS 18.7.2, build f6a638d; 32 to 80 pictures a second while it opens and scrolls, 120 otherwise): the GPU was about a
quarter busy. HyperOS pushes iOS's memory to swap although about 2 GB are available: once 8 MB of iOS were in RAM and 2.1 GB in swap, and Spotify
went from 198 to 38 MB while it was in use. Up to 4,800 pages a second came back one by one. `jetsam.rs::warm_the_waiting` now brings back the
rest (128 MB at most, once in 10 s) of a program that reads 100 pages in a second. Tested with real swap on a computer; look
for `more from swap in` in androk.log. The next log (274d663, a cooler phone) has it, and Spotify opened and scrolled at 70 pictures a second at the
least. Also in that log: battery at 42.9 °C, the CPU's limit at 81 %.

**PPSSPP ended as it opened** (same log): `glGetString(GL_VERSION)` was null, as no `EAGLContext` could be made. The accelerator in androk's IORegistry
lacked the names of Apple's OpenGL ES driver (`IOGLESBundleName` and two more, `iokit.rs`; iDroid has them).
With 274d663 it opens on the phone and presents 60 times a second, but black: one draw a frame, no pipeline refused by the host. Cause open.
PPSSPP 2.0.2, which draws with Metal, opens and shows its menu in CI (run 52633432877): the phone's copy is another version, that
draws with OpenGL ES. GL over Metal stays black there; no open IPA with it has been tried in CI.

**YouTube loads for ever (iOS 18, Adreno 710 on Qualcomm's driver, build 39f1fae; the Mali log is alike): fixed, the owner says that videos play on the phone now (2026-12-30, link of 6798cec, YTKACE; no log of it).** The app gets its feed's
data and thumbnails and does not crash; its first GPU pipelines block it for 10.5 s (`method 0x107 took 10487 ms`). Its unanswered messages go to
services of `disabled-daemons.txt`, but SpringBoard and Settings wait for the same ones, so they need not be the cause. `tools/apptell`, a library
that androk put into YouTube alone, told the steps of its player (`app-tell:` lines; removed on 30 December, last in 3140bfb). Phone log of 50466a7: Google says the
video is playable, the player's requests for the video get no answer, and after 60 s it gives up (`hamplayer 6001`). No server of googlevideo.com
is ever looked up, so the requests stay in the app. (An earlier note here blamed QUIC: wrong, the silent address was s.youtube.com, for statistics.)
Cause: the errors carry `dl=e`: YouTube 21 loads videos with Envoy, the 20.21.6 of CI with NSURLSession. Envoy's libevent tests a new
kqueue with `EV_ADD` of descriptor -1 and waits, with no timeout, for the error that XNU gives (EBADF). androk took the descriptor, so Envoy's
thread waited there for ever (thread dump: always in kevent, from the same place in YouTube). `kevent.rs`, `change` gives EBADF now. The teller
turned Envoy on in YouTube 20 (`networkStackType` 3), so CI went the same way as the phone; without it CI tests NSURLSession again.
Open: with Envoy YouTube 20 crashed in 3 of 6 CI runs ("memory corruption of free block", once before any video): 8 zero bytes are written
at +8 of a freed block, by whom is not known; libmalloc's guard did not catch it. On zammm's phone (build 869fd47, 30 December) YouTube 21 ended four times at the
same check of malloc's (`_xzm_xzone_malloc_tiny_outlined`), twice at other places. The teller was in there each time: whether it is the cause is not known, a log without it will tell.
In CI the server itself asks YouTube to load again (first Short) or answers "This content isn't available" after 2.5 s of play: Google does not
trust the machine or its address; that is another matter.
YouTube 20.21.6 runs a check of its own before it asks for a video, iOSGuard: JavaScript (JSContext), the keychain, App Attest. Without
devicecheckd App Attest only answers with an error (read from the code), and iDroid has none either.

**iOS 27.3: a dark notch in the middle of an icon's edge while the Home Screen scrolls (tester's video, Snapdragon 720G, Adreno 618), gone on 30 December, the owner says; before that: fix not tried
on that phone yet.** It moves between icons and edges and goes when the icon rests. The Poco F7 lost blocks of 16x4 pixels the same way under Turnip until
it had the two in-place read workarounds, which our patch kept from the Adreno 6xx; `Runtime-Turnip-on-the-Adreno-6xx-…` gives them those too. Costs a
subpass and barriers there, not measured. No log of that phone: if it runs on Qualcomm's own driver it had them already. The dark trails in Settings (Mali-G615) are another driver.

**Brightness**: iOS's slider dims iOS's own window (`IosActivity`), not Android's setting. CoreBrightness only tells where the slider is to a service
`AppleARMBacklight` under the tree's `backlight` node (`iokit.rs`, after iDroid); the position goes over the panel socket as `IDSR` 6. The app follows it
only after a finger was on iOS's screen, so a start does not change the phone's brightness. Build 6655692 cannot start iOS 18: CoreBrightness
(`DisplayCreateWithCapabilitiesAndID`) read three currents of the LCD's calibration that iDroid's list does not have, and backboardd ended.
**On iOS 27 only.** CI (run 52686325773) moved it there from 50 to 86 % without a crash; a phone has not shown it yet. On iOS 18 it is off
(`ANDROK_BACKLIGHT` turns it on; `ui_test.py` sets it when `oslog` names backboardd): moving the slider ends backboardd with
`-[__NSCFNumber objectForKey:]: unrecognized selector` in `-[CBSliderCommitTelemetry fillEntry:...]`, as `DisplayBrightness` is a number there and
not the dictionary `__DisplayUpdateSlider` makes. The position never reached the service either, so that function seems not to run. Where the
number comes from is not known. Do not install builds 6655692, c9f4f03, 5431f17 and 2d1104a.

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

- **iOS 27.3's sound** is done the same way since 30 December: its speaker effects bypassed, its own curve taken back (`undone_27`). Measured in CI, all
  tones even. At the highest volume it comes 1.5 dB too loud from iOS, so the loudest peaks can clip there; where that comes from is not known.
- **Sound on the Poco F7 (log 30 December, build 889f9e2, iOS 18)**: Android's own notes of the samples (`AudioTrackImpl … maxAmplitude`) are near full
  at every volume, so the double step down is gone; still quieter than an Android app below the highest volume, says the owner. Guess: the stream told no
  use, so the phone's sound effects may leave it out. Since then it is told as music, without low latency, and the samples have 32 bits from iOS
  to AAudio (16 lost up to 6 of them at a low volume). A new `androaudio/` must be built
  (`androaudio/build.sh`) and copied to `rust/ios-drivers/` by hand: no job does it. fcc51c8 and 3dce9c6 lack that copy, so their sound is garbled. Not heard on a phone yet.
**Loudness** (30 December): iOS lowered the sound by its volume (18 dB at a half, 47 dB at a tenth) and the phone's media volume did it again,
so only 100 % was loud; the sound also went through the iPhone XR's speaker tuning. `ios.rs`, `plain_speaker` takes the tuning out of
`/Library/Audio/Tunings/N841/VAD/n841_speaker_*.austrip`: with it a tone on the left comes at 0.0 dB on the left and not at all on the right, at
every frequency. iOS's step down that is left, 57.15 (v^0.34 - 1) dB, `sound.rs`, `undone` takes back. The effects' list itself is in iOS's code:
a file without an effect gives that effect its default settings, some of which are worse than the XR's. iOS 18 only: iOS 27.3's iPhone 18 Pro is
not measured. To measure: a step `volume 0.5` in `do` while hi.com's Tones play (`tools/webtest`).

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

**Androi Store** (`androstore/`; in CI Delta was installed with GET and its button became OPEN): an iOS app without a Mac: `androstore/build.sh` makes `Store.ipa`, which `ipa.rs` holds.
`ios::ready` puts it into the inbox once for each new `Store.ipa` (`private/var/db/.androi-store` is the copy that went in), so
older installs get it with an APK and one that was deleted stays away. It reads AltStore sources, downloads an IPA to
`/private/var/db/androi-store/X.ipa`, and `ipa::serve` unpacks it and answers in `X.said`: a percentage, `ok <identifier>` or
`!<why not>`. Its texts are in `strings.json`, in the languages of Androi, and follow iOS's. After a change: `build.sh`, commit `Store.ipa`.
`apple.h` declares only what `Store.m` uses. `NSObject` needs its `isa` there: without it the first build crashed at its start.
AltGallery (148 apps) is shown through `only()` in `Store.m`: 50 identifiers checked by hand, without its changed copies of closed apps and its tools against iOS.
Instagram, TikTok and the like give no IPA to anybody, so the "Social" rows open their websites. `offered` in the defaults lets a new built-in server reach a user who has a list already.
Sources that spread cracked or modified paid apps are not among its first servers; anyone can add a source.
Its first server is ours, "Androi Store": `apps.json` of the branch `androi-store` (no code there, empty at first; its README tells how to add an app). A change there
needs no APK. Its apps are IPAs only: the owner does not want websites there. itch.io has no lasting address for an IPA, and AltStore PAL's sources hold no IPAs. An entry's `translations` hold its texts by language (`said()` in `Store.m`). `index.html` beside it is an empty white page for GitHub Pages, whose source names the list, so the page's address can be imported too.
raw.githubusercontent.com answered 429 in CI (many ask from one address), so a list there that does not come is asked of jsDelivr (`mirror()`), at most 12 hours old.
An imported address that is a website: `offered()` takes the source of its "Add to AltStore" button (`altstore://source?url=`), else the row says it is a website.

**Screen recording** (Control Center): the render server copies the screen with the scaler (`iokit.rs`, AppleM2ScalerCSCDriver; seen in
CI at 57 frames a second), and `replayd` writes the film. It asks for HEVC, which nothing here encodes (-11834 "Cannot Encode"), unless
ReplayKit's switch `recordingHEVC` is off (`ios.rs`, `first_boot_done`, after iDroid). With H.264 `replayd` then ended at "Compression
property MaxKeyFrameInterval is not supported": `androvideo/AndroiVideo.m` now lists the settings that AVFoundation asks for
(`encoder_supported`). Any app that writes a film with such settings ended the same way. In CI (f6a638d) a film of 44 s was saved to
Photos as MP4, and Camera's own video still records and plays. No phone has tried it.

**Live Photos**: `IrisSupported` in the photo formats, and hooks in `AndroiCamera.m` that keep the pictures before the shutter
uncompressed, because Apple's JPEG hardware is missing. In CI: a JPG and a MOV of 3 s, and Photos shows LIVE.

**The ultra wide lens, iOS's 0.5x**: for 0.5, taken out again on Dec 31 as it did not show on the owner's phone nor in CI. The code is in 5084d4e: Android's
back camera zoomed out or another back lens (`phone_camera.rs`, `ultra_wide`), `/dev/androi-camera-wide`, "Back Ultra Wide Camera" in the profile. iOS always
writes 0.5, also for a phone's 0.6. iOS 18 as an iPhone XR stopped at `-[CAMCaptureCapabilities zoomControlSupported]`. For iOS 27 look at `zoom-code.txt` of
`ios27.yml` first. What stayed: Camera on iOS 27 is to start at 1x, not 2x (`cache.rs`).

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
- Samsung S20+ black screen may be the Exynos 990 M5 fault above (needs a user to test).

## Dec 28: older CPUs, ended starts, the black window

Eight testers' logs: Helio G99, Snapdragon 865, 720G, 695, 7s Gen 2, 6 Gen 3, Dimensity 7020 and 8400-class Mali-G720.

- **Exit code 132 with iOS 27, and Safari that loads forever on iOS 18** were not pointer authentication: they are
  instructions these CPUs lack. iOS 27's code for the A20 has LDAPUR and STLUR (FEAT_LRCPC2, ARMv8.4) everywhere; JavaScriptCore
  uses FJCVTZS (FEAT_JSCVT) and signs the code it makes at run time. All of the owner's phones have them, so it never showed.
  - `rewrite.rs`: `unscaled_word` and `unscaled_long` write LDAR and STLR instead, one for one or through a room. Only on CPUs
    without LRCPC2 (`no_unscaled`). An iOS 27 that 0.3 prepared gets this pass at its next start (marker `.androk-prepared-old`).
  - `isa.rs`: what is left is done in the SIGILL handler (list from iDroid's `kernel/isa_compat.cpp`). The first of each kind
    is in androk.log: "this CPU lacks 0x… : done in software". Tests compare each with the CPU's own in QEMU.
  - `tools/newer_isa.py` counts what such CPUs cannot run in a prepared cache; the iOS 27 job runs it with `ANDROK_NOPAC=1`.
- **Exit code 139 with iOS 18 (Helio G99)**: iOS was closed 8 s after its first start, while the shared cache was prepared; the
  next start added the slide to its pointers again. `cache.rs::prepare` now changes a copy of each file, which takes the
  file's place whole, with a journal (`.androk-journal`). A cache that 0.3 spoilt is found out (`BROKEN`) and marked, and the
  app offers to prepare iOS again.
  - The G99's cache was past that: 0.3's second start had finished and marked it done, so db46400 still ended with 139. A done
    cache is now looked at once (`rebased_twice`, about 2 s, `.androk-prepared-checked`): pointers past the cache's end.
    Preparing again removes the spoilt iOS before it writes the new one, as such a phone seldom has space for both.
- **Mali-G52 (a tablet, Helio G88 as the tester says, MT8786V/CT, 4 GB; the same tester has the Redmi Note 9 Pro with the Snapdragon 720G and the icon glitch, Android 15, release 0.4, iOS 27.3)**: every driver is refused, so the CPU draws iOS.
  PanVK, also on its small floor, has no update-after-bind descriptors on this GPU (all its limits are 0), and the runtime keeps its textures in
  such a set; the phone's own r49p1 lacks more. iDroid pins the same PanVK, so there is nothing to take over. It needs either
  update-after-bind for Bifrost in PanVK or another way to bind textures in the runtime. The device check still says "iOS draws with the GPU".
  The app was gone after four minutes of iOS with no crash in the logs; Android ending it for memory is likely but not shown.
  Since then `device.txt` in Share logs has Android's own reasons for the app's last ends.
- **Pink behind the Dynamic Island's flashlight (Helio G99, PanVK, iOS 18)**: while the big flashlight is open, all that is drawn
  behind it is pink; CI's lavapipe draws it right, so it is PanVK's path. Core Animation then uses its extended-range formats
  (`CA_*EDR_HEADROOM=1` does not stop that; the XR's device tree has no headroom to clamp). `gpu/patches/metal2vulkan` is iDroid's
  whole series at 4f4802b1 since then, with three more patches for those formats. On a
  G99 it was then red instead. The pictures with more colours than sRGB are SwiftUI's own (RenderBox, `ColorMode::pixel_format`,
  formats 550 to 555), which must be blended in the shader; `cache.rs` CODE now makes it take the older iPhones' formats.
- **Andarium (Android on iOS, imxieyi/Kernarium) — the experiment on branch `andarium`**. Andarium is an iOS app that boots its own
  Linux kernel and Android; its GPU driver is Mesa's KosmicKrisp, which sends everything through the Metal 4 API. The whole experiment
  lives on the `andarium` branch, built as its own APK for the owner to test; do not merge to `main` or `androk-dev` until it draws.
  - **Past "Needs an A14 chip or later".** The old stop was `supportsFamily(.metal4)` answering no (`RgfxMetalDevice+Unsupported.mm`).
    A Metal 4 API layer over Metal 3 was added to the iOS GPU bundle (commits `079ba0c`→`13b78a8`): queue, command buffers and
    allocators, render and compute encoders, argument tables, counter heaps. The bundle is built by the Mac runners.
  - **Its Linux now boots.** androk gained what Andarium's machine needed: `F_SETNOSIGPIPE` (`5b0b440`, what first stopped it at
    start), an mmap that honours a free-address hint and shows reservations as regions and does not wait for our video encoder
    (`ddd32e4`), `setitimer`'s real timer and `mach_wait_until` which its Linux boots by (`c669035`), `EV_CLEAR` telling of each
    descriptor arrival once (`10a262c`), and `F_PUNCHHOLE` (`f1fe083`).
  - **State (an6 phone log, Poco F7, build and-, 29 Dec 12:28).** Andarium's Android boots all the way: surfaceflinger up, zram swap
    on, `init.kernarium`, `sys.boot_completed=1`. No guest crash. It makes a surface (621x1227 BGRA). Memory is tight: 1.6 GB free of
    11 GB with 7.5 GB swapped, Andarium alone ~440 MB plus binder threads.
  - **Barycentrics are done (`f1fe083`, confirmed by the phone log of build f1fe083, 29 Dec 15:26).** Turnip has no
    `VK_KHR_fragment_shader_barycentric`, which refused 69 pipelines. The weights now read zero: KosmicKrisp reads them only so that
    Metal does not merge triangles (`msl_disable_triangle_merge`). No Barycentrics refusal is left in that log.
  - **The next refusal, `HandleUse`, has a fix that no phone has tried (29 Dec).** The same log's 63 refused pipelines:
    `the translator refused the feature Lowering(Access), needing NotImplemented, cause HandleUse`, then `ZINK: vkEndCommandBuffer failed
    (VK_ERROR_INVALID_SHADER_NV)`; the screen stays black after boot (`ready` at 124 s). KosmicKrisp prints its shaders so
    (`nir_to_msl.c`): a descriptor set's address read from a buffer, an offset added, `*(constant texture2d<float>*)address`, and a
    sampler by index out of a table. metal2vulkan took a texture only from a member it knew. Eleven fragment shaders in that form, compiled by Apple's compiler
    (`tools/kkmsl/`), all gave the same refusal before and none after, for five GPU profiles; behind it was a second one
    (`NestedAddress`). Now the 8 bytes at a computed address are the texture's resource ID. Test:
    `every_device_samples_textures_at_addresses_the_kernel_computes`, right pictures on lavapipe. The phone's own shaders were not
    seen, so another form may still be refused: this branch keeps refused shaders (`REIMS_VGPU_REFUSED_AIR_DIR`), and Share logs puts
    them in the ZIP under `refused-air/`. They are the guest's own programs: do not commit them, and do not take this switch to `main`.
  - `tools/kkmsl/` has that form in Metal source; `.github/workflows/kk-msl.yml` compiles it with Apple's compiler when either changes
    (artifact `kk-air-*`; the arm64 Mac runners were not to be had on 29 Dec, the Intel ones were). Not for `main`.
  - To run metal2vulkan's tests on Linux: `llvm-as` 21 (18 cannot read the fixtures), and for those that draw
    `RUSTFLAGS="--cfg m2v_cpu_icd"` with lavapipe and the Khronos validation layer.
  - The App Store work the owner dropped has been reverted off `andarium` too, so the branch is only the Andarium experiment, as
    `androk-dev` is.
- **AssistiveTouch's Home button (29 Dec; on `andarium`).** `assistivetouchd` makes a HID device of its own for it, and there was no
  `IOHIDResource` ("Could not create _homeButtonUserDevice" in CI's log). `iokit.rs` and `hid.rs` have it now, after iDroid; a device with
  another report descriptor is refused and logged ("a HID device not known"). To see it in CI: run "Build APK" on `andarium` with `do`
  steps whose names hold "assist", which turns AssistiveTouch on. Its rotation works in CI (Safari turns).
- **Issue #19, Chrome ends at its start (29 Dec; on `andarium`, no phone has tried it).** Chromium's `WaitableEvent` asks its port with
  `mach_port_peek` (MIG 3209) whether it is signalled and ends the program (`MACH_CHECK`, a SIGTRAP) at any answer but success or
  `KERN_FAILURE`; androk had no such call. It has now, and `machdep.virtual_address_size` (39). The issue's other crashes (signal 11 at
  pc 0 and at `0x180110290`) are not explained: they may follow from the first or come from the injected tweaks. A new log is needed.
- **Issue #20, WebKit's GPU process ends on Qualcomm's own driver (29 Dec; on `andarium`, no phone has tried it).** `FramebufferFetch`,
  needing `AttachmentFeedbackLoopLayout` alone, is refused only where a colour or its second plane is Vulkan attachment 4 or later:
  input attachments ended at four. They go to eight now (`Every-colour-and-second-plane-can-be-an-input-attach.patch`). Shown on
  lavapipe with the loop, the tile images and the raster order taken away; the issue has no log that names the page's attachments.
- **A tester's Mali-G615 (MT6897, Arm's r44p1, iOS 18, build 39f1fae; 29 Dec; the fixes are on `andarium`, no phone has tried them).**
  - The driver faulted in `vkCreateComputePipelines` 1793 times in five minutes; the first kernel is MetalPerformanceShaders'
    `lanczosVerticalScale`, which scales pictures down. Likely the black and broken pictures the tester saw when uploading. Such a
    create is now tried again without the driver's optimizations and cache; a variant that fails three times is not asked for again.
    gpu-host.log says "made without the driver's optimizations" where that helped, and names each kernel that still fails.
  - `gpsd` aborted without Apple's GPS chip and came back every 15 s: off now (`disabled-daemons.txt`).
  - Not explained: the YouTube app that loads for ever, Safari's "A problem repeatedly occurred" (the log starts after it; may be #20),
    AssistiveTouch's Home, rotation and screen recording, Live Photos. `AccessibilityUIServer` is off (iDroid's list), not tried on.
- **Raise the home bar** (Settings › Navigation, issue #13; a page since 2026-12-30 with a picture to scale, the height (off, auto, 16 to 48 dp;
  file `home_bar`, `ios::raised`; 0.4's switch `home_gap` is carried over), Android's navigation bar and whether Back is iOS's Home; auto by default under One UI): iOS's layer ends `ios::home_gap` pixels above the window's bottom,
  as high as Android's mandatory gesture area (16 to 32 dp). Touches are stretched to match. iOS's size follows at its next start, but never
  gets shorter than the XR's shape. Not seen on a phone yet.
- **Parts of vibrant icons and labels gone (Helio G99, PanVK, iOS 18.7.2, build d0894db)**: Control Center's play button had only
  dots at its edge, the Weather widget's text was dark, the Apple Account picture stood on a black square. `metal2vulkan` reads the
  picture through `VK_EXT_shader_tile_image` there. PanVK gives the shader the attachment's format in a sysval, but wrote it only when
  the input attachment map changed, not for a rendering with another format. `gpu/patches/panvk` writes it for each rendering.
  Confirmed by the tester: no glitch left with build b8ab5bb.
- **GPU calls cost weak phones 14 to 16 % of a CPU (G99, Snapdragon 695: `io_connect_method` in the health lines)**: each was a
  `sendmsg` and a `recvmsg`. `androk/src/gpu_ring.rs` now uses the host's shared ring (iDroid's `gpu_shm_rpc.h`, version 1), and the
  doorbell waits for no answer. Long calls keep a socket of their own. `gpu/host` and `gpu/patches/reims-vgpu` are iDroid's at
  4f4802b1 since then (before, the host was of 25 December and ten patches were missing). The Shared pool (memory of the
  GPU's own that the processor maps) is on since 2026-12-30, as in iDroid: androk maps its blocks (`gpu.rs`, `pool_block`). Not measured on a phone.
- **Sileo on iOS 27.3**: opens in CI (run 52338393465, no crash). Apps of packages go into installd's containers (`shelve()` in
  `rust/guest/lsrebuild.c`). launchd refused the packages' daemons with 147 until launchctl had `com.apple.private.xpc.launchd.system-job-bootstrap`,
  which androk adds (`codesign.rs`, `LOADS_JOBS`). Not tried on a phone yet.
- **Fixed, a deadlock of our own: iOS stood still for good** (iOS 27 run 52344157473, 1 of 2 runs of that commit). Since 1a1e597 all of a process's quick
  calls to the GPU host take turns on one ring, and `Free` (0x102) and `Alloc` (0x101) were among them. The host answers a block's release only once the
  frames that use it are done; backboardd's next frame waited for the display's signal, and `gpu::swap` waited behind the ring for its turn to give it.
  Now only calls that never wait for the GPU use the ring (`is_quick` in `gpu.rs`). iDroid's `is_long_blocking_call` leaves `Free` on its ring too.
  The G99's freeze was the other one, "froze after a few screen locks" below: build 186bd3d, 4 to 8 of 8 buffers "held", one more after each lock.
  Seen on a phone too (Poco F7, iOS 18.7.2, build b55c7ae, which has the ring and not the fix): at 116 pictures a second backboardd's `RgfxSlabs`
  thread was in `rgfxKextRelease` (0x102) and its frame in `rgfxRingDoorbell:`, for 7 s, until iOS was stopped; touches still came.
  `gpu-host1.log` in ios27-logs is an old one from the cache, `gpu-host1.log.gz` is the run's.
- **Weak GPUs, iOS 27.3** (Galaxy A36, Snapdragon 6 Gen 3, Adreno 710, 120 Hz chosen): 7.1 ms of GPU a picture, 10.9 for the slowest tenth, so
  187 to 222 of 240 pictures were late, 20 to 55 a second. iOS 27 gets 60 Hz at most there (`fastest`). iDroid's patches of 28 December that let
  drivers keep read-only shader data in the constant cache (measured by it on an Adreno 840 only) and its drawless resolve are in. The kept
  shaders were made anew only with a new `gpu-host`; a new `libreims_vgpu.so` does it too now. None of it is measured on a phone yet.
  The GPU was not what held it back (build b89bd30): it was over 60 % busy in one second of the whole log, a picture took 3 to 13 ms. iOS used 520
  to 660 % of the 800 % CPU, and backboardd's threads waited 850 to 1150 ms a second for one. After that build came `unpin`, the call ring and the
  60 Hz limit; Siri's unpacker and suggestions are kept to the slow cores too (`aside`).
  The limit covers all slower Adrenos too since 2026-12-31 (under 640, and 702 to 710: the 720G's 618, the 695's 619); measured on none of those.
- **Snapdragon 8s Gen 4 (Adreno 825, the owner's), 12 logs**: the GPU needs 0.4 to 3.6 ms a picture at the median, so it is no limit. The dearest
  kernel call is io_connect_method, 10 to 14 % of one CPU at about 1100 a second, of which only some 360 reach the GPU's host. The health lines
  name the service and method of each since 2026-12-31. A test of iOS 27 after a change of `androgpu/reims/gpu` has to wait for build.yml's cache.
- **Seen in CI, not on a phone**: opening RetroArch ends gpu-host with signal 11 in code that lavapipe made (old and new host alike);
  once, at a first start, assetsd ended after SQLite's "locking protocol" (two threads waited 10 s for a new database's WAL lock) and began again.
- **Issue 14 (Poco X3 Pro, iOS 27.3 in 0.3, exit 139 at 0x1800c02d8)**: as the G99's spoilt cache above, or the ARMv8.4 instructions; 0.4 has fixes
  for both, their logs could not be read from here. To be tried with 0.4.
- **G99: backboardd's threads waited 157 to 322 ms of each second for a CPU, the GPU was 44 % busy**: its power service has no hint
  sessions and its kernel refuses the scheduler floor, so `keep_to` keeps the screen's threads on the fast cores, and it has two. Linux
  passes that on to each thread they start, so an app's workers were on those two as well. New threads get all cores back (`unpin`),
  and where fewer than three cores are fast only the threads that draw are kept to them. Same for every phone without the floor
  (Galaxy A36). Not measured on a phone.
- **iOS's picture froze after a few screen locks (all phones with the display link)**: a layer that goes with its window never gives
  its last picture back, so the GPU host was one of its eight buffers short after each lock ("held" in `gpu-host.log`).
  `display.rs` gives back what is on the layer itself (`ON_LAYER`).
- **Black after the Androi logo**: iOS was still starting; its window opened at its first picture, which is black with a small
  logo and stays for minutes on a phone's first start, so testers closed it. `ios.rs::has_picture` keeps the boot screen until
  iOS has shown 24 pictures (at most 4 minutes), with a line that says the first start takes a few minutes.
- Builds 55d8ae7 and 24b200f cannot start iOS 27 ("code at 0x2a630b033 is not in its part"): its cache has a section of
  instructions at an odd address, which the new `x1_part` refused. Fixed after them; nothing is spoilt by it.
- **Exit code 134 on Android 12 and older (#12, Poco F2 Pro)**: no iOS ever started there. These give an app no `TMPDIR`, so
  androk's self-test wrote to `/data/local/tmp` and panicked. `lib.rs` sets it to `files/tmp` before any thread starts.
- **Android's gestures** (#9): iOS's window excludes its edges from the back gesture. Android does not let an app have the
  home gesture at the bottom.
- **First answer from a phone (Helio G99, Mali-G57 MC2, Android 16, build 55d8ae7)**: PanVK's small floor draws iOS 18.7.2 at 28 to
  47 pictures a second (18 on the CPU before), wallpaper, Control Center and blurs are right, no program crashed, and `isa.rs`
  did FJCVTZS and `retab` in JavaScriptCore's code, so Safari's crash is gone. iOS is told 60 Hz at most there (`ios.rs::rate`).
- **Pixels (Tensor), read from the code only, no tester yet**: Tensor G1 and G2 lack LRCPC2, PAC and JSCVT, so they had the same
  crashes as the phones above. Their Mali-G78 lacks `shaderOutputLayer`: Auto goes on to PanVK's small floor. iDroid runs on
  the Pixel 9a's Mali-G715 and the Pixel 10 and 11 Pro's PowerVR with the phone's own driver, and Androi has its patches for them
  up to Dec 24. All libraries in the APK are aligned for 16 KB pages.
- Still open: Moto G54's missing wallpaper and icons (PowerVR BXM, drawn by the CPU).

## iOS 27.3 is slow on the Poco F7 (log 28 December, build b3fe53d)

- Not the GPU: 1.4 ms a buffer. 430 to 595 % CPU, half of it in Android's kernel, 40,000 context switches a second; 3 of 4 pictures late at 120 Hz.
- 444 program starts in 206 s: widgets, poster extensions (PosterBoard makes snapshots of its gallery) and app intents. `lsrebuild` registered Sileo's app 34 s after the start with a rebuild of the app database, which makes iOS do all of it anew. That happens once after each change to `/var/jb`, not at each start.
- Dearest calls: `kevent_id` (up to 160 us each), `mach_vm_copy` (2 to 10 ms each).
- Second log (29 December, build e67212a): 55 pictures a second instead of 39. Two causes found in it:
  - Each event went through three threads: `kevent.rs`'s bridge, the poller, the worker. The first two stood in line 500 times a second each in SpringBoard and in backboardd. The poller sleeps on the event word alone since then; its descriptors have a thread of their own (`Fds`).
  - Widgets and poster extensions kept to the two slowest cores missed iOS's watchdogs (10 to 15 s: `ChronodWidgetExtensionWatchdog`, `scene-create watchdog transgression`, `Error during snapshotting`), were ended and began again, 17 times in three minutes. Background work has half of the cores now (`slower_half`), and wallpapers are not kept to them.
- `dasd`, `duetexpertd`, `linkd`, `searchpartyd`, `triald` and `biomed` stay on the slowest cores since then. The iOS 27 test profiles the boot and the use (`perf-boot.txt`, `perf-use.txt`).

- Third log (30 December, build cc076a0, after Androi Store came): 25 to 98 pictures a second, 500 % CPU, the GPU 30 % busy. Two causes:
  - `lsrebuild` registered Androi Store by a rebuild of the app database (see above), so icons, widgets and posters were made anew. Once.
  - `warm_the_waiting` (jetsam.rs), made for Spotify on iOS 18, brought 4.9 GB back from swap in 190 s for any of 200 programs, which HyperOS
    swapped out again. It serves only what the screen waits for now, and rests longer each time. No phone has tried this yet.
- Fourth log (30 December, build 3356699, a start without the rebuild): 17 to 90 pictures a second, 400 to 555 % CPU, backboardd waits 1.1 s a
  second for a CPU. The swap reading is down to 1.0 GB. 180 programs began in 200 s, most of them widgets and wallpaper extensions, 131 ended for
  memory. The switch "Without widgets" (`no_widgets`) takes `chronod` out of launchd's list; how much that gives is not measured on a phone.
- Fifth log (30 December, build e9d0e39, 120 Hz, widgets still on, frame generation on): 17 to 102 pictures a second, 440 to 520 % CPU (200 to 220 % in
  Android's kernel), 9.6 GB swapped, 200 programs, 130 of them without work. Daemons without work ended only while memory is short, so none did.
  Now two a second end after a minute without work, where Android swaps and more than 80 run (`needless`, after iDroid). Not tried on a phone yet.
  iDroid starts iOS 27.2.1 of the iPhone 14 as its default, Androi 27.3 of the iPhone 18 Pro: the two are not the same load.
- zammm (8300, 12 GB, build d9d1376) reports a slow keyboard and drops in pictures a second. Both Dimensity logs: 1.7 to 3 GB free, yet 1.0 to
  1.9 GB of iOS in swap, 500 to 7300 pages a second read back, SpringBoard 0.3 to 1.2 s a second in line for a CPU. `warm_the_waiting` came only
  after the reading began, passed over a keyboard at rest and waited up to 160 s. SpringBoard, backboardd, kbd and InputUI now come back
  before they are asked for (`TOUCHED`, jetsam.rs). No phone has tried it.
- **Frame generation** (`rust/src/ahead.rs`, switch `ahead`, off at first): Adreno's driver guesses a picture half a step after the last
  (`GL_QCOM_frame_extrapolation`; the Poco F7's driver has it). It never holds iOS's own pictures back. It runs on the Poco F7 (40 to 126 guesses in 10 s beside 300 to 700 pictures of iOS); how it looks is not told yet. androi.log says
  "frame generation: N guessed and M of iOS" every 10 s, or why it is off. It does not help where iOS itself is late.
- **What made it smooth**: 60 Hz, said by the owner, while iOS 18 is smooth at 120. So iOS 27 has a rate of its own, 60 until chosen otherwise.
- **androk uses the CPU's own atomic instructions** (`androk/.cargo/config.toml`, LSE); before, 716 loops of `ldxr`/`stxr`. Its gain on a phone is not measured.
- **Settings' iOS switches** (`ios::LOOKS`: transparency, motion, bold text, dark) write iOS's preferences when they change, for each iOS.

## MediaTek's Mali-G615, iDroid's host of 30 December 2026

Two testers (Dimensity 8300 Ultra with 12 GB, iOS 18.7.2; Dimensity 8350 with 8 GB, iOS 27.3; both Arm's r44p1) say that iDroid runs
smoothly on the same phones. No phone has tried any of this yet.

- `gpu/host`, reims-vgpu, metal2vulkan and the drivers are iDroid's of 30 December. Host and `reims-graphics.bundle` belong together: the
  bundle is made by hand (`gpu-bundle.yml` on a Mac, then committed). An APK from `fc26c71` up to
  the commit that brings the bundle of 30 December must not be given out.
- Every import of iOS's memory was a copy on that driver (`copy: 111` in gpu-host.log). The Shared pool avoids them for shared buffers.
- iOS ended on the 8350 because the diagnostic stack dump read a thread that had just ended; it reads with `process_vm_readv` now, and the
  dumps every 12 s to 5 min, which stopped the programs, are off on phones.
- iOS 27's IOSurfaceClient method 58 was refused 26,600 times in one log; it is answered as in iDroid.
- The full size of a Live Photo was green: all zeroes in YUV, while its thumbnail was right. A write that began before the GPU knew the
  surface was never told to the host, which kept its first copy. Fixed by reading the code (`iosurface.rs`, `write_ends`); CI does not show the fault.
- `iconservicesagent` was kept to the slow half of the cores with the widgets: SpringBoard waited up to 83 s for an icon. It is free now.
- An ICMP error ended the read side of a UDP socket for good (QUIC); as in XNU it is reported once now (`kevent.rs`, `come_to`).
- With PanVK a frame went through an ImageReader and a CPU wait for its fence on the window's thread. The host of 30 December hands
  its own buffers over and waits on a thread of its own. The phones that were slow had the old one.
- The CPUs ran at about half their clocks while frames were late, although both hint sessions stood; this kernel refuses a utilization
  floor. The sessions are the same as iDroid's, an app's start included (`gpu.rs`, `frame_thread`).
- A swap was queued however far behind the screen was; at most two wait now (`display.rs`, `swap_end`, since `fc26c71`). iDroid measured
  it on a Mali-G615 MC2 at 120 Hz: opening a page fell from 75 ms behind to 19. Neither tester's build had it.
- A killed process left its uses of a surface behind, and the pool made new buffers for them (`iosurface.rs`, `end_uses`).
- TCP_CONNECTIONTIMEOUT was ignored: an unanswered connect took two minutes whatever the app had asked for (`net.rs`, `syn_retries`).
- `io_iterator_next ... no such port` in the logs is a search for HID devices that are not there; CI's good runs have it too.
- Where memory ran out before our jetsam acted, Android chose by size alone: SpringBoard or the GPU's host. Each program has a score of
  its own now (`jetsam.rs`, `oom_score`).
- A texture of a surface waits for who draws into it, so it stays off the GPU's call ring (`gpu.rs`, `is_quick`; iDroid cbbd031 stood still).
- Looked at and not the cause of YouTube's faults: stop signals filling the signal stack (iDroid 6e190c4; ours do not nest), malloc's
  reclaim ring (4c00901; androk has none), reads into protected memory (b3989e0; only memory mapped twice is held, and briefly).
- Open: YouTube's memory faults on the 8300, and what the 8 GB phone's swap and restarting widgets cost.

- **YouTube's HDR surfaces were refused.** zammm's log of build 869fd47 has 282 refused IOSurfaces of the format `&RhA`
  (Apple's losslessly compressed RGBA half float), all in three YouTube processes, and each of the three then crashed: one
  through a null pointer, two in malloc on a broken block. iDroid serves those formats as linear ones; `iosurface::linear`
  now does too. Whether that was the cause is not proven: a fourth YouTube crash (pid 3212) had no refusal before it, and
  the test video of CI is not HDR.
- **launchd died at boot (a1dab85, CI, one start of two)**: giving back the surface uses of a killed task wrote into the
  surface RAM, which only processes that use surfaces have mapped, and launchd sees to dead tasks. It is noted in the table
  now (`owed`) and taken off by the next process that makes a surface (`settle`). **APKs from 59a5236 to 792461b have this
  bug: do not give them out.**
- The `mali_gralloc: ... invalid write locks` lines of that phone come from Android's own codec. Our decoder reads stride,
  slice height and crop from the output format and was right in every size logged there.

- **Both testers tried d9d1376: still slow, zammm's phone slower than before.** What their logs say, and what follows it (no phone has
  tried the changes yet):
  - **Wrong for Six Seven's phone (8350)**: over the seconds with 30 pictures or more, its GPU took 10.5 ms a picture at the median and 15.8 at the
    90th percentile: 66 % are past the 8.3 ms of 120 Hz, 8 % past the 16.6 of 60. On zammm's (8300, iOS 18) it was 2.9 and 7.3 ms, 5 % past 8.3.
    So the 8350 cannot hold 120 Hz with iOS 27.3; try 60. Both logs are of d9d1376.
  - zammm's log also has 272 dispatches refused for 36864 bytes of threadgroup memory (PanVK has 32768) and 70 failed command buffers. The kernel is
    `cnnConvWinograd`, a neural network's (photo analysis), not the screen's. PanVK's limit is left alone: a wrong one may lose the device.
  - iDroid's 5293c12 (the host's release of a surface block never waits in the completion thread) was in 90e5cde to 5dae9a6 and is out again:
    with it both ui-plain runs showed a black Calendar widget, before it none did. Not proven to be the cause; six ui-plain runs without it follow.
  - What follows is the average over all seconds, the idle ones too:
  - The GPU is not the limit (14 to 441 ms of work a second). `method 0x107` of many seconds is the wait for completions, not a slow call.
  - launchd used a median of 31 % of a CPU (6 % in zammm's older log), from the fourth minute on, also while it started nothing. 9 to 19
    messages waited for it, and iOS's watchdog ended Instagram, whose threads waited there; TikTok, Photos and Camera went the same way.
    `kevent.rs` looked at all of launchd's knotes and descriptors up to 200 times a second; it is told now. **CI never showed the
    load** (0 to 1 % when idle, before and after), so that this was all of it is not proven: the health report names launchd's threads.
  - 300 idle daemons ended in half an hour with 3 GB free, some up to 17 times, the icon service each time it had no work: no icon was
    drawn. `needless` keeps iDroid's times now, and `CORE` never ends.
  - The QUIC fix (`come_to`) left a datagram socket's error in the poll set, which answered for ever (`source`).
  - A video's first picture was green. The GPU now hears of each write's end (`written`); `write_ends` is gone. Not reproduced in CI.
  - Imports of iOS's memory are refused on the owner's Adreno too, which is smooth: not the cause.
- PanVK lost the device on the 8350 after three minutes (`vkWaitSemaphores`, render pipeline of the wallpaper). Its host lived on and the
  screen stood still; `ios.rs`, `keep_gpu` ends such a host now, and iOS's screen starts anew, at most five times. Why it was lost is open.
- **iOS 27.3's screen could stand still for good, with no crash and a green job** (runs s27, s27e and 52767895251: 27 to 32 steps in a
  row without a new picture, from the moment an app is left). backboardd's render thread waits in `commitAndWaitUntilSubmitted`, a
  second at a time for ever. Each time runningboardd had just suspended `MercuryPosterExtension` (the wallpaper), whose picture had come
  back from the GPU less than a second before: its own threads tell the render server so, and `stand_still` stopped them first. The
  release signals of our own swaps were all given. A suspended program now runs 3 seconds more (`GRACE`, `ipc.rs`). This is concluded
  from the logs; `tools/ios27.sh` fails now at 8 steps in a row without a picture (a good run has 5 at most), and three runs go at once.
  Do not take that workflow's older green ticks for a proof. A fourth run (s27d) stood still elsewhere, in a ulock 0x1000002: open.
- The CI's phone never got "crowded" (`jetsam.rs`): matrix `"crowded":1` (`ANDROK_CROWDED`) makes it so. In run lag2 the watchdog ended
  Camera as its video viewer was left, and in 52775740042's `ui-mali2` too, 2 of 7 runs, with CPU to spare: a hang. The dumps
  were empty as runningboardd stops a program (SIGSTOP) before it ends it; `sys.rs` continues it for the dump now.
  **Found** in run 52778417514 (`ui-cam3`): SwiftUI's `MovableLock`. A thread that draws calls the main thread over
  (`_MovableLockSyncMain`) with `pthread_cond_signal_thread_np`, which leaves the condition variable's U as it is; a main thread that had
  read U and did not sleep yet never heard it, and both waited for good. `tell_waiter` (`run/sys.rs`) moves U first, as iDroid does. Any
  SwiftUI screen could hang so; whether it was behind the endings of Instagram, TikTok and Photos on zammm's phone is not proven.
- iOS 27.3, run 52775742206 (33cfd07, three seconds of grace), run 3: froze again, after Maps, so the suspended wallpaper was not (all of) it.
  Two things: a standstill of about 15 s with SpringBoard and backboardd both idle, cause open (the lost signal above may be it), and then
  one for good, right at the thread dump of 1702.06 s: the drawing thread (8421), which held the lock another waited for, never answered a
  dump again. The dump's handler allocated memory; in a thread that is allocating, that waits for itself. `Counted` (`run/mod.rs`) lets the
  handler see it. Phones dump too, when a swipe brings no picture (`panel.rs`), so this could turn a short standstill into a frozen screen.
  Run 1 of the same three froze on the lock screen: at SpringBoard's dump (1006.14 s). A worker of SpringBoard (10616) answered it, went on,
  took the shared lock and never let it go nor answered again, as somebody who waits for memory whose lock is held for good does; every
  program then waited for it. Run 27x stopped within seconds of the dumps of 1501.5 s too. Run 2 stood still for about 20 s after Maps and
  went on by itself. So the freeze for good is probably the dump's; the short standstill on the slow runner is still open.
- iOS 27.3 at 63e4237 (run 52782484922): runs 2 and 3 went through, run 1 froze after Maps and Health, with 7 steps in a row and a green tick (the
  limit was 8, now 6). Its artifacts `-11` to `-13` are of `androk-dev`, not of this branch: they say nothing about it, and are no longer made.
  Both dumps after it: backboardd's render thread stands in `commitAndWaitUntilSubmitted`, the host has taken all and answered all. On androk-dev
  the ring shows the buffer: it waits for the value 2 of a surface's event that stays at 1. Every one of the three runs also has about 30 swaps
  that wait a whole second for their event; the two Dimensity logs have
  none of those, but four dumps each of a screen that stood still for seconds after a swipe (four is the most a log takes) and then went on; two of
  each phone's four show backboardd in a 0x107 wait. Whether it is the same fault is not known.
  The next dump lists the last swaps with their events (`display::tell_last`).
- That freeze, at 6cd2141 (run 52797391666: 1 and 2 froze, 3 went through): the display's own thread stood in swap 2940 (4402 in the other). iOS had
  swapped the same surface twice in a row; the app's view reads the first one's pages, which waits for the next frame posted into the surface,
  which waits for the second swap's signal, which was queued behind the read. Those signals now go before or during it (`Queue::repeated`). Only
  where the app's view shows the picture (no Vulkan layer, CI): both Dimensity logs have "copied", so their short standstills are another fault.
- aa95cbe: iOS 27.3 went through three times (run 52804308513), iOS 18 in ui-plain, ui-mali and ui-crowded (52811503328). A dispatch of build.yml
  without `do` skips the ui jobs and is green all the same.
- **Wrong pictures in CI, most likely the test driver's**: with `"hide":"incoherent"` (memory as on Mali) a video's picture in Photos is now and then magenta with
  stripes, what looks like the memory's old content (52811503328: ui-crowded `vthumb1`, ui-mali `vlook2`; before it 52781899925: ui-cam3 `vthumb5`),
  and in ui-mali the Calendar widget turned black and stayed so. ui-plain has none.
  - Our test driver (`tools/gpu-linux/incoherent_icd.rs`) is at fault at least in part: its invalidate dropped what the CPU wrote meanwhile, in 157
    of 300 frames of a small race test, 0 now. metal2vulkan invalidates the ranges of all command buffers in flight at each event (`signal_seen`).
    PanVK cleans and invalidates (DC CIVAC), so a phone loses nothing there. Before that, it also lost a write of an unchanged value; with that
    alone fixed, 2 of 8 runs still showed it (52852608616: ui-m6 `vthumb1`, ui-m8 `vhome4`). Look at the pictures: a count of colours missed them.
    With both fixed none of 12 runs showed it (52855988221, all 204 strips looked at; about half of them reached the video, the others lost step with
    the slower driver at Camera's first questions). So the magenta video was most likely the test driver; zammm's green pictures stay unexplained.
  - **The black Calendar widget is not the test driver's: open.** It came in ui-plain too, without `hide` (52865412073, 90e5cde, `b1-home`): black for
    all of the step's 10 s after Camera, right again a minute later. WidgetRenderer_Default drew as Camera opened (RenderBox built
    `primitive_gradient` for 1.2 s) and was suspended three seconds later. Not proven: that it was stopped (`GRACE`) before the picture was done, or
    that the GPU read the surface before it was written; iDroid tells the GPU as a surface's port is made while a writer holds it
    (`surface_publish`, method 35), androk only at the end of the write.
- The same run: `assetsd` ended itself once at start (`SQLITE_ERROR_SNAPSHOT`, a read of the photo database's log): open.
- Issue 23 (iQOO Neo 10, 0.4): the app is gone 1 to 4 minutes into every preparation of iOS 27.3, with no crash in the log, and lives
  9 minutes when it does nothing; the phone's system ends it. 0.4 does not log Android's reason, the builds since 2d1104a do.
- Open: YouTube crashed twice on the 8300, in its own code (null + 8) and in a library outside the shared cache (null + 0x10).

- **iOS ends after hours: `Mach port table full` (Redmi Note 9 Pro, Snapdragon 720G, iOS 27.3, build 869fd47, 31 December): fixed in the code, not yet seen on a phone.** The app says
  `androk ended with 133` 4.8 hours after the start: the table's 131072 ports went from 16 000 to full with about 3100 programs begun (some 25 a program),
  then every program aborts on port 0. Both Dimensity logs climb too (52 000 with 1065 programs). The sweep tells who keeps them past 24 000 (`census`).
  The census of two 15 minute runs (about 570 programs): 7600 to 9000 receive rights on their way in messages nobody will read, and 4100 to 4600 IoMain
  ports, which the sweep never freed. The rights: a program ends, its port with a PORT_DESTROYED request goes to a port of its own that died first, and
  stayed on that dead port. `enqueue_from` now discards what reaches a dead port, and IoMain ports go like the others.
  Seen at a8e2d0c, same two runs: none on their way without a reader, and the lowest count after a sweep went from 39 000 and 36 000 to 18 000 and 12 000.
- iOS 27.3's white widgets (3 of 3 CI runs at a8e2d0c): iOS suspends `WidgetRenderer_Default`, and 10 s later androk's jetsam ended it with 8 GB
  free, as one suspended program too many. Not the cause: at 4455eb6 it
  went last, lived on, was suspended and woken again and again, and the widgets stayed white in 3 of 3. Taken back out. Open.
- zammm's green pictures: the refused `fragmentTransformYUV` (attachment format 546) is in every machine's log, so it is not the cause. Four HEVC
  sessions of the phone's decoder ended with 0 pictures there; the log now tells how many samples came and how many got no picture.

## The Snapdragon 720G's log of 31 December 2026 (build a08bbfd, iOS 27.3)

- a08bbfd itself ran for 13 minutes only (09:08 to 09:21), with 17,500 to 19,600 ports in use. That says nothing yet about hours.
- The run before it was of the old build 869fd47, from 07:45 to 09:05. It seems to have frozen at about 08:50: the last video decoder
  closed at 08:49:56 and the battery cooled from then on. The cause is unknown, because the next start deleted androk's and the GPU
  host's logs. They are kept now as `androk.prev.log` and `gpu-host.prev.log`, and Share logs sends them.
- In a08bbfd's run the last pictures came late: one second had 895 ms of GPU submissions in the host. New 64 MiB blocks took up to 589 ms to make.
- The tester says these work: brightness, flashlight, Chrome, screen recording, Camera, Live Photos, the keyboard, saving pictures,
  downloads and YouTube. These do not: location, CarPlay, Bluetooth. Settings' model number lacks its region, though
  `FILLS` in `androk/src/iokit.rs` has `region-info`.

## The tester zammm's list (iOS 18), as of 30 December 2026

None of it is confirmed on that phone: ask for a try of each with a new build, and Share logs at once.

| Told | State |
|---|---|
| YouTube loads for ever | fixed on the owner's phone |
| Live Photos | fixed in CI: LIVE, a film of 3 s |
| Screen recording | fixed in CI: 44 s saved to Photos |
| AssistiveTouch: rotation, Home button | rotation works in CI; Home has its HID device, not seen on a phone |
| Pictures broken when uploading | compute kernels tried again without Mali's optimizations; the cause is a guess |
| Spotify heavy | 70 pictures a second at the least on the owner's phone |
| Home Screen heavy | lighter in several ways, not measured there |
| No internet in Safari and Quiche | not explained; perhaps #20's drawing fault rather than the network |
| Apple's services | App Store and Apple Account are out of reach |
| Black trail at the cards' curved edges while scrolling, broken icons | open; needs a picture and a log |

YouTube 20 in CI: three more runs with libmalloc's guard did not crash, so what writes to the freed block is still unknown.

## Drivers brought up to iDroid's (29 December 2026)

- Turnip: `tu-fix-rasterization-order-attachment-access-on-a7xx.patch`. iDroid saw icons cut diagonally and tiles in a checkerboard on an
  Adreno 840 without it. It does not touch the Adreno 6xx.
- PanVK: the tile heap of older kernels (Mali-G610, r32p1), depth and stencil state for each rendering (takes the place of our own patch for
  the tile reads' formats), and less memory kept by command pools. No phone has tried them with Androi.

## Safari is white with the CPU renderer (for 0.4.1)

- With `ANDROI_GPU_ONLY` (`7d8a0a1`) the camera shows its picture, but a web page stays white (issue #18, the `ui-apps` test).
- `com.apple.WebKit.GPU` makes its surfaces in 10 bit formats: `w30r` and `b3a8` (log lines `a surface:`), only one of them in BGRA. Probably Core Animation's CPU renderer cannot draw these; not proven.
- iOS 18.7.2: WebCore's `screenContentsFormat` now always says 8 bits a colour (`cache.rs`, `CODE`), after iDroid. To check: the UI test `{"name":"ui-apps","cpu":"apps"}`, then a phone.
- iOS 27.3: not done, the function's address there is not known (`tools/re/sym.py` finds it by name in its cache).

## Wallpapers (0.4)

- iOS 27.3 keeps them in the same folder with the same database as iOS 18, and takes them the same way (iOS 27 test, 28 December: Lock Screen and Home Screen).
- Settings > Wallpapers (`gallery.rs`, `Ui::wallpapers`): list and previews from github.com/SerStars/nugget-wallpapers (the site cowabun.ga), kept in `data_dir/wallpapers`. Only the first frame of a preview GIF is downloaded.
- Apply (`tendies.rs`): the files go to PosterBoard's `configurations`, and `SELECTED` moves to them in its SQLite database through Android's own SQLite (`MainActivity.sqlite`). Only while iOS is stopped; otherwise at the next start (`gallery::settle`).
- Test without a phone: a `ui-wallpaper` job with two boots (`ui_test.py`, `wallpaper()`).
- **Glitches with Turnip (Poco F7, Adreno 825, iOS 18.7.2, build d42cf9a)**: the Dynamic Island and more flickered. Turnip ran with UBWC; iDroid runs it with `TU_DEBUG=noubwc` everywhere, and so does Androi now (`ios.rs::turnip_env`). That did not help: a video of build b55c7ae still
  has boxes behind the label "Tidak Diputar" in Control Center and blocks of about 16x4 pixels missing from the Dynamic Island. It is what
  metal2vulkan's rows `RasterOrderWrites` and `InputAttachmentReads` describe for Qualcomm's own driver (glyph boxes on an Adreno 750), and they
  left Turnip out: our patch `Runtime-Turnip-past-the-Adreno-6xx-…` gives it both. The owner reports the glitches gone on the Poco F7 (28 December).
