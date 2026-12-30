#!/bin/sh
# Builds rust/ios-drivers/usr/lib/androi-tell.dylib (arm64, as YouTube is): clang and lld, no Mac.
set -eu
cd "$(dirname "$0")"
rm -rf out && mkdir out
# -fexceptions: an exception of the app passes through these functions to the app's own handler; without it the app ends.
clang -target arm64-apple-ios18.0 -mcpu=apple-a12 -ffreestanding -fexceptions -funwind-tables -O2 -Wall -Werror -c tell.c -o out/tell.o
lib() {
    printf -- "--- !tapi-tbd\ntbd-version: 4\ntargets: [ arm64-ios ]\ninstall-name: '%s'\nexports:\n  - targets: [ arm64-ios ]\n    symbols: [ %s ]\n...\n" "$2" "$3" > "out/$1.tbd"
}
lib libSystem /usr/lib/libSystem.B.dylib "_dprintf, _snprintf, _strstr, _strcmp, _strncmp, _strchr, _clock_gettime_nsec_np, _backtrace, __dyld_get_image_header, __dyld_get_image_name, __tlv_bootstrap, ___stack_chk_fail, ___stack_chk_guard, dyld_stub_binder"
lib libobjc /usr/lib/libobjc.A.dylib "_objc_getClass, _objc_msgSend, _sel_registerName, _object_getClassName, _object_getClass, _class_getSuperclass, _class_getInstanceMethod, _method_setImplementation"
LLD=$(command -v ld64.lld || ls /usr/lib/llvm-*/bin/ld64.lld | tail -1)
mkdir -p ../../rust/ios-drivers/usr/lib
"$LLD" -arch arm64 -platform_version ios 18.0 18.0 -dylib -fixup_chains -adhoc_codesign -install_name /usr/lib/androi-tell.dylib \
    out/tell.o out/libSystem.tbd out/libobjc.tbd -o ../../rust/ios-drivers/usr/lib/androi-tell.dylib
