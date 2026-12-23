#!/usr/bin/env python3
"""Boots iOS 27 under androk with the GPU's host and keeps pictures of its screen, for tools/ios27.sh.

ios27_boot.py <androk> <root> <out dir> <seconds>
"""
import os
import signal
import sys
import time

os.environ.setdefault("ANDROI_SCREEN", "1206x2622@3 island")
os.environ.setdefault("ANDROK_DUMP_FOR", "SpringBoard.app:120,backboardd:120,PosterBoard.app:120")
import ui_test as ui

os.makedirs(ui.OUT, exist_ok=True)
host, gpu = ui.gpu_host(1)
screen, t0, seen = ui.Screen(), time.monotonic(), 0
p = ui.boot(1, gpu)
def watch(until):
    global seen
    while time.monotonic() - t0 < until and p.poll() is None:
        time.sleep(20)
        if len(screen.changes) != seen:
            seen = len(screen.changes)
            screen.shot(f"screen-{time.monotonic() - t0:04.0f}")
        print(f"{time.monotonic() - t0:.0f} s: {seen} pictures, iOS {'runs' if p.poll() is None else 'ended'}, the GPU's host {'runs' if host and host.poll() is None else 'is not there'}", flush=True)


end = float(sys.argv[4])
watch(end * 0.7)
if host and host.poll() is None:
    host.send_signal(signal.SIGUSR1)  # its log tells where every client's work stands
if p.poll() is None:
    ui.step(screen, p, "unlock", 207, 892, 207, 300, quiet=30, limit=120)
    watch(end)
ui.stop(p)
os._exit(0)
