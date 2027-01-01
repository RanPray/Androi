#!/bin/sh
# Builds out/Slim.videoencoder and out/Slim.videodecoder for iOS (arm64e) with clang and lld; no Mac and no
# Xcode. They go into the root's /System/Library/VideoEncoders and VideoDecoders (rust/ios-drivers).
set -eu
cd "$(dirname "$0")"
ARCH=${IOS_DRIVER_ARCH:-arm64e}
case $ARCH in
    arm64) CPU=apple-a10 ;;
    arm64e) CPU=apple-a12 ;;
    *) echo "unsupported iOS driver architecture: $ARCH" >&2; exit 1 ;;
esac
rm -rf out && mkdir -p out
for f in AndroiVideo AndroiDecoder; do
    clang -x objective-c -target arm64-apple-ios18.0 -mcpu="$CPU" -ffreestanding -nostdlibinc -fno-objc-arc \
        -fvisibility=hidden -O2 -Wall -Werror -Wno-unused-parameter -Wno-unused-function -c $f.m -o out/$f.o
done

# What the libraries export, as far as the plug-ins use it.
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
lib CoreFoundation $F/CoreFoundation.framework/CoreFoundation "_CFArrayGetValueAtIndex _CFDictionarySetValue _CFRelease _CFRetain _kCFBooleanTrue
    ___CFConstantStringClassReference _OBJC_CLASS_\$_NSDictionary"
lib Foundation $F/Foundation.framework/Foundation "_OBJC_CLASS_\$_NSNumber"
lib CoreMedia $F/CoreMedia.framework/CoreMedia "_CMBaseObjectGetDerivedStorage _CMDerivedObjectCreate _CMBlockBufferCreateWithMemoryBlock
    _CMBlockBufferCopyDataBytes _CMBlockBufferGetDataLength _CMFormatDescriptionGetExtension _CMSampleBufferGetDataBuffer
    _CMVideoFormatDescriptionGetDimensions _CMVideoFormatDescriptionGetH264ParameterSetAtIndex
    _CMVideoFormatDescriptionGetHEVCParameterSetAtIndex _kCMFormatDescriptionExtension_FullRangeVideo
    _CMBlockBufferGetDataPointer _CMSampleBufferCreateReady _CMSampleBufferGetSampleAttachmentsArray
    _CMVideoFormatDescriptionCreateFromH264ParameterSets _kCMSampleAttachmentKey_NotSync"
lib CoreVideo $F/CoreVideo.framework/CoreVideo "_CVPixelBufferPoolCreatePixelBuffer _CVPixelBufferGetBaseAddressOfPlane _CVPixelBufferGetBytesPerRowOfPlane
    _CVPixelBufferGetHeight _CVPixelBufferGetPixelFormatType _CVPixelBufferGetWidth _CVPixelBufferLockBaseAddress
    _CVPixelBufferUnlockBaseAddress _kCVPixelBufferHeightKey _kCVPixelBufferIOSurfacePropertiesKey
    _kCVPixelBufferPixelFormatTypeKey _kCVPixelBufferWidthKey"
lib VideoToolbox $F/VideoToolbox.framework/VideoToolbox "_VTVideoEncoderGetClassID _VTRegisterVideoEncoderWithInfo
    _VTEncoderSessionSetPixelBufferAttributes _VTEncoderSessionEmitEncodedFrame _kVTEncodeFrameOptionKey_ForceKeyFrame
    _kVTPropertyReadWriteStatusKey _kVTPropertyReadWriteStatus_ReadWrite
    _VTVideoDecoderGetClassID _VTRegisterVideoDecoderWithInfo _VTDecoderSessionSetPixelBufferAttributes
    _VTDecoderSessionGetPixelBufferPool _VTDecoderSessionEmitDecodedFrame"

LD=$(command -v ld64.lld || ls /usr/lib/llvm-*/bin/ld64.lld | tail -1)
plugin() {
    "$LD" -arch arm64 -platform_version ios 18.0 18.0 -dylib -install_name "/System/Library/$2" \
        -fixup_chains -adhoc_codesign "out/$1.o" out/*.tbd -o "out/$(basename "$2")"
    if [ "$ARCH" = arm64e ]; then python3 ../androaudio/arm64e.py "out/$(basename "$2")"; fi
}
plugin AndroiVideo VideoEncoders/Slim.videoencoder
plugin AndroiDecoder VideoDecoders/Slim.videodecoder
