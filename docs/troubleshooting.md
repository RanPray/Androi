# Troubleshooting

## Share logs

**Settings › Share logs** makes one ZIP and opens the share sheet. It holds:

| File | What |
| --- | --- |
| `device.txt` | The device check (chip, CPU features, RAM, storage, kernel), then a listing of Androi's data folder (names and sizes only) |
| `androi.log`, `androi.prev.log` | The app's log, this run and the previous one |
| `prep.log` | The firmware preparation |
| `androk.log` | The kernel: every system call it could not answer, crashes with registers |
| `logcat.txt` | Android's log for Androi |
| crash reports | iOS crash reports, when there are any |

The ZIP has no Apple files and no personal files. Attach it to an issue.

## The device check is red

- **RAM:** 2–3 GB phones cannot run iOS.
- **Storage:** free space until 50 GB are free, then tap **Check again**.
- **Kernel, PAC keys:** the kernel cannot turn off pointer authentication. A newer Android update
  may fix it.
- **Processor:** only arm64 phones can run iOS.

## The download stops

- Androi retries every 15 seconds. After 40 failures it stops; start it again from the firmware card.
- **Stop** and **Resume** keep what is downloaded. Only **Cancel** deletes it.
- Allow notifications. On Android 13+ the download notification needs it.
- Some phones stop background apps. Turn off battery optimisation for Androi.

## Import says the file is wrong

Androi checks the name and the exact size (8,683,872,901 bytes). A partly copied file, or another
iOS build, is refused. Download it again, or let Androi download it.

## Prepare iOS fails

- **Not enough space:** preparation needs about 20 GB on top of the firmware.
- **Key download failed:** the decryption key comes from Apple once. Check the connection and try
  again.
- **CRC error:** the firmware is damaged. Remove it and download it again.

A failed run leaves no half-made system. Tap **Prepare iOS** again.

## iOS ends, stops or closes an app

Hold the Androi icon, tap **Settings**, then **Share logs**: the ZIP can be made while iOS runs or
after it ended. `androk.log` has every crash and every call androk lacks. Say what you did and at
what time.

## Touch or pictures are slow

- **Settings › Refresh rate**: 60 or 30 Hz ask less of the phone.
- **Settings › Rendering quality › 2× · no blur** draws the fewest pixels and turns off iOS's blurs. A smaller **Interface size**
  draws fewer pixels too. Both apply the next time iOS starts.
- Free some RAM: with less than 2 GB available, Android moves iOS's memory to swap and everything waits for it. Close other
  apps before **Start iOS**.
- With root (Magisk, KernelSU, APatch): **Settings › Root › Fix lag and fps drops**. Some phones cut the CPU's clock to half while
  iOS runs, even when they are cool. **CPU may run at** on that page shows the limit now; if it stays low after switching on, the
  phone holds the clock somewhere Androi does not reach. Send the logs then.
- **Settings › Renderer** must be **GPU**. The CPU renderer is only for phones without Vulkan.
- On Adreno phones try the other **Driver**: the phone's own, or Turnip.

## "Android stopped iOS" or "exit code 137"

Android stopped it. iOS runs more than 100 processes, and Android 12 and newer allow an app only 32. Lift that
limit once, then tap **Start iOS** again. You do not need to prepare iOS again.

- Android 14+: *Developer options › Disable child process restrictions*. Developer options are hidden until you tap the
  build number in *About phone* 7 times (on Xiaomi phones the OS version).
- Android 12–13: run the ADB commands from the setup page once.

Builds after 0.1 check this limit: the **Device** page shows it, **Start iOS** warns about it, and **Show how** opens
the setup page with both ways.
