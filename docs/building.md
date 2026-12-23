# Building Androi

## With GitHub Actions

Every push builds the APK (`.github/workflows/build.yml`):

1. Rust tests for the app.
2. `cargo ndk -t arm64-v8a` builds `libandroi.so` (the app) and androk.
3. androk is copied to `app/src/main/jniLibs/arm64-v8a/libandrok.so`.
4. Gradle builds the APK. Artifact: `Androi-apk-<commit>`.

Android installs an update only over an app with the same signature. The repository secret
`ANDROID_KEYSTORE` holds the signing key: a PKCS12 or JKS keystore in base64, with the alias
`androiddebugkey` and the passwords `android`. Without it (in a fork, for example) the build still
works, but signs with a key made for that run.

A second job runs on an arm64 Linux runner (`ubuntu-24.04-arm`): androk's tests, `--selftest`,
then a real iOS program from the ramdisk. It fetches only the ramdisk member from Apple with HTTP
ranges (`tools/fetch-member.py`). It uploads only the logs, never Apple files.

## On a computer

Needs Rust stable. For Android: the NDK and `cargo-ndk`.

```sh
cd rust
cargo test --release
cargo run --release                         # the app in a window
cargo check --release --lib --target aarch64-linux-android

cd ../androk
cargo test --release
cargo build --release                       # runs only on arm64 Linux
```

### Prepare a firmware without a phone

```sh
cd rust
cargo run --release -- --prep iPhone11,8_18.7.2_22H124_Restore.ipsw out/
cargo run --release -- --apfs ramdisk.dmg out/ramdisk     # one APFS image
```

### Screenshots

The app renders screens without a window (a software Vulkan driver such as lavapipe works):

```sh
ANDROI_FAKE_DEVICE=sd680 cargo run --release -- --shot out.png --setup 1
cargo run --release -- --shot out.png --tab 0 --fw stopped
cargo run --release -- --shot out.png --tab 0 --fw done --ios prep
cargo run --release -- --shot out.png --ios boot --boot-t 2
```

| Flag | Values |
| --- | --- |
| `--setup` | `0`..`3`: setup page |
| `--tab` | `0` Home, `1` Device, `2` Settings |
| `--fw` | `none`, `dl`, `stopped`, `done`, `import`, `bad` |
| `--ios` | `prepared`, `prep`, `boot` |
| `--boot-t` | seconds into the boot animation |
| `--scroll`, `--press`, `--tap`, `--size WxH`, `--scale N` | scroll offset, pressed state, a tap, size, scale |

`ANDROI_FAKE_DEVICE` is `sd680`, `sd8g2` or `old`.

## Layout

| Folder | What |
| --- | --- |
| `rust/` | The app (Rust, wgpu) |
| `app/` | The Android shell (Java, Gradle) |
| `androk/` | The kernel (Rust, arm64 Linux) |
| `tools/` | CI helpers |
| `licenses/` | Licenses of reused code |
