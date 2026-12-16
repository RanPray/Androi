#!/bin/sh
# Builds AndroiAudio.driver for iOS (arm64e) on a Mac with Xcode: out/AndroiAudio.driver,
# which goes into the root's /Library/Audio/Plug-Ins/HAL. After iDroid's scripts/build-audio.sh.
set -eu
cd "$(dirname "$0")"
SDK=$(xcrun --sdk iphoneos --show-sdk-path)
B=out/AndroiAudio.driver
rm -rf out && mkdir -p "$B"
xcrun clang -arch arm64e -isysroot "$SDK" -miphoneos-version-min=${IOS_MIN:-16.0} -O1 -Wall -Wno-unused-parameter \
    -bundle -framework CoreFoundation -framework CoreAudio -lobjc AndroiAudio.c -o "$B/AndroiAudio"
# dyld loads nothing unsigned; an ad hoc signature does.
codesign -f -s - "$B/AndroiAudio"
cp Info.plist "$B/"
ls -la "$B"
