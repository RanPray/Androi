# Install Androi

Androi runs iOS inside an Android app. This page takes you from the APK to the first start.

> iOS boots to its Home Screen on the phone Androi is made on, a Poco F7. Other phones are untested.
> See [What works](../README.md#what-works) for what works.

## 1. Get the APK

1. Open the [latest release](../../../releases/latest) and download `Androi.apk` under **Assets**.
2. Open it on the phone. Allow installs from your browser or file manager when Android asks.

Only arm64 phones are supported (`arm64-v8a`). Newer builds between two releases are in the
[Actions tab](../../../actions): the artifact `Androi-apk-<commit>` of a green run is a ZIP with `Androi.apk` inside.

## 2. Setup

The setup has four pages.

1. **Welcome.**
2. **Check your phone.** CPU, LSE atomics, pointer authentication (PAC), RAM, free storage, kernel
   and GPU. Green means it fits, yellow means it works with limits, red means it cannot run iOS.
   Details in [Phones](phones.md).
3. **Background processes.** iOS runs as many processes. Android may stop them.
   - Android 14 and newer: *Developer options › Disable child process restrictions*. The buttons
     open About phone, where 7 taps on the build number show Developer options, and Developer options.
   - Android 12 and 13: run the ADB commands that the page shows, once, from a computer.
4. **Firmware.** Download it or import it (next section).

**Settings › Run setup again** opens the setup later.

## 3. Get the firmware

Androi uses iOS 18.7.2 (`22H124`) for the iPhone XR, 8.68 GB, or iOS 27.3 (`24C69`) for the iPhone 18 Pro, 14.1 GB. Androi contains no Apple software.

### Download

Tap **Download** on the card of the iOS you want. The file comes straight from Apple (`updates.cdn-apple.com`).

- It keeps going in the background, with a notification.
- **Stop** pauses it and keeps every byte. No question is asked.
- **Resume** goes on from the same byte. It does not start again at 0%.
- **Cancel** deletes the partial file, after a question.
- A broken connection is retried every 15 seconds.

Use Wi-Fi. Keep at least 50 GB free.

### Import

Tap **Import IPSW** and pick `iPhone11,8_18.7.2_22H124_Restore.ipsw` for iOS 18.7.2, or the file of iOS 27.3
([link and size](firmware.md)). Androi checks the name and the exact size. The two stand beside each other: with
both, the start page has **Change**. If a firmware is already there, Androi asks before it replaces
it, and only after you picked a file.

## 4. Prepare iOS

Tap **Prepare iOS** on the firmware card. Androi:

1. unpacks the restore ramdisk (a small iOS system),
2. decrypts the system image (AEA),
3. unpacks the root filesystem (APFS, about 210,000 files),
4. unpacks the SystemOS and AppOS cryptexes.

It takes about 8 minutes on a Poco F7 (459 s) and needs about 20 GB. It uses under 100 MB of RAM. The card shows one bar for all four steps and the time left.
It goes on behind other apps and with the screen off, with a notification. The decryption key is fetched from Apple once.

More in [Firmware](firmware.md).

## 5. Start iOS

Tap **Start iOS** on Home. The boot screen shows a logo and the time since the start, then iOS's Lock
Screen. Swipe up from the bottom to unlock, and again to leave an app. The volume keys belong to iOS
while it is on screen. To change Androi's settings while iOS runs, hold the Androi icon and tap
**Settings**. When iOS ends, Androi shows its last lines with **Back** and **Share logs**.

## Updating

Androi asks GitHub for a newer release at its start and once a day, and tells you with a dialog and a
notification. **Settings › Check for updates** asks at once. **Download** opens the release's page.
Install the new APK over the old one: iOS, your apps and settings stay.

If Android says that the app is *not installed* or that it *conflicts with an existing package*, the
two APKs have different signatures: the test builds before release 0.1 each had their own. Uninstall
Androi once, which removes iOS too, and install the new one.

## Something went wrong

**Settings › Share logs** makes one ZIP with every log. See [Troubleshooting](troubleshooting.md).
