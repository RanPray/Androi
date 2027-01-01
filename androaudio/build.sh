#!/bin/sh
# Builds out/AndroiAudio.driver for iOS (arm64e) with clang and lld; no Mac and no Xcode. It goes
# into the root's /Library/Audio/Plug-Ins/HAL.
set -eu
cd "$(dirname "$0")"
ARCH=${IOS_DRIVER_ARCH:-arm64e}
case $ARCH in
    arm64) CPU=apple-a10 ;;
    arm64e) CPU=apple-a12 ;;
    *) echo "unsupported iOS driver architecture: $ARCH" >&2; exit 1 ;;
esac
B=out/AndroiAudio.driver
rm -rf out && mkdir -p "$B"
clang -target arm64-apple-ios18.0 -mcpu="$CPU" -ffreestanding -nostdlibinc -O2 -Wall -Werror \
    -Wno-unused-parameter -Wno-multichar -Wno-four-char-constants -c AndroiAudio.c -o out/driver.o

# What the libraries export, as far as the driver uses it.
lib() {
    cat > "out/$1.tbd" <<TBD
--- !tapi-tbd
tbd-version:     4
targets:         [ arm64-ios ]
install-name:    '$2'
exports:
  - targets:         [ arm64-ios ]
    symbols:         [ $(echo "$3" | tr -s ' \n' ',,' | sed 's/^,//;s/,$//;s/,/, /g') ]
...
TBD
}
lib libSystem /usr/lib/libSystem.B.dylib "___error ___stack_chk_fail ___stack_chk_guard __os_log_impl
    _close _dlopen _mach_absolute_time _mach_timebase_info _memcpy _memset _nanosleep _open _os_log_create
    _os_log_type_enabled _poll _pthread_create _pthread_detach _pthread_mutex_lock _pthread_mutex_unlock
    _pthread_once _read _setsockopt _signal _strncmp _sysctlbyname _write dyld_stub_binder"
lib libobjc /usr/lib/libobjc.A.dylib "_objc_getClass _objc_msgSend _sel_registerName"
lib CoreFoundation /System/Library/Frameworks/CoreFoundation.framework/CoreFoundation "_CFDictionaryGetTypeID
    _CFDictionaryGetValue _CFEqual _CFGetTypeID _CFNumberGetTypeID _CFNumberGetValue _CFPreferencesCopyAppValue
    _CFRelease _CFUUIDCreateFromUUIDBytes _CFUUIDGetConstantUUIDWithBytes ___CFConstantStringClassReference"

LD=$(command -v ld64.lld || ls /usr/lib/llvm-*/bin/ld64.lld | tail -1)
"$LD" -arch arm64 -platform_version ios 18.0 18.0 -bundle -fixup_chains -adhoc_codesign \
    out/driver.o out/CoreFoundation.tbd out/libobjc.tbd out/libSystem.tbd -o "$B/AndroiAudio"
if [ "$ARCH" = arm64e ]; then python3 arm64e.py "$B/AndroiAudio"; fi
cp Info.plist "$B/"
