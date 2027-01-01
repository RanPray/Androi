#!/bin/sh
# Builds the test app and packs it: tools/testapp/build.sh out.ipa
set -eu
out=$(realpath "$1")
cd "$(dirname "$0")"
T=$(mktemp -d)
A="$T/Payload/Test.app"
mkdir -p "$A"
clang -target arm64-apple-ios18.0 -O2 -c main.c -o "$T/main.o"
LD=$(command -v ld64.lld || ls /usr/lib/llvm*/bin/ld64.lld | head -1)
"$LD" -arch arm64 -platform_version ios 18.0 18.0 -e _main -o "$A/Test" "$T/main.o" ../../rust/guest/libSystem.tbd
python3 - "$T" "$out" <<'PY'
import os, plistlib, sys, zipfile
top, out = sys.argv[1:]
info = dict(CFBundleIdentifier="com.androi.test", CFBundleExecutable="Test", CFBundleName="Test", CFBundleDisplayName="Imported",
    CFBundlePackageType="APPL", CFBundleVersion="1", CFBundleShortVersionString="1.0", CFBundleInfoDictionaryVersion="6.0",
    CFBundleSupportedPlatforms=["iPhoneOS"], MinimumOSVersion="15.0", LSRequiresIPhoneOS=True, UIDeviceFamily=[1, 2], UILaunchScreen={})
with open(f"{top}/Payload/Test.app/Info.plist", "wb") as f:
    plistlib.dump(info, f, fmt=plistlib.FMT_BINARY)
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for n in ("Info.plist", "Test"):
        z.write(f"{top}/Payload/Test.app/{n}", f"Payload/Test.app/{n}")
PY
rm -r "$T"
