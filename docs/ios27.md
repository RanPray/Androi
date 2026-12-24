# iOS 27 on Androi: what the firmware needs

Notes for 0.3, read out of Apple's file, seen in CI and on the Poco F7. Compared with iOS 18.7.2 (22H124) for the
iPhone XR, which Androi runs now.

| | |
| --- | --- |
| Device | iPhone 18 Pro (`iPhone19,2`, `V63AP`, chip `t8160`) |
| iOS | 27.3, build `24C69`, Darwin 27.3.0 (xnu-13432.62.1) |
| File | `iPhone19,2,iPhone19,3,iPhone19,7_27.3_24C69_Restore.ipsw` |
| Size | 14,086,689,919 bytes |
| URL | `https://updates.cdn-apple.com/2026FallFCS/4c230496-5bab-4de7-ba87-8c403bec5394/iPhone19,2,iPhone19,3,iPhone19,7_27.3_24C69_Restore.ipsw` |

Single files can be read from Apple's server without the whole IPSW: `ipsw extract --remote --files --ranged
[--ranged-dmg sys|app|exc] --pattern <regex> <url>`.

## The CPU: arm64e_x1

The programs looked at (`launchd`, `dyld`, `backboardd`, `SpringBoard`) are for a new kind of CPU, `arm64e_x1`: subtype 12
instead of 2, and no other slice in the file. The shared cache is `dyld_shared_cache_arm64e_x1`, magic `dyld_v1arm64ex1`.

What the code uses that the one of 18.7.2 does not. Counted over three of the cache's parts (01, 03, 05: 98 million words;
the same masks over 79 million words of 18.7.2 show what is only data that looks like an instruction):

| Instructions | 27.3 | 18.7.2 | In their place |
| --- | --- | --- | --- |
| `pacibsppc` | 907,306 | 0 | `nop` |
| `retaasppc`, `retabsppc` | 598,603 | 358 | `ret` |
| `autiasppc`, `autibsppc` | 354,252 | 119 | `nop` |
| `addpt`, `subpt` | 294,140 | 118 | `add`, `sub` |
| `maddpt`, `msubpt` | 1,405 | 513 | `madd`, `msub` |
| `umin`, `umax`, `smin`, `smax` of general registers | 42,598 | 1,356 | more than one instruction |
| `ctz` | 14,690 | 0 | `rbit` and `clz` |
| `abs`, `cnt` of general registers | 1,068 | 0 | more than one instruction |
| `irg`, `stg`, `ldg` (memory tags) | 1,624 | 1,536 | hardly used; `dyld` has 23 |

- The first five rows are one word for one word, as `androk/src/rewrite.rs` does for pointer authentication now. `addpt` can
  shift by up to 7 and may use `sp`; `add` with `sp` shifts by up to 4 only. None of `dyld`, `launchd` and `backboardd` uses `sp`.
- Done in `androk/src/rewrite.rs`: `x1_word` for the first five rows (the signatures become the older ones of `arm64e`, so what
  signs and what checks still fit together), `x1_long` for the rows below. Its test runs what stands in for each instruction and
  compares the result, the other registers and the flags.
- What does not fit in one word branches to a few instructions in the gaps between the cache's parts and back. A branch reaches
  128 MB, a part's code is up to 131 MB, and between two of them 2.6 to 3.4 MB of addresses are free. Parts 01, 03 and 05 need
  0.3 to 0.5 MB each. Registers are put away 144 to 160 bytes under `sp`: a signal's frame must stay below that.
- `run/cache.rs` (`x1_prepare`) does it once for the files and writes the gaps' code into `.androk-rooms`. It changes only sections
  that hold instructions: a constant can look like one. Tried on six of the 81 files.
- Programs outside the cache get the same as they are mapped (`run/mod.rs`, `x1_rewrite`), with the longer pieces right after them.
  Libraries that `dyld` maps itself too (`x1_library`).
- The whole cache is prepared in 37 seconds in the CI, once.
- Without pointer authentication everywhere (`pac = false`, as on phones that lack it) nothing has to match the new signatures,
  which also hold the address of the code.
- Six samples (3.1 million words), disassembled whole, show no other new kind. SVE, SME, `bc.cond` and the memory copy
  instructions are data there, not code.
- Open: whether a phone's own CPU has some of these. The app's log does not tell the CPU's features yet.

## Memory

The cache takes 0x190e04000 bytes of addresses (6.3 GB; 4.1 GB in 18.7.2) from 0x180000000, in 81 parts (66), with 4,827
libraries (3,861). Its end, 0x310e04000, must stay free of everything else. Much of that is never read; what it costs in RAM is open.

## The kernel's side

- System calls: the same numbers up to 557. New: `pipe2` 148, `dup3` 149, `funmount` 164, `fchflagsat` 214, `getumask` 215,
  `aio_readv` 246, `aio_writev` 247, `fsctlat` 249, `guarded_ftruncate_np` 352. Names as the `ipsw` tool gives them.
- Mach traps: the same table; 63 has three arguments now.
- Mach messages: a new subsystem 866900 to 866902; one more in 235, 2891, 3632, 3633, 3833, 4828, 4829, 4903, 4904. Other
  sizes: `io_service_open` 2815, the region calls 3821, 3822 and 4815, the deferred reclamation calls 4822 to 4827.
- `dyld` reads a byte at 0xFFFFFC10C for write protection of its own data: 0 is none (kinds 2 and 3 use `S3_6_C15_C1_5`, 4 uses
  two instructions that no disassembler here knows, `d5900040` and `d5940000`). Androi must leave it 0.
- The device tree says `has-exclaves` and `exclaves-enabled`. Open: which services insist on them (camera, microphone, the
  Secure Indicator). iDroid's iPhone 14 has none, so its source does not answer that.

## Services

672 launchd jobs instead of 572: 106 new, 6 gone. `applecamerad` is `appleh16camerad` now. Each new one has to be
looked at for the lists in `rust/src/disabled-daemons.txt` and `kept-daemons.txt`.

## Graphics

- The system's own shaders are there as AIR (`air64_v29`, 27.3), which metal2vulkan translates; iDroid runs iOS 27.2.1 with it.
  18.7.2 has `air64`, 18.7. Compiled code for Apple's GPU only comes beside it.
- The device tree names the feature set `APPLE11`, down to `APPLE3`.

## Screen

`artwork-device-subtype` 0xa3e (2622 pixels high), scale 3, P3. The Dynamic Island is described there too (`island-notch-location` 144).

## Wanted: photo wallpapers with depth (spatial scenes)

The owner's favourite. Both the iPhone 14's and the iPhone 18 Pro's 27.3 are set up for it. It takes three things:

- The model that gives a photo its depth. It is not in the firmware but a download of its own
  (`com.apple.MobileAsset.UAF.Photos.SpatialPhotosRelive`). On the Poco F7 iOS fetched another asset of this kind from Apple
  (`UAF.Siri.Understanding`) and unpacked it: a sealed image, for which `cryptexd` started. To mount one takes `graftdmg` (549)
  and probably `AppleImage4`, which androk lacks. `rust/src/prep/apfs.rs` can unpack such an image.
- Something that runs the model. There is no Neural Engine. The system asks (`_ANEDeviceInfo hasANE`) before it uses one; open
  whether this model then takes the CPU or the GPU, and how long it needs.
- The phone's motion: the service `devicemotion` (Apple's motion page, usage 5) since 24 Dec, after iDroid's. Not yet seen on a phone.

## Seen in the CI

`.github/workflows/ios27.yml` starts it under androk on the GPU's path (lavapipe), then tries each next commit within minutes.

- It comes up to the Lock Screen, unlocks with a swipe and shows both pages of the Home Screen. Settings and Safari open.
- The hash tree of the sealed system image is SHA3-256 (hash type 0x106), not SHA-256.
- `cc_fips_test` checks the CPU's new instructions, and its failure ends the boot ("boot task failure: fips"). It is left out.
- The state of a screen swap is at least 0x830 bytes and its surface ids lie 0x40 further on (0xd8) than in 18.7.2.
- For a display with extended colours the frame is `b3a8`: 10 bits a colour, the alpha in a plane of its own. A patch gives `BGRA`.
- The words changed in the cache are in `CODE_27` of `androk/src/run/cache.rs`, each with its reason.
- `cloudd` and `fileindexerd` ended again and again and stay off (`OFF_27` in `rust/src/ios.rs`), as in iDroid.
- `backboardd` draws a surface again only once the display has signalled the shared event of the swap that showed it (client type
  `RGSE` of the GPU). Without these events its third frame never came.
- The camera and microphone dot is a layer that only exclaves draw. SpringBoard gets the plain one (`CODE_27`).
- Paths may begin with `/.nofollow/`: no part after it may be a link. `nsurlsessiond` opens its downloads this way.
- The always-on display draws into the panel's own memory, which nothing shows here. `always-on-time` is taken out of the device tree.
- The bulk attachments of an IOSurface are 0x84 bytes at 0x34 of its state page (18.7.2: 0x74 at 0x30). Method 27 has its length, mask
  and id at 0x88, 0x90 and 0x98. Refused, they stopped the compositor after five frames.
- The next frame is posted while it waits for the signal of the swap before. A swap's signals therefore go before its pages are read.
- A finger's event is 160 bytes with doubles (18.7.2: 104 with fixed-point numbers), and each event of an entry has a header of its own.
- The CPU's subtype is 12 (`arm64e_x1`). With 2, `kern.grade_cputype` said that no app runs here: "Needs to Be Updated".
- An app that iOS once found unfit to run stays so in its database: `tools/ios27.sh` deletes that before each round.
- The wallpaper asks the GPU for 2 samples a pixel. lavapipe has only 1 and 4, so it stays black in the CI. Not yet seen on a phone.
- The rewriter must leave the cache's first part alone: it holds the list of libraries and no code. The address of
  `LearnedFeatures.framework` in that list, `0x291c4f000`, reads like an instruction of the A20. Rewritten, it lay below every other
  library, and `dyld` took their classes for its own: Photos, Notes and `maild` looked for their resources there and ended.
- Nothing here encodes HEVC stills: photos as wallpapers and the widgets' icons are kept as PNG or JPEG, as on 18.7.2. A window's
  picture is taken without extended colours, and `chronod` waits 40 s for the window server, not 5 (`CODE_27` in `cache.rs`).
- Only in the CI, whose system has no `/System/Library/LinguisticData`: `photoanalysisd` and Screen Time's widget end in `NPNameParser`.

## In which order

1. The rewriter for `arm64e_x1`, with tests, then the cache's import with it: done.
2. `dyld`, then `launchd`, in the CI: the same way 18.7.2 came up: done.
3. New calls and messages as the log asks for them; the lists of services.
4. The screen, then the two firmwares side by side ([roadmap](roadmap.md#more-firmware-in-03)): the app's part is
   written, the Home Screen, Settings, Safari, Photos, Camera, Notes, Mail, Messages, Music, Calendar, Health and the App Store
   open in the CI. It runs on the Poco F7.

## Frame rate

Core Animation gives what asks for no rate of its own (`CAFrameRateRangeToFrameIntervalRange` with
an empty range) the display's full rate on an iPhone XR, and 60 a second on an iPhone with ProMotion
(`CAPrefers60HzAPT`). On a phone's 120 Hz screen the log then shows pictures 2 or 4 refreshes apart
and hardly ever 1 or 3 (`androk: 240 swaps at …, refreshes after the last [1, 2, 3, 4, more]`).
`CA_FRAME_RATE_POLICY=2` turns that off (1 turns it on, on any device); the app sets it for iOS 27
(`ENV_27` in `rust/src/ios.rs`). `CA_PRINT_FRAME_RATE_ARBITRATION=1` prints the rates asked for.

## Render quality

- iOS takes whole scales only. 1.5 leaves parts of it at 3 and the interface falls apart; 0.5 becomes 0 and SpringBoard ends.
- 1x works on iOS 18.7.2. iOS 27 lays its screen out for 2x all the same, too large for the panel, so it is not offered there.
- "No liquid glass" is iOS's own Reduce Transparency. With it iOS 27 ran smoothly on the Poco F7.
- `CA_FORCE_TRIPLE_BUFFERED_LATENCY=1` did no harm in the CI, but showed no gain either. It is not set.
