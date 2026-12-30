#!/bin/sh
# Builds out/tell.dylib (arm64 and arm64e): clang and lld, no Mac.
set -eu
cd "$(dirname "$0")"
rm -rf out && mkdir out
clang -target arm64-apple-ios18.0 -mcpu=apple-a12 -ffreestanding -O2 -Wall -Werror -c tell.c -o out/tell.o
lib() {
    printf -- "--- !tapi-tbd\ntbd-version: 4\ntargets: [ arm64-ios ]\ninstall-name: '%s'\nexports:\n  - targets: [ arm64-ios ]\n    symbols: [ %s ]\n...\n" "$2" "$3" > "out/$1.tbd"
}
lib libSystem /usr/lib/libSystem.B.dylib "_dprintf, _snprintf, _strstr, _strlen, _clock_gettime_nsec_np, _backtrace, __dyld_get_image_header, __dyld_get_image_name, __tlv_bootstrap, ___stack_chk_fail, ___stack_chk_guard, dyld_stub_binder"
lib libobjc /usr/lib/libobjc.A.dylib "_objc_getClass, _objc_msgSend, _sel_registerName, _object_getClassName, _object_getClass, _class_getSuperclass, _class_getInstanceMethod, _method_setImplementation"
LLD=$(command -v ld64.lld || ls /usr/lib/llvm-*/bin/ld64.lld | tail -1)
for a in arm64 arm64e; do
    "$LLD" -arch arm64 -platform_version ios 18.0 18.0 -dylib -fixup_chains -adhoc_codesign -install_name /var/jb/usr/lib/TweakInject.dylib \
        out/tell.o out/libSystem.tbd out/libobjc.tbd -o out/$a
done
python3 ../../androaudio/arm64e.py out/arm64e
LIPO=$(command -v llvm-lipo || ls /usr/lib/llvm-*/bin/llvm-lipo | tail -1)
"$LIPO" -create out/arm64 out/arm64e -output out/tell.dylib
