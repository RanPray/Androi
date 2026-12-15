# Androi: notes for Claude

Android app that aims to run iOS natively on arm64 Android (first firmware: iOS 18.7.2, 22H124, iPhone XR `iPhone11,8`; other iOS versions and iPadOS later), with a kernel in Rust (**androk**) in the place of XNU. Package `com.androi`. GPL-3.0. Owner: RanPray. The owner writes casual Indonesian; answer in Indonesian. The app UI is English only.

## Rules from the owner

- Do not commit or push until the owner approves the change in chat. Finish and test first, then ask.
- Version stays **0.1.0** (versionCode 1) through every stage, until the first release. Only the owner decides a new version.
- Do not create GitHub Releases or push `v*` tags.
- Motion follows Glasmio (Apache-2.0, iOS 27 recreation): springs from damping ratio + response, alert curve, push/pop, tab lens. Keep its constants; credit in README.
- iDroid (GPL-3.0): the owner allows adapting its code. Credit each adapted part in a code comment and in the README Licenses table. Never use iDroid's name or picture. Bergamota: reference only, do not copy.
- Liquid Glass (port of QWEA0/Liquid-Glass-Android, MIT) is the UI style. No AI-slop design.
- Device limits: arm64; RAM 4 GB minimum (saver mode), 6-8 GB recommended, below 4 GB unsupported; 50 GB free storage; older ARMv8.0 CPUs (Snapdragon 680 is only one example) supported in compatibility mode. Do not write "iOS 18" as if it were the only target.
- Every license goes in README.md.

## Layout

- `rust/`: the whole app, a `cdylib` (`libandroi.so`) loaded by `com.androi.MainActivity` (small `NativeActivity` subclass: file picker, DownloadManager, share sheet, settings screens). winit 0.30 + wgpu 31, ab_glyph text, resvg icons (Lucide).
- `gfx.rs` + `shaders/`: scene pass, quarter blur, glass pass (`glass.wgsl`), second glass layer (`glass2`/`top`) for tab bar and toasts, present.
- `ui.rs`: `Draw` builder (Scene/Under/Over/TopUnder/Top), springs, scroll, setup (4 steps), Home/Device/Settings tabs.
- `device.rs`: device check. `firmware.rs`: firmware constants and state. `logs.rs`: logcat + `androi.log` (Share logs). `android.rs`: JNI.
- Desktop: `cargo run --release`; headless `--shot out.png [--setup 0..3|--tab 0..2] [--fw none|dl|done|import|bad] [--scroll dp] [--press x,y] [--scale N]`, `ANDROI_FAKE_DEVICE=sd680|sd8g2|old`. Needs a Vulkan driver (lavapipe: `apt-get install mesa-vulkan-drivers`).
- Android check: `cargo check --release --lib --target aarch64-linux-android`. APK only from GitHub Actions (artifact `Androi-apk`, arm64-v8a only).
- Not yet: androk (stage 2), IPSW unpacking and SHA-256 check, boot.
