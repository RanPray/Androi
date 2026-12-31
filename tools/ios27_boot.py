#!/usr/bin/env python3
"""Boots iOS 27 under androk with the GPU's host and keeps pictures of its screen, for tools/ios27.sh.

ios27_boot.py <androk> <root> <out dir> <seconds>
"""
import os
import signal
import sys
import time

os.environ.setdefault("ANDROI_SCREEN", "804x1748@2 island")  # this round: two pixels a point
os.environ.setdefault("ANDROI_HZ", "120")  # as a phone that can
os.environ.setdefault("ANDROK_DUMP_FOR", "SpringBoard.app:120,backboardd:120,PosterBoard.app:120")
os.environ.setdefault("ANDROK_OSLOG_FOR", "SpringBoard.app/SpringBoard,Sileo,PosterBoard.app,MercuryPosterExtension,CollectionsPoster,Preferences.app,MobileSafari.app/MobileSafari,audiomxd,Camera.app/Camera,+cameracaptured,mobileassetd,MobileAssetBrain,cryptexd,STExtractionService,Photos.app,AppStore.app,MobileNotes.app")
os.environ.setdefault("ANDROK_TRACE_FOR", "")
import subprocess
subprocess.run([sys.executable, "-m", "pip", "install", "-q", "--break-system-packages", "av"])  # the test cameras
import ui_test as ui
# What the app tells iOS 27, and CoreAnimation's own word on the rates it chooses.
os.environ["ANDROI_SYSTEM_ENV"] = ui.app_const("ENV_27") + ";CA_PRINT_FRAME_RATE_ARBITRATION=1"

os.makedirs(ui.OUT, exist_ok=True)
# As the app does for another screen (rust/src/ios.rs, screen_changed): iOS keeps the size of the last round's.
kept = sys.argv[2] + "/private/var/containers/Shared/SystemGroup/systemgroup.com.apple.mobilegestaltcache/Library/Caches/com.apple.MobileGestalt.plist"
if os.path.exists(kept): os.remove(kept)
# This round: "no liquid glass", as the app writes it.
import plistlib
less = sys.argv[2] + "/private/var/mobile/Library/Preferences/com.apple.Accessibility.plist"
d = plistlib.load(open(less, "rb")) if os.path.exists(less) else {}
d["EnhancedBackgroundContrastEnabled"] = True
plistlib.dump(d, open(less, "wb"), fmt=plistlib.FMT_BINARY)


# A wallpaper as the app applies it, once an earlier round has made PosterBoard's database.
posters = sys.argv[2] + "/private/var/mobile/Library/Application Support/PRBPosterExtensionDataStore/61/PBFPosterExtensionDataStoreSQLiteDatabase.sqlite3"
def chosen(when):
    import sqlite3
    if not os.path.exists(posters): return print("wallpaper", when, "no database", flush=True)
    db = sqlite3.connect(posters)
    print("wallpaper", when, {t: db.execute(f"SELECT * FROM {t} WHERE roleId = 'PRPosterRoleLockScreen'").fetchall() for t in ("posterAttributes", "posterRoleMembership")}, flush=True)
    db.close()
if os.path.exists(posters):
    try: ui.wallpaper()
    except Exception as e: print("wallpaper:", repr(e), flush=True)
chosen("before")

# What Settings plays (tools/testtweak): how loud iOS makes it at each volume.
subprocess.run([os.path.dirname(os.path.abspath(__file__)) + "/webtest/movies.sh", sys.argv[2] + "/private/var/mobile", "tones"], check=True)

host, gpu = ui.gpu_host(1)
screen, t0, seen = ui.Screen(), time.monotonic(), 0
lenses = ui.Lenses()
p = ui.boot(1, gpu)
speaker = ui.Speaker(p)
def watch(until):
    global seen
    while time.monotonic() - t0 < until and p.poll() is None:
        time.sleep(20)
        if len(screen.changes) != seen:
            seen = len(screen.changes)
            screen.shot(f"screen-{time.monotonic() - t0:04.0f}")
        print(f"{time.monotonic() - t0:.0f} s: {seen} pictures, iOS {'runs' if p.poll() is None else 'ended'}, the GPU's host {'runs' if host and host.poll() is None else 'is not there'}", flush=True)


def profile(name, after, secs=20):
    """What the CPUs do from `after` seconds on: by program, androk's own functions and, for the kernel's, what called them."""
    import threading
    def run():
        time.sleep(after)
        data = f"/tmp/{name}.data"
        subprocess.run(["sudo", "perf", "record", "-q", "-a", "-g", "-e", "cpu-clock", "-F", "299", "-o", data, "--", "sleep", str(secs)], stderr=subprocess.STDOUT)
        with open(f"{ui.OUT}/{name}.txt", "w") as f:
            for title, args in (("programs", ["--no-children", "-g", "none", "--sort", "comm,dso"]), ("symbols", ["--no-children", "-g", "none", "--sort", "dso,sym"]),
                                ("callers", ["--children", "-g", "none", "--sort", "sym"]), ("stacks", ["--no-children", "-g", "caller,0.5,callee,function,percent", "--max-stack", "14", "--sort", "sym"])):
                got = subprocess.run(["sudo", "perf", "report", "-i", data, "--stdio", "--percent-limit", "0.3", *args], capture_output=True, text=True, timeout=600)
                f.write(f"##### {title}\n" + "\n".join(l[:200] for l in got.stdout.splitlines() if l.strip())[:300000] + "\n" + got.stderr[-500:] + "\n")
        subprocess.run(["sudo", "rm", "-f", data])
    threading.Thread(target=run, daemon=True).start()


kernel = os.uname().release
if subprocess.run(["sudo", "perf", "--version"], capture_output=True).returncode:
    subprocess.run(["sudo", "apt-get", "install", "-y", "-q", f"linux-tools-{kernel}"], stdout=subprocess.DEVNULL)
profile("perf-boot", 60)
profile("perf-use", 420, 40)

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
    chosen("while iOS runs")
    screen.tilt()  # the wallpaper follows it, as far as it can
    screen.shot("tilted")
    ui.step(screen, p, "unlock", 207, 892, 207, 300, quiet=10, limit=40)
    # Control Center's brightness slider: "androk: brightness" in the log tells what came of it. Where it stands is a guess.
    ui.step(screen, p, "control-center", 390, 4, 390, 450, quiet=8, limit=40)
    ui.step(screen, p, "brightness", 250, 400, 250, 250, 0.6, quiet=8, limit=30)
    ui.step(screen, p, "home", 207, 892, 207, 400, quiet=5, limit=20)
    ui.step(screen, p, "first-page", 0, 0, quiet=8, limit=30, key=0x40)  # iOS can show its second page after the unlock
    ui.step(screen, p, "settings", 350, 640, quiet=10, limit=60)
    speaker.heard("settings")
    for v in (1, 0.75, 0.5, 0.25, 0.1, 1): speaker.tones("tones", v)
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
            for zoom, x in (("half", 127), ("half2", 167), ("one", 247)):  # 0.5x is one or two places left of the chosen one
                ui.step(screen, p, "camera-" + zoom, x, 644, quiet=8, limit=30)
                lenses.asked("camera-" + zoom)
        if name == "calendar": ui.step(screen, p, "calendar-no", 130, 531, quiet=5, limit=20)  # no notifications
    ui.step(screen, p, "home", 207, 892, 207, 400, quiet=5, limit=20)
    ui.step(screen, p, "maps-no", 206, 742, quiet=5, limit=15)  # a question that Maps may have left
    ui.step(screen, p, "maps-cancel", 275, 497, quiet=5, limit=15)
    ui.step(screen, p, "home", 207, 892, 207, 400, quiet=5, limit=20)
    ui.step(screen, p, "page2", 350, 450, 60, 450, quiet=8, limit=30)  # the imported app
    if os.environ.get("ANDROI_TWEAKS") == "1":
        # Sileo and the imported app are the last two, in either order. Each answers its question, then shows its first page.
        for name, x, y in (("last", 64, 631), ("second", 350, 530)):
            ui.step(screen, p, name, x, y, quiet=10, limit=60)
            ui.step(screen, p, name + "-no", 145, 630, quiet=10, limit=40)
            ui.step(screen, p, "home", 207, 892, 207, 400, quiet=5, limit=20)
    watch(end)
ui.stop(p)
chosen("after")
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
# Camera starts at 2x: who multiplies by the ultra wide lens's factor.
with open(sys.argv[3] + "/zoom-code.txt", "w") as f:
    subprocess.run(FUNC + ["3000", "CAMCaptureCapabilities superWideToWideZoomFactorForDevicePosition:", "CAMCaptureCapabilities initWithHostProcess",
                    "CAMZoomControlUtilities shouldEmulateWideDualCameraZoomForMode"], stdout=f, stderr=subprocess.STDOUT, timeout=300)
print("Camera's own list of lenses:", glob.glob(root + "/private/var/mobile/Media/DCIM/.MISC/CAMFallback*"))
# What the camera profile switches on: only the plain values, for all lenses and for the back camera.
plain = lambda d: {k: v for k, v in d.items() if not isinstance(v, (dict, list))}
for f in glob.glob(root + "/System/Library/PrivateFrameworks/CMCapture.framework/V63/AVCaptureSession*.plist"):
    d = plistlib.load(open(f, "rb"))
    print("profile", os.path.basename(f), plain(d.get("AVCaptureDeviceCommonSettings", {})), [plain(x) for x in d["AVCaptureDevices"] if x.get("uniqueName") in ("Back Camera", "Back Ultra Wide Camera")], flush=True)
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
