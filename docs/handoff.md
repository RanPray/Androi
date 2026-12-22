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

## State (commit 0b43362d: posix_spawn adopts persona uid/gid, after 2bbe24c2; then the
## 11:56 log's allocation exhaustion fix)

### 11:56 phone log (6 minutes after Start) — still the Apple logo, but the cause is now named

- Persona fix and the lsd catalog scan both finished: lsd scanned 187 apps and 185
  ExtensionKit items by 04:51:40, installd, SpringBoard's UI scenes and backboardd's
  `START WATCHDOG for com.apple.SpringBoard` all ran (04:52:12). No
  `unsupported user (0)` line any more.
- Then the kernel ran out of two things at once:
  - `backboardd[16410] unable to make mach memory entry. (00000006)` 34× from 04:53:38
    to 04:56:23, every ~5 s. 6 = KERN_RESOURCE_SHORTAGE from `ipc.rs::make_entry`: the
    `entries[4096]` table was full — an entry was never freed (only created).
  - `lsd[16653] Failed to allocate 9764864 bytes with kernel error 3.` 40× at 04:55:22,
    then `kCSStoreAllocFailedErr` and `NSInvalidArgumentException: Unable to allocate
    enough memory to encode data` → lsd died. 3 = KERN_NO_SPACE from `vm::alloc`: the
    per-process address cursor `vm::NEXT` never reused a range, and `vm::release`
    split the PROT_NONE reservation into one VMA per hole. On the phone
    `/proc/sys/vm/max_map_count` is 65,530 VMAs: after ~65k alloc/release pairs mmap
    fails with ENOMEM, even though 54 GiB of the guest range is still addressable.
- Fix (this commit): `androk/src/run/vm.rs` keeps a sorted, coalescing free list: `release`
  adds the range, `alloc` takes the lowest fitting block before moving NEXT; `ipc.rs`
  `mach_vm_deallocate` (MIG 4801, `VM_FREE` callback set in `run/mod.rs`) and
  `mach_port_deallocate` (trap 18 → `ipc::release_entry`) give the address space and the
  entry slot back again. `shm::alloc_pages` still never reuses pages — next if the arena
  itself runs out.
- Untested on the phone: only the local checks ran (20/20 tests, both Android targets).

### 14:22 phone log (after the allocation fix, commit 49b2f3b) — the allocation errors are gone

- Both errors from 11:56 are gone: `unable to make mach memory entry` **0×** (was 34) and
  `kernel error 3` **0×** (was 40). So the vm free list + entry release works.
- Boot still not done: SpringBoard ran its UI for 2 m 52 s (07:16:07 check-in → 07:18:59)
  doing Workspace/FileManifest ingest of apps, then died with
  `guest crashed: signal 5 at pc 0x18ab5e9e0` (lr 0x18ab3b2a0, main thread, frames
  `0x18ab3aa60 0x20d06ca0c 0x20d06caac`). That is libdispatch's
  `BUG IN LIBDISPATCH: Invalid wlh state` trap (the same one seen once before, handoff
  open problem 3). Regression, not in the 11:56 log because it did not get that far.
- Also seen: peakpowermanagerd printed `BUG in libdispatch: 22H124 - 612 - 0x4`.
- SpringBoard was not respawned after the crash and nothing in the log says why; backboardd
  stayed alive, keeping the Apple logo overlay.
- Cause found (Claude, after the 14:22 log): the trap's dq_state is `0x6000a00002f900`, whose
  low 32 bits are a drain-lock owner (tid 0x2f900). androk started a workloop servicer thread
  while another thread still owned the workloop; XNU never does that, and libdispatch's drain
  (0x18ab3b1a4, `(state & 0x6000000001) == 0x2000000001` else trap) checks it. Fix:
  `ready()` in `androk/src/run/kevent.rs` keeps a workloop thread request waiting while
  `*ext[1] & 0xffff_fffc != 0` (owned). Untested on the phone.
- Was next: fix the workloop (wlh) state in `androk/src/run/kevent.rs` — the crash is a libdispatch
  assert that its workloop wake state does not match what the kernel delivered through
  `kevent_id` (syscall 375) / workloop knotes.

- The 2026-12-17 10:59 phone log proved 2bbe24c2 works: chronod (pid 29193) stays alive
  through 03:58:30, no send-once/BoardServices assertion or crash.
- The Apple logo is still stuck. SpringBoard starts (pid 28910), registers widgets, then goes
  idle at 03:58:34 and never reports finished launching, so backboardd keeps the boot logo.
- The same log proved SpringBoard runs as root instead of the mobile user (501):
  - `[28910] androk: mkdirat = EEXIST /var/root/Library/Caches/MappedImageCache/Session`
  - `03:58:27.622581 SpringBoard[28910:28910] [_] Called from unsupported user (0). This can only be called from user mobile(501)`
- Cause: launchd passes `_posix_spawn_persona_info` in the posix_spawn args descriptor
  (`desc[10]` size, `desc[11]` pointer: id, flags, uid, gid), and androk ignored it, so every task
  stayed uid/gid 0. iDroid `proc.cpp` `adopt_persona` enters the persona and applies the ids when
  `POSIX_SPAWN_PERSONA_UID` (0x10000) / `GID` (0x20000) are set.
- Fix in androk/src/run/proc.rs parses `desc[10]`/`desc[11]` and logs
  `posix_spawn <path>: persona id ... flags ... uid ... gid ...`; androk/src/ipc.rs adds a
  `persona` field to tasks, `adopt_persona` sets id/uid/gid, `spawn_task` inherits the parent's
  persona, and `persona()` GET/PIDINFO/PIDINFO-by-audit-token answer from the task table.
  Checks pass locally (`cargo test --release` 20/20, both Android target checks).
- The 2026-12-17 11:31 phone log proved the persona fix works:
  - `posix_spawn /System/Library/CoreServices/SpringBoard.app/SpringBoard: persona id 200 flags 0x70000 uid 501 gid 501`
  - no `unsupported user (0)` line; SpringBoard now runs as mobile (501).
  - chronod and backboardd stay alive; backboardd reaches `startup complete` at 04:29:09.
- 11:31 log still shows the Apple logo. SpringBoard's main thread sits in `ulock_wait2`
  (guest call 544) with libdispatch frames; lsd is scanning the whole app/extension catalog
  (`Scanned 187 apps in /Applications`, `Scanned 185 items in ExtensionKit extensions dir`)
  and spams `container_set_data_protection_for_current_user: error = 0→(72) UNSUPPORTED` 825×.
  The log ends at 04:31:00.583, the exact second lsd finishes the ExtensionKit scan; in the
  10:59 log SpringBoard resumed ~11 s after that scan finished. The app's ShareLogs fired at
  04:31:00.911, so the capture is ~10 s too early to see whether SpringBoard resumes.
- Still broken in the old 10:59 log: no finished-launching report; backboardd
  `Failed to create event at index=1 , eventDataMaxSize: 188 < eventDataSize: <low32 timestamp>`
  on touches around 03:59:28-03:59:31; SpringBoard `No Metal renderer available` (CPU mode);
  duetexpertd/mDNSResponder/audiomxd/PerfPowerServices signals.
- Touch: fixed in 066e2c4 (one IOHIDSystemQueueElement header per event, androk/src/hid.rs). Untested.
- "CoreAnimation: Software renderer! Simulating crash!" is only a log line; CA still draws on the CPU.

## 14:41 log (after 7874af1)

- No SpringBoard crash any more; still the Apple logo. SpringBoard logs until 07:37:46, then the
  whole system is silent for 4 minutes.
- The 90 s thread dump (07:36:41) came *before* SpringBoard went quiet, so its `ulock_wait2`
  (ControlCenterServices waiting on a CoreServices/LaunchServices lock) was mid-boot, not the
  final hang. The dump now runs at 200 s for SpringBoard and backboardd (`rust/src/ios.rs`).
  Next log: read SpringBoard's main thread there and symbolize its `frames:`.
- SpringBoard failed to reach: coretelephony (12x), linkd.registry (6x), WiFiManager,
  callservicesdaemon. Not yet known whether any of them blocks "finished launching".

## 14:57 log (after e1ac3c1)

- 200 s dump: SpringBoard's main thread waits in `kevent_id` (375), a dispatch_sync from
  SpringBoard via FrontBoardServices/FrontBoard into a workloop; no thread serves it.
- Cause (likely): 7874af1 deferred every thread request while the workloop has a drain-lock
  owner, but here the owner is the dispatch_sync waiter itself, so nothing ever served it.
- Fix: `kevent.rs` keeps `SYNC_WAITERS` (thread port names in sync wait); an owner on that
  list does not defer the request. Untested on the phone. If "Invalid wlh state" comes back,
  this rule is wrong: then read XNU's `kqworkloop_update_threads_qos` / `filt_wlupdate`.

## 15:07 log (after 8ca2f23)

- Same sync wait, no crash. REQUEST registration also parked a request (triggered=false) when
  dq_state had an owner, even the waiter itself. Now registration only checks QoS; `ready()`
  checks the owner live each poll. Untested on the phone.

## 15:16 log (after 1b1085e): both waiter exemptions were wrong, reverted

- "Invalid wlh state" came back in 3 processes (SpringBoard among them) once a dispatch_sync
  waiter that owned the workloop got a servicer. So 8ca2f23 and 1b1085e are reverted; the code is
  back to 7874af1: no crash, but SpringBoard's main thread hangs in a workloop sync wait
  (kevent_id 375 from FrontBoardServices -> FrontBoard).
- Real cause still open, most likely in androk's `workloop()` (kevent.rs) sync handling, not in
  the owner rule. Suspects, to check against XNU `filt_wlattach`/`filt_wlupdate`/`filt_wlprocess`
  and libdispatch `_dispatch_sync_waiter_redirect_or_wake`/`_dispatch_event_loop_wait_for_ownership`:
  1. A NOTE_WL_SYNC_WAKE (maybe with EV_DELETE) that arrives before the waiter's NOTE_WL_SYNC_WAIT
     knote exists returns ENOENT and the wake is lost; XNU never loses it.
  2. An ownership handoff to the waiter (the owner bits become the waiter's port name) must wake
     the waiter even without a SYNC_WAKE (NOTE_WL_DISCOVER_OWNER / END_OWNERSHIP paths).
  3. A waiter knote's ext[1]/ext[3] staleness (ESTALE) handling.
- Trace one process: `ANDROK_TRACE_FOR=SpringBoard` and log every WORKLOOP change in
  `workloop()` (fflags, flags, ext[1..3], the dq_state read) to see the order of WAIT/WAKE.

## 15:16 suspects checked against XNU and libdispatch (analysis only, no code change)

Sources read (apple-oss-distributions): XNU `bsd/kern/kern_event.c` (`filt_wlupdate`,
`filt_wlattach`, `filt_wlupdate_sync_ipc`, `filt_wlprocess`) + `bsd/sys/event_private.h`
(the kevent contract); libdispatch `src/event/event_kevent.c`
(`_dispatch_kq_fill_workloop_sync_event`, `_dispatch_kevent_workloop_drain_error`,
`_dispatch_sync_ipc_handoff_begin/end`).

What libdispatch actually sends (`ident` = waiter tid for sync knotes, `wlh` for the request):
- SYNC_WAIT:  `EV_ADD|EV_DISABLE`, fflags `NOTE_WL_SYNC_WAIT`, ext[1]=0
- SYNC_WAKE:  `EV_ADD|EV_DISABLE`, fflags `SYNC_WAKE|DISCOVER_OWNER`, mask 0, ext[1]=`&dq_state`
- SYNC_END:   `EV_DELETE|EV_ENABLE`, fflags `SYNC_WAKE|END_OWNERSHIP`, ext[1]=0
- DISCOVER:   `EV_ADD|EV_DISABLE`, `SYNC_WAKE|DISCOVER_OWNER|IGNORE_ESTALE`, mask = role|recv_sync_wait|uncontended
- FAKE:       `EV_ADD|EV_DISABLE`, `SYNC_WAKE` only
- REQUEST:    `EV_ADD`, `THREAD_REQUEST|...`, ext[1]=`&dq_state`, mask, value
- RETARGET:   `EV_ADD|EV_DELETE|EV_ENABLE`, `THREAD_REQUEST|END_OWNERSHIP`
- SYNC_IPC:   begin `EV_ADD|EV_DISABLE`, `NOTE_WL_SYNC_IPC|IGNORE_ESTALE`, ext[1]=`&port`/`&addr`, mask `~0`;
  end `EV_ADD|EV_DELETE|EV_ENABLE`, `NOTE_WL_SYNC_IPC`

Contract (`event_private.h`):
- SYNC_WAIT: "If the NOTE_WL_SYNC_WAKE bit is already set then the caller is not blocked, else it
  blocks until it is set."
- SYNC_WAKE: "can only be set once, trying it again will fail with EALREADY."
- END_OWNERSHIP: "If the update is successful (including deletions) or returns ESTALE, and the
  caller thread ... is currently owning the workloop, then ownership is forgotten."
- IGNORE_ESTALE: masks the error, "the operation itself didn't happen ... This modifier doesn't
  affect NOTE_WL_END_OWNERSHIP."

Verdicts on the three suspects in the 15:16 section:
1. SYNC_WAKE arriving before the SYNC_WAIT knote returns ENOENT and loses the wake: REFUTED as the
   failure mode. SYNC_WAKE is `EV_ADD|EV_DISABLE`, not `EV_DELETE`; androk attaches a knote with
   `triggered=true` and a later SYNC_WAIT consumes it (`if k.triggered { k.triggered=false; return 0 }`),
   same as XNU's sticky bit. SYNC_END's `EV_DELETE` with no knote does answer ENOENT, and
   libdispatch's error table explicitly allows that (it redrives). One small deviation: XNU would
   answer EALREADY on a second SYNC_WAKE, androk answers 0; libdispatch's default branch crashes on
   unexpected errors, so keep answering 0.
2. An ownership handoff must wake the waiter without SYNC_WAKE: REFUTED. In XNU `filt_wlupdate`,
   `needs_wake` is only set for `NOTE_WL_SYNC_WAKE` (touch) or when dropping a SYNC_WAIT knote that
   never saw its WAKE (drop). A pure owner change only updates the turnstile inheritor and
   `KQWL_UTQ_REDRIVE_EVENTS` (a servicer push), never `waitq_wakeup64_thread` on the waiter.
3. ESTALE handling: CONFIRMED divergent, three parts in androk's `workloop()` (kevent.rs):
   a. ESTALE returns 70 from the top of `workloop()` before END_OWNERSHIP is applied. XNU still
      clears ownership on ESTALE, even under IGNORE_ESTALE. So an ESTALE `THREAD_REQUEST|END_OWNERSHIP`
      (DISPATCH_WORKLOOP_RETARGET) leaves the owner never forgotten; the REQUEST was parked at
      registration (`triggered=false`) and nothing re-triggers it -> no servicer.
   b. END_OWNERSHIP is not gated on the caller owning the workloop. XNU:
      `new_owner = (fflags & END_OWNERSHIP) && new_owner == current_thread() ? THREAD_NULL : new_owner`,
      where the owner is `udata & ~3` from the copyin'd dq_state translated with
      `port_name_to_thread(name, PORT_INTRANS_THREAD_IN_CURRENT_TASK)` (EOWNERDEAD if not a thread
      port of this task). androk clears the request knote's ext[3] owner bits for whoever asks.
      That is the rule 8ca2f23/1b1085e broke: a servicer/owner decision made without the real owner.
   c. androk keeps no per-workloop owner (`State` = kqs, next, poller, loops, serving). XNU's
      `kqwl_owner` is set by DISCOVER_OWNER from the copyin'd dq_state (`if already tracked as
      servicer, don't also track as owner`) and cleared by END_OWNERSHIP. androk drops pure
      ownership updates: `if e.fflags & (REQUEST|SYNC_WAKE|SYNC_WAIT) == 0 { return 0 }` returns
      before DISCOVER_OWNER (0x80) is looked at; the only owner info it uses is the registration
      snapshot ext[3] and the live `dq_state` read in `ready()`.

New suspect found while checking:
4. `NOTE_WL_SYNC_IPC` (0x80000000) is dropped completely. XNU's `filt_wlattach` case
   `NOTE_WL_SYNC_IPC` calls `filt_wlupdate_sync_ipc` (allocates the kqueue turnstile, attaches a
   knote on the mach port, runs the copyin/ESTALE debounce). androk's early
   `(REQUEST|SYNC_WAKE|SYNC_WAIT) == 0` matches nothing for it, so no knote exists, no ESTALE is
   reported and the port handoff never fires. libdispatch `_dispatch_sync_ipc_handoff_begin` only
   tolerates rc 0 or ENOENT, and `_dispatch_kevent_workloop_poke_drain` expects SYNC_IPC events to
   come back as ENOENT. A dispatch_sync over an IPC handoff (FrontBoardServices -> FrontBoard)
   is exactly the kind of wait in this hang.

Where the waiter actually sits:
- 14:41 dump: SpringBoard main thread last syscall `544` = `ulock_wait2` (androk/src/run/sys.rs),
  a userspace futex (`dsc_event` / unfair lock), not `375` (`kevent_id`). A waiter told it owns the
  drain but whose `_dispatch_waiter_wake` never ran (or a stale owner) shows 544. Check whether the
  15:16 dump says 375 or 544 for the hung thread before touching `workloop()` again.

Next for whoever picks this up:
1. Fresh log with `ANDROK_TRACE_FOR=SpringBoard` and `ANDROK_DUMP_FOR=SpringBoard:90`. Both are
   hardcoded in `rust/src/ios.rs` (`.env("ANDROK_TRACE_FOR", "peakpower")`,
   `.env("ANDROK_DUMP_FOR", "SpringBoard:200,backboardd:200")`), so the trace target has to be
   edited there, and a 200 s dump only appears if the log runs that long.
2. From the dump, the main thread's `guest call N` (375 vs 544) and, for 375, the `ident` it is
   blocked on.
3. In the trace (`change kq ... filter -17 flags ... fflags ... qos ... ext [...]`, printed before
   `workloop()` in kevent.rs, no result code yet), follow that workloop kq: any REQUEST
   (fflags&1) with END_OWNERSHIP (0x20), any SYNC_IPC (0x80000000), any SYNC_WAIT (0x4) with no
   later SYNC_WAKE (0x8). Adding the returned error to that trace line is a zero-behaviour change.
4. Fix order, one cause per push: (i) apply END_OWNERSHIP even when the update is ESTALE;
   (ii) per-workloop owner from DISCOVER_OWNER, END_OWNERSHIP only from the owning thread;
   (iii) SYNC_IPC attach/delete and ESTALE; (iv) re-test 7874af1's `ready()`/REQUEST owner
   gating against the real owner state.

## Workloop fixes staged from androk-dev 17b02151

The phone attachment `androi-logs-20261217-151653-647124087864604898.zip`
contains a run matching the 15:16 crash symptoms. In `androk.log`, line 317 identifies
SpringBoard as PID 7588. Backboardd reports the Apple Logo and selects SpringBoard
at lines 4497 and 4676. SpringBoard then traps at line 7349 (signal 5,
PC `0x18ab5e9e0`, LR `0x18ab3b2a0`), the PC recorded above for the libdispatch
workloop failure. The dump starting at line 8858 is for backboardd (PID 7614).
The archive has no SpringBoard thread dump or WORKLOOP change trace for PID 7588.
It cannot distinguish syscall 375 from 544 on the reverted build.

Local commits, in order (remote `androk-dev` was at `17b02151` when checked):

- `bbb0a68` enables `ANDROK_TRACE_FOR=SpringBoard` and keeps both 200 second dumps.
- `8faea11` releases ownership before returning ESTALE or suppressing it with IGNORE_ESTALE.
- `dbe6470` records the discovered thread port per workloop, excludes the bound servicer
  from ownership and honors END_OWNERSHIP only for the owner. The existing live drain-lock
  check on request delivery remains in place.
- `ac03092` resolves SYNC_IPC to a Mach port and registers a passive knote. Add,
  touch and delete debounce the guest value. Stale changes leave the attachment in place,
  and a stale add creates no attachment. The trace includes the result of WORKLOOP changes.

The local Cloud attempt had no Cargo or phone toolchain. The GitHub Actions
branch `ci/androk-workloop-checks` subsequently ran the ARM64 androk tests and both
Android target checks. All three checks passed for each cause after the SYNC_IPC
compile correction:

| Change | GitHub commit | Actions run |
| --- | --- | --- |
| END_OWNERSHIP on ESTALE | `68b97ce4` | [50208371583](https://github.com/RanPray/Androi/actions/runs/50208371583) |
| Track the owner | `5356b853` | [50208525594](https://github.com/RanPray/Androi/actions/runs/50208525594) |
| SYNC_IPC with Mach trap return type corrected | `67fdcc6e` | [50208796465](https://github.com/RanPray/Androi/actions/runs/50208796465) |

The first SYNC_IPC run failed with E0308 in `sys.rs`: the Mach trap returns
a `u64` but the new port helper returns a `u32`. The follow-up widens the port name
before returning it. The APK job now requires the reusable Cargo workflow to pass.
The changes are on the CI branch. The `androk-dev` branch is still at `17b02151`.
No post-fix phone log is available. Whether SpringBoard gets past the Apple logo
is still open. SYNC_IPC has attachment and debounce semantics in androk, but full
XNU turnstile inheritance and sync-link chain state are still missing.

In the next phone log, grep the SpringBoard PID for `filter -17`, `workloop .*result`,
the main thread's last guest syscall and its stack. `Err(ident)` in the workloop
trace is entry into the sync-knote wait path, not a Darwin errno. Compare with
backboardd's `[BootUI]` overlay and check whether the libdispatch trap comes back.

## Dec 18 phone test and follow-up workloop trace

The APK containing all three changes still shows the Apple logo. In
`androi-logs-20261218-094413-8002299896019839913.zip`, SpringBoard PID 28542
survives through the 200 second dump. Its main thread is in `kevent_id` (375),
waiting on workloop `0x286154600`, ident `0x403` (androk.log lines 116319–116323
and 116628–116632). The preceding discover operation names `0x1003`.
No later SYNC_WAKE or END_OWNERSHIP appears for this workloop in the capture.
An early thread_selfid trace associates port `0x1003` with host TID 28591,
but its dump contains only host registers. That association does not rule out
port reuse or identify the owner's wait. SYNC_IPC was observed on a different
workloop and is not yet tied to this stall.

For the next run, grep `workloop ownership`, `workloop sync resumed` and
`workloop owners`. Ownership lines identify the caller's TID and Mach port,
the owner before and after the update, the servicer, and the sampled debounce
value and result. The phone dump includes TID and port alongside guest calls.
The ownership trace changes logging only.

## Dec 18 diagnostic APK phone test

In `androi-logs-20261218-101101-6952695203588853085.zip`, the 200-second dump
shows SpringBoard PID 23425 still in kevent_id on its main thread (`0x403`).
On workloop `0x28a6c9c80`, a previous waiter successfully resumed and ended
ownership at lines 74372–74382. The next wait starts at lines 74387–74392 with
neither a tracked owner nor a servicer. A subsequent THREAD_REQUEST is accepted
at lines 74396–74399 with snapshot `0x6000a400000401`. Its debounce mask does
not cover owner bits, but androk used those bits from the snapshot to clear the
knote's activation. No later wake or servicer for that workloop appears in the
capture. The dump lists another owned workloop, `0x28639ba00`, separately.

The follow-up retains accepted QoS requests as pending and defers delivery with
the existing tracked owner and live drain-lock checks. The ARM64 regression test
covers an owner bit pattern in an accepted request, suppressed delivery while the
lock is held and delivery after the live lock clears. The log does not capture
when the live drain lock for the hung request cleared. Check on the phone
whether this workloop resumes and whether the Apple logo is dismissed.

## Dec 18 phone test after keeping workloop requests pending

In `androi-logs-20261218-103506-3397842651801303792.zip`, SpringBoard PID
22321 reaches several successful workloop wakeups. The late hang is on
workloop `0x286154600`, whose drain lock is owned by port `0x1803`
(androk.log lines 144186–144202). The dump identifies that owner as TID 22438
and shows it in `mach_msg2_trap` (72671–72676). Its stack address range traces
to an XPC check-in taking a MOVE_RECEIVE descriptor for `0x2d03` to launchd
(3272–3278). Later XPC sends to that port still report SpringBoard itself
as the receiver, including the synchronous request with reply port `0x1d03`
(3377–3380). This does not establish whether launchd read the carrier or
whether a reply was sent.

The IPC change moves the receive right into transit when the carrier is queued.
The source can send but cannot receive on that port while the right is in
transit. Existing messages are recovered from the source port set, receive
ownership changes on copyout, and discarding the carrier releases its
in-transit receive rights. The regression test covers sends before and during
transit and FIFO receive after copyout, plus a discarded carrier. Follow the
port's global ID in `Mach receive right ... left/arrived` and the owner's TID
in `Mach reply wait` in the next phone log. Whether this clears the boot
hang still requires a phone run.

## Correlating the blocked Mach request across processes

Grep the next phone log for `Mach trace`, then use the trace number and TID
from the workloop owner's `Reply wait` line. A synchronous request sent by a
traced process and its special-port reply share a number across processes.
`queued` identifies the sender, global destination, queue and receiver task.
`delivered` identifies the receiving task. Buffer failures, discards and
receive timeouts are also logged. A traced MOVE_RECEIVE carrier gets its own
transfer number. Match its destination and the global receive-right ID from
the existing `Mach receive right ... left/arrived` lines.

The correlation follows messages through shared androk IPC, including servers
with their syscall trace disabled. It records header metadata only. A reply
wait without a tagged request appears with number zero. The new trace does not
change the guest-visible message or its scheduling.

## Dec 18 phone test with cross-process Mach trace

In `androi-logs-20261218-110043-2595829302893892635.zip` SpringBoard PID
21780 waits in kevent_id on workloop `0x286154600` (lines 152794–152810).
The owner is port `0x1003`, TID 21834, blocked in mach_msg2 (153651–153654).
Trace 26 shows check-in reach chronod PID 22008 (6759), which takes receive
right 5780 (6760). Trace 28 queues the XPC request to 5780 (3599),
SpringBoard waits on reply port 2795 (3602), and chronod consumes the request
(7565). Trace 28 has no reply queue or delivery entry in the rest of the
capture. An earlier request on the same reply port, trace 17, completes
(2577, 2593–2594). This locates the gap after chronod's IPC receive. The
capture does not show why its handler finishes without an observed response.

A delivered message's unused send-once reply right previously vanished without
a notification: Mach port deallocate and send-once mod_refs were stubs.
The fix sends MACH_NOTIFY_SEND_ONCE (message 71) when that right is dropped,
and consumes it silently when a real reply uses it. Each received send-once
right gets its own name. The regression test verifies the normal and abandoned
reply paths without reusing another outstanding right for the same port.
A chronod thread dump is enabled at 200 seconds to distinguish a live stuck
request handler from an abandoned reply. Verify trace 28's equivalent on the
next phone boot. Send-once abandonment by chronod is a hypothesis, and boot
completion remains unverified.

## Dec 18 phone test after send-once notification fix

In `androi-logs-20261218-121326-5401450376508864416.zip`, chronod PID 30610
copies out the transferred port 5777 (androk.log 6713–6714) and consumes request
28 (8061). There is still no reply or send-once notification for that request.
SpringBoard owner port `0x1003` maps to TID 30276 and is waiting for the reply
on port 3443 (3580 and 148755). SpringBoard's main thread remains in
`kevent_id` on workloop `0x286154600` (148159–148174 and 148661).

Chronod is alive. Its main thread is itself in `kevent_id` (149042), and
several chronod worker threads are in `ulock_wait2` with the same guest stack.
The dump does not identify the chronod workloop or the lock addresses, and it
does not prove these workers are processing request 28. The follow-up dump
records the workloop and waiter, the ulock operation, address, expected value
and timeout, and Mach receive names. Process workloop owners and servicers
are printed for all configured phone dumps, including chronod. There is no
new boot behavior change in this diagnostic commit.

## Dec 18 phone test with wait addresses

In `androi-logs-20261218-122540-578479661548744251.zip`, request 28 is
delivered to chronod PID 16758 on global port 5768 (7164). There is no reply
to SpringBoard's port 3166. SpringBoard's main thread waits on workloop
`0x286154600`; owner port `0x1803` is TID 16526 in Mach receive
(153633–153658). Chronod's main thread waits on workloop `0x286196900`.
Its servicer port `0x12a03` maps to TID 20733 and is waiting on local Mach
port `0x14103` (154076–154125). Five chronod workers are waiting on the
same unfair lock at `0x286074f20`, with expected word `0x12a02`, which
encodes that same owner `0x12a03`.

The prior APK traces SpringBoard's outbound traffic only; it cannot map
chronod's local receive name to an outbound request or confirm it belongs to
request 28's handler. Enable chronod's trace and correlate its send and receive
by TID and local/global reply port. This is a diagnostic change. It preserves
the workloop and lock semantics while the missing downstream reply is located.

## ChronoServices boot fallback (removed in a401ea1: it kept the widgets empty)

The phone logs repeatedly show SpringBoard's initial synchronous XPC request
with the `bsxpc_CIDr` field reaching chronod without a reply. The underlying
dependency inside chronod is still unresolved. For the test APK, the emulator
fails the first matching inline request per SpringBoard task before delivering
it to chronod. It matches the executable paths, synchronous XPC message and
field, and a live special reply port owned by SpringBoard. It queues
`MACH_NOTIFY_SEND_ONCE` for that reply port so the client can take its existing
error path. Later requests proceed normally. This intentionally fails one
ChronoServices RPC and does not fix chronod itself.

The IPC regression exercises the synchronous request, notification and a
subsequent request on the same port. On the phone, look for
`ChronoServices boot fallback`, SpringBoard's corresponding reply message 71,
and whether backboardd removes the boot overlay. Boot completion and the
visible effect of failing that ChronoServices RPC still require a phone test.

## Dec 18 phone test with the one-time ChronoServices fallback

In `androi-logs-20261218-125019-1746117302315417452.zip`, trace 60 is rejected
by the fallback and SpringBoard receives message 71 (9606–9607, 9691).
SpringBoard continues and posts the lockcomplete notification (199119).
Its main thread later makes another 456-byte synchronous XPC request to
chronod on the same destination (trace 1341, 201815–201821). Chronod consumes
it and does not reply in the capture. The 200-second dump shows SpringBoard's
main thread blocked on that reply port (202449), after getting past the
original workloop stall.

The follow-up applies the fallback to repeated requests that match the
observed ChronoServices message envelope and startup payload signature within
the first 300 seconds of SpringBoard startup. Other request shapes continue
through IPC, and the same requests are delivered after the window expires.
The IPC regression exercises two rejected requests and a delivered request
after expiry. This remains a boot workaround; boot completion and the
underlying chronod dependency are unverified.

## Dec 18 phone test after repeated ChronoServices fallback

In `androi-logs-20261218-130924-7790834290455554712.zip`, both ChronoServices
fallbacks activate (9815–9816 and 200024–200025). SpringBoard posts
`SBSpringBoardDidLaunchNotification` at 208673, but the Apple logo remains.
Its main thread then waits on workloop `0x2863e2e00` (208709–208714, 212203).
Servicer port `0x28103`, TID 21137, waits on reply port 23335 (212256).
Its request 758 is queued on port 23516 (88800), whose receive right is
carried by transfer 756 to launchd's on-demand endpoint 4796 (88745–88746).
Neither the transfer's delivery nor the receive-right arrival appears in the
capture. The service lookup preceding it is in the CoreMedia routing family.

During the five-minute SpringBoard startup window, bound a synchronous inline
XPC call sent to an in-transit port. After 20 seconds of reply wait, cancel the
queued request and send MACH_NOTIFY_SEND_ONCE if the destination is still in
transit and the original request is still queued. A request whose destination
has acquired an owner remains on the normal reply path. The abandoned request
is removed before a server can receive it, and other messages in the queue
remain. This does not correct why launchd never handed off this receive right.
The phone must confirm whether the next boot gets past this wait and the logo.

## Dec 18 phone test after stalled transit cancellation

In `androi-logs-20261218-182437-5736269849423120598` (APK from this
branch, `dbf94a79`), 14 SpringBoard in-transit requests expire
(219429–224378) and the repeated ChronoServices fallback fires 5 times
(10488, 207618, 221306, 221455, 221859). SpringBoard's main thread waits
in kevent_id on workloop `0x2863e2d80` for ident `0x403` until its
servicer TID 24093 sends the end-of-ownership change at 221041–221048,
and `workloop sync resumed ... tid 18880` at 221050. SpringBoard then
keeps running (the 20-second `FigXPCRemoteClientCreate failed with
error=-16155` retry continues through 11:24:16), but in this capture it
never posts `SBSpringBoardDidLaunchNotification` or lockcomplete, the
BootUI overlay added at 49618 is never removed, and the 200 s dump shows
no `Invalid wlh state` or `unable to make mach memory entry` lines. New
crash: duetexpertd PID 24485, signal 5 at `pc 0x1d0df2a4c` (216173).

Chronod's main thread is still waiting on workloop `0x286186980` for
ident `0x403` (88035–88039); the ownership change reports servicer port
`0x13703` = TID 23690, and no `workloop sync resumed kq 0x286186980`
line appears. TID 23690's trace shows why it never services the
workloop: it sends requests with special reply port `0x1bc03` and
blocks receiving on it (e.g. 88040–88045). At 99041 it enters
`mach_msg2_trap receive on 0x1bc03 tid 23690 options 0x40700020e: may
wait`; at 99046 another chronod thread destroys that receive right with
`_kernelrpc_mach_port_destruct_trap(0x103, 0x1bc03, 0x0)`. The 200 s
dump still reports `guest call -47 tid 23690 ... wait: Mach receive
name 0x1bc03 options 0x40700020e` (220269). Only after the dump signal
interrupts its futex does `mach_msg2_trap(..., 0x40700020e, 0x0)` return
`0x10004006` (MACH_RCV_PORT_CHANGED) and the thread deallocates `0x1bc03`
(220271–220272). `destroy_receive_id` in androk/src/ipc.rs set
`recv_task = DEAD` without advancing the port's `seq` or waking its
futex waiters, so a thread blocked in `ipc::run` receive on a destroyed
right slept until an unrelated signal.

The fix bumps `seq` and calls `wake_all` after `destroy_receive_id`
changes the receiver, in both the dead-right and port-destroyed-notify
paths. A regression test in `ipc::tests` blocks one thread in `mach_msg`
receive on a port, destroys the right from the main thread, and asserts
the receiver returns `RCV_PORT_CHANGED` within two seconds. Not yet
tested on a phone: next boot should show chronod's servicer leaving the
destroyed reply port promptly, chronod's workloop sync resuming, and
whether SpringBoard then reports launch and removes the BootUI overlay.

## Dec 18 phone test after the destroyed-right wake fix (20:52 log)

In `androi-logs-20261218-205200-7853986955353263326` (APK with `50b3b24d`),
the previous fix did its job: chronod's workloop `0x286186980` resumes
(`workloop sync resumed kq 0x286186980 ident 0x403 tid 31765`, 26 times
for chronod), and the 20 s `0x1bc03` timeout pattern is gone. The boot
is still stuck at the Apple logo: `SBSpringBoardDidLaunch`, `DidLaunch`
and `lockcomplete` never appear, the BootUI overlay added at 41549 is
never removed, and `FigXPCRemoteClientCreate failed with error=-16155`
keeps repeating every 20 s (13:49:58–13:51:38).

What now blocks: SpringBoard (and chronod) keep handing their new
receive right to launchd's service ports and nothing ever picks it up.
E.g. line 91844 `Mach receive right 32813 left task 22 in message
1999646836 to port 4769`, 91845 `Mach trace 728 Transfer queued msg
0x77303074 task 22 tid 1006 dest 4769 owner task 0 queue 4769 reply 0`
— owner task 0 is launchd, and that message is never delivered. The
same happens for 4686 (7×), 4745 (5×), 711 (2×), 649, 4769, 16618,
628, 34837, 41057, 39127, 40783, 40916, 41227, 41636, 44650, 44843,
45332 (38 transfers queued to launchd; the 62 others are delivered
after launchd hands the port on to a job). After 20 s the boot-transit
cancel in `ipc.rs` fires: 217736 `Request discarded: startup port still
in transit`, 217737 `SpringBoard startup request to port 32813 expired
in transit; notified reply 28498` (12×).

Decisive detail: of 668 traced sends to launchd-owned ports, every one
logs `set 0` (e.g. 1108 `to 0xc03 (port 591, set 0, receiver pid
31490)`), and launchd's deliveries only ever land on port 591 with
`queue 591` — never on a set. In XNU launchd receives the jobmgr port
and every on-demand job's MachService port through `demand_port_set`
(`runtime_add_mport` → `mach_port_move_member`), a message in a member
wakes the `EVFILT_MACHPORT` knote on the set, and
`mportset_callback` starts the job (`job_dispatch`) which then
receives the port. In our kernel that set membership never appears:
so the knote on the set never fires, `mportset_callback` is never
called (and `mach_port_get_set_status`, MIG 3211, is not implemented
either), the job for `com.apple.coremedia.systemcontroller.xpc` /
`com.apple.biome.access.user` / `com.apple.mediaremoted.xpc` etc. never
starts, and the client's transfer message sits in the port's queue
until the 20 s cancel. Our port-set support itself works when it is
built with `insert_member` (SpringBoard's set 40277 receives a message
to member 40275: 214861 `recv id 0 on port 40277 from task 22`), so the
suspect is the one path nobody traced uses: `mach_port_move_member`
(trap 20), which launchd's `runtime_add_mport` calls (its syscall
trace is off, so nothing about it is in the log).

This commit only adds what is needed to prove or disprove that on the
next phone log, plus a regression test: `run::sys` logs every
`move_member` call and its result (`androk: move_member member .. after
.. -> ok/failed`), and `ipc::tests::move_member_puts_the_port_in_the_set_queue`
checks that a member put in a set by `set_member` (what trap 20 does)
routes its messages to the set's queue, wakes a waiter there, and
leaves the set again when `after` is 0. No behaviour change. Not yet
tested on a phone: the next log should show whether launchd calls
`move_member` (and whether it fails), and whether the service ports
then get a nonzero `set` and get delivered.

## Dec 19: the move_member test says no (22:20 log + CI stage3)

`androi-logs-20261218-222039-6952177358022464707` (APK befbd2a3, CI
run 50322767762) still stuck at the same point: 14 `SpringBoard
startup request to port X expired in transit` (239988–244373), 24
stuck transfers to launchd-owned ports (4845 `com.apple.coremedia.systemcontroller.xpc`
9×, 4880 5×, 711 `com.apple.mediaremoted.xpc` 2× …), 8
`FigXPCRemoteClientCreate failed -16155`, no `SBSpringBoardDidLaunch`.
And the diagnostic answer: `androk: move_member` appears **zero** times
in the log, so launchd never calls mach_port_move_member (trap 20).
The port-set idea was wrong.

The CI build of the same commit uploads the launchd run with `--trace`
(artifact `androk-logs`, `stage3-launchd.log`, 194 MB), and it shows
the same picture with full visibility:
- launchd (pid 2434) calls neither move_member, insert_member nor
  mach_port_allocate; only backboardd (2483) and init_data_protection
  call them.
- launchd's 138 distinct EVFILT_MACHPORT knotes are on IOKit/other
  ports (0x1403 6242×, 0xe03 1171×); 6191 `return change … filter -8`
  prove knotes do fire — but `kevent_id` always returns 0 events
  (6876 calls).
- CI also leaves 93 of 1867 transfers stuck on owner task 0. E.g. port
  887 = `com.apple.identityservicesd.<…>` looked up by tccd (trace 1234
  → reply rights (887,19)), then 235548 `Mach trace 1370 Transfer
  queued … dest 887 owner task 0` — never delivered. launchd never
  mentions port 887 in any syscall. The job identityservicesd (task 37)
  runs and has checked in other names (884 arrived in task 37) but not
  this one.
So the 18:52/20:52 "port set" theory is dead; this is a reproducible
CI bug (Linux, full trace) — the place to debug it next.

What changed in this commit: no behaviour fix, only diagnostics for the
next phone log, and a test fix.
- `run::sys` trap 77: `mach_port_request_notification` now logs every
  request whose id is not 69 (PORT_DESTROYED): CI launchd asks for
  SEND_POSSIBLE (66) 151× and we never deliver it.
- `ipc::tests` now serializes its two tests with a mutex: the new
  move_member test and `host_info_round_trip` share the global kernel
  and raced (2 of 5 full runs failed before).

## Dec 19: the demand knotes are peek knotes (06:52 log + CI stage3)

`androi-logs-20261219-065203-3776066636842483403` (branch head f47ec318)
is still stuck at the same point: 21 transfers stuck on `owner task 0`
(4969 ×7, 5003 ×5, 709 ×2, 646, 5012, 18079, 32683, 625, 36737, 37333),
launchd (pid 10381) asks for notification 66 (SEND_POSSIBLE) 240× and
70 (NO_SENDERS) 3282× — every one `(not delivered)` — no
`SBSpringBoardDidLaunch`. The new trap 20 log shows launchd makes no
`move_member` call on the phone either, so the port-set theory stays dead.

The CI launchd trace (artifact `androk-logs`, run 50322767762) adds the
piece that was missing: launchd's per-service knotes are
`EVFILT_MACHPORT` with **`fflags 0x8000` (MACH_RCV_SYNC_PEEK)** and
`flags 0x385` (ADD|ENABLE|DISPATCH|UDATA_SPECIFIC|VANISHED) — 155 adds,
140 deletes, 134 distinct idents. launchd is the only process in the log
that uses a peek knote; every other process uses recv-mode knotes
(`fflags 0x7000a0e`, MACH_RCV_MSG set).

Correction to the previous section: the 7411 `return change … filter -8
fflags 0x700080e` lines are **not** fires. `kevent::returned` logs the
changes the guest hands back when a kevent thread returns (libdispatch
re-arming its knotes), so those lines only say the IOKit knote (ident
0x1403) is re-armed 7411 times. There is no line in the log that shows a
peek knote firing, which is why the demand path is still open.

The demand messages themselves: 1731 `w00t` (`0x77303074`) transfers,
1638 delivered, 93 stuck. 316 were queued while the destination's
`recv_task` was 0 (launchd); 223 of those were delivered later, by the
job that received the port (e.g. dest 659 → task 21, dest 4988 → task
80), i.e. the normal hand-over of a service port to the running job. The
93 stuck ones (625, 628, 649, 655, 720, 850, 887, 1145, 1288, 1291,
1292, 1301, 4583, 4638, 4647, 4657, 7807, 8609, 11962, 12592, 13483,
16083, 16086, 16093, 16101, 17802, 18616, 21842, 24109, 26672, 27239,
27719, 27812) never reached a job, so their knote never told launchd to
start one.

The unit test `run::kevent::machport_tests::peek_knote_fires_when_a_message_arrives`
shows the peek path itself works: with the knote on the port that gets
the message, `ready()` fires and the event's ident/filter are the port's.
So what is left is the knote-to-port identity in the real run, or the
knote being disabled/out with a thread. This commit is diagnostics only:

- `run::kevent::change` logs every MACHPORT change with the port id the
  ident resolves to: `androk: knote MACHPORT kq … ident … port N recv
  task T queue C set S set queue M head H flags … fflags …`.
- `run::kevent::ready` logs once per ident when a MACHPORT knote holds a
  message but is disabled or out with a thread.
- `run::kevent::collect` logs every MACHPORT fire with ident and port.
- `ipc::peek` / `ipc::queue_info` expose the port id, queue length and
  set of a name for those lines; `ipc::tests` is `pub(crate)` so the new
  kevent test can share its serial mutex.

Not yet tested on a phone. The next CI log should be matched as
`androk: knote MACHPORT … ident X port N` against the stuck `w00t` dest
ids above: if N is never one of them, the knote is on the wrong port;
if it is, the knote is disabled/out or `pending` misses it.

## Dec 19: kevent_id poll returned 0 events — the demand peek was starved (CI run 50501543425)

CI run `50501543425` (commit `2a561890`, artifact `androk-logs`, partial
deflate stream `stage3-partial.log`, 705k lines) gives the answer to the
"peek knotes never fire" question: they do fire, but not while a kevent
thread is servicing the workloop, and the `kevent_id` poll that would
have delivered them returned 0 because androk's `kevent()` returned
early for n == 375.

The 16-port bluetoothd cycle (lines 516052–516519):

- 516052 `service inactive: com.apple.bluetoothd`
- 516062..516178 16 single-change `kevent_id(0x284d13420, …, 1, …,
  flags=0x403)` adds `0x14c03`..`0x15a03` (ports 1271–1285); e.g.
  516107/516108 `change … ident 0x15103 filter -8 flags 0x385 fflags
  0x8000` / `knote MACHPORT kq 0x284d13420 ident 0x15103 port 1276 recv
  task 0 queue 2 set 0 set queue 0 head 274947082000 flags 0x385 fflags
  0x8000` — port 1276 already holds two `w00t` messages (queued at
  246276 and 259218 by aonsensed 2781/task 42: `Mach trace … Transfer
  queued msg 0x77303074 … dest 1276 owner task 0 queue 1276`).
- 516424..516520 the `0x20401` drain (`kevent_id … nevents=16
  data_out=0x284cb63b0 data_avail=0x284cbe3b0 flags=0x20401`) deletes
  each of them with `flags 0x186` (e.g. 516480 `change … ident 0x15103
  … flags 0x186`), after 516446 the first. Same 16 ports re-added at
  676790–676922 and deleted 677300–677389 (port 1276 again queue 2,
  port 1285 queue 1 at 676922).

Why no fire in between: the workloop `0x284d13420` had a servicer from
515516/515521 (a kevent thread started by `poller()`, which sets
`s.serving`) until 516695 (`return change kq 0x284d13420 ident
0x284d13420 filter -17 flags 0x7` — the thread returning via
`workq_kernreturn`). `poller()` skips a loop that `serving`/`owners`
has (`kqs` filter), so during the whole bluetoothd add/delete burst
nothing collected the loop; fires resume at 516699/516702 (ports
14/591) right after the return. A peek knote that was added when the
loop was free does fire: port 1675 at 108470, port 2226 at 156608, port
9239 at 425410, port 8659 at 441573 (added 441524 with queue 2). In
every case the fire is from `collect()` in the poller, never from a
`kevent_id` call: **no `kevent_id` call in the whole log returns a
nonzero count** (all 0x0, 2717's included: 5991 `0x403` + 4229
`0x20401` + 963 nchanges=2 + 7 + 3).

XNU's `kevent_internal` (`bsd/kern/kern_event.c:8209`): when
`KEVENT_FLAG_ERROR_EVENTS` is clear and `nevents > 0` and no change
output was produced, `kqueue_scan` runs and returns ready events. That
is exactly libdispatch's `0x20401` poll (`_dispatch_kq_drain` with
`poll_for_events = !(flags & KEVENT_FLAG_ERROR_EVENTS)`); `0x403`
(ERROR_EVENTS set) is the change-only flush. androk's `kevent()` did
`if … n == 375 { return Ok(out); }` before the scan, so the poll always
returned 0 and only the poller could deliver events — never while a
servicer was out.

Fix (this commit): `run::kevent::kevent` n == 375 now does what XNU
does: with no change output, ERROR_EVENTS clear and room > 0 it runs
`collect()` on the workloop's kqueue (no serving/ownership gate) and
writes the events into the guest's eventlist, returning their count.
New test `run::kevent::machport_tests::kevent_id_poll_returns_ready_events`:
adds the peek knote through a `0x403` call, queues a `w00t` message,
gets it from a `0x20401` poll while the loop has a servicer, and a
second poll is empty. `cargo test --release`: 24 passed.

Not yet tested on a phone. Next CI log should show `kevent_id(…,
flags=0x20401) = 0x1` (or more) for launchd and fires of the peek
knotes before their `0x186` deletes; then whether the bluetoothd demand
job actually spawns from the queued `w00t`.

### CI result of the fix (run 50507891655, commit 85d71942)

`kevent_id` now returns events: 1526 nonzero returns in the launchd
trace, e.g. 86861 `[2571] kevent_id(0x284d13420, 0x284cc6b80, 0x1,
0x284cbe3b8) = 0x4`. The bluetoothd peek cycle now fires before the
delete: 522556 `knote MACHPORT fires kq 0x284d13420 ident 0x15103 port
1262 … sfflags 0x8000` then 522557 `kevent_id(0x284d13420, …) = 0x2`;
684601/684602 fire ports 1262 and 1271 and the poll returns 0x2 right
after (684603); same at 1374622/1374623 and 2387716/2387717. 99 peek
fires on launchd's kq (was 61 in the partial of 50501543425), 1516
`w00t` transfers with 1435 delivered (30 of 133 queued-on-task-0 never
delivered; the previous partial had 47 of 90). 55 jobs spawned
"because ipc (mach)". bluetoothd's 4 spawns are 1 "speculative" and 3
"event publisher" — the demand message of port 1262 fires the peek but
the queued `w00t` is still never received (no `recv id 1999646836 on
port 1262`, the knote is later logged "has a message but is disabled",
and no job names the demand as its reason). That is the next question,
not this fix.

The run still ends at the CI cgroup OOM: 16:01:01.220 `Memory cgroup
out of memory: Killed process 4589 (exe) … shmem-rss:2643304kB`;
4589 is pivtoken. 157 guest processes started (last: assetsd 4722),
time span 15:59:55–16:01:00, still no `SBSpringBoardDidLaunch` (same as
before; the BootUI overlay is an Apple Logo at 16:00:15 and SpringBoard
is the system shell at 16:00:16/16:00:49). Guest crashes: xpcproxy
com.apple.mobile.lockdown (2642, signal 5 at 0x100a5079c, line 818742)
and xpcproxy com.apple.audiomxd (3055, signal 5 at 0x18ab5f3fc, line
989791). No `expired in transit` lines.

## Dec 20: phone test of the kevent_id poll fix (log 23:35, build 85d71942+c12dcb97)

Phone log `androi-logs-20261219-233543-6279167684686778233` (APK from
CI run 50507891655): still no `SBSpringBoardDidLaunch`, but the fix
works on the phone and the boot gets to a new stall.

- `kevent_id` returns events now: 1 nonzero return in the SB trace
  (48317 `[9065] kevent_id(0x286157c80, 0x287392b80, 0x1,
  0x28738a3b8) = 0x1`, the MACHPORT event 0x7603 port 18050 fired at
  48316).
- 101 peek fires on launchd's kq 0x284d13470 (330 peek adds). Boot
  reaches the BootUI shell change at 16:30:20 (backboardd
  `systemShellChangedWithPrimary: SpringBoard.9065`), Apple logo
  overlay still there.
- 158 processes started; time 16:29:51–16:35:43. Two guest crashes:
  xpcproxy com.apple.mDNSResponder.reloaded (11095, signal 11 pc 0x0)
  and xpcproxy com.apple.audiomxd (9948, signal 5 at 0x18ab5f3fc).
  No `expired in transit`.

The new stall: SpringBoard's main thread (9065) blocks on
`ulock_wait2(0x1000002, 0x1ed76efc8, 0x2002)` at line 47477
(16:30:21) and is still there in the 200 s thread dump (105804):
`guest call 544 tid 9065 … wait: ulock op 0x1000002 addr 0x1ed76efc8
expected 0x2002`. That dump shows only 3 SB threads: main (above),
9940 waiting `Mach receive name 0x2403 options 0x40700420e` (a reply
port), and 9119. 9940 is the servicer of workloop 0x286157200
(`servicers {286157200: 2003}`) and has been waiting for the reply to
message 114 it sent to lsd port 18465 (`41073 send id 1073741824 to
0x1ae03 (port 18465, receiver pid 9312), reply 0x2403`; the lsd side
knote `41082 knote MACHPORT kq 0x2860d9c80 ident 0x10003 port 18465
queue 1` never fires).

That knote's kq 0x2860d9c80 is stuck being "served": its last fire is
20069 (`knote MACHPORT fires kq 0x2860d9c80 ident 0x7303 port 11505`)
and 22 later adds on the same kq (queue 1) never fire. That is the
poller's `serving` gate: after the poller starts a kevent-thread for a
workloop it skips that workloop (kqs filter) until the thread calls
`workq_kernreturn` (returned() clears `serving`). If the guest
libdispatch worker blocks in a sync wait (mach receive / ulock) it
never returns, so no more events reach that workloop — XNU instead
arms the return-to-kernel AST (R2K) for the servicer thread and the
thread re-polls when its syscall returns. Same stuck servicers show in
the other dumps: backboardd `servicers {286223000: 2103, 2860a9880:
2a03}` (thread 9854 in receive 0x3303, thread 9304 in ulock), chronod
`{28619ad00: 2a03, 284d14270: 3103}` (thread 9943 in receive 0x2c03,
thread 10256 in ulock). The pre-fix log (06:52, logs_0652) also
blocked SB main on the same ulock (line 22017, 0x1ed76efc8) but woke
after ~3 min (30061); pre-fix log format has no knote lines so no
service view there.

Diagnostic in this commit (no behaviour change): `ANDROK_DUMP_FOR` gets
`/lsd:200` (rust/src/ios.rs) so the next phone log shows lsd's threads
and the wait of the stuck servicer of kq 0x2860d9c80 (the lsd is not
traced: only SpringBoard,chronod are). Not tested on a phone.

## Dec 20: phone test of 85d71942 (06:42 log) and the port name leak

Phone log `phone_logs_0642/androk.log` (APK from `dc6fbbdf`): boot gets to
SpringBoard's CoverSheet, still no `SBSpringBoardDidLaunch`. New concrete
defect right before `dasd` crashes (exact lines):

- 243662 `[21483] androk: port name space full`
- 243668 `[21483] androk: guest crashed: signal 5 at pc 0x18ab5ff8c (fault address 0x18ab5ff8c) lr 0x18ab42f10 sp 0x289171480`

Cause in `androk/src/ipc.rs`: `name_in_right()` allocates task port names
from an 8192-slot table (`MAXN`), and a received send right got a name
each time, but `mach_port_deallocate` (sys trap 18) only handled
send-once, iterator and memory-entry rights. Ordinary send names were
never cleared, neither were they reference-counted. So after 8192
received rights `name_in_right` returned 0 (logged `port name space
full`) and the daemon crashed. The CI trace (`ci_logs_506`, 0
occurrences of the message) also shows the same stale-name effect in
lockdown (pid 2642):

- 817641 receives receive right 15211 as name 94979 (`0x17303`)
- 817684 `fileport_makefd(0x2903, ...) = errno 6`, then crash 817702
- name `0x2903` (10499) came from 243429 (`rights [(4499, 19), ...] as
  [(10499, 17), ...]`) and was mod_refs/deallocated at 243435/243438;
  because names were never cleared, `fileport_of(0x2903)` still
  resolved to the old fileport after deallocate.

Fix (this commit): track user refs per name (`urefs: [u16; MAXN]` in
`TaskS`), count refs in `name_in_right`, add `release_send` /
`add_send_refs`, handle trap 18 and trap 19 SEND right deltas, and
free the name when the last ref goes (a live receive right of the task
keeps its name; a destroyed receive right becomes a dead name until
deallocated, as the existing test expects). `localize()`'s destination
port uses the non-counting variant. Tests: `send_dealloc_recycles_port_names`
(> MAXN rights in a row, no exhaustion) and
`rights_are_ref_counted_and_receive_destroy_frees_name`; all 26 tests
pass, both aarch64 checks pass. Not tested on a phone yet.

## 09:02 phone log (after 58ca66e, APK 17340409263): no port-name exhaustion; mount-phase-2 crashes

The 06:42 log's port-name leak is fixed on the phone too: no `port name space full` and dasd
is gone. The boot now dies much earlier, in the second `/sbin/mount` (pid 26528, task 4):

- lines 55-65: `posix_spawn /sbin/mount as task 4`, `mount -P 2` runs, resolves the fstab,
  `IOKit open AppleAPFSContainer type 0`, `sysctl vfs.generic.apfs.edt_fstab unknown`
- line 66: `androk: guest crashed: signal 11 at pc 0x5863466044 (fault address 0x1a03) lr 0x5863465f6c`
  with `x6=0x6f6f625f73667061 x7=0x6c6974755f746f6f` ("apfs_boot_util"), `x9=0x103`,
  `x20=0x1a03 x22=0x1a03`
- line 76: `[26497] androk: reboot 0xc00: boot task failure: mount-phase-2 - exited due to exit(139)`
- no `posix_spawn ... persona id ...` line for pid 26528, while the 06:42 log had one for the
  same spawn (`persona id 2852127713 flags 0x910033e2 uid 2853438432 gid 2483080845`) and CI has
  one with other garbage values (`3090573975`, ...).

`pc 0x5863466044` is outside the guest range (`0x1_0000_0000..0x10_0000_0000`) and is host code:
the SIGSEGV lands in `posix_spawn`'s descriptor read, before the persona log line. In XNU's
`_posix_spawn_args_desc` words 10 and 11 are `persona_size` and the persona pointer; iOS libc
leaves the words it does not fill as the stack had them. `0x1a03` is a port name (CI's mount
deallocates port `0x1a03` right there: step 3590 `_kernelrpc_mach_port_deallocate_trap(0x103,
0x1a03, ...)`), and the old code dereferenced `desc[11]` with no check.

Fix (`c489892`): `androk/src/run/proc.rs::desc_of` reads a descriptor word only when the word and
what it points at lie inside guest memory (`vm::inside`); the same for port/file action arrays,
the pid out pointer, argv/envp pointers and the path. Tests
`run::proc::tests::a_descriptor_word_that_is_not_a_guest_pointer_is_ignored` and
`a_filled_descriptor_is_read_back`; 28 tests pass, both aarch64 checks pass. Not tested on a
phone yet.

Note on the boot screen: the line `timezone links reset (/var is a link)` was not an error. It
was printed on every boot before launchd even started (and the screen then only showed
`exit code 0`, because launchd exits 0 after asking for the reboot). Commit `f868879` printed
that upkeep line only if putting the UTC link back failed, and after androk ends shows the log's
last `boot task failure` / `guest crashed` line as `stopped: ...`.

The 09:32 phone log is still an old APK, not `c489892`/`f868879`: its crash is
`signal 11 at pc 0x56ebe56044 (fault address 0x1a03) lr 0x56ebe55f6c`, i.e. the old
`libandrok.so` (sha256 `ae656288...`, run 50564685226) instruction `ldr w8,[x22]` at vaddr
`0x66044`; in the fixed `.so` (sha256 `9dffaf2c...`) that address is `mov x0,x24` and the
persona pointer is checked with `vm::inside` first. The old screen also still has
`timezone links reset`, so the new screen/behaviour had not run yet.

Follow-up (`rust/src/ios.rs`): the user read the removed success line as "timezone is no longer
reset each boot". The reset was still there; `reset_timezone(&root)` now runs on every boot,
removes/recreates both `db/timezone` folders, recreates `localtime -> /usr/share/zoneinfo/UTC`
and verifies it with `read_link`. The boot screen prints `timezone: UTC link reset ok` when it
succeeded and `timezone: UTC link could not be put back (N of 2)` when not. Test
`timezone_utc_link_is_reset_each_boot` runs two boots. Checks: androk 28 tests, rust check both
targets (rust tests run in CI). Not tested on a phone yet.

## 09:53 phone log (after 36d59533, APK 17344116230): mount -P 2 exits 66

The timezone line now works and the 09:02 mount crash is gone, but the boot stops right after
`apfs_boot_util` is started. Exact lines from `androk.log`:

- `[23561] androk 1.0.0: /sbin/mount -P 2`
- `[23561] androk: IOKit open AppleAPFSContainer type 0`
- `[23561] androk: sysctl vfs.generic.apfs.edt_fstab unknown`
- `[23561] androk: posix_spawn /System/Library/Filesystems/apfs.fs/apfs_boot_util as task 5`
- `[23561] exit(66)`
- `[23562] androk 1.0.0: /System/Library/Filesystems/apfs.fs/apfs_boot_util 2`
- `[23562] exit(0)`
- `[23548] androk: reboot 0xc00: boot task failure: mount-phase-2 - exited due to exit(66)`

The same spawn in the 06:42 phone log and in CI had `posix_spawn ...: persona id ...` and
`as task 4`, i.e. it stayed in mount's own task. `/sbin/mount` runs `execv(apfs_boot_util)`
(syscall 59), and `androk/src/run/sys.rs` answered that by building a
`_posix_spawn_args_desc` on androk's own stack and passing it to `proc::posix_spawn`. The
`desc_of` guard from `c489892` requires every word to be in guest memory, so that synthetic
descriptor was ignored, SETEXEC (`0x40`) was lost, and `posix_spawn` forked a new task instead.
`execve` then returned to mount (which continued and exited 66) while the child task ran
`apfs_boot_util` and exited 0. This also corrects the earlier 09:02 explanation: the fault
address `0x1a03` was not a guest descriptor from libc but the old code reading 12 words of the
6-word stack array, where `desc[11]` happened to be that port name.

Fix: `androk/src/run/proc.rs` now has `execve()` -> `spawn(force_exec = true)`, which uses
`exec_desc()` (flags `0x40`, no descriptor, no persona) instead of parsing `a[2]`; syscall 59
calls it with no descriptor. Test `run::proc::tests::execve_has_setexec_without_a_guest_descriptor`;
29 androk tests pass, `cargo check --release --target aarch64-linux-android` passes for androk
and rust. Not tested on a phone yet.

## 10:42 phone log (APK 13a6eccc): mount-phase-2 is fixed; no Metal driver in the APK

The phone log `androi-logs-20261220-104222-7599192593525411995.zip` confirms the
mount fix: `/sbin/mount -P 2` runs `apfs_boot_util` as task 4 and exits 0 (no
`exited due to exit(66)`). launchd 15533, backboardd 15620 and SpringBoard 15600
all start.

The boot now gets through SpringBoard's CoverSheet setup but never reaches
`SBSpringBoardDidLaunch`, and backboardd never removes the Apple-logo overlay.
The log proves that this APK has no GPU driver:

- `prep.log` lists only `driver usr/libexec/peakpowermanagerd: installed`.
- `androk.log` 31141: `backboardd ... [WindowServer] CoreAnimation: Software renderer! Simulating crash!`
- 31142: `CoreAnimation: Failed to initialize Metal or OpenGLES contexts!`
- 330619: `SpringBoard ... [api] No Metal renderer available.`
- repeated `CGContext... invalid context 0x0` after that.
- backboardd `[BootUI]` adds overlays 1-4 (30518-118396) and never removes one.
- SpringBoard 15600's main thread is idle in its workloop in the 200 s dump
  (`wait: workloop 0x2863df300 waiter 0x403`), not blocked in a syscall.

The CI build log for run 50575248960 also says `Cache not found for input keys:
ios-drivers-x27-8a7036...` (the `gpu-bundle` job is disabled and its cache is
absent), so `rust/build.rs` embedded no `ios-drivers`. androk's IOKit path
requires `/System/Library/Extensions/reims-graphics.bundle`
(`androk/src/iokit.rs`: `RgfxAccelerator`, `reims-graphics`, `RgfxMetalDevice`).

Fix (this commit): restore the prebuilt `reims-graphics.bundle` from
`iDroid-ios18-test14.apk` (`assets/gpu/reims-graphics.bundle/`) into
`rust/ios-drivers/System/Library/Extensions/`. That bundle was built from the
same pinned `reims-vgpu` commit `abc5591f...` (wire-version-3, arm64e, minos
18.0, principal class `RgfxMetalDevice`), so `rust/build.rs` embeds it and
`rust/src/ios.rs` starts `gpu-host` and passes `ANDROI_GPU` again. It predates
the later guest-only patches in this tree; if the wire handshake fails on the
phone, the next step is to re-enable the `gpu-bundle` CI job on a macOS runner.
Not tested on a phone yet.

CI result: run 50646101571 (commit 50aa93e4) built `libandroi.so` 8,636,608
bytes; it now contains `System/Library/Extensions/reims-graphics.bundle`
(Info.plist, `_CodeSignature/CodeResources`, `reims-graphics`, wire-version-3)
and the bundle's `RgfxMetalDevice` symbols. APK artifact 17374620249, saved as
`/data/user/0/com.celoext/files/native/home/outbox/Androi-gpu-driver-50aa93e4.apk`
(14,845,550 bytes, sha256
`a3fb09cc0d6ed68a480b3cc2f2591c3cdb1eac42d8fbaff7eb1fecafbd0ce8d5`). The
`libandrok.so` is unchanged (sha256 `1c0a17be...`), so the mount-phase-2 fix and
the 10:42 behaviour are unchanged.

## 23:20 phone log (APK 50aa93e4, GPU bundle embedded): no Apple logo, boot stalls early

Phone log `androi-logs-20261220-232205-4214405541742922238.zip` (APK from commit
50aa93e4, the one that restored `reims-graphics.bundle`):

- The driver is in the root now: `prep.log` lists all four
  `System/Library/Extensions/reims-graphics.bundle/...` files as installed, and
  `gpu-host.log` says `wire 3`, `listening on .../gpu.sock`, `client 1 opened
  (32734 exe)`, `client 1: context 1 at unit 0`. So the bundle loads and talks
  to the host.
- But the boot got **much earlier stuck** than the 10:42 build (which had no GPU):
  - only 91 `posix_spawn`s (10:42: 191), 165 `androk 1.0.0` processes (10:42: 348)
  - SpringBoard 32716 has only 7 threads in the 200 s dump (10:42: 24+), and
    **zero** SpringBoard stderr lines (10:42: 416)
  - backboardd 32736 never logs `[BootUI] addUnderlay` / `addOverlay`, no
    `BKDisplayRenderOverlayAppleLogo`, no `RenderOverlay`, no `CoreAnimation`:
    the Apple logo is never added — matches the owner's "no Apple logo at all".
    It stops after `start HID system open` and the
    `PearlEventFilter ... AssertMacros: service (value = 0x0)` (16:17:17).
  - SpringBoard 32716 blocks at ~16:17:17 in a synchronous reply wait to launchd
    (port 590, reply port 7523): `Mach trace 61 Request queued msg 0x400002c8
    ... dest 590 ... reply 7523` (line 12591), `Reply wait tid 671 name 0x3b03
    port 7523`, and it is still waiting in the 200 s dump
    (`guest call -47 tid 671 ... wait: Mach receive name 0x3b03`). That message
    is the same "pid lookup" request 10:42 delivered and answered (trace 55
    queued 10248 → delivered 10724 → reply 10730).
  - launchd 32671 never delivers it: its queue on port 590 is 45 deep at the
    dump (`knote MACHPORT ... port 590 recv task 0 queue 45`, lines 12713-12747),
    the last launchd line in the log is 12747, and after the 200 s dumps
    (12768-12851) the log has no line for the next 95 s.
  - runningboardd (32715) and cameracaptured (32734) now match `IOGPU` -> 1
    (10:42: 0), open `RgfxAccelerator` type 1 and type `RGFX`, and get
    `GPU client 0x1 method 0x4 -> 0xe00002c7` / `method 0x6 -> 0xe00002c7` and
    `IOSurface method 32: 0xe00002c7` (UNSUPPORTED) — then no more lines.
    With no GPU (10:42) runningboardd simply continued after `IOGPU -> 0`.
  - the four dumps print `workloop state is locked` (10:42 did not): the 39
    signal lands on a thread that holds the kevent STATE lock, so `try_lock`
    fails; not a deadlock (the dump still prints every thread).
- No `guest crashed`, no `boot task failure`, no `expired in transit`.

The one thing that changed between 10:42 and now is the GPU: bundle embedded,
`ANDROI_GPU` set, `ANDROI_SYSTEM_ENV=GPU_ENV` passed to every process, and an
`RgfxAccelerator` (`IOGPU`) node in the IOKit registry. The log shows the boot
stalls where it never did with no GPU, so this commit **reverts 50aa93e4**:
remove `rust/ios-drivers` so the app goes back to the 10:42 behaviour (no
Metal driver, Apple logo, SpringBoard reaches CoverSheet). A user who wants
the GPU path can still pick Settings → GPU → Renderer → CPU to get the same
state with the bundle present. Diagnosing the GPU-induced stall is the next
task (trace launchd and runningboardd, dump launchd's threads).

CI result of the revert: run 50655661219 (commit 5a25e451) success; APK artifact
17378285857, saved as
`/data/user/0/com.celoext/files/native/home/outbox/Androi-revert-gpu-5a25e451.apk`
(14,050,258 bytes, sha256
`39e358aa224edf0edcf5c744128cac5fad7a15fae95c52bf4ef28ef3ac4ae62d`); it has no
`rust/ios-drivers` bytes again (no `RgfxMetalDevice` in `libandroi.so`; only
the path string), `libandrok.so` sha256 `1c0a17be...` unchanged.

## Dec 21 logs (Claude): "dirender oleh cpu" and "dirender gpu", same APK with the bundle

CPU run (Renderer CPU, 344 processes):
- SpringBoard 17983 is not deadlocked: the 200 s dump caught its main thread in a dispatch_sync
  (`wait: workloop 0x2863db300 waiter 0x403`), but the servicer (tid 20409) sent
  SYNC_WAKE|END_OWNERSHIP right after (line 349592) and the main thread resumed. SpringBoard then
  builds the lock screen (`transition completion not called` twice, `[Startup] no windowScene
  passed in somehow`) and goes quiet at 11:14:46; it never reports finished launching.
- It retries `FigXPCRemoteClientCreate failed with error=-16155` every 20 s: the media server
  is gone, because **audiomxd traps on every boot**: `BUG IN LIBDISPATCH: Invalid workgroup port`
  (libdispatch 0x18ab5f3fc, called from caulk 0x2104fcc58). androk answered `work_interval_ctl`
  with 0 and left the CREATE2 port null.
- Fix 440c958: `work_interval_ctl` CREATE2 makes a port for a JOINABLE interval and GET_FLAGS
  answers its flags (iDroid `bsd_misc.cpp`). Untested on the phone. Whether SpringBoard's boot
  waits on the media server is not proven; the next CPU log must show audiomxd alive and whether
  the FigXPC errors stop.
- "Software renderer! Simulating crash!" is only a log line (Bergamota METAL_ADRENO630.md
  confirms: the constructor returns the SW renderer); the CPU path itself can draw.

GPU run (Renderer GPU, 165 processes):
- launchd 23185 is alive but behind: its port 593 queue swings 17-56 for the whole run. The
  same message head fires up to 21 times, but the CPU run shows that too (73), so it is not
  GPU-only. backboardd's main thread waits for a launchd reply from dyld/libxpc while
  IOKit loads a CFPlugIn (frames: BackBoardHIDEventFoundation -> IOKit -> CFBundle -> dyld ->
  libxpc), SpringBoard too.
- launchd's threads were never dumped, so why it is slow is unknown. f696369 brings the GPU
  bundle back (Settings > GPU > Renderer > CPU still boots without it) and adds
  `/sbin/launchd:200` to `ANDROK_DUMP_FOR`. Next GPU log: read launchd's dump first.

## Dec 21 second logs (after 02413ce)

- CPU: audiomxd no longer traps and the `FigXPCRemoteClientCreate` errors are gone (440c958 works).
  Still the Apple logo, but SpringBoard 3806 kept logging from 11:36:55 to 11:39:53, when the log
  ends: it was still working, not hung. Its 200 s dump did not run (no `[3806] thread dump`).
  Next CPU test: wait 10 minutes before sharing logs (Bergamota's first CPU boot took 4-5 min).
- GPU: launchd's dump shows its servicer (tid 12544) stuck in a workloop sync wait inside
  `kevent_id`, and every dump of every process finds the kevent state locked. Cause found:
  `ipc::send` serves kernel objects under the kernel lock all tasks share, and IOKit's
  RgfxAccelerator methods waited there for the GPU host's socket answer, so every task's Mach
  traffic stalled. Fix 9aa850f: `gpu::open`/`gpu::method` run under `ipc::unlocked`
  (`shm::Lock::unlocked`), and `main.rs` asks the host for its device at start. Untested on the phone.

## Open problems

1. Allocation exhaustion fix (11:56 log) is pushed but NOT seen on a phone yet: next log
   must show whether SpringBoard now gets past the boot and tells backboardd it finished
   launching (`[BootUI]` overlay dismissed), and whether lsd survives its CSStore encode.
2. `shm::alloc_pages` (the 4 GiB kernel arena for memory entries and surfaces) still has no
   free list. If the arena fills next, `make_entry` answers 6 again with a different cause.
3. SpringBoard once crashed with "BUG IN LIBDISPATCH: Invalid wlh state" (libdispatch at
   0x18ab5e9e0): workloop/kevent state (`kevent_id`, syscall 375) in androk. Seen once, and again
   after 8ca2f23/1b1085e. See the section above: END_OWNERSHIP must only be honoured for the thread
   that really owns the workloop, and must still be honoured on ESTALE.
4. Other crashes: audiomxd (libdispatch trap), mDNSResponder (pc 0). Not blocking.
5. `IOSurface method 27` (set bulk attachments) answers `0xe00002c2` (BAD_ARGUMENT) 584×
   from chronod — the input is shorter than the 0xa0 the arm expects; chronod then can't
   write its icons. Not blocking the boot so far.
6. The 09:02 APK booted without the Metal driver (`no Metal driver for iOS in this build`,
   `GPU not used: iOS draws on the CPU`): `reims-graphics.bundle` was not in that build's
   APK (GPU bundle cache miss). Not the mount crash, but it leaves CoreAnimation on the CPU.
7. The mount-phase-2 exit 66 is fixed on paper only (this commit has not run on a phone).
   Next phone log must show `/sbin/mount -P 2` becoming `apfs_boot_util` in the same pid/task
   (`as task 4`, no separate `[pid] androk 1.0.0: ... apfs_boot_util` line) and no
   `exited due to exit(66)`.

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

## Dec 21 third logs (after 39d5add)

- **GPU mode:** in all three GPU logs so far, every process stops within about 7 s of boot,
  right after cameracaptured opens `RgfxAccelerator` (type `RGFX`) and gpu-host opens its
  context. No process spawns after that (logcat). At the 200 s dump every dumped process says
  "workloop state is locked": its kevent poller holds `STATE` and waits on the kernel lock,
  so some thread holds the kernel lock for good. The GPU host calls already run outside the
  lock (9aa850f), so the holder is not known yet. backboardd waits on MobileGestalt (an xpc
  reply), SpringBoard on RunningBoard.
- **CPU mode:** boot keeps going for 11 minutes. At 200 s SpringBoard's main thread waits on
  a LaunchServices lock held by a thread waiting for lsd; backboardd also waits on lsd. lsd is
  busy (a thread in `open_nocancel` under CoreServices), likely registering apps for the first time.
- **This commit, for the next logs:** a waiter that sees the same holder of a shared lock for
  5 s logs "a shared lock held over 5 s by tid N (pid P)" and sends that thread signal 39; its
  dump then says the guest call it serves and "holds a shared lock taken at file:line". Thread
  dumps repeat every 90 s (also MobileGestaltHelper, cameracaptured). A GPU method over 200 ms
  is logged. The syscall trace is off (`ANDROK_TRACE_FOR` empty) so CPU boot runs faster.

## Dec 21 fourth log (d40c4e6, GPU only)

- The watchdog named the holder: cameracaptured's main thread (`/usr/libexec/cameracaptured`)
  holds the kernel lock, taken at `src/ipc.rs:635` (the send in `ipc::run`), right after it
  opens `RgfxAccelerator` and gpu-host opens its context. Its own process reports the lock held
  by itself, and its host thread sits in the same futex wait as the lock's waiters: it waits on
  a lock it already holds (taken twice), or a send guard never ended before a Mach receive.
- Fix in this commit: `Lock::lock` on a thread that already holds the lock logs "shared lock
  taken again at X, held since Y" and goes on without waiting; a Mach receive that finds the
  kernel lock still held by its thread logs "shared lock still held at a Mach receive" and lets
  it go. The next log names the exact place either way.

## Dec 21 fifth log (765b2b8): the GPU deadlock found

- No "taken again" and no "still held": cameracaptured's main thread holds the kernel lock
  (send, `ipc.rs:635`) and waits in a std futex (the same return address as the workq threads'
  channel waits). Another of its threads sits in `recvmsg` on the GPU host socket.
- Cause: `iokit_reply` held `iokit::ITERS` (a process mutex) across `iokit::serve`. A GPU method
  lets the kernel lock go (`ipc::unlocked`) while waiting for gpu-host, still holding ITERS; the
  next IOKit call of that process takes the kernel lock, then waits for ITERS. Every task then
  waits for the kernel lock.
- Fix: ITERS is held only around an iterator's own call, and again to add new iterators.

## Dec 21 sixth log (e1570cb): past the deadlock

- The ITERS fix works: no lock is held over 5 s, 149 programs start, gpu-host serves
  cameracaptured and backboardd (Metal pipelines made; 8 render pipelines crash inside the
  Adreno 825 driver, "the driver ended vkCreateGraphicsPipelines with signal 11").
- Now GPU mode stops where CPU mode did: SpringBoard's main thread waits on LaunchServices'
  lock, backboardd's on an lsd reply. lsd is registering the apps for the first time: 31 of
  about 190 apps in 4 minutes (its os_log), with 450 "Failed to copy activation record ...
  Unactivated" (mobileactivationd) and about 1400 connections to online-auth-agent (libmis
  code signature checks from InstalledContentLibrary).
- Next: os_log of mobileactivationd, online-auth-agent and misagent (why unactivated, why each
  check is slow); dumps every 300 s.

## Why boot was slow: the poller's lock storm

- launchd's bootstrap port held 15 to 55 messages all boot; it fired about 28 times a second.
  Every kevent poller pass (each process, every 5 ms) asked `ipc::pending` of every Mach knote,
  and `pending` took the kernel lock: launchd alone has about a thousand. All tasks queued on
  that one lock. `pending` now reads the queue head without the lock (a hint; the receive
  checks again under it).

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
