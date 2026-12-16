#!/bin/sh
# Builds AndroiGPU.bundle for iOS (arm64e) on a Mac with Xcode: out/AndroiGPU.bundle.
set -eu
cd "$(dirname "$0")"
SDK=$(xcrun --sdk iphoneos --show-sdk-path)
B=out/AndroiGPU.bundle
rm -rf out && mkdir -p "$B"
xcrun clang -arch arm64e -isysroot "$SDK" -miphoneos-version-min=${IOS_MIN:-16.0} -fobjc-arc -Os -Wall \
    -bundle -framework Foundation IOGPU.tbd AndroiGPU.m -o "$B/AndroiGPU"
cp Info.plist "$B/"
ls -la "$B"
