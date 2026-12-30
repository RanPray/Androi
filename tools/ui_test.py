#!/usr/bin/env python3
"""Boots iOS under androk without a phone, touches it and keeps what it shows.

ui_test.py <androk> <root> <out dir>

Frames and touches go over androk's panel socket (androk/src/panel.rs), as in the app. With
GPU_HOST=<gpu-host> (tools/gpu-linux) iOS draws through the app's GPU path on lavapipe, else on the
CPU. Each step gets a half-size PNG and a line in steps.txt: the delay from the finger's first
event to the first new picture, the pictures a second while things move, the longest standstill
between two of them, and when the last one came. Both renderers are slow, so compare runs with
each other, not with a phone. PERF=<perf> also tells which code ran while the pages moved
(perf-pages.txt), and records who slept, where, and who woke them (sched-*.txt.gz). The end of
steps.txt has the frame rates and crashes from androk's log.
"""
import array
import atexit
import collections
import cmath
import glob
import gzip
import json
import math
import os
import re
import select
import shutil
import signal
import socket
import struct
import subprocess
import sys
import threading
import time
import zlib

ANDROK, ROOT, OUT = sys.argv[1:4]
PANEL = os.path.abspath(os.path.join(OUT, "panel.sock"))
AUDIO = os.path.abspath(os.path.join(OUT, "audio.sock"))
CAMERA = os.path.abspath(os.path.join(OUT, "camera.sock"))
MIC = os.path.abspath(os.path.join(OUT, "mic"))
HAPTIC = os.path.abspath(os.path.join(OUT, "haptic.sock"))
W, H = 414.0, 896.0  # the XR's points: steps give positions in these
BOOT_S = 420  # with 1.9 GB of memory the Lock Screen takes 205 to 240 s


class Screen:
    """The newest frame, and when pictures changed (time.monotonic of each new one)."""

    def __init__(self):
        self.lock, self.frame, self.changes, self.sock, self.awake = threading.Lock(), None, [], None, True
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        while True:
            try:
                s = socket.socket(socket.AF_UNIX)
                s.connect(PANEL)
                self.sock = s
                f = s.makefile("rb", 1 << 20)
                while True:
                    magic, w, h, _ = struct.unpack("<4I", f.read(16))
                    if magic == 0x52534449:  # 'IDSR': a motion sensor, and how often iOS wants it
                        if w == 4:
                            self.awake = h == 1
                        say(f"sensor {w} every {h} us" if w != 4 else f"iOS's display is {'on' if self.awake else 'off'}")
                        continue
                    assert magic == 0x42464449, hex(magic)  # 'IDFB'
                    px = f.read(w * h * 4)
                    with self.lock:
                        if self.frame is None or px != self.frame[2]:
                            self.changes.append(time.monotonic())
                        self.frame = (w, h, px)
            except (OSError, struct.error):  # not there yet, or backboardd ended
                self.sock = None
                time.sleep(0.2)

    def lit(self):
        """The share of the picture that is not black: the Apple logo is about 2 %."""
        with self.lock:
            if self.frame is None:
                return 0.0
            g = self.frame[2][1::4 * 97]
        return sum(v > 24 for v in g) / len(g)

    def touch(self, phase, x, y):
        s = self.sock
        if s:
            try:
                s.sendall(struct.pack("<4s2I2f", b"IDTC", 0, phase, x / W, y / H))
            except OSError:
                pass

    def wake(self):
        """A dark display lights up at a touch, as the app does it: by the side button (0x30)."""
        for _ in range(3):
            if self.awake:
                return
            self.key(0x30, 1)
            time.sleep(0.08)
            self.key(0x30, 0)
            until = time.monotonic() + 8
            while not self.awake and time.monotonic() < until:
                time.sleep(0.1)
        time.sleep(1)

    def key(self, usage, down):
        """A button of the phone's side: its usage on the HID consumer page."""
        self.send(struct.pack("<4s2I2f", b"IDKY", 0x0C | usage << 16, down, 0, 0))

    def turn(self, way):
        """Which way up the phone is: 1 portrait, 3 on its left side, 4 on its right side."""
        self.send(struct.pack("<4sI3f", b"IDSN", 3, way, 0, 0))

    def tilt(self, seconds=3):
        """The phone's device motion as it is tilted to and fro."""
        for i in range(int(seconds * 50)):
            a = 0.25 * math.sin(i / 12)
            self.send(struct.pack("<4s10fI", b"IDDM", 0.6, math.sin(a / 2), 0, 0.8 * math.cos(a / 2), 0, 0.5 * math.cos(i / 12), 0, 0, 0, 0, 0))
            time.sleep(0.02)

    def send(self, record):
        if self.sock:
            try:
                self.sock.sendall(record)
            except OSError:
                pass

    def rows(self, every):
        """The picture now, as RGB rows of every so many pixels."""
        with self.lock:
            if self.frame is None:
                return []
            w, h, px = self.frame
        out = []
        for y in range(0, h - every + 1, every):
            r = px[y * w * 4:(y + 1) * w * 4]
            line = bytearray(w // every * 3)
            for c in range(3):
                line[c::3] = r[c::4 * every][:w // every]
            out.append(line)
        return out

    def shot(self, name):
        png(name, self.rows(1 if os.environ.get("DO") else 2))  # whole for the workflow's own steps: docs/images


def kept(n):
    """Every file of the Data volume but the apps, with its number, size and time: what a next start makes again has another number."""
    with open(os.path.join(OUT, f"boot{n}-files.txt"), "w") as f:
        for at, dirs, files in os.walk(f"{ROOT}/private/var"):
            dirs[:] = [d for d in dirs if d not in ("Bundle", "staged_system_apps")]
            for name in files:
                s = os.lstat(os.path.join(at, name))
                f.write(f"{s.st_ino} {s.st_size} {time.strftime('%H:%M:%S', time.gmtime(s.st_mtime))} {os.path.relpath(os.path.join(at, name), ROOT)}\n")


def png(name, rows):
    if not rows:
        return
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    with open(os.path.join(OUT, name + ".png"), "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">2I5B", len(rows[0]) // 3, len(rows), 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(b"".join(b"\0" + r for r in rows), 6)) + chunk(b"IEND", b""))


def say(l):
    print(l, flush=True)
    with open(os.path.join(OUT, "steps.txt"), "a") as f:
        f.write(l + "\n")


HOST = None  # the GPU host's process


def keep_gpu(n):
    """Starts the GPU host again where it ends, as the app does (rust/src/ios.rs, keep_gpu), and says how it ended."""
    global HOST
    for _ in range(5):
        p = HOST
        code = p.wait()
        if HOST is not p:
            return
        say(f"THE GPU HOST ENDED with {code}" + (" (signal)" if code < 0 else ""))
        HOST = gpu_host(n)[0]
        if not HOST:
            return


def gpu_host(n):
    """Starts the GPU host: its process and socket, or None without one."""
    exe = os.environ.get("GPU_HOST")
    if not exe or os.environ.get("NO_GPU") == "1": # as on a phone whose GPU the host refuses (Moto G54's PowerVR)
        return None, ""
    sock, log = os.path.abspath(os.path.join(OUT, "gpu.sock")), os.path.join(OUT, f"gpu-host{n}.log")
    f = open(log, "ab")
    began = f.tell()
    icd = glob.glob("/usr/share/vulkan/icd.d/lvp_icd*.json")
    vk = dict(VK_DRIVER_FILES=icd[0] if icd else "")
    # GPU_HIDE: extensions lavapipe is to be without, so that the host takes the way it takes on PanVK.
    if icd and os.environ.get("GPU_HIDE"):
        shim, lib = os.path.abspath(os.path.join(OUT, "shim.json")), json.load(open(icd[0]))["ICD"]["library_path"]
        so = os.path.join(os.path.dirname(os.path.abspath(exe)), "libno_feedback_loop_icd.so")
        json.dump({"file_format_version": "1.0.1", "ICD": {"library_path": so, "api_version": "1.3.0"}}, open(shim, "w"))
        vk = dict(VK_DRIVER_FILES=shim, M2V_SHIM_DRIVER=lib, M2V_SHIM_HIDE=os.environ["GPU_HIDE"], M2V_SMALL_FLOOR="1")
    # A phone's GPU works beside its CPU: here iOS's threads must not take the software GPU's turn.
    p = subprocess.Popen(["nice", "-n", "-6", exe, "-v", "--no-pool", sock], env=dict(os.environ, **vk), stdout=f, stderr=f)
    for _ in range(300):
        if b"listening on " in open(log, "rb").read()[began:]:
            return p, sock
        if p.poll() is not None:
            break
        time.sleep(0.1)
    say("the GPU host is not up")
    p.kill()
    return None, ""


def app_const(name):
    """What the app tells iOS's daemons (rust/src/ios.rs)."""
    src = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../rust/src/ios.rs")).read()
    return re.search(r'const %s: &str = "([^"]*)"' % name, src).group(1)


def variant():  # TEMPORARY: which of AUXTC's settings lowers the sound
    import plistlib
    name = os.environ.get("UI_TEST", "")
    for f in glob.glob(f"{ROOT}/Library/Audio/Tunings/*/VAD/*_speaker_*.austrip"):
        d = plistlib.load(open(f, "rb"))
        for strip in d["strips"]:
            for e in list(strip["effects"]):
                if e["unit"]["subtype"] != int.from_bytes(b"axtc", "big"):
                    continue
                if name.endswith("-gone"):
                    strip["effects"].remove(e)
                elif m := re.search("-p([0-9]+)$", name):
                    b = bytearray(e["aupreset"]["data"])
                    struct.pack_into(">f", b, 12 + 8 * int(m[1]) + 4, 0)
                    e["aupreset"]["data"] = bytes(b)
        plistlib.dump(d, open(f, "wb"), fmt=plistlib.FMT_BINARY)
    say(f"variant {name}")


def boot(n, gpu):
    gpu_env = app_const("GPU_ENV")
    # A phone at 80 %, not charging: without one iOS says "10% battery remaining" over everything.
    env = dict(os.environ, ANDROI_PANEL=PANEL, ANDROI_AUDIO=AUDIO, ANDROI_GPU=gpu, ANDROI_GPU_ONLY=app_const("GPU_ONLY") if gpu and os.environ.get("NO_GPU") == "apps" else "", ANDROK_TRACE_FOR=os.environ.get("ANDROK_TRACE_FOR", ""), ANDROK_LOW_STACKS="1", ANDROK_SELINUX="1", ANDROI_CAMERA=CAMERA, ANDROI_MIC=MIC, ANDROI_HAPTIC=HAPTIC, ANDROI_SYSTEM_ENV=(gpu_env if gpu else "") + ";CG_CONTEXT_SHOW_BACKTRACE=1;" + os.environ.get("ANDROI_SYSTEM_ENV", ""), ANDROI_BATTERY="80 3 0 1 300 3900 -400 3000 10",
               ANDROK_OSLOG_FOR=os.environ.get("ANDROK_OSLOG_FOR") or "SpringBoard.app,PosterBoard.app,Preferences.app/Preferences,Support/chronod,WidgetRenderer,Support/assetsd,TextInput/kbd,InputUI,MobileNotes.app/MobileNotes,Spotlight.app/Spotlight,Camera.app/Camera,cameracaptured,audiomxd,mediaremoted",
               ANDROK_DUMP_FOR=os.environ.get("ANDROK_DUMP_FOR") or "kbd:15,InputUI:15,Spotlight.app:25,MobileNotes.app:25")
    if "backboardd" in env["ANDROK_OSLOG_FOR"]:  # asked for by hand: the brightness slider, off on iOS 18 (iokit.rs)
        env["ANDROK_BACKLIGHT"] = "1"
    out = open(os.path.join(OUT, f"boot{n}.out"), "wb")
    return subprocess.Popen([ANDROK, "--root", ROOT, "--log", os.path.join(OUT, f"boot{n}.log"), "/sbin/launchd"],
                            env=env, stdout=out, stderr=out, start_new_session=True)


def stop(p):
    """As Android ends the app: every task at once."""
    for _ in range(3):
        subprocess.run(["pkill", "-KILL", "-f", os.path.basename(ANDROK) + " --root"])
        subprocess.run(["pkill", "-KILL", "-x", os.path.basename(ANDROK)])
        time.sleep(0.5)
    p.wait()


def settle(scr, quiet=3.0, limit=30.0, strip=None):
    """Waits until the picture stood still for `quiet` seconds; `strip` gets a small one each 0.3 s."""
    t = time.monotonic()
    while time.monotonic() - t < limit:
        last = scr.changes[-1] if scr.changes else 0
        if time.monotonic() - max(last, t) > quiet:
            return
        if strip is not None and len(strip) < 10:
            strip.append(scr.rows(6))
            time.sleep(0.2)
        time.sleep(0.1)


def same(a, b):
    """Whether two pictures are alike: a touch that led nowhere (a dialog in the way) has good times too."""
    return len(a) == len(b) and sum(abs(x - y) for x, y in zip(a, b)) < 2 * len(a)


class Crashes:
    """The programs that crashed since the last look at androk's log."""

    def __init__(self, path):
        self.path, self.at, self.names = path, 0, {}

    def new(self):
        with open(self.path, "rb") as f:
            f.seek(self.at)
            b = f.read()
        b = b[:b.rfind(b"\n") + 1]
        self.at += len(b)
        out = []
        for line in b.decode(errors="replace").splitlines():
            pid = re.match(r"\[(\d+)\] ", line)
            if pid and (start := re.search(r"androk [\d.]+: (.*?) \(LSE", line)):
                self.names[pid[1]] = os.path.basename(start[1])
            elif pid and "guest crashed" in line:
                out.append(self.names.get(pid[1], pid[1]))
        return out


CRASHES = None


def step(scr, p, name, x0, y0, x1=None, y1=None, secs=0.25, quiet=3.0, limit=30.0, hold=0.0, key=0, turn=0):
    """A tap, or a swipe to (x1, y1) in `secs` that rests there for `hold`, or the button `key`, or a `turn` of the phone;
    then the picture's answer to it, until it stood still for `quiet`."""
    if p.poll() is not None:
        say(f"{name}: androk ended with {p.returncode}")
        return
    if not key:
        scr.wake()
    was = b"".join(scr.rows(6))
    n, t0 = len(scr.changes), time.monotonic()
    if turn:
        scr.turn(turn)
    elif key:
        scr.key(key, 1)
    else:
        scr.touch(0, x0, y0)
    moves = 0 if x1 is None else max(int(secs * 60), 2)
    for i in range(1, moves + 1):
        time.sleep(secs / moves)
        scr.touch(1, x0 + (x1 - x0) * i / moves, y0 + (y1 - y0) * i / moves)
    if x1 is None:
        time.sleep(0.08)
        x1, y1 = x0, y0
    time.sleep(hold)
    if key:
        scr.key(key, 0)
    elif not turn:
        scr.touch(2, x1, y1)
    strip = []
    settle(scr, quiet, limit, strip)
    c = scr.changes[n:]
    if c:
        gaps = [b - a for a, b in zip(c, c[1:])]
        time_all = c[-1] - c[0]
        say(f"{name} at {t0:.3f}: first picture after {(c[0] - t0) * 1000:.0f} ms, {len(c)} pictures, {len(gaps) / time_all if time_all else 0:.1f} a second, "
            f"longest gap {max(gaps, default=0) * 1000:.0f} ms, last after {c[-1] - t0:.1f} s" + (", ENDS AS IT BEGAN" if same(was, b"".join(scr.rows(6))) else ""))
    else:
        say(f"{name}: NO new picture")
    for program in CRASHES.new() if CRASHES else []:
        say(f"{name}: CRASHED: {program}")
    scr.shot(name)
    png(name + "-strip", [b"".join(r) for r in zip(*strip)])


# Icons on the first page and in the dock.
# Without Apple News, as in Indonesia, the apps after it on the first page stand one place earlier.
NEWS = "ID" not in os.environ.get("ANDROI_LANGUAGE", "")
SETTINGS, APPSTORE = ((351, 627), (351, 522)) if NEWS else ((252, 627), (252, 522))
APPS = [("settings", *SETTINGS), ("notes", 159, 417), ("clock", 351, 417), ("photos", 252, 312), ("safari", 159, 831), ("messages", 252, 831)]


def profile(name, secs):
    """Samples what every CPU runs for `secs` seconds."""
    perf = os.environ.get("PERF")
    if not perf:
        return None
    data = os.path.join(OUT, f"{name}.perf")
    return subprocess.Popen(["sudo", "-n", perf, "record", "-q", "-e", "cpu-clock", "-F", "299", "-a", "-o", data, "--", "sleep", str(secs)],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def sleeps(name, secs):
    """Records every sleep and wake-up of every thread, with the stacks, for `secs` seconds."""
    perf = os.environ.get("PERF")
    if not perf:
        return
    data = os.path.join(OUT, f"{name}.sched")
    subprocess.Popen(["sudo", "-n", perf, "record", "-q", "-k", "CLOCK_MONOTONIC", "-e", "sched:sched_switch/max-stack=48/", "-e", "sched:sched_waking/max-stack=24/",
                      "--call-graph", "fp", "--user-callchains", "-m", "4M", "-a", "-o", data, "--", "sleep", str(secs)],
                     stdout=open(os.path.join(OUT, f"{name}-perf.log"), "wb"), stderr=subprocess.STDOUT)
    time.sleep(1)


def report_sleeps(name):
    data = os.path.join(OUT, f"{name}.sched")
    if not os.path.exists(data):
        return
    with open(os.path.join(OUT, f"sched-{name}.txt.gz"), "wb") as f:
        p = subprocess.Popen(["sudo", "-n", os.environ["PERF"], "script", "-F", "comm,pid,tid,cpu,time,event,trace,ip", "-i", data], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        subprocess.run(["gzip", "-3"], stdin=p.stdout, stdout=f)
    subprocess.run(["sudo", "-n", "rm", data])


def report(name):
    data = os.path.join(OUT, f"{name}.perf")
    if not os.path.exists(data):
        return
    with open(os.path.join(OUT, f"perf-{name}.txt"), "wb") as f:
        for by in ("comm", "comm,dso", "comm,dso,sym"):
            subprocess.run(["sudo", "-n", os.environ["PERF"], "report", "--stdio", "-q", "--percent-limit", "0.15", "--sort", by, "-i", data],
                           stdout=f, stderr=subprocess.DEVNULL)
    subprocess.run(["sudo", "-n", "rm", data])


def told(n):
    """The frame rates and the crashes in androk's log."""
    exe, dead = {}, collections.Counter()
    for l in open(os.path.join(OUT, f"boot{n}.log"), errors="replace"):
        pid, _, t = l.rstrip().partition("] ")
        if m := re.match(r"androk [\d.]+: (/\S+)", t):
            exe[pid] = os.path.basename(m[1])
        elif " swaps at " in t:
            say(f"{exe.get(pid)}: {t}")
        elif m := re.match(r"androk: guest crashed: (signal \d+ at pc \S+)", t):
            dead[f"{exe.get(pid)} {m[1]}"] += 1
        elif "expired in transit" in t:
            dead["a request of SpringBoard's that no one took in 20 s"] += 1
    for what, times in dead.most_common(30):
        say(f"{times} x {what}")


def wait_ui(scr, p, t0):
    while time.monotonic() - t0 < BOOT_S and p.poll() is None:
        if scr.lit() > 0.03:  # the Lock Screen's clock alone is 4 %, the Apple logo 2 %
            say(f"UI after {time.monotonic() - t0:.0f} s")
            return True
        if not scr.awake:  # gone dark before its wallpaper came: the side button, as one would press it
            scr.key(0x30, 1)
            time.sleep(0.1)
            scr.key(0x30, 0)
            time.sleep(3)
        time.sleep(0.5)
    say(f"no UI after {time.monotonic() - t0:.0f} s, androk {p.poll()}, {len(scr.changes)} pictures, {scr.lit():.2f} lit")
    scr.shot("no-ui")
    return False


TONES = 100, 200, 400, 800, 1600, 3200, 6400, 12800  # as tools/webtest/movies.sh makes them


class Speaker:
    """The app's end of iOS's sound (rust/src/sound.rs): how much came, how loud, and iOS's volumes."""

    def __init__(self, p):
        self.p, self.sock, self.frames, self.peak, self.volumes = p, None, 0, 0, []
        self.last = array.array("h")  # the last second
        threading.Thread(target=self.run, daemon=True).start()

    def run(self):
        while self.p.poll() is None:
            try:
                self.sock = socket.socket(socket.AF_UNIX)
                self.sock.connect(AUDIO)
                f = self.sock.makefile("rb")
                while len(n := f.read(4)) == 4:
                    b = f.read(struct.unpack("<I", n)[0])
                    if len(b) == 8 and b[:4] == b"IDVL":
                        self.volumes.append(round(struct.unpack("<f", b[4:])[0], 3))
                    elif b[:4] != b"IDAU":
                        x = array.array("h", b[:len(b) // 2 * 2])
                        self.frames += len(x) // 2
                        self.peak = max(self.peak, max(x), -min(x))
                        self.last = (self.last + x)[-96000:]
            except OSError:
                pass
            time.sleep(0.5)

    def volume(self, v):
        """The phone's media volume."""
        try:
            self.sock.sendall(b"IDVL" + struct.pack("<f", v))
        except OSError as e:
            say(f"volume {v}: not sent ({e})")

    def tones(self, name, v):
        """How loud each tone of tones.wav comes at iOS's volume `v`, in dB below its level in the file."""
        self.volume(v)
        time.sleep(4)
        both, out = self.last, []
        for side, hz in ((side, hz) for side in (0, 1) for hz in TONES):
            x = both[side::2]
            w = [cmath.exp(-1j * math.tau * hz * i / 48000) for i in range(480)]  # each fits 480 samples
            a = abs(sum(sum(x[k::480]) * w[k] for k in range(480))) * 2 / max(len(x), 1) / 3276.7
            out.append(f"{20 * math.log10(max(a, 1e-6)):.1f}")
        say(f"{name}: volume {v}, dB from 100 to 12800 Hz: left {' '.join(out[:8])}, right {' '.join(out[8:])}; peak {max(map(abs, both), default=0)}")

    def heard(self, name):
        say(f"{name}: {self.frames / 48000:.1f} s of sound, peak {self.peak} of 32767, volumes from iOS {self.volumes}")
        self.frames, self.peak, self.volumes = 0, 0, []


class Body:
    """The phone's microphone and motor, as the app plays them (rust/src/sound.rs, haptics.rs): a tone of 440 Hz while
    iOS listens, and what iOS has for the motor."""

    def __init__(self):
        self.heard = self.cycles = self.peak = 0
        for end in ("pcm", "demand"):
            if os.path.exists(f"{MIC}-{end}"):
                os.remove(f"{MIC}-{end}")
            os.mkfifo(f"{MIC}-{end}")
        self.pcm, self.demand = (os.open(f"{MIC}-{end}", os.O_RDWR | os.O_NONBLOCK) for end in ("pcm", "demand"))
        if os.path.exists(HAPTIC):
            os.remove(HAPTIC)
        self.motor = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
        self.motor.bind(HAPTIC)
        threading.Thread(target=self.speak, daemon=True).start()
        threading.Thread(target=self.feel, daemon=True).start()

    def speak(self):
        tone = b"".join(struct.pack("<h", round(9000 * math.sin(math.tau * 440 * i / 48000))) for i in range(4800))
        while select.select([self.demand], [], []):
            os.read(self.demand, 4096)
            for i in range(0, len(tone), 960):
                try:
                    self.heard += os.write(self.pcm, tone[i:i + 960]) / 96000
                except BlockingIOError:
                    break
            time.sleep(0.05)

    def feel(self):
        while b := self.motor.recv(1 << 16):
            x = array.array("h", b[:len(b) // 2 * 2])
            self.cycles += 1
            self.peak = max(self.peak, max(x), -min(x))

    def asked(self, name):
        say(f"{name}: {self.heard:.1f} s from the microphone; {self.cycles} cycles for the motor, peak {self.peak} of 32767")
        self.heard = self.cycles = self.peak = 0


class Lenses:
    """The app's end of iOS's cameras (rust/src/camera.rs). Orange (back) or blue (front), a dark band along the
    sensor's top, and a white bar that runs to the right."""

    def __init__(self):
        self.seen = []
        if os.path.exists(CAMERA):
            os.remove(CAMERA)
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.bind(CAMERA)
        self.sock.listen()
        threading.Thread(target=self.run, daemon=True).start()

    def run(self):
        while True:
            c, _ = self.sock.accept()
            threading.Thread(target=self.lens, args=(c,), daemon=True).start()

    def lens(self, c, w=1920, h=1440, fps=15):
        which = c.recv(1)
        if which == b"\2":
            return self.torch(c)
        if which == b"\3":
            return self.encoder(c)
        if which == b"\4":
            return self.decoder(c)
        front = which == b"\1"
        me = {"lens": "front" if front else "back", "frames": 0, "stills": 0}
        self.seen.append(me)
        colour = bytes((160, 100) if front else (80, 180)) * (w // 2) * (h // 2)
        bars = (bytes([110]) * (w - 200) + bytes([235]) * 200) * 2
        try:
            c.sendall(struct.pack("<4I", w, h, w, h))
            while True:
                still = bool(select.select([c], [], [], 1 / fps)[0])
                if still and not c.recv(16):
                    break
                at = w - me["frames"] * 40 % w
                y = bytes([30]) * (w * h // 8) + bars[at:at + w] * (h - h // 8)
                c.sendall(bytes([still]) + struct.pack("<q", time.monotonic_ns()) + y + colour)
                me["frames"] += 1
                me["stills"] += still
        except OSError:
            pass
        me["closed"] = True

    def torch(self, c):
        """The LED: lit while the connection lasts, a byte for each level."""
        me = {"lens": "torch", "levels": []}
        self.seen.append(me)
        while more := c.recv(16):
            me["levels"] += more
        me["closed"] = True

    def encoder(self, c):
        """The phone's video encoder (androvideo/AndroiVideo.m has the protocol), here x264. FLV has the samples as a movie
        does, each after its size: a tag's byte 0 is 0x17 for a key frame, and byte 1 is 0 for the sets, 1 for a picture."""
        me = {"lens": "encoder", "pictures": 0, "samples": 0, "bytes": 0}
        self.seen.append(me)
        take = lambda f, n: f.read(n) if n else b""
        io = c.makefile("rwb")
        w, h = struct.unpack("<2I", take(io, 8))
        me["size"] = (w, h)
        x = subprocess.Popen(["ffmpeg", "-v", "error", "-f", "rawvideo", "-pix_fmt", "nv12", "-s", f"{w}x{h}", "-r", "30", "-i", "-", "-c:v", "libx264",
            "-x264-params", "colorprim=bt470bg:transfer=smpte170m:colormatrix=bt470bg:range=tv", # as Android's says
            "-preset", "ultrafast", "-tune", "zerolatency", "-bf", "0", "-g", "30", "-force_key_frames", "expr:eq(n,1)", "-flush_packets", "1", "-f", "flv", "-"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)

        def tag():
            while True:
                head = take(x.stdout, 11)
                if len(head) < 11:
                    return None
                body = take(x.stdout, int.from_bytes(head[1:4], "big"))
                take(x.stdout, 4)
                if head[0] == 9:
                    return body

        def pictures():
            size = w * h * 3 // 2
            while len(b := take(io, 1 + size)) == 1 + size:
                me["pictures"] += 1
                x.stdin.write(b[1:])
                x.stdin.flush()
            x.stdin.close()

        try:
            x.stdin.write(bytes([16]) * (w * h) + bytes([128]) * (w * h // 2))
            x.stdin.flush()
            take(x.stdout, 13)
            config = tag()[5:]
            n = int.from_bytes(config[6:8], "big")
            sps, rest = config[8:8 + n], config[9 + n:]
            pps = rest[2:2 + int.from_bytes(rest[:2], "big")]
            tag()  # the black picture
            c.sendall(struct.pack("<2I", len(sps), len(pps)) + sps + pps)
            threading.Thread(target=pictures, daemon=True).start()
            while t := tag():
                if t[1] != 1:
                    continue
                me["samples"] += 1
                me["bytes"] += len(t) - 5
                c.sendall(struct.pack("<i", (len(t) - 5) * (1 if t[0] == 0x17 else -1)) + t[5:])
        except (OSError, TypeError) as e:
            me["error"] = repr(e)
        x.kill()
        me["closed"] = True

    def decoder(self, c):
        """The phone's video decoders (androvideo/AndroiDecoder.m has the protocol), here FFmpeg's."""
        me = {"lens": "decoder", "samples": 0, "pictures": 0}
        self.seen.append(me)
        io = c.makefile("rwb")
        words = lambda n: struct.unpack(f"<{n}I", io.read(4 * n))
        try:
            import av
            codec, w, h, n = words(4)
            me["codec"], me["size"] = ("h264", "hevc")[codec - 1], (w, h)
            sets = b"".join(b"\0\0\0\1" + io.read(words(1)[0]) for _ in range(n))
            x = av.CodecContext.create(me["codec"], "r")
            x.thread_count, x.flags = 1, x.flags | 0x80000  # low delay
            io.write(struct.pack("<I", 1))
            io.flush()
            while True:
                size, = words(1)
                s, units, at = io.read(size), b"", 0
                while at < size:
                    n = int.from_bytes(s[at:at + 4], "big")
                    units, at = units + b"\0\0\0\1" + s[at + 4:at + 4 + n], at + 4 + n
                packet = None
                if size:
                    me["samples"] += 1
                    packet = av.Packet((sets if me["samples"] == 1 else b"") + units)
                    packet.pts = me["samples"]
                for f in x.decode(packet):
                    me["pictures"] += 1
                    io.write(struct.pack("<2I", f.pts, 1))
                    for i, p in enumerate(f.reformat(format="nv12").planes):
                        b, row = bytes(p), p.line_size
                        io.write(b"".join(b[y * row:y * row + w] for y in range(h >> i)))
                if not size:
                    x.flush_buffers()
                io.write(bytes(4))
                io.flush()
        except (OSError, struct.error, ImportError, ValueError) as e:
            me["ended"] = repr(e)[:90]
        c.close()
        me["closed"] = True

    def asked(self, name):
        say(f"{name}: lenses {self.seen}")


def typing(scr, p, n):
    """Types "hi" where iOS asks for text: the search of the Home Screen, then a new note."""
    # Past "Speed up your typing" (over the keyboard once), the welcome of Notes and its iCloud alert.
    for name, way in (("search", [(207, 745), (207, 851)]), ("note", [(159, 417), (207, 781), (140, 503), (380, 845)])):
        for i, (x, y) in enumerate(way):
            step(scr, p, f"b{n}-{name}-{i}", x, y, quiet=6, limit=12)
        # The QWERTY keyboard of a screen 414 points wide. The cursor blinks: the picture never stands still.
        for key, x, y in (("h", 248, 681), ("i", 310, 625)):
            step(scr, p, f"b{n}-{name}-{key}", x, y, limit=6)
        for key, x, y in (("emoji", 45, 855), ("face", 60, 690), ("abc", 45, 855)):
            step(scr, p, f"b{n}-{name}-{key}", x, y, limit=12)
        step(scr, p, f"b{n}-{name}-home", 207, 892, 207, 450, 0.2, limit=8)


def safari(scr, p, n):
    """Searches the web for "hi": a page needs names, addresses and the way out."""
    step(scr, p, f"b{n}-safari", 159, 832, quiet=8)
    step(scr, p, f"b{n}-safari-bar", 207, 797, quiet=6, limit=12)
    for key, x, y in (("h", 248, 681), ("i", 310, 625)):
        step(scr, p, f"b{n}-safari-{key}", x, y, limit=6)
    step(scr, p, f"b{n}-safari-go", 365, 790, quiet=15, limit=60)
    step(scr, p, f"b{n}-safari-home", 0, 0, limit=8, key=0x40)  # Android's Back


def settings(scr, p, n):
    """Settings must name the network and show it joined on its Wi-Fi page, offer new wallpapers and open its sign-in."""
    step(scr, p, f"b{n}-set", *SETTINGS, quiet=6)
    step(scr, p, f"b{n}-wifi", 207, 380, quiet=6)
    step(scr, p, f"b{n}-wifi-back", 30, 72, limit=8)
    # To the end of the list: Wallpaper is up there then.
    step(scr, p, f"b{n}-set-scroll", 207, 700, 207, 200, limit=8)
    step(scr, p, f"b{n}-set-scroll-2", 207, 700, 207, 200, limit=8)
    step(scr, p, f"b{n}-wallpaper", 207, 117, quiet=5)
    # "Add New Wallpaper" is under the pictures of the present one: the lowest place that answers.
    for y in range(680, 440, -40):
        was, changes = b"".join(scr.rows(6)), len(scr.changes)
        step(scr, p, f"b{n}-wallpaper-add", 207, y, quiet=8 if y < 680 else 3, limit=40)
        if len(scr.changes) > changes and not same(was, b"".join(scr.rows(6))):
            break
    step(scr, p, f"b{n}-wallpaper-home", 207, 892, 207, 450, 0.2, limit=8)
    # Settings opens where it was: back, to the list's top, "Apple Account".
    step(scr, p, f"b{n}-set-2", *SETTINGS, quiet=4)
    step(scr, p, f"b{n}-set-back", 30, 72, limit=8)
    step(scr, p, f"b{n}-set-top", 207, 12, limit=8)
    step(scr, p, f"b{n}-account", 207, 236, quiet=8, limit=40)
    step(scr, p, f"b{n}-account-home", 207, 892, 207, 450, 0.2, limit=8)


# Every app where a new iPhone XR has it: the first page, the second one, the dock.
COLUMNS = (64, 159, 252, 351)
PAGES = [["facetime calendar photos camera", "mail notes reminders clock", "news tv podcasts appstore", "maps health wallet settings"],
         ["weather stocks findmy home", "books itunes fitness watch", "contacts files translate -", "freeform journal tips -"]]
DOCK = "phone safari messages music"


def every_app(scr, p, n):
    """Opens each app once: none may crash."""
    for page, rows in enumerate(PAGES):
        if page:
            step(scr, p, f"b{n}-to-page-2", 350, 450, 60, 450, limit=8)
        spots = [(app, x, (102 if page else 312) + 105 * r) for r, row in enumerate(rows) for app, x in zip(row.split(), COLUMNS)]
        if not page:
            spots += [(app, x, 831) for app, x in zip(DOCK.split(), COLUMNS)]
        for app, x, y in spots:
            if app != "-":
                step(scr, p, f"b{n}-app-{app}", x, y, quiet=2.5, limit=12)
                changes = len(scr.changes)
                step(scr, p, f"b{n}-app-{app}-home", 207, 892, 207, 450, 0.2, quiet=1.5, limit=6)
                if len(scr.changes) == changes:
                    # An alert keeps the app there (Location Services: "Cancel").
                    step(scr, p, f"b{n}-app-{app}-cancel", 274, 507, quiet=1.5, limit=6)
                    step(scr, p, f"b{n}-app-{app}-home", 207, 892, 207, 450, 0.2, quiet=1.5, limit=6)


def camera(scr, p, n, lenses):
    step(scr, p, f"b{n}-camera", 351, 312, quiet=6)
    lenses.asked(f"b{n}-camera")
    # iOS asks for Location Services the first time: Cancel.
    step(scr, p, f"b{n}-camera-alert", 274, 507, limit=10)
    step(scr, p, f"b{n}-shutter", 207, 767, limit=12)
    lenses.asked(f"b{n}-shutter")
    step(scr, p, f"b{n}-camera-front", 370, 767, limit=12)
    lenses.asked(f"b{n}-camera-front")
    step(scr, p, f"b{n}-camera-home", 207, 892, 207, 450, 0.2, limit=8)
    # The picture it took.
    step(scr, p, f"b{n}-photos", 252, 312, quiet=6)
    step(scr, p, f"b{n}-photos-home", 207, 892, 207, 450, 0.2, limit=8)
    say(f"DCIM: {[(os.path.basename(f), os.path.getsize(f)) for f in glob.glob(f'{ROOT}/private/var/mobile/Media/DCIM/*/*')]}")


def stores(scr, p, n):
    """App Store, then Files on the second page."""
    step(scr, p, f"b{n}-appstore", *APPSTORE, quiet=10, limit=60)
    step(scr, p, f"b{n}-appstore-home", 207, 892, 207, 450, 0.2, limit=8)
    step(scr, p, f"b{n}-files-page", 350, 450, 60, 450, limit=8)
    step(scr, p, f"b{n}-files", 159, 312, quiet=6)
    step(scr, p, f"b{n}-files-home", 207, 892, 207, 450, 0.2, limit=8)
    step(scr, p, f"b{n}-files-back", 60, 450, 350, 450, limit=8)


def imported(scr, p, n):
    """Import IPA while iOS runs, then open it from the Home Screen's second page, whose last icon it is."""
    if not os.path.exists("test.ipa"):
        return
    r = subprocess.run(["rust/target/release/androi-ipa", "test.ipa", ROOT], capture_output=True, text=True)
    said = f"{ROOT}/private/var/db/androi-inbox/com.androi.test.said"
    t = time.monotonic()
    while not os.path.exists(said) and time.monotonic() - t < 30:
        time.sleep(0.2)
    answer = open(said).read() if os.path.exists(said) else "no answer"
    say(f"import: {r.stdout.strip()}{r.stderr.strip()}: {answer} after {time.monotonic() - t:.1f} s")
    # iOS turns to the page of a new app by itself.
    settle(scr, 3, 10)
    step(scr, p, f"b{n}-ipa-open", 64, 522, quiet=4, limit=15)
    step(scr, p, f"b{n}-ipa-home", 207, 892, 207, 450, 0.2, limit=8)
    step(scr, p, f"b{n}-ipa-back", 60, 450, 350, 450, quiet=3, limit=8)


def tweaks(scr, p, n):
    """Sileo from the Home Screen's second page, then Settings: the test's tweak (tools/testtweak) says in the log where
    ElleKit loaded it and whether its hooks work."""
    step(scr, p, f"b{n}-sileo-page", 350, 450, 60, 450, limit=8)
    step(scr, p, f"b{n}-sileo", 64, 522, quiet=10, limit=60)
    step(scr, p, f"b{n}-sileo-no", 139, 523)  # its question about notifications: Don't Allow
    step(scr, p, f"b{n}-sileo-home", 207, 892, 207, 450, 0.2, limit=8)
    step(scr, p, f"b{n}-sileo-back", 60, 450, 350, 450, limit=8)
    step(scr, p, f"b{n}-settings", *SETTINGS, quiet=6)
    step(scr, p, f"b{n}-settings-home", 207, 892, 207, 450, 0.2, limit=8)
    say("a package's daemon:", "ran" if os.path.exists(f"{ROOT}/private/var/mobile/androi-daemon-ran") else "DID NOT RUN")
    with open(os.path.join(OUT, f"boot{n}.log"), errors="replace") as f:
        for l in sorted({l[l.index("androi-tweak: "):].strip() for l in f if "androi-tweak: " in l}) or ["NO TWEAK LOADED"]:
            say(l)


def ipas(scr, p, n, only=""):
    """Imports the apps of ipas/ one by one while iOS runs, and opens each: none may crash. They follow each other on
    the second page, from its fifth row on."""
    spot = 17  # after Androi Store
    for f in sorted(glob.glob(f"ipas/*{only}*.ipa")):
        name, t = os.path.basename(f)[2:-4].lower(), time.monotonic()
        r = subprocess.run(["rust/target/release/androi-ipa", f, ROOT], capture_output=True, text=True)
        unpacked = time.monotonic()
        if r.returncode:
            say(f"import {name}: {r.stderr.strip()}")
            continue
        said = f"{ROOT}/private/var/db/androi-inbox/{r.stdout.split()[0]}.said"
        while not (os.path.exists(said) and os.path.getsize(said)) and time.monotonic() - unpacked < 60:
            time.sleep(0.1)
        answer = open(said).read() if os.path.exists(said) else "no answer"
        say(f"import {name}: {os.path.getsize(f) >> 20} MiB unpacked in {unpacked - t:.1f} s, installed after {time.monotonic() - unpacked:.1f} s more: {answer}")
        if answer != "ok":
            continue
        settle(scr, 3, 10)
        step(scr, p, f"b{n}-{name}", COLUMNS[spot % 4], 102 + 105 * (spot % 24 // 4), quiet=25 if name == "retroarch" else 6, limit=100)  # RetroArch unpacks its files at first, black
        step(scr, p, f"b{n}-{name}-home", 207, 892, 207, 450, 0.2, quiet=2, limit=8)
        spot += 1


def movies(n):
    """What iOS recorded, as another program reads it: whole movies with pictures in them."""
    for at in sorted(glob.glob(f"{ROOT}/private/var/mobile/Media/DCIM/*/*.MOV") + glob.glob(f"{ROOT}/private/var/mobile/Containers/Shared/AppGroup/*/Recordings/*.m4a")):
        got = subprocess.run(["ffprobe", "-v", "error", "-count_frames", "-show_entries", "stream=codec_name,width,height,nb_read_frames,duration", "-of", "csv=p=0", at],
                             capture_output=True, text=True)
        say(f"b{n}: {os.path.basename(at)}, {os.path.getsize(at)} bytes: {' | '.join((got.stdout + got.stderr).split())[:300]}")
        if os.path.getsize(at) < 20 << 20:
            shutil.copy(at, f"{OUT}/b{n}-{os.path.basename(at)}")


def do(scr, p, n, steps, speaker):
    """The workflow's own steps: "name x,y[>x,y] [hold=1] [limit=40] [key=48] [turn=3] [boot=1]", with ";" between them. Of steps in a row
    whose names begin with "?" only those up to the first with an answer are taken: places where a button may be."""
    found = False
    for name, way, *more in (s.split() for s in steps.split(";") if s.strip()):
        if name == "import":  # of the ui-ipa job: "import RetroArch"
            ipas(scr, p, n, way)
            continue
        if name == "volume":  # "volume 0.5", while hi.com's tones play
            speaker.tones(f"b{n}", float(way))
            continue
        if found and name[0] == "?" or [m for m in more if m.startswith("boot=") and m != f"boot={n}"]:
            continue
        was, changes = b"".join(scr.rows(6)), len(scr.changes)
        step(scr, p, f"b{n}-{name.strip('?')}", *(float(v) for v in way.replace(">", ",").split(",")), **{k: int(v) if k in ("key", "turn") else float(v) for k, v in (m.split("=") for m in more) if k != "boot"})
        speaker.heard(f"b{n}-{name}")
        found = name[0] == "?" and len(scr.changes) > changes and not same(was, b"".join(scr.rows(6)))


def wallpaper():
    """What the app's page of wallpapers does when one is applied (rust/src/gallery.rs): iOS starts with it."""
    import sqlite3
    url = "https://raw.githubusercontent.com/SerStars/nugget-wallpapers/main/wallpapers/custom/RollingHills.tendies"
    tables = ("poster", "posterAttributes", "posterRoleMembership")
    subprocess.run(["curl", "-fsSL", "--retry", "3", "-o", "test.tendies", url], check=True)
    out = subprocess.run(["rust/target/release/androi-ipa", "wallpaper", "test.tendies", ROOT], check=True, capture_output=True, text=True).stdout
    db = sqlite3.connect(f"{ROOT}/private/var/mobile/Library/Application Support/PRBPosterExtensionDataStore/61/PBFPosterExtensionDataStoreSQLiteDatabase.sqlite3")
    say("schema " + str([r[0] for r in db.execute("SELECT sql FROM sqlite_master")]))
    say("before " + str({t: db.execute(f"SELECT * FROM {t}").fetchall() for t in tables}))
    with db:
        for l in out.splitlines():
            db.execute(l)
    say("after " + str({t: db.execute(f"SELECT * FROM {t}").fetchall() for t in tables}))
    db.close()


def time_zone(name):
    """The phone's zone, as the app sets it before every boot (ios.rs, reset_timezone): the clock must show it."""
    d = f"{ROOT}/private/var/db/timezone"
    os.chmod(d, 0o755)
    if os.path.lexists(f"{d}/localtime"):
        os.remove(f"{d}/localtime")
    os.symlink(f"/usr/share/zoneinfo/{name}", f"{d}/localtime")


def memory(n):
    """b<n>-memory.txt: the programs' own memory (changed pages, in RAM or swapped out) by the kind of mapping, in all and for the largest.
    b<n>-cache-pages.txt.gz: each page of the shared cache some program changed, and how many did."""
    androk = os.path.realpath(ANDROK)
    exe = {}
    for l in open(os.path.join(OUT, f"boot{n}.log"), errors="replace"):
        if m := re.match(r"\[(\d+)\] androk [\d.]+: (/.*?) \(LSE", l):
            exe[m[1]] = m[2]
    kinds, programs, changed = {}, [], collections.Counter()
    page = os.sysconf("SC_PAGE_SIZE")
    for d in glob.glob("/proc/[0-9]*"):
        try:
            if os.path.realpath(f"{d}/exe") != androk:
                continue
            text = open(f"{d}/smaps").read()
            pages = open(f"{d}/pagemap", "rb")
        except OSError:
            continue
        mine, kind = {}, None
        for l in text.splitlines():
            f = l.split()
            if "-" in f[0] and not f[0].endswith(":"):
                at, end = (int(x, 16) for x in f[0].split("-"))
                file = f[5] if len(f) > 5 else ""
                if 0x180000000 <= at < 0x300000000 and not file:
                    kind = "iOS's heaps and stacks"
                elif "dyld_shared_cache" in file:
                    kind = "shared cache " + ("code" if "x" in f[1] else "data")
                    pages.seek(at // page * 8)
                    for i, (e,) in enumerate(struct.iter_unpack("<Q", pages.read((end - at) // page * 8))):
                        if e >> 62 and not e >> 61 & 1:  # in RAM or swapped out, and no longer the file's
                            changed[at + i * page] += 1
                elif "memfd" in file or "/dev/shm" in file:
                    kind = "shared arena"
                elif file.startswith("["):
                    kind = file
                elif file:
                    kind = "androk itself" if os.path.realpath(file) == androk else "program files"
                else:
                    kind = "anonymous " + ("under 1 MB" if end - at < 1 << 20 else "1 to 16 MB" if end - at < 16 << 20 else "over 16 MB")
            elif f[0] in ("Private_Dirty:", "Swap:", "LazyFree:"):  # LazyFree: given back, and Linux takes it when it needs it
                mine[kind] = mine.get(kind, 0) + int(f[1]) * (-1 if f[0] == "LazyFree:" else 1)
        for k, v in mine.items():
            kinds[k] = kinds.get(k, 0) + v
        programs.append((sum(mine.values()), exe.get(os.path.basename(d), "androk")[-60:], mine))
    programs.sort(key=lambda p: -p[0])
    mb = lambda d: ", ".join(f"{k} {v / 1024:.1f}" for k, v in sorted(d.items(), key=lambda x: -x[1]) if v > 99)
    with open(os.path.join(OUT, f"b{n}-memory.txt"), "w") as f:
        print(f"{len(programs)} programs, {sum(p[0] for p in programs) / 1024:.0f} MB: {mb(kinds)}", file=f)
        for total, name, mine in programs:
            print(f"{total / 1024:7.1f}  {name}: {mb(mine)}", file=f)
    with gzip.open(os.path.join(OUT, f"b{n}-cache-pages.txt.gz"), "wt") as f:
        for at, times in sorted(changed.items()):
            print(f"{at:x} {times}", file=f)


def assistive_touch():
    """AssistiveTouch on, as its switch in Settings leaves it."""
    import plistlib
    at = f"{ROOT}/private/var/mobile/Library/Preferences/com.apple.Accessibility.plist"
    prefs = plistlib.load(open(at, "rb")) if os.path.exists(at) else {}
    prefs.update(AssistiveTouchEnabled=True, AssistiveTouchEnabledByiTunesPreference=True)
    plistlib.dump(prefs, open(at, "wb"))


def main():
    os.makedirs(OUT, exist_ok=True)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))
    store = subprocess.Popen(["rust/target/release/androi-ipa", "serve", ROOT])  # what the app does for Androi Store
    atexit.register(store.kill)
    for n in range(1, int(os.environ.get("BOOTS", "1")) + 1):
        say(f"== boot {n}")
        if n > 1:  # as the app does before every boot
            subprocess.run(["rust/target/release/androi-ci", "ready", ROOT])
            if os.environ.get("UI_TEST") == "ui-wallpaper":
                wallpaper()
        time_zone("Asia/Jakarta")
        if "assist" in os.environ.get("DO", ""):
            assistive_touch()
        global HOST
        HOST, gpu = gpu_host(n)
        if HOST:
            threading.Thread(target=keep_gpu, args=(n,), daemon=True).start()
        scr, t0 = Screen(), time.monotonic()
        # The GPU's own YCbCr textures (AndroiCamera.m) are tried in one of the two jobs.
        if os.environ.get("ANDROI_HZ") == "120":
            open(f"{ROOT}/private/var/db/androi-camera-nv12", "w").close()
        variant()
        p = boot(n, gpu)
        if n == 1:
            profile("start", 60)
        global CRASHES
        CRASHES = Crashes(os.path.join(OUT, f"boot{n}.log"))
        speaker, lenses, body = Speaker(p), Lenses(), Body()
        try:
            if not wait_ui(scr, p, t0):
                return 1
            settle(scr, 5, 60)
            scr.shot(f"boot{n}")
            sleeps("unlock", 7)
            before = len(scr.changes)
            step(scr, p, f"b{n}-unlock", 207, 890, 207, 300, quiet=6)
            if len(scr.changes) - before < 5:  # the Lock Screen had just come back and missed it
                step(scr, p, f"b{n}-unlock-again", 207, 890, 207, 300, quiet=6)
            if os.environ.get("DO"):  # iOS's display may have gone off: one swipe lights it, the next opens. On the Home Screen they do nothing.
                for _ in range(4):
                    step(scr, p, f"b{n}-unlock-more", 207, 890, 207, 300, quiet=1.5, limit=4)
            speaker.heard(f"b{n}-unlock")
            if os.environ.get("DO"):
                do(scr, p, n, os.environ["DO"], speaker)
                lenses.asked("do")
                body.asked("do")
                continue
            if os.environ.get("UI_TEST") == "ui-ipa":
                ipas(scr, p, n)
                continue
            if os.environ.get("UI_TEST") == "ui-tweaks":
                tweaks(scr, p, n)
                continue
            only = os.environ.get("ONLY")
            if only and os.environ.get("ANDROI_HZ") == "120":
                camera(scr, p, n, lenses)
                every_app(scr, p, n)
                continue
            if not only:
                typing(scr, p, n)
                speaker.heard(f"b{n}-typing")
            safari(scr, p, n)
            camera(scr, p, n, lenses)
            stores(scr, p, n)
            settings(scr, p, n)
            imported(scr, p, n)
            step(scr, p, f"b{n}-music", 345, 831, quiet=5, limit=25)
            step(scr, p, f"b{n}-music-home", 207, 892, 207, 450, 0.2, limit=8)
            step(scr, p, f"b{n}-volume", 0, 0, key=0xE9, limit=8)
            speaker.heard(f"b{n}-volume")
            # The phone's volume goes to iOS: a quarter, then a press makes it 0.313.
            speaker.volume(0.25)
            time.sleep(3)
            step(scr, p, f"b{n}-volume-2", 0, 0, key=0xE9, limit=8)
            speaker.heard(f"b{n}-volume-2")
            if only:
                continue
            perf = profile("pages", 12)
            step(scr, p, f"b{n}-page-2", 350, 450, 60, 450)
            step(scr, p, f"b{n}-page-1", 60, 450, 350, 450)
            if perf:
                perf.wait()
            sleeps("pages", 7)
            step(scr, p, f"b{n}-page-2b", 350, 450, 60, 450)
            step(scr, p, f"b{n}-page-1b", 60, 450, 350, 450, limit=8)
            for app, x, y in APPS:
                step(scr, p, f"b{n}-{app}", x, y, quiet=6)
                if app == "settings":
                    step(scr, p, f"b{n}-scroll", 207, 700, 207, 200)
                    step(scr, p, f"b{n}-scroll-back", 207, 250, 207, 750)
                    sleeps("home", 5)
                step(scr, p, f"b{n}-{app}-home", 207, 892, 207, 450, 0.2, limit=8)
            step(scr, p, f"b{n}-control-center", 400, 2, 400, 500)
            for name in ("torch-on", "torch-off"):
                step(scr, p, f"b{n}-{name}", 80, 525, limit=8)
                lenses.asked(name)
            step(scr, p, f"b{n}-control-center-home", 207, 892, 207, 450, 0.2, limit=8)
            step(scr, p, f"b{n}-switcher", 207, 892, 207, 500, 0.5, hold=0.6, limit=8)
        finally:
            memory(n)
            stop(p)
            kept(n)
            movies(n)
            report("start")
            for f in glob.glob(f"{ROOT}/private/var/preferences/SystemConfiguration/*.plist"):
                shutil.copy(f, f"{OUT}/b{n}-{os.path.basename(f)}")
            host, HOST = HOST, None
            if host:
                host.terminate()
                host.wait()
        told(n)
        report("pages")
        report_sleeps("unlock")
        report_sleeps("pages")
        report_sleeps("home")
    return 0


if __name__ == "__main__":
    sys.exit(main())
