#!/usr/bin/env python3
"""Boot the iPadOS guest on lavapipe and capture the lock screen and Home Screen."""
import os
import signal
import subprocess
import time

import ui_test as ui


def main():
    os.makedirs(ui.OUT, exist_ok=True)
    ui.W, ui.H = 810.0, 1080.0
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
            raise SystemExit("iPadOS never drew the Lock Screen")
        expected = tuple(map(int, os.environ["ANDROI_SCREEN"].split("@")[0].split("x")))
        with screen.lock:
            actual = screen.frame[:2]
        if actual != expected:
            screen.shot("unexpected-size")
            raise SystemExit(f"iPadOS drew {actual}, expected {expected}")
        screen.shot("lock-screen")
        ui.CRASHES = ui.Crashes(os.path.join(ui.OUT, "boot1.log"))
        for attempt in range(3):
            with screen.lock:
                before = screen.frame
            ui.step(screen, guest, f"home-{attempt + 1}", 0, 0, key=0x40, quiet=6, limit=25)
            with screen.lock:
                after = screen.frame
            if guest.poll() is None and screen.awake and after != before and screen.lit() > 0.03:
                screen.shot("home-screen")
                print(f"Interactive screen after {time.monotonic() - started:.1f}s; inspect home-screen.png", flush=True)
                return
        raise SystemExit("No lit frame change after the Home button")
    finally:
        if store is not None and store.poll() is None:
            store.terminate()
            store.wait()
        if guest.poll() is None:
            os.killpg(guest.pid, signal.SIGKILL)
        guest.wait()
        if host and host.poll() is None:
            host.kill()
            host.wait()


if __name__ == "__main__":
    main()
