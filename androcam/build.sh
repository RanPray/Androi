#!/bin/sh
# Builds out/H16ISP.mediacapture for iOS (arm64e) with clang and lld; no Mac and no Xcode. It goes
# into the root's /System/Library/MediaCapture (rust/ios-drivers).
set -eu
cd "$(dirname "$0")"
ARCH=${IOS_DRIVER_ARCH:-arm64e}
case $ARCH in
    arm64) CPU=apple-a10 ;;
    arm64e) CPU=apple-a12 ;;
    *) echo "unsupported iOS driver architecture: $ARCH" >&2; exit 1 ;;
esac
rm -rf out && mkdir -p out
clang -x objective-c -target arm64-apple-ios18.0 -mcpu="$CPU" -ffreestanding -nostdlibinc -fblocks -fno-objc-arc \
    -fvisibility=hidden -O2 -Wall -Werror -Wno-unused-parameter \
    -c AndroiCamera.m -o out/camera.o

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
F=/System/Library/Frameworks P=/System/Library/PrivateFrameworks
lib libSystem /usr/lib/libSystem.B.dylib "___error _access ___stack_chk_fail ___stack_chk_guard __os_log_impl _close _dup _free
    _malloc _memcpy _memset _open _os_log_create _os_log_type_enabled _pthread_cond_broadcast _pthread_cond_destroy
    _pthread_cond_init _pthread_cond_wait _pthread_create _pthread_detach _pthread_mutex_destroy _pthread_mutex_init
    _pthread_mutex_lock _pthread_mutex_unlock _pthread_self _read _send _shutdown _bzero dyld_stub_binder"
lib libobjc /usr/lib/libobjc.A.dylib "_objc_alloc_init _objc_autoreleasePoolPop _objc_autoreleasePoolPush _objc_enumerationMutation
    _objc_getClass _objc_msgSend _sel_registerName _class_getInstanceMethod _method_setImplementation _objc_retain
    _objc_release _objc_autorelease"
lib CoreFoundation $F/CoreFoundation.framework/CoreFoundation "_CFArrayCreateCopy _CFDictionaryGetTypeID _CFEqual _CFGetTypeID _CFRelease _CFRetain _kCFNull
    ___CFConstantStringClassReference _OBJC_CLASS_\$_NSArray _OBJC_CLASS_\$_NSDictionary _OBJC_CLASS_\$_NSMutableArray
    _OBJC_CLASS_\$_NSMutableDictionary"
lib Foundation $F/Foundation.framework/Foundation "_OBJC_CLASS_\$_NSNumber"
lib CoreMedia $F/CoreMedia.framework/CoreMedia "_CMBaseObjectGetDerivedStorage _CMClockGetHostTimeClock _CMClockGetTime
    _CMDerivedObjectCreate _CMSampleBufferGetImageBuffer _CMSampleBufferGetPresentationTimeStamp _CMTimeAdd
    _CMTimeGetSeconds _CMTimeMake _CMVideoFormatDescriptionCreate"
lib CoreVideo $F/CoreVideo.framework/CoreVideo "_CVBufferCopyAttachment _CVBufferSetAttachment
    _CVPixelBufferGetBaseAddress _CVPixelBufferGetBaseAddressOfPlane _CVPixelBufferGetBytesPerRow
    _CVPixelBufferGetBytesPerRowOfPlane _CVPixelBufferGetHeight _CVPixelBufferGetHeightOfPlane
    _CVPixelBufferGetPixelFormatType _CVPixelBufferGetPlaneCount _CVPixelBufferGetWidth _CVPixelBufferGetWidthOfPlane
    _CVPixelBufferLockBaseAddress _CVPixelBufferPoolCreate _CVPixelBufferPoolCreatePixelBuffer
    _CVPixelBufferPoolCreatePixelBufferWithAuxAttributes _CVPixelBufferUnlockBaseAddress
    _kCVImageBufferYCbCrMatrixKey _kCVImageBufferYCbCrMatrix_ITU_R_601_4 _kCVImageBufferYCbCrMatrix_ITU_R_709_2
    _kCVPixelBufferHeightKey _kCVPixelBufferIOSurfacePropertiesKey _kCVPixelBufferPixelFormatTypeKey
    _kCVPixelBufferPoolAllocationThresholdKey _kCVPixelBufferWidthKey"
lib vImage $F/Accelerate.framework/Frameworks/vImage.framework/vImage "_kvImage_YpCbCrToARGBMatrix_ITU_R_601_4
    _kvImage_YpCbCrToARGBMatrix_ITU_R_709_2 _vImageConvert_420Yp8_CbCr8ToARGB8888
    _vImageConvert_YpCbCrToARGB_GenerateConversion _vImageScale_CbCr8 _vImageScale_Planar8"
lib CMCapture $P/CMCapture.framework/CMCapture "_BWCMSampleBufferCreateCopyWithNewPixelBuffer"
lib CMCaptureDevice $P/CMCaptureDevice.framework/CMCaptureDevice "_FigCaptureDeviceGetClassID _FigCaptureStreamGetClassID"

LD=$(command -v ld64.lld || ls /usr/lib/llvm-*/bin/ld64.lld | tail -1)
"$LD" -arch arm64 -platform_version ios 18.0 18.0 -dylib -install_name /System/Library/MediaCapture/H16ISP.mediacapture \
    -fixup_chains -adhoc_codesign out/camera.o out/*.tbd -o out/H16ISP.mediacapture
if [ "$ARCH" = arm64e ]; then python3 ../androaudio/arm64e.py out/H16ISP.mediacapture; fi
