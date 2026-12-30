#!/bin/sh
# Builds out/AndroiTest.dylib (arm64 and arm64e) and its filter for the test of tweak injection:
# clang and lld, no Mac.
set -eu
cd "$(dirname "$0")"
rm -rf out && mkdir out
clang -target arm64-apple-ios18.0 -mcpu=apple-a12 -ffreestanding -O2 -Wall -Werror -c tweak.c -o out/tweak.o
lib() {
    printf -- "--- !tapi-tbd\ntbd-version: 4\ntargets: [ arm64-ios ]\ninstall-name: '%s'\nexports:\n  - targets: [ arm64-ios ]\n    symbols: [ %s ]\n...\n" "$2" "$3" > "out/$1.tbd"
}
lib libSystem /usr/lib/libSystem.B.dylib "___error, _dprintf, _getpgid, _getprogname, _strtol, _access, _strcmp, _dlopen, __dispatch_main_q, _dispatch_time, _dispatch_after_f, dyld_stub_binder"
lib libobjc /usr/lib/libobjc.A.dylib "_objc_getClass, _objc_msgSend, _sel_registerName"
lib libellekit /var/jb/usr/lib/libellekit.dylib "_MSHookFunction, _MSHookMessageEx"
LLD=$(command -v ld64.lld || ls /usr/lib/llvm-*/bin/ld64.lld | tail -1)
for a in arm64 arm64e; do
    "$LLD" -arch arm64 -platform_version ios 18.0 18.0 -dylib -fixup_chains -adhoc_codesign -install_name \
        /var/jb/usr/lib/TweakInject/AndroiTest.dylib out/tweak.o out/libSystem.tbd out/libobjc.tbd out/libellekit.tbd -o out/$a
done
python3 ../../androaudio/arm64e.py out/arm64e
LIPO=$(command -v llvm-lipo || ls /usr/lib/llvm-*/bin/llvm-lipo | tail -1)
"$LIPO" -create out/arm64 out/arm64e -output out/AndroiTest.dylib
cat > out/AndroiTest.plist <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>Filter</key><dict>
<key>Bundles</key><array><string>com.apple.springboard</string><string>com.apple.Preferences</string></array>
<key>Executables</key><array><string>mediaserverd</string></array>
</dict></dict></plist>
P
