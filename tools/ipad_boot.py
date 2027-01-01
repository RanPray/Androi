#!/usr/bin/env python3
"""Boot the guest on lavapipe and capture the lock screen and Home Screen."""
import os
from pathlib import Path
import re
import subprocess
import time

import ui_test as ui


def home_visible(screen, shot, scale):
    ui.png(shot, screen.rows(min(scale, 2)))
    path = os.path.join(ui.OUT, f"{shot}.png")
    try:
        words = subprocess.check_output(["tesseract", path, "stdout", "--psm", "11"],
                                        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
                                        stderr=subprocess.DEVNULL, text=True, timeout=20).lower()
    except subprocess.TimeoutExpired:
        ui.say(f"OCR timed out for {shot}")
        return False
    apps = {"facetime", "files", "reminders", "maps", "camera", "books", "settings", "podcasts", "calendar"}
    return not re.search(r"press home|swipe up to open|enter passcode", words) and len(apps.intersection(words.split())) >= 2


def verify_install(guest, bundle, name):
    answer = Path(ui.ROOT) / "private/var/db/androi-inbox" / f"{bundle}.said"
    deadline = time.monotonic() + 90
    while guest.poll() is None and time.monotonic() < deadline:
        if answer.exists() and (status := answer.read_text().strip()):
            if status != "ok":
                raise SystemExit(f"iPadOS did not register {name}: {status}")
            ui.say(f"iPadOS registered {name}")
            return
        time.sleep(0.5)
    raise SystemExit(f"The iPadOS app installer did not answer for {name}")


def main():
    os.makedirs(ui.OUT, exist_ok=True)
    mode = os.environ["ANDROI_SCREEN"]
    pixels, settings = mode.split("@", 1)
    expected = tuple(map(int, pixels.split("x")))
    scale = int(settings.split()[0])
    ui.W, ui.H = (length / scale for length in expected)
    ui.BOOT_S = 720
    host, gpu = ui.gpu_host(1)
    if not gpu:
        raise SystemExit("The GPU host did not start")
    screen = ui.Screen()
    started = time.monotonic()
    guest = ui.boot(1, gpu)
    store = None
    try:
        store = subprocess.Popen(["rust/target/release/androi-ipa", "serve", ui.ROOT])
        if not ui.wait_ui(screen, guest, started):
            raise SystemExit("The guest never drew the Lock Screen")
        with screen.lock:
            actual = screen.frame[:2]
        if actual != expected:
            screen.shot("unexpected-size")
            raise SystemExit(f"The guest drew {actual}, expected {expected}")
        screen.shot("lock-screen")
        ui.CRASHES = ui.Crashes(os.path.join(ui.OUT, "boot1.log"))
        for attempt in range(6):
            if attempt % 2 == 0 and not mode.endswith(" duo"):
                screen.wake()
                ui.step(screen, guest, f"home-{attempt + 1}", 0, 0, key=0x40, quiet=6, limit=25)
            else:
                ui.step(screen, guest, f"home-{attempt + 1}", ui.W / 2, ui.H - 4, ui.W / 2, ui.H * 0.35, quiet=6, limit=25)
            if guest.poll() is None and screen.awake and home_visible(screen, "unlock-candidate", scale):
                os.replace(os.path.join(ui.OUT, "unlock-candidate.png"), os.path.join(ui.OUT, "home-screen.png"))
                if mode.endswith(" duo"):
                    screen.turn(3)
                    deadline = time.monotonic() + 90
                    while guest.poll() is None and time.monotonic() < deadline:
                        with screen.lock:
                            rotated = screen.frame[:2] == expected[::-1]
                        if rotated and home_visible(screen, "landscape-candidate", scale):
                            os.replace(os.path.join(ui.OUT, "landscape-candidate.png"), os.path.join(ui.OUT, "home-landscape.png"))
                            break
                        time.sleep(0.5)
                    else:
                        screen.shot("rotation-failed")
                        raise SystemExit("Duo Home Screen did not draw a landscape frame")
                if mode.endswith(" ipad"):
                    verify_install(guest, "com.androi.store", "Androi Store")
                    subprocess.run(["rust/target/release/androi-ipa", "test.ipa", ui.ROOT], check=True, timeout=60)
                    verify_install(guest, "com.androi.test", "the manually imported IPA")
                print(f"Interactive screen after {time.monotonic() - started:.1f}s; inspect home-screen.png", flush=True)
                return
        raise SystemExit("Home Screen app labels were not visible after unlock")
    finally:
        if store is not None and store.poll() is None:
            store.terminate()
            store.wait()
        # Guest daemons can leave launchd's process group; stop them before the next boot.
        ui.stop(guest)
        if host and host.poll() is None:
            host.kill()
            host.wait()


if __name__ == "__main__":
    main()
