> [!IMPORTANT]
> **Still on 0.4? Update to 0.4.1.** Install it over 0.4: iOS, your apps and settings stay. The first start of iOS can take a few minutes longer.

**0.4.1 is the version that keeps going.** iOS no longer ends by itself after hours, YouTube plays, and apps come from a store inside iOS. Nearly all of it began with your reports and logs. Thank you!

### Snapdragon or MediaTek?

- **Snapdragon: stable.** This is what we recommend for daily use. One open problem on the Snapdragon 720G is under *Known issues*.
- **MediaTek: not stable yet.** iOS starts and apps run, but expect lag, green pictures and an app that closes now and then. We are still working on it.

### 0.4 or 0.4.1?

| | 0.4 | 0.4.1 |
| --- | --- | --- |
| iOS left on for hours | ended by itself after about 5 hours | keeps running * |
| YouTube | loaded forever | plays, with sound |
| Installing apps | Import IPA only | Androi Store inside iOS, with search |
| Sound at normal volume | too quiet | as loud as Android's * |
| Live Photos | no | yes |
| Deleting a prepared iOS | not in the app | *Settings › Remove iOS* |
| Home bar | raised or not | choose the height, with a preview |
| Icons on the Snapdragon 720G | had notches | fixed |

\* Fixed in our own tests. No tester has confirmed it yet.

### New

- **Androi Store.** An app inside iOS that finds and installs IPAs. It has a search, follows iOS's language, and takes a server of your own.
- **Live Photos** in iOS's Camera, with their three seconds of film.
- **Remove iOS** in *Settings › Firmware* deletes an iOS that is already prepared, with its apps, photos and settings, and frees its space. Choose the version first, and stop iOS. *Remove firmware* still deletes only the downloaded file.
- **0.5× in iOS 27.3's Camera**, on phones that have an ultra wide lens. iOS always writes 0.5, also when your phone calls it 0.6. \*
- **Navigation page** in *Settings*: choose how high iOS's home bar sits and see it before you start iOS (#17, asked for by @easyvpn848-star).
- **iOS's brightness slider works on iOS 27.3.** It sets the brightness of iOS's window. On iOS 18.7.2 it is off.
- **Frame generation** on Adreno GPUs, off at first. It draws pictures between the real ones. The edges can flicker, and a phone that is already busy gets slower.
- iOS 27.3 has a refresh rate of its own in *Settings*.

### Fixed: iOS stopped or stood still

- iOS ended by itself after hours, 4.8 of them on a Redmi Note 9 Pro. Each program that closed left some of iOS's message ports behind, until none was free. \*
- iOS 27.3's screen could stand still for good when a picture was shown twice.
- iOS 27.3's wallpaper could stop the screen while iOS put it to sleep.
- Camera and other apps could hang while they opened.
- When the GPU's driver loses the device, its host starts again.

### Fixed: apps

- YouTube loaded forever. It plays now, seen on a Poco F7.
- Chrome did not start (#19, thanks @Seregaosm66pon).
- Screen recordings are saved to Photos.
- AssistiveTouch rotates the screen, and its Home button is there. \*
- Apps that draw with OpenGL ES find their driver.

### Fixed: picture and sound

- iOS was too quiet at normal volume. Its volume counted twice, and the sound was tuned for the iPhone's own speaker. \*
- Icons had notches on the Redmi Note 9 Pro.
- Black blocks on the screen of the Snapdragon 6 Gen 3 (Adreno 710), such as the Galaxy A36 5G.
- Drawing faults on GPUs that read their own picture while they draw (#20, thanks @Seregaosm66pon). \*
- Live Photos and the first picture of some videos were green. \*
- The Calendar widget could turn black for a while.

### Faster

- iOS 27.3 runs at 60 Hz at most on older Adreno GPUs, such as the 618 in the Snapdragon 720G.
- Mali phones no longer copy every shared buffer.
- The keyboard and the Home Screen come back from Android's swap before you need them.
- Idle daemons no longer end and start in circles.

### Settings

- Chips of MediaTek's MT6769 family have their own names. The Helio G91 Ultra in a Redmi 13 was shown as a Helio G85.
- *Share logs* tells why Android ended the app.

### After you update

1. Start iOS once and give it a few minutes. It prepares some parts again, and widgets and wallpapers fill in slowly the first time.
2. Not smooth? Set *Refresh rate* to 60 Hz first. Then try *Rendering quality*: **2×** is lighter than 3×. On iOS 27.3 take **2× · no liquid glass**.
3. On a phone that is not among the fastest, iOS 18.7.2 is the better choice. Both versions can be installed side by side.
4. Android closes iOS after a moment (exit code 137)? Lift its limit on background processes: the setup page shows how.
5. Something is wrong? *Settings › Share logs* makes a ZIP. Attach it to an [issue](https://github.com/RanPray/Androi/issues) with your phone's name.

### Confirmed on a Redmi Note 9 Pro

Brightness, flashlight, Chrome, YouTube, screen recording, Camera, Live Photos, a smooth keyboard, saving photos and downloading files.

### Planned for 0.5

- Location
- CarPlay
- Bluetooth
- The region in the model number
- Kernel 4.14

### Phones used by testers

| Phone | Chip |
| --- | --- |
| Poco F7 | Snapdragon 8s Gen 4 |
| Redmi Note 9 Pro | Snapdragon 720G |
| Samsung Galaxy A36 5G | Snapdragon 6 Gen 3 |
| Poco X6 Pro | Dimensity 8300 Ultra |
| Infinix GT 30 Pro | Dimensity 8350 Ultimate |
| Redmi 13 | Helio G91 Ultra |

Your phone is not here? It may still work: see if the checks on the setup page pass.

### Known issues

- **Poco X6 Pro:** some pictures are still green, the keyboard can lag, frames drop at times, and YouTube can crash.
- **Redmi Note 9 Pro:** iOS 27.3's picture can freeze. Close iOS and start it again.
- **Infinix GT 30 Pro:** iOS 27.3 lags at 120 Hz. Choose 60 Hz.
- **Dimensity phones:** the screen can stand still for some seconds after a swipe.
- **Helio G99:** iOS runs, but slowly with the GPU. Safari's pages stay white with the CPU renderer.
- **iOS 27.3:** widgets can stay white, and the About page in Settings is sometimes empty.
- Weather shows no data. The App Store says "Cannot Connect" (#3). Apple Account, iCloud, iMessage and FaceTime cannot sign in.
- Only apps that are not encrypted can be installed.
- Location, CarPlay and Bluetooth do not work, and the model number has no region. They are planned for 0.5.
- Linux 4.14 and the Mali-G52 are not supported yet (#22).

### Experimental: Andarium

[Andarium](https://github.com/imxieyi/Kernarium), Android inside iOS, starts in Androi, but its screen stays black. It is here for those who like to try things. Please do not report the black screen.

### Thanks

For reports, logs and ideas on GitHub: @Seregaosm66pon (#19, #20, #21), @easyvpn848-star (#17, #18) and @omasianwhite-droid (#13).

And everyone in the Telegram group who installed one test build after another and sent logs.

Androi builds on the work of others: [iDroid](https://github.com/tiann/iDroid), whose GPU path and many findings are in here, Mesa (Turnip and PanVK), ElleKit and Sileo.

### Install

Download **Androi.apk** below and open it. Steps and requirements are in the [README](https://github.com/RanPray/Androi#readme).

**Full changelog**: https://github.com/RanPray/Androi/compare/v0.4...v0.4.1
