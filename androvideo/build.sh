#!/bin/sh
# Builds out/Slim.videoencoder for iOS (arm64e) with clang and lld; no Mac and no Xcode. It goes into
# the root's /System/Library/VideoEncoders (rust/ios-drivers).
set -eu
cd "$(dirname "$0")"
rm -rf out && mkdir -p out
clang -x objective-c -target arm64-apple-ios18.0 -mcpu=apple-a12 -ffreestanding -nostdlibinc -fno-objc-arc \
    -fvisibility=hidden -O2 -Wall -Werror -Wno-unused-parameter \
    -c AndroiVideo.m -o out/video.o

# What the libraries export, as far as the plug-in uses it.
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
F=/System/Library/Frameworks
lib libSystem /usr/lib/libSystem.B.dylib "___error ___stack_chk_fail ___stack_chk_guard _close _free _malloc _memcpy _memset _open
    _read _send _shutdown _bzero _dispatch_queue_create _dispatch_async_f _dispatch_sync_f _dispatch_semaphore_create
    _dispatch_semaphore_wait _dispatch_semaphore_signal _dispatch_release dyld_stub_binder"
lib libobjc /usr/lib/libobjc.A.dylib "_objc_autoreleasePoolPop _objc_autoreleasePoolPush _objc_msgSend"
lib CoreFoundation $F/CoreFoundation.framework/CoreFoundation "_CFArrayGetValueAtIndex _CFDictionarySetValue _CFRelease _kCFBooleanTrue
    ___CFConstantStringClassReference _OBJC_CLASS_\$_NSDictionary"
lib Foundation $F/Foundation.framework/Foundation "_OBJC_CLASS_\$_NSNumber"
lib CoreMedia $F/CoreMedia.framework/CoreMedia "_CMBaseObjectGetDerivedStorage _CMDerivedObjectCreate _CMBlockBufferCreateWithMemoryBlock
    _CMBlockBufferGetDataPointer _CMSampleBufferCreateReady _CMSampleBufferGetSampleAttachmentsArray
    _CMVideoFormatDescriptionCreateFromH264ParameterSets _kCMSampleAttachmentKey_NotSync"
lib CoreVideo $F/CoreVideo.framework/CoreVideo "_CVPixelBufferGetBaseAddressOfPlane _CVPixelBufferGetBytesPerRowOfPlane
    _CVPixelBufferGetHeight _CVPixelBufferGetPixelFormatType _CVPixelBufferGetWidth _CVPixelBufferLockBaseAddress
    _CVPixelBufferUnlockBaseAddress _kCVPixelBufferHeightKey _kCVPixelBufferIOSurfacePropertiesKey
    _kCVPixelBufferPixelFormatTypeKey _kCVPixelBufferWidthKey"
lib VideoToolbox $F/VideoToolbox.framework/VideoToolbox "_VTVideoEncoderGetClassID _VTRegisterVideoEncoderWithInfo
    _VTEncoderSessionSetPixelBufferAttributes _VTEncoderSessionEmitEncodedFrame _kVTEncodeFrameOptionKey_ForceKeyFrame"

LD=$(command -v ld64.lld || ls /usr/lib/llvm-*/bin/ld64.lld | tail -1)
"$LD" -arch arm64 -platform_version ios 18.0 18.0 -dylib -install_name /System/Library/VideoEncoders/Slim.videoencoder \
    -fixup_chains -adhoc_codesign out/video.o out/*.tbd -o out/Slim.videoencoder
python3 ../androaudio/arm64e.py out/Slim.videoencoder
