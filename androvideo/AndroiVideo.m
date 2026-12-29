// SPDX-License-Identifier: GPL-3.0-or-later

// From iDroid (github.com/tiann/iDroid, guest/camera/encoder.m, GPL-3.0), changed for Androi.
//
// The phone's H.264 encoder for iOS's recordings. An iPhone encodes video with a chip, and iOS 18 has
// nothing for one without it. VideoToolbox loads each encoder of a fixed list of files; this one takes
// the name of a chip that iOS 18 no longer has (VideoEncoders/Slim.videoencoder, SLIMEncoderRegister).
// /dev/androi-encoder is a connection to the app (androk/src/camera.rs, rust/src/encoder.rs): two u32,
// width and height, go out; the sizes of the SPS and the PPS and both come back. Then for each picture
// a byte (1: a key frame) and NV12 go out, and an i32 comes back, the size of the sample, negative when
// it depends on others, with the sample: units that each follow their size.
#include "link.h"

typedef struct { CMTime duration, pts, dts; } CMSampleTimingInfo;
typedef struct dispatch_queue_s* dispatch_queue_t;
typedef struct dispatch_semaphore_s* dispatch_semaphore_t;
extern const void* VTVideoEncoderGetClassID(void);
extern OSStatus VTRegisterVideoEncoderWithInfo(uint32_t codec, CFDictionaryRef, int (*)(uint32_t, CFAllocatorRef, CFTypeRef*));
extern OSStatus VTEncoderSessionSetPixelBufferAttributes(void* session, CFDictionaryRef);
extern OSStatus VTEncoderSessionEmitEncodedFrame(void* session, void* source, OSStatus, uint32_t flags, CMSampleBufferRef);
extern OSStatus CMVideoFormatDescriptionCreateFromH264ParameterSets(CFAllocatorRef, size_t n, const uint8_t* const* sets,
                                                                    const size_t* sizes, int prefix, CMVideoFormatDescriptionRef*);
extern OSStatus CMBlockBufferCreateWithMemoryBlock(CFAllocatorRef, void* memory, size_t, CFAllocatorRef, const void*, size_t at, size_t n,
                                                   uint32_t flags, CMBlockBufferRef*);
extern OSStatus CMBlockBufferGetDataPointer(CMBlockBufferRef, size_t at, size_t*, size_t*, char**);
extern OSStatus CMSampleBufferCreateReady(CFAllocatorRef, CMBlockBufferRef, CMVideoFormatDescriptionRef, long samples, long timings,
                                          const CMSampleTimingInfo*, long sizes, const size_t*, CMSampleBufferRef*);
extern CFArrayRef CMSampleBufferGetSampleAttachmentsArray(CMSampleBufferRef, unsigned char create);
extern const void* CFArrayGetValueAtIndex(CFArrayRef, long);
extern void CFDictionarySetValue(void*, const void*, const void*);
extern const CFTypeRef kCFBooleanTrue;
extern const CFStringRef kCMSampleAttachmentKey_NotSync, kVTEncodeFrameOptionKey_ForceKeyFrame;
extern const CFStringRef kVTPropertyReadWriteStatusKey, kVTPropertyReadWriteStatus_ReadWrite;
extern dispatch_queue_t dispatch_queue_create(const char*, const void*);
extern void dispatch_async_f(dispatch_queue_t, void*, void (*)(void*));
extern void dispatch_sync_f(dispatch_queue_t, void*, void (*)(void*));
extern dispatch_semaphore_t dispatch_semaphore_create(long);
extern long dispatch_semaphore_wait(dispatch_semaphore_t, uint64_t);
extern long dispatch_semaphore_signal(dispatch_semaphore_t);
extern void dispatch_release(void*);

enum { kNotSupported = -12900, kMalfunction = -12912, kNotNow = -12915, kAsynchronous = 1, kH264 = 0x61766331, kMostBytes = 4 << 20, kWaiting = 6 };

struct Encoder {
  int control;  // the connection + 1: Core Media zeroes the storage
  int width, height;
  void* session;
  CMVideoFormatDescriptionRef format;
  uint8_t* pixels;
  dispatch_queue_t queue;       // takes the samples, in order
  dispatch_semaphore_t places;  // pictures on their way: a session sends more while the first is encoded
  int failure;
};

// Samples carry no number: after a part of one the next cannot be told from it.
static int fail(struct Encoder* e, int status) {
  int none = 0;
  if (!__atomic_compare_exchange_n(&e->failure, &none, status, false, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST)) return none;
  shutdown(e->control - 1, SHUT_RDWR);
  return status;
}

static void nothing(void* unused) {}

static int encoder_invalidate(CFTypeRef o) {
  struct Encoder* e = CMBaseObjectGetDerivedStorage(o);
  if (e->queue) dispatch_sync_f(e->queue, NULL, nothing);
  if (e->control) close(e->control - 1);
  e->control = 0;
  return 0;
}

static void encoder_finalize(CFTypeRef o) {
  struct Encoder* e = CMBaseObjectGetDerivedStorage(o);
  encoder_invalidate(o);
  if (e->format) CFRelease(e->format);
  if (e->places) dispatch_release(e->places);
  if (e->queue) dispatch_release(e->queue);
  free(e->pixels);
}

static bool configure(struct Encoder* e) {
  int fd = open("/dev/androi-encoder", O_RDWR | O_CLOEXEC);
  if (fd < 0) return false;
  e->control = fd + 1;
  uint32_t words[2] = {e->width, e->height};
  if (!put(fd, words, sizeof words) || !get(fd, words, sizeof words)) return false;
  uint8_t sets[1024];
  if (!words[0] || !words[1] || words[0] > 512 || words[1] > 512 || !get(fd, sets, words[0] + words[1])) return false;
  const uint8_t* const each[] = {sets, sets + words[0]};
  const size_t sizes[] = {words[0], words[1]};
  e->pixels = malloc(1 + (size_t)e->width * e->height * 3 / 2);
  return e->pixels && !CMVideoFormatDescriptionCreateFromH264ParameterSets(NULL, 2, each, sizes, 4, &e->format);
}

static int encoder_start(CFTypeRef o, void* session, uint64_t size) {
  struct Encoder* e = CMBaseObjectGetDerivedStorage(o);
  e->width = (int32_t)size, e->height = (int32_t)(size >> 32);  // CMVideoDimensions
  e->session = session;
  if (!configure(e)) return kNotNow;
  e->queue = dispatch_queue_create("com.androi.video-encoder", NULL);
  e->places = dispatch_semaphore_create(kWaiting);
  return VTEncoderSessionSetPixelBufferAttributes(session, (CFDictionaryRef) @{
    (id)kCVPixelBufferPixelFormatTypeKey : @(k420v),
    (id)kCVPixelBufferWidthKey : @(e->width),
    (id)kCVPixelBufferHeightKey : @(e->height),
    (id)kCVPixelBufferIOSurfacePropertiesKey : [NSDictionary dictionary],
  });
}

static bool send_picture(struct Encoder* e, CVPixelBufferRef pixel, bool key) {
  if (CVPixelBufferGetPixelFormatType(pixel) != k420v || CVPixelBufferGetWidth(pixel) != (size_t)e->width ||
      CVPixelBufferGetHeight(pixel) != (size_t)e->height || CVPixelBufferLockBaseAddress(pixel, kReadOnly)) return false;
  uint8_t* p = e->pixels;
  *p++ = key;
  for (int i = 0; i < 2; ++i) {
    const uint8_t* from = CVPixelBufferGetBaseAddressOfPlane(pixel, i);
    size_t row = CVPixelBufferGetBytesPerRowOfPlane(pixel, i);
    for (int y = 0; y < e->height >> i; ++y, p += e->width) memcpy(p, from + y * row, e->width);
  }
  CVPixelBufferUnlockBaseAddress(pixel, kReadOnly);
  return put(e->control - 1, e->pixels, p - e->pixels);
}

static CMSampleBufferRef take_sample(struct Encoder* e, CMTime pts, CMTime duration) {
  int32_t word;
  if (!get(e->control - 1, &word, sizeof word)) return NULL;
  size_t size = word < 0 ? -(int64_t)word : word;
  if (!size || size > kMostBytes) return NULL;
  CMBlockBufferRef block = NULL;
  CMSampleBufferRef sample = NULL;
  char* bytes;
  if (CMBlockBufferCreateWithMemoryBlock(NULL, NULL, size, NULL, NULL, 0, size, 1 /* memory now */, &block)) return NULL;
  CMSampleTimingInfo times = {duration, pts, {0}};
  if (!CMBlockBufferGetDataPointer(block, 0, NULL, NULL, &bytes) && get(e->control - 1, bytes, size) &&
      !CMSampleBufferCreateReady(NULL, block, e->format, 1, 1, &times, 1, &size, &sample) && word < 0)
    CFDictionarySetValue((void*)CFArrayGetValueAtIndex(CMSampleBufferGetSampleAttachmentsArray(sample, 1), 0),
                         kCMSampleAttachmentKey_NotSync, kCFBooleanTrue);
  CFRelease(block);
  return sample;
}

struct Picture { struct Encoder* e; void* source; CMTime pts, duration; };

static void encoded(void* arg) {
  struct Picture p = *(struct Picture*)arg;
  free(arg);
  struct Encoder* e = p.e;
  int status = __atomic_load_n(&e->failure, __ATOMIC_SEQ_CST);
  CMSampleBufferRef sample = status ? NULL : take_sample(e, p.pts, p.duration);
  if (!status && !sample) status = fail(e, kMalfunction);
  VTEncoderSessionEmitEncodedFrame(e->session, p.source, status, kAsynchronous, sample);
  if (sample) CFRelease(sample);
  dispatch_semaphore_signal(e->places);
}

static int encoder_encode(CFTypeRef o, void* source, CVPixelBufferRef pixel, CMTime pts, CMTime duration, CFDictionaryRef options,
                          uint32_t* flags) {
  struct Encoder* e = CMBaseObjectGetDerivedStorage(o);
  bool key = [((NSDictionary*)options)[(id)kVTEncodeFrameOptionKey_ForceKeyFrame] boolValue];
  dispatch_semaphore_wait(e->places, ~0ull);
  int failure = __atomic_load_n(&e->failure, __ATOMIC_SEQ_CST);
  if (!failure && !send_picture(e, pixel, key)) failure = fail(e, kMalfunction);
  if (failure) {
    dispatch_semaphore_signal(e->places);
    return failure;
  }
  if (flags) *flags = kAsynchronous;
  struct Picture* p = malloc(sizeof *p);
  *p = (struct Picture){e, source, pts, duration};
  dispatch_async_f(e->queue, p, encoded);
  return 0;
}

static int encoder_complete(CFTypeRef o, CMTime until) {
  struct Encoder* e = CMBaseObjectGetDerivedStorage(o);
  dispatch_sync_f(e->queue, NULL, nothing);
  return __atomic_load_n(&e->failure, __ATOMIC_SEQ_CST);
}

// AVFoundation ends a program whose compression settings are not in this list ("Compression property ... is not supported").
// shortcut: they are taken and change nothing, the app encodes at a rate of its own (rust/src/encoder.rs); pass them on when films get too big.
static int encoder_supported(CFTypeRef o, CFDictionaryRef* out) {
  NSDictionary* set = @{(id)kVTPropertyReadWriteStatusKey : (id)kVTPropertyReadWriteStatus_ReadWrite};
  *out = CFRetain((CFTypeRef) @{
    @"AverageBitRate" : set, @"DataRateLimits" : set, @"ExpectedFrameRate" : set, @"MaxKeyFrameInterval" : set,
    @"MaxKeyFrameIntervalDuration" : set, @"AllowFrameReordering" : set, @"RealTime" : set, @"ProfileLevel" : set,
    @"H264EntropyMode" : set, @"MaxFrameDelayCount" : set, @"Quality" : set,
  });
  return 0;
}
static int encoder_copy(CFTypeRef o, CFStringRef key, CFAllocatorRef a, CFTypeRef* out) {
  if (out) *out = NULL;
  return kNotSupported;
}
static int encoder_set(CFTypeRef o, CFStringRef key, CFTypeRef value) { return 0; }

static const struct {
  uintptr_t version;
  int (*start)(CFTypeRef, void*, uint64_t);
  int (*encode)(CFTypeRef, void*, CVPixelBufferRef, CMTime, CMTime, CFDictionaryRef, uint32_t*);
  int (*complete)(CFTypeRef, CMTime);
  int (*supported)(CFTypeRef, CFDictionaryRef*);
  void *properties, *serializable;
} methods = {1, encoder_start, encoder_encode, encoder_complete, encoder_supported, NULL, NULL};
static const struct Base base = {.version = 1, .storage = sizeof(struct Encoder), .invalidate = encoder_invalidate, .finalize = encoder_finalize,
                                 .copy = encoder_copy, .set = encoder_set};
static const struct Table table = {NULL, &base, &methods};

static int create(uint32_t codec, CFAllocatorRef alloc, CFTypeRef* out) {
  return CMDerivedObjectCreate(alloc, &table, VTVideoEncoderGetClassID(), out);
}

__attribute__((visibility("default"))) void SLIMEncoderRegister(void) {
  @autoreleasepool {
    VTRegisterVideoEncoderWithInfo(kH264, (CFDictionaryRef) @{@"VTRating" : @500, @"VTIsHardwareAccelerated" : @YES}, create);
  }
}
