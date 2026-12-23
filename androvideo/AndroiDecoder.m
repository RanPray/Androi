// SPDX-License-Identifier: GPL-3.0-or-later

// After iDroid's decoder (github.com/tiann/iDroid, kernel/avc.cpp, GPL-3.0).
//
// The phone's H.264 and HEVC decoders for iOS. An iPhone decodes video with a chip; without one iOS does it on
// the CPU, and tells apps that ask that there is no hardware for it. VideoToolbox loads each decoder of a fixed
// list of files; this one takes the name of a chip that iOS 18 no longer has (VideoDecoders/Slim.videodecoder,
// SLIMRegister). /dev/androi-decoder is a connection to the app (androk/src/camera.rs, rust/src/decoder.rs): four
// u32 go out, the codec, width, height and the number of parameter sets, then each set after its size, and a u32
// comes back: 1, or 0 for a stream the phone does not decode. Then each sample goes out after its size, or a size
// of 0 for the pictures still on their way, and pictures come back, each after its sample's number (from 1) and
// a 1, as NV12; a 0 for the 1 says there is none for that sample. The number 0 ends the answer.
#include "link.h"

typedef struct { int32_t width, height; } CMVideoDimensions;
extern const void* VTVideoDecoderGetClassID(void);
extern OSStatus VTRegisterVideoDecoderWithInfo(uint32_t codec, CFDictionaryRef, int (*)(uint32_t, CFAllocatorRef, CFTypeRef*));
extern OSStatus VTDecoderSessionSetPixelBufferAttributes(void* session, CFDictionaryRef);
extern CVPixelBufferPoolRef VTDecoderSessionGetPixelBufferPool(void* session);
extern OSStatus VTDecoderSessionEmitDecodedFrame(void* session, void* frame, OSStatus, uint32_t flags, CVPixelBufferRef);
extern CMVideoDimensions CMVideoFormatDescriptionGetDimensions(CMVideoFormatDescriptionRef);
extern CFTypeRef CMFormatDescriptionGetExtension(CMVideoFormatDescriptionRef, CFStringRef);
extern OSStatus CMVideoFormatDescriptionGetH264ParameterSetAtIndex(CMVideoFormatDescriptionRef, size_t, const uint8_t**, size_t*, size_t*, int*);
extern OSStatus CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(CMVideoFormatDescriptionRef, size_t, const uint8_t**, size_t*, size_t*, int*);
extern CMBlockBufferRef CMSampleBufferGetDataBuffer(CMSampleBufferRef);
extern size_t CMBlockBufferGetDataLength(CMBlockBufferRef);
extern OSStatus CMBlockBufferCopyDataBytes(CMBlockBufferRef, size_t at, size_t n, void*);
extern const CFTypeRef kCFBooleanTrue;
extern const CFStringRef kCMFormatDescriptionExtension_FullRangeVideo;

enum {
  kBadData = -12909, kUnsupported = -12910, kMalfunction = -12911, kNoInstance = -12907,
  kDoNotOutput = 2, kAsynchronous = 1, kDropped = 2, kH264 = 0x61766331, kHEVC = 0x68766331,
  kMostBytes = 4 << 20, kMostSets = 16, kWaiting = 64, kRows = 32,
};

struct Picture { void* frame; uint32_t flags, number; };

struct Decoder {
  int control;  // the connection + 1: Core Media zeroes the storage
  uint32_t codec, pixel, width, height, sent;
  bool broken;
  void* session;
  uint8_t *sample, *rows;
  size_t room;
  struct Picture waiting[kWaiting];  // by number
};

static int decoder_invalidate(CFTypeRef o) {
  // It may come while a picture is read: that ends, and the connection closes with the object.
  struct Decoder* d = CMBaseObjectGetDerivedStorage(o);
  if (d->control) shutdown(d->control - 1, SHUT_RDWR);
  return 0;
}

static void decoder_finalize(CFTypeRef o) {
  struct Decoder* d = CMBaseObjectGetDerivedStorage(o);
  if (d->control) close(d->control - 1);
  free(d->sample);
  free(d->rows);
}

// The parameter sets, without the SEI an hvcC may have beside them.
static bool send_sets(struct Decoder* d, CMVideoFormatDescriptionRef format) {
  OSStatus (*at)(CMVideoFormatDescriptionRef, size_t, const uint8_t**, size_t*, size_t*, int*) =
      d->codec == kHEVC ? CMVideoFormatDescriptionGetHEVCParameterSetAtIndex : CMVideoFormatDescriptionGetH264ParameterSetAtIndex;
  const uint8_t* sets[kMostSets];
  size_t sizes[kMostSets], count = 1;
  uint32_t n = 0;
  for (size_t i = 0; i < count; ++i) {
    int prefix = 0;
    if (at(format, i, &sets[n], &sizes[n], &count, &prefix) || prefix != 4 || count > kMostSets) return false;
    if (sizes[n] < 2 || sizes[n] > 65535) return false;
    int kind = sets[n][0] >> 1 & 63;
    if (d->codec == kHEVC && (kind < 32 || kind > 34)) continue;
    ++n;
  }
  uint32_t words[4] = {d->codec == kHEVC ? 2 : 1, d->width, d->height, n};
  if (!put(d->control - 1, words, sizeof words)) return false;
  for (uint32_t i = 0; i < n; ++i) {
    uint32_t size = sizes[i];
    if (!put(d->control - 1, &size, sizeof size) || !put(d->control - 1, sets[i], size)) return false;
  }
  return true;
}

static int decoder_start(CFTypeRef o, void* session, CMVideoFormatDescriptionRef format) {
  struct Decoder* d = CMBaseObjectGetDerivedStorage(o);
  CMVideoDimensions size = CMVideoFormatDescriptionGetDimensions(format);
  if (size.width < 16 || size.height < 16 || size.width > 4096 || size.height > 4096 || (size.width | size.height) & 1) return kUnsupported;
  d->session = session, d->width = size.width, d->height = size.height;
  d->pixel = CMFormatDescriptionGetExtension(format, kCMFormatDescriptionExtension_FullRangeVideo) == kCFBooleanTrue ? k420f : k420v;
  uint32_t takes = 0;
  if (!send_sets(d, format) || !get(d->control - 1, &takes, sizeof takes) || takes != 1) return kUnsupported;
  d->rows = malloc((size_t)d->width * kRows);
  if (!d->rows) return kMalfunction;
  return VTDecoderSessionSetPixelBufferAttributes(session, (CFDictionaryRef) @{
    (id)kCVPixelBufferPixelFormatTypeKey : @(d->pixel),
    (id)kCVPixelBufferWidthKey : @(d->width),
    (id)kCVPixelBufferHeightKey : @(d->height),
    (id)kCVPixelBufferIOSurfacePropertiesKey : [NSDictionary dictionary],
  });
}

// A plane's rows, into nothing without `to`.
static bool take_plane(struct Decoder* d, uint8_t* to, size_t row, size_t rows) {
  if (to && row == d->width) return get(d->control - 1, to, rows * row);
  while (rows) {
    size_t n = rows < kRows ? rows : kRows;
    if (!get(d->control - 1, d->rows, n * d->width)) return false;
    for (size_t i = 0; to && i < n; ++i, to += row) memcpy(to, d->rows + i * d->width, d->width);
    rows -= n;
  }
  return true;
}

static bool take_picture(struct Decoder* d, CVPixelBufferRef pixel) {
  bool there = pixel && CVPixelBufferGetPixelFormatType(pixel) == d->pixel && CVPixelBufferGetWidth(pixel) == d->width &&
               CVPixelBufferGetHeight(pixel) == d->height && !CVPixelBufferLockBaseAddress(pixel, 0);
  bool whole = true;
  for (int i = 0; whole && i < 2; ++i)
    whole = take_plane(d, there ? CVPixelBufferGetBaseAddressOfPlane(pixel, i) : NULL,
                       there ? CVPixelBufferGetBytesPerRowOfPlane(pixel, i) : 0, d->height >> i);
  if (there) CVPixelBufferUnlockBaseAddress(pixel, 0);
  return whole;
}

// The answer to one request. false: the connection is of no more use.
static bool answer(struct Decoder* d) {
  uint32_t words[2];
  for (;;) {
    if (!get(d->control - 1, &words[0], 4)) return false;
    if (!words[0]) return true;
    struct Picture* at = &d->waiting[words[0] % kWaiting];
    if (!get(d->control - 1, &words[1], 4) || at->number != words[0]) return false;
    struct Picture p = *at;
    CVPixelBufferRef pixel = NULL;
    if (words[1] && !(p.flags & kDoNotOutput)) {
      CVPixelBufferPoolRef pool = VTDecoderSessionGetPixelBufferPool(d->session);
      if (pool) CVPixelBufferPoolCreatePixelBuffer(NULL, pool, &pixel);
    }
    if (words[1] && !take_picture(d, pixel)) {
      if (pixel) CFRelease(pixel);
      return false;
    }
    at->number = 0;
    VTDecoderSessionEmitDecodedFrame(d->session, p.frame, 0, pixel ? 0 : kDropped, pixel);
    if (pixel) CFRelease(pixel);
  }
}

// The samples that still wait for a picture get none, but for `current`, whose caller is told by the result.
static int fail(struct Decoder* d, uint32_t current) {
  d->broken = true;
  shutdown(d->control - 1, SHUT_RDWR);
  int status = 0;
  for (int i = 0; i < kWaiting; ++i) {
    struct Picture p = d->waiting[i];
    d->waiting[i].number = 0;
    if (p.number && p.number == current) status = kMalfunction;
    else if (p.number) VTDecoderSessionEmitDecodedFrame(d->session, p.frame, kMalfunction, kDropped, NULL);
  }
  return status;
}

static int decoder_decode(CFTypeRef o, void* frame, CMSampleBufferRef sample, uint32_t flags, uint32_t* info) {
  struct Decoder* d = CMBaseObjectGetDerivedStorage(o);
  if (info) *info = 0;
  if (d->broken) return kMalfunction;
  CMBlockBufferRef block = CMSampleBufferGetDataBuffer(sample);
  size_t n = block ? CMBlockBufferGetDataLength(block) : 0;
  if (!n || n > kMostBytes) return kBadData;
  if (n > d->room) {
    free(d->sample);
    d->room = 0, d->sample = malloc(4 + n);
    if (!d->sample) return kMalfunction;
    d->room = n;
  }
  uint32_t size = n;
  memcpy(d->sample, &size, 4);
  if (CMBlockBufferCopyDataBytes(block, 0, n, d->sample + 4)) return kBadData;
  uint32_t number = ++d->sent;
  struct Picture* at = &d->waiting[number % kWaiting];
  if (at->number) return fail(d, 0), kMalfunction;
  *at = (struct Picture){frame, flags, number};
  if (!put(d->control - 1, d->sample, 4 + n) || !answer(d)) return fail(d, number);
  if (info && at->number == number) *info = kAsynchronous;
  return 0;
}

static int decoder_finish(CFTypeRef o) {
  struct Decoder* d = CMBaseObjectGetDerivedStorage(o);
  const uint32_t none = 0;
  bool waits = false;
  for (int i = 0; i < kWaiting; ++i) waits |= d->waiting[i].number != 0;
  if (d->broken) return kMalfunction;
  if (!waits || (put(d->control - 1, &none, 4) && answer(d))) return 0;
  fail(d, 0);
  return kMalfunction;
}

static const struct {
  uintptr_t version;
  int (*start)(CFTypeRef, void*, CMVideoFormatDescriptionRef);
  int (*decode)(CFTypeRef, void*, CMSampleBufferRef, uint32_t, uint32_t*);
  void *supported, *set, *serializable, *accepts;
  int (*finish)(CFTypeRef);
  void* more[3];
} methods = {3, decoder_start, decoder_decode, NULL, NULL, NULL, NULL, decoder_finish, {NULL}};
static const struct Base base = {.version = 1, .storage = sizeof(struct Decoder), .invalidate = decoder_invalidate, .finalize = decoder_finalize};
static const struct Table table = {NULL, &base, &methods};

static int create(uint32_t codec, CFAllocatorRef alloc, CFTypeRef* out) {
  int fd = open("/dev/androi-decoder", O_RDWR | O_CLOEXEC);
  if (fd < 0) return kNoInstance;
  int status = CMDerivedObjectCreate(alloc, &table, VTVideoDecoderGetClassID(), out);
  if (status) return close(fd), status;
  struct Decoder* d = CMBaseObjectGetDerivedStorage(*out);
  d->control = fd + 1, d->codec = codec;
  return 0;
}

__attribute__((visibility("default"))) void SLIMRegister(void) {
  @autoreleasepool {
    CFDictionaryRef info = (CFDictionaryRef) @{@"VTRating" : @500, @"VTIsHardwareAccelerated" : @YES, @"VTAllowSandboxedDecode" : @YES};
    VTRegisterVideoDecoderWithInfo(kH264, info, create);
    VTRegisterVideoDecoderWithInfo(kHEVC, info, create);
  }
}
