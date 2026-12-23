#!/usr/bin/env python3
"""Holds memory so that only MB of it stay available: a phone with little left, for the UI test.

    sudo tools/balloon.py MB

It locks its pages (the kernel cannot swap them out) and stays until it is killed. "ready" comes once it holds them."""
import ctypes
import mmap
import sys
import time


def available():
    return next(int(l.split()[1]) for l in open("/proc/meminfo") if l.startswith("MemAvailable")) // 1024


libc, held = ctypes.CDLL(None, use_errno=True), []
while (more := min(256, available() - int(sys.argv[1]))) > 0:
    m = mmap.mmap(-1, more << 20)
    if libc.mlock(ctypes.c_void_p(ctypes.addressof(ctypes.c_char.from_buffer(m))), ctypes.c_size_t(more << 20)):
        sys.exit(f"mlock: error {ctypes.get_errno()}")
    held.append(m)
print(f"ready: holds {sum(len(m) for m in held) >> 20} MB, {available()} MB available", flush=True)
while True:
    time.sleep(3600)
