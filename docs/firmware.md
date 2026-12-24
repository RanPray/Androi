# The iOS firmware

Androi's first firmware is iOS 18.7.2 for the iPhone XR. Androi never ships it: the app downloads
it from Apple, or you import your own copy.

| | |
| --- | --- |
| Device | iPhone XR (`iPhone11,8`, Apple A12, arm64e) |
| iOS | 18.7.2, build `22H124`, released 2025-11-05 |
| File | `iPhone11,8_18.7.2_22H124_Restore.ipsw` |
| Size | 8,683,872,901 bytes |
| SHA-256 | `5c0d2aed5451fa1871a1b2822eeedcbc323a082d616b8453dfebb99edf5caecb` |
| URL | `https://updates.cdn-apple.com/2025FallFCS/fullrestores/089-20598/F931AA9E-D08B-48D9-BA00-E52F26A230D2/iPhone11,8_18.7.2_22H124_Restore.ipsw` |

Apple no longer signs this build. That only matters for restoring a real iPhone; Androi does not
need a signature.

## iOS 27.3

| | |
| --- | --- |
| Device | iPhone 18 Pro (`iPhone19,2`) |
| iOS | 27.3, build `24C69` |
| File | `iPhone19,2,iPhone19,3,iPhone19,7_27.3_24C69_Restore.ipsw` |
| Size | 14,086,689,919 bytes |
| URL | `https://updates.cdn-apple.com/2026FallFCS/4c230496-5bab-4de7-ba87-8c403bec5394/iPhone19,2,iPhone19,3,iPhone19,7_27.3_24C69_Restore.ipsw` |

Tap **Download** on its card on the start page, or import your own copy. **Change** picks the iOS that starts.

## Why the iPhone XR

- The A12 is arm64e, like every iPhone since. Code built for it runs on arm64 Android CPUs.
- iOS 18 is lighter than newer iOS. That helps phones with 4–6 GB of RAM.
- [Bergamota](https://github.com/ry-diffusion/Bergamota) boots the same device's iOS 18 userland on
  a Poco F1, with Apple's XNU kernel. Its notes on this firmware guide Androi.

## The download

`DownloadService` is a foreground service. It writes `firmware.ipsw.part` in the app's download
folder and asks the server for the rest with an HTTP `Range` header. So **Stop** and **Resume** keep
every byte. When the size is right, the file is renamed to `firmware.ipsw`. Network errors are
retried every 15 seconds, up to 40 times.

## What is inside the IPSW

An IPSW is a ZIP64 archive. Androi reads four members of `22H124`:

| Member | What | Format |
| --- | --- | --- |
| `043-81325-026.dmg` | Restore ramdisk: a small, whole iOS userland (dyld, launchd, `/bin`, `/usr/bin`) | IM4P wrapping a raw APFS image |
| `043-81469-025.dmg.aea` | Root filesystem (OS) | AEA-encrypted APFS image |
| `043-82189-026.dmg.aea` | SystemOS cryptex: the dyld shared cache and most frameworks | AEA-encrypted APFS image |
| `043-81658-026.dmg` | AppOS cryptex: built-in apps | raw APFS image |

## Preparation

**Prepare iOS** runs these steps on the phone. Each member is streamed; the ZIP CRC-32 of every
member is checked.

1. **Ramdisk.** Find the APFS payload in the IM4P header and extract it to `ios/ramdisk`.
2. **Decrypt.** AEA (Apple Encrypted Archive, profile 1). The archive's metadata names a key URL on
   Apple's servers. Androi fetches the P-256 private key (PEM) from it once and keeps it in
   `ios/keys/`. The key opens the archive key with HPKE. Each segment is then checked with
   HMAC-SHA256, decrypted with AES-256-CTR and decompressed (LZFSE or zlib).
3. **System.** Extract the root APFS volume to `ios/root`.
4. **Cryptexes.** `/System/Cryptexes/OS` and `App` are links to
   `/private/preboot/Cryptexes/OS` and `App`. The cryptexes are extracted there.

Everything is built in a `.part` folder and renamed when it is complete. A failed run leaves no
half-made system. The marker `ios/prepared` holds the build number.

### The APFS reader

`rust/src/prep/apfs.rs` reads APFS without mounting it, so it needs no root:

- container superblock and checkpoint, object map, file-system tree, extent tree;
- sealed volumes (hashed tree nodes, as in signed system volumes);
- compressed files (decmpfs): zlib, LZVN, LZFSE and LZBITMAP, inline or in the resource fork;
- links, symbolic links, file modes.

### Measured on a computer

| | |
| --- | --- |
| Ramdisk | 684 MB, 1,181 files, 2.2 s |
| Whole preparation | 18 GB, 213,666 files, 244 s |
| Peak memory | 95 MB |

On a Poco F7 (Snapdragon 8s Gen 4) the whole preparation took 459 s. The progress bar weighs each
step by its time there, and the time left is worked out from the time so far.

## Other firmware

Other iOS versions and iPadOS are part 6 of the [roadmap](roadmap.md). Each needs androk to match
its kernel interface.
