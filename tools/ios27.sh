#!/bin/bash
# A push that changes this file starts a job with a fresh system; see .github/workflows/ios27.yml.
# Last round: a block's release no longer holds the ring the display's signals go behind (the standing Lock Screen)
# Programs of iOS 27 under androk, for .github/workflows/ios27.yml: from the smallest to launchd. Logs go to logs27/.
if [ "$1" = wait ]; then # for a commit after this one, 25 minutes at most
  [ "$GITHUB_REF_NAME" != andarium ] || exit 0 # it would try androk-dev, not this branch
  old=$(git rev-parse HEAD)
  for _ in $(seq 100); do
    git fetch -q --depth 1 origin androk-dev; new=$(git rev-parse FETCH_HEAD)
    [ "$new" != "$old" ] && break
    sleep 15
  done
  [ "$new" = "$old" ] && exit 0
  echo again=1 >> "$GITHUB_OUTPUT"
  git checkout -q --force "$new" && git log --oneline -1
  (cd androk && cargo build --release) && (cd rust && cargo build --release --bin androi-ci --bin androi-ipa) || exit 1
  exec bash tools/ios27.sh
fi
pkill -KILL androk; rm -rf logs27
mkdir -p logs27
run() { # name, seconds, program and arguments
  local n=$1 t=$2; shift 2
  timeout -s KILL "$t" androk/target/release/androk --root iosroot ${TRACE---trace} --log "logs27/$n.log" "$@" > "logs27/$n.out" 2>&1
  echo "=== $* : exit $?"
  grep -a 'shared cache\|abort\|crashed\|not loaded\|unknown\|not handled' "logs27/$n.log" "logs27/$n.out" | cut -d: -f2- | sort | uniq -c | sort -rn | head -20 | cut -c1-240
  head -c 1500 "logs27/$n.out" | head -20
}
ls iosroot/private/preboot/Cryptexes/OS/System/Library/Caches/com.apple.dyld/ | wc -l
# The apps in /Applications, SpringBoard's PosterBoard among them: a job that began without them gets them here.
if [ ! -e iosroot/Applications/PosterBoard.app/PosterBoard ]; then
  U="https://updates.cdn-apple.com/2026FallFCS/4c230496-5bab-4de7-ba87-8c403bec5394/iPhone19,2,iPhone19,3,iPhone19,7_27.3_24C69_Restore.ipsw"
  python3 tools/fetch-member.py "$U" 141-81742-101.dmg.aea os.aea && rust/target/release/androi-desktop --aea os.aea os.dmg && rm os.aea &&
    rust/target/release/androi-ci apps os.dmg iosroot
  rm -f os.aea os.dmg; ls iosroot/Applications | wc -l; df -h / | tail -1
fi
# On andarium: with Settings' "Without widgets".
[ "$GITHUB_REF_NAME" != andarium ] || { mkdir -p /tmp/androi; echo no_widgets=1 > /tmp/androi/settings; }
rust/target/release/androi-ci ready iosroot
# The speaker's tunings that ios.rs, plain_speaker bypasses: the model's names
ls iosroot/Library/Audio/Tunings/*/VAD | grep -i speaker | tee logs27/speaker.txt
python3 - iosroot/System/Library/PrivateFrameworks/CMCapture.framework/V63 <<'EOF'
import os, plistlib, sys
for f in ("AVCaptureSession.apple.plist", "AVCaptureSession.plist"):
    p = os.path.join(sys.argv[1], f)
    if not os.path.exists(p): print(f, "is not there"); continue
    plain = lambda d: {k: v for k, v in d.items() if not isinstance(v, (dict, list))}
    print(f, "for all:", plain(plistlib.load(open(p, "rb")).get("AVCaptureDeviceCommonSettings", {})))
    for d in plistlib.load(open(p, "rb")).get("AVCaptureDevices", []):
        m = d.get("MultiStream", {})
        if d.get("uniqueName") == "Back Camera": print(f, "back:", plain(d))
        print(f, d.get("uniqueName"), d.get("deviceType"), d.get("position"), "presets", len(m.get("AVCaptureSessionPresets", {})), "streams", list(m.get("FigCaptureStreamFormats", {}))[:3])
EOF
ls -la iosroot/System/Library/MediaCapture
# An app of an open source project: iOS registers it when it starts ("lsrebuild: org.videolan.vlc-ios: ok" in the log).
[ -f vlc.ipa ] || curl -fsSL --retry 3 -m 600 -o vlc.ipa https://download.videolan.org/pub/videolan/vlc-iOS/3.6.4/VLC-iOS.ipa
rust/target/release/androi-ipa vlc.ipa iosroot
# The app database remembers what an earlier round's kernel could run: iOS makes it anew.
find iosroot/private/var -name '*.csstore*' -print -delete | head
ls -la iosroot/System/Library/PrivateFrameworks/EmailDaemon.framework | grep -i 'mom\|plist'
run tzinit 180 /usr/libexec/tzinit
# Prepared above as 0.3 did it; from here for a CPU without pointer authentication and LRCPC2.
export ANDROK_NOPAC=1
run tzinit-old 900 /usr/libexec/tzinit
python3 -c "import numpy" 2>/dev/null || python3 -m pip install -q --break-system-packages numpy
python3 tools/newer_isa.py iosroot/private/preboot/Cryptexes/OS/System/Library/Caches/com.apple.dyld | tee logs27/isa.txt
# Sileo, ElleKit and the test's tweak, as in build.yml's ui-tweaks.
command -v ld64.lld ld64.lld-18 >/dev/null || ls /usr/lib/llvm-*/bin/ld64.lld >/dev/null 2>&1 || sudo apt-get install -y -q clang lld llvm > /dev/null
if [ ! -e iosroot/private/var/db/androi-sileo ]; then
  (time timeout 900 rust/target/release/androi-ipa sileo sileo-parts iosroot androk/target/release/androk) > logs27/sileo-setup.txt 2>&1; echo "sileo set-up: exit $?"
  tail -n 60 logs27/sileo-setup.txt | cut -c1-240
fi
(tools/testtweak/build.sh && cp tools/testtweak/out/AndroiTest.{dylib,plist} iosroot/private/var/jb/usr/lib/TweakInject/) 2>&1 | tail -5
rm -f iosroot/private/var/mobile/.eksafemode iosroot/private/var/jb/var/mobile/.eksafemode iosroot/private/var/jb/usr/lib/ellekit/.safemode
mkdir -p iosroot/private/var/db/androi-inbox; touch iosroot/private/var/db/androi-inbox/.sileo # as after a set-up on the phone
run launchctl 60 /var/jb/usr/bin/launchctl error 147
O=$(ls /usr/lib/llvm-*/bin/llvm-objdump llvm-objdump 2>/dev/null | head -1)
$O -d --no-show-raw-insn --arch=arm64e iosroot/sbin/launchd 2>/dev/null > /tmp/ld.txt; grep -n '#0x93\b' /tmp/ld.txt | head -20 | tee logs27/launchd-147.txt
strings -n 12 iosroot/sbin/launchd | grep 'com.apple.private\|com.apple.security' > logs27/launchd-names.txt
grep -B60 -A6 '#0x93$' /tmp/ld.txt | cut -c1-110 | head -400 >> logs27/launchd-147.txt
run dpkg 120 /var/jb/usr/bin/dpkg -l
run uicache 60 /var/jb/usr/bin/dash -c 'echo hello; ls /var/jb/Applications'
export ANDROI_TWEAKS=1
command -v ffmpeg > /dev/null || { sudo apt-get update -q && sudo apt-get install -y -q --no-install-recommends ffmpeg; } > /dev/null
# iOS on the GPU's path (lavapipe), with pictures of the screen.
GPU_HOST=tools/gpu-linux/out/gpu-host timeout 1700 python3 tools/ios27_boot.py androk/target/release/androk iosroot logs27 600 | tee logs27/watch.txt
pkill -KILL androk; pkill -KILL gpu-host
rm -f logs27/*.sock; ls -la logs27
echo '== brightness'; grep -a 'androk: brightness' logs27/boot1.log | cut -d: -f2- | tail -n 40
echo '== sound'; grep -E '^(settings|tones):' logs27/steps.txt | tee -a logs27/speaker.txt
echo '== tweaks'; grep -a -o 'androi-tweak: .*' logs27/boot1.log | sort | uniq -c | head -40; grep -a 'tweaks go into' logs27/boot1.log | cut -d: -f2- | sort | uniq -c; ls -la iosroot/private/var/mobile/.eksafemode 2>/dev/null
gzip -f logs27/*.log
# Up to 5 steps in a row show nothing new in a good run; a screen that stood still for good made 18 and more, with no crash.
python3 - <<'EOF'
import itertools, sys
told = [("NO new" in l) for l in open("logs27/steps.txt", errors="replace") if "NO new" in l or "first picture after" in l]
most = max((len(list(g)) for none, g in itertools.groupby(told) if none), default=0)
print(f"== {len(told)} steps, {most} in a row without a new picture")
if most >= 6 or not told: sys.exit("THE SCREEN STOOD STILL")
EOF
