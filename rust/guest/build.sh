#!/bin/sh
# Builds lsrebuild for iOS on Linux (clang and ld64.lld from LLVM), signed with the entitlements
# LaunchServices asks for. Output: lsrebuild, committed next to this script.
set -e
cd "$(dirname "$0")"
LD=$(command -v ld64.lld || ls /usr/lib/llvm*/bin/ld64.lld | head -1)
clang -target arm64-apple-ios18.0 -O2 -c lsrebuild.c -o /tmp/lsrebuild.o
"$LD" -arch arm64 -platform_version ios 18.0 18.0 -headerpad 0x200 -e _main -o lsrebuild /tmp/lsrebuild.o libSystem.tbd
python3 -I sign.py lsrebuild com.androi.lsrebuild platform-application com.apple.private.security.no-sandbox \
    com.apple.lsapplicationworkspace.rebuildappdatabases com.apple.private.coreservices.canmaplsdatabase \
    com.apple.private.MobileContainerManager.allowed com.apple.private.security.container-manager \
    com.apple.managedconfiguration.profiled-access
rm -f /tmp/lsrebuild.o
