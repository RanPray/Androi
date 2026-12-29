> [!IMPORTANT]
> **Still on 0.3? Update to 0.4.** Install it over 0.3: iOS, your apps and settings stay. The first start of iOS can take a few minutes longer.

**0.4 is the version that brings Androi to more phones.** iOS starts on phones where 0.3 stopped, MediaTek phones with a Mali GPU get a driver, and iOS 27.3 runs more smoothly. Most of it began with your reports. Thank you!

### 0.3 or 0.4?

| | 0.3 | 0.4 |
| --- | --- | --- |
| MediaTek phones like the Helio G99 | the CPU drew iOS | drawn by the GPU, with PanVK |
| iOS 27.3 on older processors | exit code 132 | starts |
| iOS 27.3 without pointer authentication | exit code 139 | starts |
| Android 12 and older | could stop with exit code 134 | fixed |
| Safari on older processors | loaded forever | opens pages |
| Animated wallpapers | no | yes, with a search and previews |
| Sileo on iOS 27.3 | no | yes |
| Locking the screen again and again | the picture could freeze | fixed |
| Exynos 990 phones | not handled | support added, still looking for a tester |
| iOS's home bar on Samsung phones | too close to One UI's own swipe | raised |

If 0.3 did not work on your phone, please try again with 0.4.

### Which phones gain the most?

| Your phone | What 0.4 does for it |
| --- | --- |
| MediaTek with a Mali GPU (Helio G99 and similar) | The GPU draws iOS, icons and labels are complete, the flashlight no longer turns the screen pink |
| Snapdragon 6 Gen 3 (Adreno 710) | iOS 27.3 starts, and the black blocks are gone |
| Snapdragon with Turnip (Adreno 7xx and 8xx) | A clean Dynamic Island, labels without boxes, shapes without missing parts |
| Older processors (Snapdragon 720G and similar) | iOS 27.3 starts and Safari opens pages |
| Phones without pointer authentication | iOS 27.3 starts |
| Android 12 and older | Androi starts iOS without exit code 134 |
| Samsung with One UI | iOS's home bar is clear of Android's own swipe up |

### New

- **Animated wallpapers.** *Settings › Wallpapers* searches, downloads and applies `.tendies` wallpapers, with previews, on iOS 18.7.2 and iOS 27.3. *Import tendies* takes a file of your own. Stop iOS before you apply one, or see it at the next start.
- **A GPU driver for Mali phones.** Androi brings PanVK, so phones like the Helio G99 can draw iOS with the GPU. *Auto* chooses it where the phone's own driver cannot do enough; *Settings › Driver* picks it by hand (#9, asked for by @Cryztalic).
- **Sileo and tweak support on iOS 27.3.** Before, they were for iOS 18 only.
- **Camera with the CPU renderer**, on phones whose GPU driver can be used for it (#18, asked for by @easyvpn848-star).
- **Raise the home bar** (*Settings*): iOS ends a little above the bottom, clear of Android's own swipe up, with a thin black strip under it. Rather have the full screen? Switch it off and start iOS again. On by default on Samsung phones (#13, asked for by @omasianwhite-droid).
- **Drivers to choose from.** *Settings › Driver* has *Auto*, the phone's own, Turnip, PanVK and one you import. *Auto* is right for most phones.
- The start page offers the iOS version that is not installed yet, with its own download.

### Fixed: iOS did not start

- iOS 27.3 stopped with exit code 132 on processors without newer instructions, such as the Snapdragon 6 Gen 3 (#7, thanks @stanleykan22-hash).
- iOS 27.3 stopped on phones without pointer authentication (#14, thanks @Aamiirr).
- Androi stopped with exit code 134 on Android 12 and older, before iOS began (#12, thanks @Kyot4ro).
- Import IPSW refused a good file because of its name. It goes by the file's size now (#2, thanks @killuaxiaomi-lang).
- Phones with an Exynos 990 have cores that iOS cannot run on (Galaxy S20 and Note 20 series). Androi keeps off them now. Nobody has confirmed this on such a phone yet, so a report helps.
- iOS 18.7.2 stopped with exit code 139 when it had been closed during its very first start. 0.4 prevents that. An iOS that is already damaged this way must be prepared once more, from the start: Androi says so and offers it. It needs the firmware file for that, so download it again if you deleted it.

### Fixed: while iOS runs

- Safari loaded forever on older processors, because the process that draws pages crashed (#6, thanks @Kauanzinho208).
- The picture froze after the screen was locked and unlocked a few times.
- Black blocks on the screen on the Snapdragon 6 Gen 3 (Adreno 710). A tester confirmed that they are gone.
- The flashlight turned the screen pink on Mali phones.
- With the Turnip driver, the Dynamic Island flickered, labels had boxes behind them and shapes lost parts.
- With PanVK, icons and labels lost their middle or had the wrong colors.
- iOS could stand still while it waited for the GPU.
- The boot screen stays until iOS shows its own picture, and its error messages are no longer cut off.
- The back swipe from the side edges stays inside iOS (#9, thanks @Cryztalic).

### Faster

- Touches and pictures take a shorter way through Androi's kernel.
- iOS and the GPU share memory instead of sending messages for every call.
- Faster shaders and lighter drawing, from iDroid's newest GPU work.
- The screen has the fast cores. Background work stays on the slower ones, also on phones that do not let apps choose, like many with a Helio G99.
- Mali phones like the Helio G99, and iOS 27.3 on the Snapdragon 6 Gen 3, run at up to 60 Hz: steadier than a higher rate they cannot keep.
- iOS 27.3: widgets and wallpapers get enough time to appear. Before, iOS ended them and began again, many times.

On a Poco F7, iOS 27.3 went from about 39 to 55 frames a second between two test builds of 0.4. The last changes came after that and are not measured yet.

### How to update

1. Stop iOS in Androi if it is running.
2. Download **Androi.apk** at the bottom of this page and open it. Android asks whether to update: choose *Update*. Do not uninstall 0.3 first, or iOS and your apps in it are gone.
3. Open Androi and start iOS as before. There is no need to import the IPSW again, unless Androi says that this iOS is damaged.

New here? Follow the steps in the [README](https://github.com/RanPray/Androi#readme).

### After you update

1. Start iOS once and give it a few minutes. It prepares some parts again, and widgets and wallpapers fill in slowly the first time.
2. Not smooth? *Settings › Rendering quality*: **2×** is lighter than 3×. On iOS 27.3 take **2× · no liquid glass**. *Refresh rate* at 60 Hz also helps.
3. On a phone that is not among the fastest, iOS 18.7.2 is the better choice. Both versions can be installed side by side.
4. Android closes iOS after a moment (exit code 137)? Lift its limit on background processes: the setup page shows how.
5. Something is wrong? *Settings › Share logs* makes a ZIP. Attach it to an [issue](https://github.com/RanPray/Androi/issues) with your phone's name.

### Phones used by testers

| Phone | Chip |
| --- | --- |
| Poco F7 | Snapdragon 8s Gen 4 |
| Redmi Note 9 Pro | Snapdragon 720G |
| Infinix Note 30 4G | Helio G99 |
| Samsung Galaxy A24 | Helio G99 |
| Redmi Note 14 4G | Helio G99 Ultra |
| Tecno Pova 6 | Helio G99 Ultimate |
| Samsung Galaxy A36 5G | Snapdragon 6 Gen 3 |

Your phone is not here? It may still work: see if the checks on the setup page pass.

### Known issues

- **Helio G99:** iOS runs, but slowly with the GPU. If the CPU renderer is faster on your phone, use *Settings › Renderer › CPU*. Safari's pages stay white there.
- **Moto G54 and other PowerVR phones:** the CPU draws iOS, so Safari and the camera do not work. Planned for 0.5.
- **iOS 27.3** needs more of the phone than iOS 18.7.2, and its first minutes are slower. *Settings › Rendering quality › 2× · no liquid glass* helps.
- iOS 27.3: videos recorded with the camera have problems with the microphone. Planned for 0.5.
- Swiping up at the very bottom can leave Androi, because Android keeps that gesture (#9). *Raise the home bar* helps.
- The App Store says "Cannot Connect" (#3). Apple Account, iCloud, iMessage and FaceTime cannot sign in.
- Import IPA only takes apps that are not encrypted.
- Passcode and Face ID cannot be turned on. No Bluetooth, calls or SMS in iOS.

### Questions

**iOS 18.7.2 or iOS 27.3?** iOS 18.7.2 is lighter and the better first choice. iOS 27.3 is newer, has Liquid Glass and wants a fast phone. You can have both.

**Is root needed?** No.

**Do my iOS apps and photos survive the update?** Yes, as long as you install over 0.3.

**Why is the first start slow?** iOS prepares its parts once, and the GPU's shaders are made while you use it. The second start is faster.

**Which driver should I take?** Leave it on *Auto*. Try another one only when the picture is wrong, and tell us which one helped.

**Can I use my Apple Account?** No, signing in does not work.

### Next: 0.5

iPadOS for tablets, more iOS versions, PowerVR phones, and video with sound on iOS 27.

### Thanks

For reports, logs and ideas on GitHub:

- @killuaxiaomi-lang: Import IPSW refused a good file (#2)
- @Kauanzinho208: Safari on the Moto G54 and G84, with logs of both (#6)
- @stanleykan22-hash: exit code 132 on iOS 27.3 (#7)
- @Cryztalic: PanVK for the Helio G99, and the gestures (#9)
- @Kyot4ro: logs from Android 12 (#12)
- @omasianwhite-droid: a test and the home bar (#13)
- @Aamiirr: iOS 27.3 on the Poco X3 Pro (#14)
- @easyvpn848-star: four reports about the Tecno Pova 6 (#15, #16, #17, #18)
- @hydrexe and @orreip-cmd: Safari's internet and the App Store (#1, #3)

And everyone in the Telegram group who installed one test build after another and sent logs.

Androi builds on the work of others: [iDroid](https://github.com/tiann/iDroid), whose GPU path and many findings are in here, Mesa (Turnip and PanVK), ElleKit and Sileo. The wallpapers come from the users of [cowabun.ga](https://cowabun.ga).

### Install

Download **Androi.apk** below and open it. Steps and requirements are in the [README](https://github.com/RanPray/Androi#readme).

**Full changelog**: https://github.com/RanPray/Androi/compare/v0.3...v0.4
