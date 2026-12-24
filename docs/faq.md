# FAQ

### What is Androi?

An Android app that aims to run Apple's iOS on Android phones. It runs the iOS system on the phone's
own CPU and replaces only the kernel, with its own kernel, androk.

### Does iOS boot today?

Yes, to its Home Screen. On a Poco F7 it unlocks, opens its own apps and follows the finger at up to
120 Hz. Phones other than that one are untested. The first start after "Prepare iOS" takes longer
than the later ones. What is missing is in the [README](../README.md#what-works).

### Is it an emulator?

No. There is no CPU emulation and no virtual machine. iOS code is arm64 code and runs directly on
the phone's arm64 CPU. Only the kernel calls are translated. On CPUs without pointer
authentication a few instructions are rewritten. CPUs without LSE atomics (ARMv8.0) cannot run iOS yet.

### Does it need root?

No. Everything runs inside the app as normal Linux processes.

### Which phones work?

arm64 phones with at least 4 GB of RAM and 50 GB free. 6–8 GB is recommended. See
[Phones](phones.md).

### Which iOS version?

iOS 18.7.2 (`22H124`) for the iPhone XR and iOS 27.3 (`24C69`) for the iPhone 18 Pro. iPadOS is planned for 0.4.

### Is the firmware included?

No. Androi contains no Apple software. The app downloads the firmware from Apple's own servers, or
you import a copy you have. iOS is Apple's software, used under Apple's license.

### How big is it?

The firmware is 8.68 GB. The prepared system is about 20 GB. Keep 50 GB free.

### Can I use the App Store and iCloud?

No. The App Store opens and says "Cannot Connect": its servers ask for a token that only a real device's
chip can make. Its apps are encrypted for such a chip too. Androi does not break that protection. Signing
in to an Apple Account, and with it iCloud, iMessage and FaceTime, needs the same proof, and Androi does
not pretend to be a real, signed iPhone.

### Can I install other apps?

Yes, IPA files that are not encrypted, with **Settings › Import IPA**: the ones open source projects
publish themselves, such as PPSSPP, VLC, iSH, RetroArch, UTM SE, Feather and LiveContainer, which
every build imports and opens in CI. No signing is needed.

### Does it have Sileo and tweaks?

**Settings › Sileo and bootstrap** installs Procursus's rootless tools, Sileo, ElleKit, which loads
tweaks, and PreferenceLoader, which gives them their pages in iOS's Settings. **Enable tweak injection** loads the tweaks into iOS at its next start. They must be
rootless tweaks for iOS 18. A tweak that ends the Home Screen again and again puts ElleKit into its
safe mode; switching the injection off starts iOS without any.

### Does iOS's passcode work?

No: **Turn Passcode On** does nothing in iOS's Settings, and there is no Face ID. Your phone's own
lock protects Androi and iOS with it.

### What does the power button do?

While iOS is in front it is iOS's side button: iOS goes dark and locks together with the phone, and
wakes with it. You see iOS's Lock Screen first only if the phone has no screen lock of its own;
otherwise the phone's lock comes first, so Androi is no way around it. With Androi closed
or in the background, the button is Android's again.

### Will it be fast?

iOS code runs at the CPU's own speed. Graphics go from Metal to Vulkan, which costs some speed; the
refresh rate (30, 60 or 120 Hz), the rendering quality and the interface size are in Settings. Without Vulkan the CPU draws the screen, slowly.

### Can I have a Dynamic Island?

Yes: **Settings › Dynamic Island**. *With Live Activities* shows it only while an app uses it, *Always* draws the black pill all
the time, as iPhones with an island look. It applies the next time iOS starts.

### Battery?

Not measured yet. iOS runs many background daemons; 4 GB phones get a saver mode with fewer of them.

### Is it safe for my phone?

Androi is a normal app. It does not flash, root or change the system. iOS processes run with the
app's own permissions. To remove everything, uninstall Androi.

### Is it free?

Yes. Androi is free and open source under GPL-3.0.

### Is it related to iDroid or Bergamota?

No. Androi is its own project. It learns from both and reuses some of their code under their
licenses; see [Licenses](../README.md#licenses). It does not use iDroid's name or picture.

### Why the iPhone XR?

Its A12 chip is arm64e like every newer iPhone, iOS 18 is lighter than newer versions, and Bergamota
documented this firmware well. See [Firmware](firmware.md).
