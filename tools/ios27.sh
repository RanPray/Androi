#!/bin/bash
# A push that changes this file starts a job with a fresh system; see .github/workflows/ios27.yml.
# Last round: 0.3 as it goes out, at 2x without its glass
# Programs of iOS 27 under androk, for .github/workflows/ios27.yml: from the smallest to launchd. Logs go to logs27/.
if [ "$1" = wait ]; then # for a commit after this one, 25 minutes at most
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
rust/target/release/androi-ci ready iosroot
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
# iOS on the GPU's path (lavapipe), with pictures of the screen.
GPU_HOST=tools/gpu-linux/out/gpu-host timeout 1700 python3 tools/ios27_boot.py androk/target/release/androk iosroot logs27 600 | tee logs27/watch.txt
pkill -KILL androk; pkill -KILL gpu-host
rm -f logs27/*.sock; ls -la logs27
gzip -f logs27/*.log
exit 0
