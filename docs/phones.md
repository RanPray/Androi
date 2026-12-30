# Phones that can run iOS with Androi

Androi runs iOS code on the phone's own CPU. There is no CPU emulation. So the phone needs an arm64
CPU, enough RAM and a recent enough kernel. The **Device** screen checks all of this.

## Requirements

| | Needed | Recommended |
| --- | --- | --- |
| CPU | arm64 with LSE atomics (ARMv8.1 or newer) | with PAC too |
| RAM | 4 GB | 6–8 GB or more |
| Free storage | 50 GB | 64 GB |
| Kernel | Linux 4.19; 5.13 on CPUs with PAC | 5.15 or newer |
| GPU | none (CPU drawing) | Vulkan, Android 11+ |
| Android | 9 (API 28) | 12 or newer |

## RAM

| RAM | Result |
| --- | --- |
| 2–3 GB | Cannot run iOS. |
| 4 GB | Saver mode: smaller iOS screen, fewer background daemons. |
| 6 GB | Recommended. |
| 8 GB and more | Recommended; room for more iOS apps at once. |

Androi reads the RAM as the phone's marketing size: a "4 GB" phone shows about 3.6 GB to Linux.

## CPU

| Kind | Examples | Mode |
| --- | --- | --- |
| ARMv8.2+ with LSE and PAC | Snapdragon 8 Elite, 8 Gen 1–3, 8s Gen 3–4, 7+ Gen 2–3, 7 Gen 1–3; Dimensity 9000, 9200 | Native |
| ARMv8.2+ with LSE, no PAC | Snapdragon 888, 865, 855, 845, 778G, 750G, 730, 695, 480; Helio G85, G90T, G99; Dimensity 700, 1080, 8100 | Native; PAC instructions are rewritten |
| ARMv8.0, no LSE | Snapdragon 680, 665, 662, 460; Helio G35, G37 | **Cannot run iOS yet**: its atomics are missing |

The iPhone XR firmware is built for the Apple A12 (arm64e). It uses LSE atomics and pointer
authentication. androk rewrites the pointer authentication where the CPU lacks it, but not the atomics. Chip names come from the SoC model; the check
itself reads the CPU features from `AT_HWCAP`, so an unknown chip is still checked correctly.

## GPU

| GPU | Chips | Driver |
| --- | --- | --- |
| Adreno | Snapdragon | The phone's own or Turnip. The best tested. On the Adreno 710 (Snapdragon 6 Gen 3) there can be black blocks |
| Mali | MediaTek Helio G and Dimensity, Exynos, Google Tensor | The phone's own where it can do enough, else PanVK. Tested on the Helio G99 (Mali-G57); others little or not at all. On a Mali-G52 (Helio G70 to G92) neither was enough in the one test so far: the CPU draws iOS there |
| PowerVR | some MediaTek Dimensity, such as the Moto G54's | None yet: the CPU draws iOS, without Safari's pages and the camera. Planned for 0.5 |

**Settings › Driver** picks one by hand; **Auto** tries them in order.

## Kernel

- CPUs without PAC: Linux 4.19 or newer.
- CPUs with PAC: the kernel must let androk turn the PAC keys off (`PR_PAC_SET_ENABLED_KEYS`,
  Linux 5.13+, also in many 5.10 GKI kernels). Androi tests this directly.
- If Android hides the kernel version, Androi does not count it against the phone.

## Examples

| Phone | Chip | RAM | Expected |
| --- | --- | --- | --- |
| Poco F7 | Snapdragon 8s Gen 4 | 12 GB | Native, all green |
| Oppo Reno 14 F | Snapdragon 6 Gen 1 | 12 GB | Native, no PAC |
| Poco F5 | Snapdragon 7+ Gen 2 | 8 GB | Native, all green |
| Redmi Note 12 | Snapdragon 685/680 | 4–8 GB | Cannot run iOS yet |
| Redmi Note 9 Pro | Snapdragon 720G | 6 GB | Native, no PAC |
| Samsung Galaxy A24, Infinix Note 30 4G | Helio G99 | 6–8 GB | Native, no PAC, with PanVK |
| Poco F1 | Snapdragon 845 | 6 GB | Native |

The Poco F7 is a full test result: iOS runs there at about 120 fps. On the Oppo Reno 14 F it reaches the Home Screen, with
up to 40 fps and drops to about 10. On the Poco F5 the check is green, the preparation took
454 s and iOS starts; its Home Screen is not confirmed yet. The Redmi Note 9 Pro runs iOS 27.3 and the Helio G99 phones iOS 18.7.2 for
testers, the latter slower than the Snapdragons above. The others follow from the rules above.

## Not supported

- 32-bit phones and 32-bit-only Android (`armeabi-v7a`).
- x86 and x86_64 phones, tablets and emulators.
- Phones with 2 or 3 GB of RAM.
