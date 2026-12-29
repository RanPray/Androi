# Androi: notes for Claude

Android app that aims to run iOS natively on arm64 Android (first firmware: iOS 18.7.2, 22H124, iPhone XR `iPhone11,8`; other iOS versions and iPadOS later), with a kernel in Rust (**androk**) in the place of XNU. Package `com.androi`. GPL-3.0. Owner: RanPray. The owner writes casual Indonesian; answer in Indonesian. The app UI is English only.

## Rules from the owner

- Do not commit or push until the owner approves the change in chat. Finish and test first, then ask.
- Version is **0.4.1 Tester** on `andarium` (versionCode 5; both Cargo files say 0.4.1), set by the owner. 0.4 is the latest release (2026-12-29). Only the owner decides a new version. `VERSION` in `lib.rs` is Cargo's three numbers: a later 0.5 would show as 0.5.0.
- Do not create GitHub Releases or push `v*` tags.
- Motion follows Glasmio (Apache-2.0, iOS 27 recreation): springs from damping ratio + response, alert curve, push/pop, tab lens. Keep its constants; credit in README.
- iDroid (GPL-3.0): the owner allows adapting its code. Credit each adapted part in a code comment and in the README Licenses table. Never use iDroid's name or picture. Bergamota (MIT): the owner allows copying too, with the same credit. Keep reading Bergamota's docs (`NOTES.md`, `docs/IOS18_PORT.md`) for this firmware.
- Liquid Glass (port of QWEA0/Liquid-Glass-Android, MIT) is the UI style. No AI-slop design.
- Device limits: arm64; RAM 4 GB minimum (saver mode), 6-8 GB recommended, below 4 GB unsupported; 50 GB free storage; older ARMv8.0 CPUs (Snapdragon 680 is only one example) were to be supported in a compatibility mode, which does not exist yet: programs die at their first LSE instruction (tried with QEMU's cortex-a53). Do not write "iOS 18" as if it were the only target.
- Every license goes in README.md.

## Layout

- `rust/`: the whole app, a `cdylib` (`libandroi.so`) loaded by `com.androi.MainActivity` (small `NativeActivity` subclass: file picker, download service calls, share sheet, settings screens, `openFd`, `fetchText`, `nativeDir`). `DownloadService.java`: resumable download (Range, foreground service). `LogShare.java`/`LogProvider.java`: Share logs ZIP (from iDroid).. winit 0.30 + wgpu 31, ab_glyph text, resvg icons (Lucide).
- `gfx.rs` + `shaders/`: scene pass, quarter blur, glass pass (`glass.wgsl`), second glass layer (`glass2`/`top`) for tab bar and toasts, present.
- `i18n.rs`: the languages. Every new text of the UI goes into all 15 files of `assets/i18n/` (same line in each).
- `ui.rs`: `Draw` builder (Scene/Under/Over/TopUnder/Top), springs, scroll, setup (4 steps), Home/Device/Settings tabs.
- `device.rs`: device check, Android's limit of 32 processes (`process_limit`). `firmware.rs`: firmware constants and state. `logs.rs`: logcat + `androi.log` (Share logs). `android.rs`: JNI.
- `prep/`: IPSW zip, AEA, APFS reader (+ `lzbitmap.rs` from Bergamota), `prepare()` into `data_dir/ios/{ramdisk,root}`. `ios.rs`: preparation and start threads, `Phase`, log lines for the boot screen.
- Desktop: `cargo run --release`; `--prep ipsw dir`, `--apfs image dir`; headless `--shot out.png [--setup 0..3|--tab 0..2] [--fw none|dl|stopped|done|import|bad] [--ios prepared|prep|boot] [--boot-t s] [--scroll dp] [--press x,y] [--scale N]`, `ANDROI_FAKE_DEVICE=sd680|sd8g2|old`. Needs a Vulkan driver (lavapipe: `apt-get install mesa-vulkan-drivers`).
- Android check: `cargo check --release --lib --target aarch64-linux-android`. APK only from GitHub Actions (artifact `Androi-apk-<commit>`, the commit also at the end of Settings, arm64-v8a only).
- `androk/`: separate Rust binary (GPL-3.0, iDroid ikernel design), shipped as `jniLibs/arm64-v8a/libandrok.so`. Runs only on arm64 Linux; CI job `androk` on `ubuntu-24.04-arm` tests it with the real ramdisk (logs only, never upload Apple files). Check: `cd androk && cargo test --release && cargo check --release --target aarch64-linux-android`.
- User docs: `README.md` + `docs/*.md` (install, phones, firmware, androk, faq, troubleshooting, building, roadmap). Keep them honest about what works.
- UI test: CI boots iOS to the Home Screen on lavapipe, touches it and keeps pictures and delays (`tools/ui_test.py`, jobs `ui` and `ui-120`; read `steps.txt`). What it found and how to read it: `docs/handoff.md`, "Dec 22".
- Release notes: `RELEASE.md` (the text of the GitHub release; the owner publishes it, tag `v0.2`).
  Short, as iDroid's: New, Fixed, Known issues, Install. What Androi is belongs in the README. One line per bullet:
  GitHub breaks wrapped lines in a release.
- Not yet: Bluetooth, telephony, photo flash. Out of reach: the App Store and Apple Account (FairPlay).
