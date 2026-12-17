# Handoff: where the boot stands

For any AI or person picking up Androi. Read `CLAUDE.md` first, then this.

## Goal now

Boot iOS 18.7.2 (iPhone XR) in CPU-render mode past the Apple logo to the lock screen.
Work happens on branch `androk-dev`; every push builds an APK in GitHub Actions.
The `gpu-bundle` job is off. Do not push to `main` or bump the version without the owner's OK.

## State (commit 0a311a0)

- SpringBoard starts, registers 40 system apps, builds the lock screen, then goes idle.
- backboardd draws the Apple logo and removes it only when SpringBoard reports
  "finished launching" (`-[FBSystemShell _informSystemShellServiceDidFinishLaunching]` then
  `BKSSystemShellService _tellServerWeFinishedLaunching`). That report never arrives yet.
- Main suspect: chronod trapped (signal 5 in BoardServices). Its log said
  "you must pass in a send-once (or dead) right" while answering SpringBoard's
  `subscribeToExtensionsWithProviderOptions:completion:`. Fixed in 0a311a0:
  `ipc::port_type` (androk/src/ipc.rs) now reports send-once rights. **Untested on the phone.**
- Touch: fixed in 066e2c4 (one IOHIDSystemQueueElement header per event, androk/src/hid.rs). Untested.
- "CoreAnimation: Software renderer! Simulating crash!" is only a log line; CA still draws on the CPU.

## Open problems

1. If the logo still stays: read chronod's and SpringBoard's os_log in the new log (see below).
2. SpringBoard once crashed with "BUG IN LIBDISPATCH: Invalid wlh state" (libdispatch at
   0x18ab5e9e0): workloop/kevent state (`kevent_id`, syscall 375) in androk. Seen once.
3. Other crashes: audiomxd (libdispatch trap), mDNSResponder (pc 0). Not blocking.

## Reading a phone log

The app's "Share logs" gives a `.7z`. Inside, `androk.log` has every guest process:
- `[pid] androk 1.0.0: <path>` names the process.
- `[pid]   stderr: ...` lines are the os_log of the processes listed in `ANDROK_OSLOG_FOR`
  (set in `rust/src/ios.rs`, now `SpringBoard,backboardd,/lsd,installd,chronod`).
- `androk: guest crashed: signal N at pc ...` plus registers and `frames:`.
- `ANDROK_DUMP_FOR=SpringBoard:90` dumps every thread after 90 s (`guest call N` = last syscall).
- Logo progress: grep `\[BootUI\]`.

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
- `cd rust && cargo check --release --lib --target aarch64-linux-android`
