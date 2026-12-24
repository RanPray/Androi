#!/usr/bin/env python3
"""Boots iOS 27 under androk with the GPU's host and keeps pictures of its screen, for tools/ios27.sh.

ios27_boot.py <androk> <root> <out dir> <seconds>
"""
import os
import signal
import sys
import time

os.environ.setdefault("ANDROI_SCREEN", "1206x2622@3 island")
os.environ.setdefault("ANDROI_HZ", "120")  # as a phone that can
os.environ.setdefault("ANDROK_DUMP_FOR", "SpringBoard.app:120,backboardd:120,PosterBoard.app:120")
os.environ.setdefault("ANDROK_OSLOG_FOR", "SpringBoard.app/SpringBoard,PosterBoard.app,MercuryPosterExtension,CollectionsPoster,Preferences.app,MobileSafari.app/MobileSafari,Camera.app/Camera,+cameracaptured,mobileassetd,MobileAssetBrain,cryptexd,STExtractionService,Photos.app,AppStore.app,MobileNotes.app")
os.environ.setdefault("ANDROK_TRACE_FOR", "")
import subprocess
subprocess.run([sys.executable, "-m", "pip", "install", "-q", "--break-system-packages", "av"])  # the test cameras
import ui_test as ui
# What the app tells iOS 27, and CoreAnimation's own word on the rates it chooses.
os.environ["ANDROI_SYSTEM_ENV"] = ui.app_const("ENV_27") + ";CA_LOG_TRIPLE_BUFFERING=1;CA_FORCE_TRIPLE_BUFFERED_LATENCY=1"  # this round: does it stay whole

os.makedirs(ui.OUT, exist_ok=True)


def scale_reader():
    """Where MobileGestalt reads the device tree's display-scale: a few instructions, for androk's patch (cache.rs)."""
    import glob, struct
    parts, base = [], 0x180000000
    for f in glob.glob(sys.argv[2] + "/private/preboot/Cryptexes/OS/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e_x1*"):
        with open(f, "rb") as h:
            head = h.read(24)
            if head[:6] != b"dyld_v" or f.endswith((".symbols", ".atlas")): continue
            at, n = struct.unpack("<II", head[16:24]); h.seek(at)
            parts += [(f,) + struct.unpack("<QQQII", h.read(32)) for _ in range(n)]
    def read(at, n):
        for f, a, z, o, _, _ in parts:
            if a <= at < a + z:
                with open(f, "rb") as h: h.seek(o + at - a); return h.read(min(n, a + z - at))
        return b""
    text, start = read(0x1afc34000, 1 << 20), 0x1afc34000
    out = open(os.path.join(ui.OUT, "scale.txt"), "w")
    names = []
    for f, a, z, o, _, _ in parts:
        d = open(f, "rb").read()[o:o + z]
        i = d.find(b"display-scale\0")
        while i >= 0: names.append(a + i); i = d.find(b"display-scale\0", i + 1)
    print("names", [hex(n) for n in names], file=out)
    strings = list(names)
    for f, a, z, o, _, ip in parts:
        if ip & 4: continue
        d = open(f, "rb").read()[o:o + z]
        for n in names:
            for low in {(n - base) & 0xffffffff, n & 0xffffffff}:
                k = struct.pack("<I", low); i = d.find(k)
                while i >= 0:
                    if i % 8 == 0: strings.append(a + i - 16)
                    i = d.find(k, i + 1)
    print("strings", [hex(n) for n in strings], file=out)
    w = struct.unpack("<%dI" % (len(text) // 4), text)
    for i, x in enumerate(w[:-6]):
        if x & 0x9f000000 != 0x90000000: continue
        imm = (x >> 5 & 0x7ffff) << 2 | x >> 29 & 3
        page = ((start + 4 * i) & ~0xfff) + ((imm - (1 << 21) if imm >> 20 else imm) << 12)
        for y in w[i + 1:i + 6]:
            if y & 0xffc00000 == 0x91000000 and y >> 5 & 31 == x & 31 and page + (y >> 10 & 0xfff) in strings:
                print("read at", hex(start + 4 * i), file=out)
                for j in range(i, min(i + 400, len(w))):
                    if w[j] & 0xfffffc00 in (0x1e220000, 0x1e230000): print(" ", hex(start + 4 * j), " ".join("%08x" % v for v in w[j - 2:j + 4]), file=out)
    out.close()
    print(open(out.name).read(), flush=True)


try:
    scale_reader()
except Exception as e:
    print("scale_reader:", e, flush=True)
host, gpu = ui.gpu_host(1)
screen, t0, seen = ui.Screen(), time.monotonic(), 0
lenses = ui.Lenses()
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
watch(end * 0.5)
def threads(pid):
    """Every thread's name and the CPU time it has had, in hundredths of a second."""
    found = {}
    for t in os.listdir(f"/proc/{pid}/task"):
        name, rest = open(f"/proc/{pid}/task/{t}/stat").read().rsplit(")", 1)
        found[t] = (name.split("(", 1)[1], sum(map(int, rest.split()[11:13])))
    return found


if host and host.poll() is None:
    # Its log tells where every client's work and every thread stands; here, which threads work.
    old = threads(host.pid)
    time.sleep(5)
    print("the GPU's host in 5 s:", ", ".join(f"{t} {n} {c - old[t][1]}" for t, (n, c) in threads(host.pid).items() if t in old and c - old[t][1] > 4), flush=True)
    host.send_signal(signal.SIGUSR1)
    time.sleep(2)
    host.send_signal(signal.SIGUSR2)
    time.sleep(5)
if p.poll() is None:
    # lavapipe draws a few pictures a second: iOS goes on drawing, so a step ends by its limit.
    screen.tilt()  # the wallpaper follows it, as far as it can
    screen.shot("tilted")
    ui.step(screen, p, "unlock", 207, 892, 207, 300, quiet=10, limit=40)
    ui.step(screen, p, "settings", 350, 640, quiet=10, limit=60)
    ui.step(screen, p, "general", 101, 577, quiet=8, limit=40)
    # Where the row "About" stands is a guess: the second tap is for a page whose first one missed.
    ui.step(screen, p, "about", 120, 440, quiet=8, limit=40)
    ui.step(screen, p, "about2", 207, 750, 207, 300, quiet=8, limit=40)
    ui.step(screen, p, "home-key", 0, 0, quiet=10, limit=30, key=0x40)  # Android's Back
    ui.step(screen, p, "safari", 159, 830, quiet=8, limit=40)
    for name, x, y in (("photos", 252, 320), ("camera", 351, 320), ("notes", 159, 425), ("appstore", 252, 530),
                       ("mail", 64, 425), ("messages", 252, 830), ("music", 351, 830), ("calendar", 159, 320), ("maps", 351, 425), ("health", 64, 640)):
        ui.step(screen, p, "home", 207, 892, 207, 400, quiet=5, limit=20)
        ui.step(screen, p, name, x, y, quiet=8, limit=40)
        if name == "camera":
            lenses.asked("camera")
            ui.step(screen, p, "camera-no-place", 275, 498, quiet=8, limit=40)  # Location Services: Cancel
            ui.step(screen, p, "camera-not-now", 199, 523, quiet=8, limit=40)  # Photographic Styles
            ui.step(screen, p, "camera-shutter", 207, 722, quiet=8, limit=40)
            lenses.asked("camera-shutter")
        if name == "calendar": ui.step(screen, p, "calendar-no", 130, 531, quiet=5, limit=20)  # no notifications
    ui.step(screen, p, "home", 207, 892, 207, 400, quiet=5, limit=20)
    ui.step(screen, p, "maps-no", 206, 742, quiet=5, limit=15)  # a question that Maps may have left
    ui.step(screen, p, "maps-cancel", 293, 454, quiet=5, limit=15)
    ui.step(screen, p, "home", 207, 892, 207, 400, quiet=5, limit=20)
    ui.step(screen, p, "page2", 350, 450, 60, 450, quiet=8, limit=30)  # the imported app
    watch(end)
ui.stop(p)
# What iOS 27 has for depth in wallpapers: its feature switches, and the models that are on the system image.
import glob, plistlib, re
root = sys.argv[2]
FUNC = [sys.executable, os.path.dirname(os.path.abspath(__file__)) + "/re/func.py", root + "/private/preboot/Cryptexes/OS/System/Library/Caches/com.apple.dyld"]
# Where the threads stood of programs that iOS ended as they took too long, and what reads the clock.
late, stands = [], {}
for l in open(ui.OUT + "/boot1.log", errors="replace"):
    if (g := re.match(r"\[\d+\] androk: terminate pid (\d+) .*code 0x8badf00d", l)): late.append(g[1])
    if (g := re.match(r"\[(\d+)\] androk:   ?(thread|guest call) ", l)) and g[1] in late[:4]: stands.setdefault(g[1], []).append(l.strip())
at = sorted({a for ls in stands.values() for l in ls for a in re.findall(r"0x[0-9a-f]{9}\b", l)})
with open(sys.argv[3] + "/late.txt", "w") as f:
    names = subprocess.run(FUNC + ["1"] + at, capture_output=True, text=True, timeout=300).stdout if at else ""
    called = dict(l.split(" ", 1) for l in names.splitlines() if " " in l)
    for ls in stands.values():
        for l in ls: f.write(re.sub(r"0x[0-9a-f]{9}\b", lambda g: f"\n    {g[0]} {called.get(g[0], '')}", l) + "\n")
        f.write("\n")
    f.flush()
    subprocess.run(FUNC + ["120", "_mach_continuous_time", "_mach_absolute_time", "_mach_approximate_time", "_mach_boottime", "_clock_gettime"], stdout=f, stderr=subprocess.STDOUT, timeout=300)
# Why the camera asks our stream for masks of what is in the picture: the code that decides it.
with open(sys.argv[3] + "/camera-code.txt", "w") as f:
    subprocess.run(FUNC + ["9000", "_csp_configureMultiStreamCameraNode", "BWMultiStreamCameraSourceNode _updateOutputsStorage",
                    "FigCaptureCameraSourcePipeline _buildMultiStreamCameraSourcePipeline"], stdout=f, stderr=subprocess.STDOUT, timeout=300)
# What the camera profile switches on: only the plain values, for all lenses and for the back camera.
plain = lambda d: {k: v for k, v in d.items() if not isinstance(v, (dict, list))}
for f in glob.glob(root + "/System/Library/PrivateFrameworks/CMCapture.framework/V63/AVCaptureSession*.plist"):
    d = plistlib.load(open(f, "rb"))
    print("profile", os.path.basename(f), plain(d.get("AVCaptureDeviceCommonSettings", {})), [plain(x) for x in d["AVCaptureDevices"] if x.get("uniqueName") == "Back Camera"], flush=True)
for f in sorted(glob.glob(root + "/System/Library/FeatureFlags/**/*.plist", recursive=True)):
    try:
        for name, v in plistlib.load(open(f, "rb")).items():
            if re.search("spatial|parallax|depth|glass|poster|wallpaper|segment", name + os.path.basename(f), re.I):
                print("flag", os.path.basename(f), name, v)
    except Exception as e:
        print("flag", f, repr(e)[:80])
for d, dirs, files in os.walk(root + "/System/Library"):
    for n in dirs + files:
        if re.search(r"\.(mlmodelc|espresso\.net|bnns|e5|mlasset)$", n) or re.search("spatialphoto", n, re.I):
            print("model", os.path.join(d, n)[len(root):])
print("camera plug-in:", os.path.exists(root + "/System/Library/MediaCapture/ISP.mediacapture"))
# How far iOS came with the models it downloads: a sealed image each, which it has to mount.
assets = root + "/private/var/MobileAsset/AssetsV2"
for d, dirs, files in os.walk(assets):
    if d.count("/") - assets.count("/") < 6:
        for n in files:
            p = os.path.join(d, n)
            if not os.path.islink(p):
                print("asset", p[len(assets):], os.path.getsize(p), open(p, "rb").read(36).hex() if n.endswith((".dmg", ".im4m", ".root_hash", ".trustcache")) else "")
sys.stdout.flush()
os._exit(0)
