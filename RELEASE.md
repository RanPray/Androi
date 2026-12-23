> [!NOTE]
> Installed a test build before? Android then says *App not installed*. Uninstall the old Androi first; this also deletes its iOS and firmware. From 0.1 on, updates install over the old version and keep iOS.

### New

- iOS 18.7.2 boots to the Lock Screen and Home Screen, drawn by the phone's GPU at 30, 60 or 120 Hz.
- Internet, sound, camera photos, flashlight, and your own photo as wallpaper.
- Import IPA, Sileo, and tweaks with ElleKit.
- Turnip is included, and you can import another GPU driver.
- Androi looks for updates and tells you. 0.2 will be its first real one.

### Fixed

- Boot stuck at the Apple logo or in iOS's setup.
- Lag and freezes on the Home Screen and in apps.
- Apps closed right after they opened.
- The keyboard did not type, and its emoji key closed the app.
- The volume keys changed Android's volume, not iOS's.
- iOS's battery level did not follow the phone's.
- Camera crashed, and later showed a black picture.
- Safari did not load pages.
- The Files app crashed.

### Known issues

- The App Store says "Cannot Connect". Apple Account, iCloud, iMessage and FaceTime cannot sign in.
- The microphone does not work on the Poco F7 yet.
- Video recording does not work: its timer stays at 0.
- Photos are taken without the flash.
- Files does not show a new folder.
- Passcode and Face ID cannot be turned on.
- The Weather and News widgets stay empty.
- No Bluetooth, calls or SMS in iOS.
- Import IPA only takes apps that are not encrypted.
- Tested only on the Poco F7. Other phones may have more problems, above all without an Adreno GPU.

### Install

Download **Androi.apk** below and open it. On Android 14 and newer, turn on *Developer options › Disable child process restrictions* before you start iOS. Without it Android stops iOS after a minute or two (*exit code 137*). Steps and requirements are in the [README](https://github.com/RanPray/Androi#readme).
