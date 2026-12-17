# Handoff: where the boot stands

For any AI or person picking up Androi. Read `CLAUDE.md` first, then this.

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

## Goal now

Boot iOS 18.7.2 (iPhone XR) in CPU-render mode past the Apple logo to the lock screen.
Work happens on branch `androk-dev`; every push builds an APK in GitHub Actions.
The `gpu-bundle` job is off. Do not push to `main` or bump the version without the owner's OK.

## State (commit `androk: send-once rights get their own port name`, after 0a311a0)

- SpringBoard starts, registers system apps, then goes idle; no finished-launching report yet.
- backboardd draws the Apple logo and removes it only when SpringBoard reports
  "finished launching" (`-[FBSystemShell _informSystemShellServiceDidFinishLaunching]` then
  `BKSSystemShellService _tellServerWeFinishedLaunching`). That report never arrives yet.
- The 2026-12-17 phone log proved 0a311a0 alone was not enough. chronod still crashes with the
  same BoardServices assertion:
  - `chronod[15849:16043] [general] *** Assertion failure in -[BSMachPortSendOnceRight initWithPort:], BSMachPortRight.m:444`
  - `Exception thrown while encoding object of class BSAction (key: "2"): you must pass in a send-once (or dead) right or NULL`
  - `Error encoding reply block for subscribeToExtensionsWithProviderOptions:completion:: you must pass in a send-once (or dead) right or NULL`
  - `[15849] androk: guest crashed: signal 5 at pc 0x19d224c1c`
- Cause: `name_in` gave a send-once right the same task-local name as the receive/send right for
  the same port, so `mach_port_type` returned `0x3_0000` (receive/send), not `0x4_0000`.
  Fix in androk/src/ipc.rs: send-once rights get a separate name (`name_in_right`), `port_type`
  checks send-once before receive, `note_right`/`forget_right` track and clear it, and `localize`
  covers the header, port descriptors and port arrays. Unit test in `ipc::tests::host_info_round_trip`
  asserts `0x3_0000` for the receive/send name and `0x4_0000` for the send-once name.
  Checks pass locally (`cargo test --release` 20/20, both Android target checks). **Untested on the phone.**
- Still broken in the same log: backboardd `[BootUI] Current bootUI is an Apple Logo` with no
  finished-launching; mDNSResponder (16353) signal 11 at pc 0; audiomxd (16016) and
  PerfPowerServices (15544) signal 5 in libdispatch.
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
