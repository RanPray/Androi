// SPDX-License-Identifier: GPL-3.0-or-later

// From iDroid (github.com/tiann/iDroid, guest/camera/{provider,preview-layer}.m, GPL-3.0), changed for
// Androi: iOS 18's plug-in name and IOKit class, no video encoder yet.
//
// The camera hardware, as iOS's capture daemon sees it: CMCapture loads this in the place of Apple's
// image processor plug-in (H16ISP.mediacapture stands beside the IOKit class AppleH16CamIn, which
// androk publishes) and asks H16ISPCaptureDeviceCreate for a device with a stream for each lens of the
// capture profile. A stream opens /dev/androi-camera, -front or -wide, which androk connects
// to the app: the app sends four u32 (width and height of a preview and of a still frame), then frames
// (a byte: 0 preview, 1 still; the i64 time in ns; NV12). A byte 1 to the app is the shutter.
// The method tables are those of Apple's H10ISP.mediacapture in the same firmware.
#include "apple.h"

extern int CMDerivedObjectCreate(CFAllocatorRef, const void* table, const void* classID, CFTypeRef*);
extern void* CMBaseObjectGetDerivedStorage(CFTypeRef);
extern const void *FigCaptureDeviceGetClassID(void), *FigCaptureStreamGetClassID(void);

struct Base {
  uintptr_t version;
  size_t storage;
  void* equal;
  int (*invalidate)(CFTypeRef);
  void (*finalize)(CFTypeRef);
  void* description;
  int (*copy)(CFTypeRef, CFStringRef, CFAllocatorRef, CFTypeRef*);
  int (*set)(CFTypeRef, CFStringRef, CFTypeRef);
  void *barrier, *more[3];
};
struct Table { const void* reserved; const struct Base* base; const void* methods; };

enum { kBadArgument = -12780, kNoProperty = -12784, kMinRate = 15, kMaxRate = 30 };
// The iPhone 18 Pro's (iOS 27), else the iPhone XR's.
#define PROFILE_V63 @"/System/Library/PrivateFrameworks/CMCapture.framework/V63/AVCaptureSession.plist"
#define PROFILE @"/System/Library/PrivateFrameworks/CMCapture.framework/N841/AVCaptureSession.plist"

static os_log_t gLog;
static void loaded(void);
#define LOG(...) os_log(gLog, __VA_ARGS__)

typedef void (^FrameHandler)(CVPixelBufferRef, CMTime);

struct Stream {
  pthread_mutex_t lock;
  pthread_cond_t done;
  NSMutableDictionary* properties;
  bool hasStill, outputsChanged, pumping, hasPumpThread;
  int width, height;
  CFStringRef port, unique;
  const char* device;
  int control;  // the app's connection + 1 while active: Core Media zeroes the storage
  uint64_t session;
  pthread_t pumpThread;
};

static int stream_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a, CFTypeRef* out) {
  *out = NULL;
  struct Stream* s = CMBaseObjectGetDerivedStorage(o);
  NSDictionary* empty = [NSDictionary dictionary];
  NSDictionary* configuration = @{@"Width" : @(s->width), @"Height" : @(s->height), @"PixelFormat" : @(k420v)};
  NSDictionary* values = @{
    @"VideoOutputsColorInfo" : @{@"PrimaryScaler" : empty, @"StillImage" : empty},
    @"MultipleOutputSupportEnabled" : @YES,
    @"VideoOutputConfigurations" : @{@"PrimaryScaler" : configuration, @"StillImage" : configuration},
    @"VideoOutputHandlers" : empty,
    @"VideoOutputsEnabled" : empty,
    @"MinimumFrameRate" : @(kMinRate),
    @"MaximumFrameRate" : @(kMaxRate),
    @"SupportedColorSpaces" : @[ @0 ],
    @"FormatIndex" : @0,
    @"PortType" : (id)s->port,
    @"UniqueID" : (id)s->unique
  };
  pthread_mutex_lock(&s->lock);
  id v = s->properties[(id)k];
  if (v) *out = CFRetain(v);
  pthread_mutex_unlock(&s->lock);
  if (*out) return 0;
  if (CFEqual(k, CFSTR("SupportedPropertiesDictionary"))) {
    NSMutableDictionary* names = [[empty mutableCopy] autorelease];
    for (NSString* name in values) names[name] = empty;
    pthread_mutex_lock(&s->lock);
    for (NSString* name in @[ @"PixelSize", @"FocalLength", @"LensFNumber", @"TorchLevel" ])
      if (s->properties[name]) names[name] = empty;
    pthread_mutex_unlock(&s->lock);
    names[@"StillImageCaptureNow"] = empty;
    names[@"SupportedFormatsArray"] = empty;
    *out = CFRetain(names);
    return 0;
  }
  v = values[(id)k];
  if (v) {
    *out = CFRetain(v);
    return 0;
  }
  if (CFEqual(k, CFSTR("SupportedFormatsArray"))) {
    CMVideoFormatDescriptionRef format = NULL;
    CMVideoFormatDescriptionCreate(NULL, k420v, s->width, s->height, NULL, &format);
    if (!format) return kNoProperty;
    NSDictionary* output = @{
      @"NativeWidth" : @(s->width),
      @"NativeHeight" : @(s->height),
      @"SupportedPixelFormats" : @[ @(k420v), @(k420f) ]
    };
    *out = CFRetain(@[ @{
      @"SupportedOutputs" : @{@"PrimaryScaler" : output, @"StillImage" : output},
      @"SensorWidth" : @(s->width),
      @"SensorHeight" : @(s->height),
      @"FormatDescription" : (id)format,
      @"VideoMaxFrameRate" : @(kMaxRate),
      @"VideoMinFrameRate" : @(kMinRate),
      // Without it AVCaptureDeviceFormat.maxExposureDuration is zero. Whole microseconds, rounded up.
      @"VideoMaxIntegrationTime" : @((1000000 + kMinRate - 1) / kMinRate)
    } ]);
    CFRelease(format);
    return 0;
  }
  LOG("stream property %{public}@: none", k);
  return kNoProperty;
}

// iOS 18 names one output at a time in these, and in a configuration only the keys that change: the rest
// stays, null takes away.
static NSDictionary* merged(NSDictionary* old, NSDictionary* changes) {
  NSMutableDictionary* all = old ? [[old mutableCopy] autorelease] : [NSMutableDictionary dictionary];
  for (NSString* name in changes) {
    id v = changes[name], was = all[name];
    if (v == (id)kCFNull) {
      [all removeObjectForKey:name];
      continue;
    }
    if (CFGetTypeID(v) == CFDictionaryGetTypeID())
      v = merged(was && CFGetTypeID(was) == CFDictionaryGetTypeID() ? was : nil, v);
    all[name] = v;
  }
  return all;
}

// The phone's LED, for iOS's flashlight and for videos: a connection to the app that takes a byte for each new
// level. The app turns the LED off where it ends, so also when this process does.
static int torch(float level) {
  static pthread_mutex_t lock = {0x32AAABA7, {0}};  // PTHREAD_MUTEX_INITIALIZER
  static int connection;                            // + 1 while the LED is on
  if (!(level >= 0 && level <= 1)) return kBadArgument;
  const uint8_t byte = 1 + level * 254;
  bool done = level == 0;
  pthread_mutex_lock(&lock);
  if (!done && !connection) connection = open("/dev/androi-torch", O_RDWR | O_CLOEXEC) + 1;
  if (!done && connection) done = send(connection - 1, &byte, 1, MSG_DONTWAIT) == 1;
  if (connection && (!done || level == 0)) {
    close(connection - 1);
    connection = 0;
  }
  pthread_mutex_unlock(&lock);
  LOG("torch at %d of 255: %d", level == 0 ? 0 : byte, done);
  return done ? 0 : kBadArgument;
}

static int stream_set(CFTypeRef o, CFStringRef k, CFTypeRef v) {
  struct Stream* s = CMBaseObjectGetDerivedStorage(o);
  if (CFEqual(k, CFSTR("TorchLevel"))) {
    pthread_mutex_lock(&s->lock);
    bool has = s->properties[(id)k] != nil;  // from the profile: the LED is beside this lens
    pthread_mutex_unlock(&s->lock);
    if (!has || !v) return kNoProperty;
    int err = torch([(NSNumber*)v floatValue]);
    if (err) return err;
  }
  if (CFEqual(k, CFSTR("FormatIndex"))) return [(NSNumber*)v intValue] == 0 ? 0 : kNoProperty;
  if (CFEqual(k, CFSTR("StillImageCaptureNow"))) {
    int err = kBadArgument;
    pthread_mutex_lock(&s->lock);
    if (s->control && s->hasStill) {
      const uint8_t shutter = 1;
      long n;
      do n = send(s->control - 1, &shutter, 1, MSG_DONTWAIT);
      while (n < 0 && errno == EINTR);
      if (n == 1) err = 0;
    }
    pthread_mutex_unlock(&s->lock);
    return err;
  }
  pthread_mutex_lock(&s->lock);
  if (!s->properties) s->properties = [[NSMutableDictionary alloc] init];
  id old = [s->properties[(id)k] retain];
  if (CFEqual(k, CFSTR("VideoOutputsEnabled")) || CFEqual(k, CFSTR("VideoOutputHandlers")) ||
      CFEqual(k, CFSTR("VideoOutputConfigurations"))) {
    s->outputsChanged = true;
    if (v) v = merged(old, (NSDictionary*)v);
  }
  if (v)
    s->properties[(id)k] = (id)v;
  else
    [s->properties removeObjectForKey:(id)k];
  pthread_mutex_unlock(&s->lock);
  [old release];
  return 0;
}

static int stream_stop(CFTypeRef o) {
  struct Stream* s = CMBaseObjectGetDerivedStorage(o);
  pthread_mutex_lock(&s->lock);
  s->session++;
  int fd = s->control ? s->control - 1 : -1;
  s->control = 0;
  s->hasStill = false;
  pthread_mutex_unlock(&s->lock);
  if (fd >= 0) {
    shutdown(fd, SHUT_RDWR);
    close(fd);
  }
  pthread_mutex_lock(&s->lock);
  while (s->pumping && !(s->hasPumpThread && pthread_self() == s->pumpThread)) pthread_cond_wait(&s->done, &s->lock);
  pthread_mutex_unlock(&s->lock);
  return 0;
}

// The middle of the frame, in the buffer's shape, scaled to the buffer's size.
static bool fill_nv12(CVPixelBufferRef pixel, uint8_t* bytes, size_t width, size_t height) {
  if (CVPixelBufferGetPlaneCount(pixel) != 2 || CVPixelBufferLockBaseAddress(pixel, 0)) return false;
  const size_t dw = CVPixelBufferGetWidthOfPlane(pixel, 0), dh = CVPixelBufferGetHeightOfPlane(pixel, 0);
  size_t cw = width, ch = height;
  if (width * dh > height * dw)
    cw = (height * dw / dh) & ~(size_t)1;
  else if (width * dh < height * dw)
    ch = (width * dh / dw) & ~(size_t)1;
  // Four luma samples share one chroma pair: the same even origin for both planes.
  const size_t left = ((width - cw) / 2) & ~(size_t)1, top = ((height - ch) / 2) & ~(size_t)1;
  long err = 0;
  for (size_t p = 0; p < 2 && !err; ++p) {
    size_t sub = p ? 2 : 1;
    uint8_t* start = (p ? bytes + width * height : bytes) + (top / sub) * width + left;
    vImage_Buffer src = {start, ch / sub, cw / sub, width};
    vImage_Buffer dst = {CVPixelBufferGetBaseAddressOfPlane(pixel, p), CVPixelBufferGetHeightOfPlane(pixel, p),
                         CVPixelBufferGetWidthOfPlane(pixel, p), CVPixelBufferGetBytesPerRowOfPlane(pixel, p)};
    if (src.width == dst.width && src.height == dst.height) {
      for (size_t y = 0; y < src.height; ++y) memcpy((uint8_t*)dst.data + y * dst.rowBytes, start + y * width, cw);
    } else {
      err = p ? vImageScale_CbCr8(&src, &dst, NULL, 0) : vImageScale_Planar8(&src, &dst, NULL, 0);
    }
  }
  CVPixelBufferUnlockBaseAddress(pixel, 0);
  return !err;
}

static bool read_all(int fd, void* out, size_t length) {
  uint8_t* p = out;
  while (length) {
    long n = read(fd, p, length);
    if (n < 0 && errno == EINTR) continue;
    if (n <= 0) return false;
    p += n;
    length -= n;
  }
  return true;
}

struct Size { uint32_t width, height; };

static bool good(struct Size s) {
  return s.width >= 2 && s.height >= 2 && !((s.width | s.height) & 1) && (uint64_t)s.width * s.height <= 4096 * 3072;
}

// The enabled outputs that have a handler and a pool; one that gets them later joins then. Only StillImage
// takes still frames.
static NSMutableArray* stream_outputs(NSDictionary* props, bool* hasStill) {
  NSDictionary* enabled = props[@"VideoOutputsEnabled"];
  NSMutableArray* outputs = [NSMutableArray array];
  *hasStill = false;
  for (NSString* name in enabled) {
    if (![(NSNumber*)enabled[name] boolValue]) continue;
    BOOL still = [name isEqualToString:@"StillImage"], preview = [name isEqualToString:@"PrimaryScaler"];
    id block = ((NSDictionary*)((NSDictionary*)props[@"VideoOutputHandlers"])[name])[@"PixelBufferHandler"];
    id pool = ((NSDictionary*)((NSDictionary*)props[@"VideoOutputConfigurations"])[name])[@"BufferPool"];
    if (!block || !pool) {
      if (preview || still) LOG("%{public}@: %{public}s", name, block ? "no pool yet" : "no handler yet");
      continue;
    }
    *hasStill |= still;
    NSDictionary* output = @{@"BufferPool" : pool, @"PixelBufferHandler" : block, @"StillImage" : @(still)};
    [outputs insertObject:output atIndex:preview ? 0 : [outputs count]];
  }
  return outputs;
}

struct Pump { CFTypeRef stream; int fd; uint64_t session; };

static bool running(struct Stream* s, uint64_t session) {
  pthread_mutex_lock(&s->lock);
  bool r = s->session == session && s->control != 0;
  pthread_mutex_unlock(&s->lock);
  return r;
}

static void frames(struct Stream* s, int fd, uint64_t session) {
  struct Size sizes[2];
  if (!read_all(fd, sizes, sizeof sizes) || !good(sizes[0]) || !good(sizes[1])) {
    LOG("no frame sizes from the app");
    return;
  }
  LOG("frames of %ux%u, stills of %ux%u", sizes[0].width, sizes[0].height, sizes[1].width, sizes[1].height);
  size_t a = (size_t)sizes[0].width * sizes[0].height, b = (size_t)sizes[1].width * sizes[1].height;
  uint8_t* buf = malloc(8 + (a > b ? a : b) * 3 / 2);
  NSArray* outputs = nil;
  int64_t first = 0;
  unsigned count = 0, busy = 0;
  CMTime base = {0};
  // The viewfinder and a recorder both keep buffers of the preview's output: a bound on the backlog. Beside
  // stills iOS keeps the last 1.5 seconds and some more, a Live Photo's video before its shutter.
  NSDictionary* limits = nil;
  while (buf) {
    uint8_t tag = 0;
    if (!read_all(fd, &tag, 1) || tag > 1) break;
    size_t w = sizes[tag].width, h = sizes[tag].height;
    if (!read_all(fd, buf, 8 + w * h * 3 / 2)) break;
    if (!running(s, session)) break;
    @autoreleasepool {
      NSArray* previous = nil;
      NSDictionary* before = nil;
      pthread_mutex_lock(&s->lock);
      if (!outputs || s->outputsChanged) {
        previous = outputs;
        before = limits;
        outputs = [stream_outputs(s->properties, &s->hasStill) retain];
        s->outputsChanged = false;
        limits = [@{(id)kCVPixelBufferPoolAllocationThresholdKey : s->hasStill ? @90 : @6} retain];
      }
      pthread_mutex_unlock(&s->lock);
      [previous release];
      [before release];
      int64_t ts;
      memcpy(&ts, buf, sizeof ts);
      if (!first) {
        first = ts;
        base = CMClockGetTime(CMClockGetHostTimeClock());
      }
      CMTime pts = CMTimeAdd(base, CMTimeMake(ts - first, 1000000000));
      for (NSDictionary* output in outputs) {
        BOOL still = [(NSNumber*)output[@"StillImage"] boolValue];
        if (still != (tag == 1)) continue;
        CVPixelBufferRef pixel = NULL;
        if (CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(NULL, (CVPixelBufferPoolRef)output[@"BufferPool"],
                                                                still ? NULL : (CFDictionaryRef)limits, &pixel)) {
          busy++;
          continue;  // a full pool must not keep the others waiting
        }
        uint32_t format = CVPixelBufferGetPixelFormatType(pixel);
        if ((format != k420v && format != k420f) || !fill_nv12(pixel, buf + 8, w, h)) {
          LOG("a frame of format %{public}.4s not filled", (const char*)&format);
          CFRelease(pixel);
          continue;
        }
        CVBufferSetAttachment(pixel, kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_601_4, kPropagate);
        CVBufferSetAttachment(pixel, CFSTR("MetadataDictionary"), @{@"PortType" : (id)s->port}, kPropagate);
        if (!count++) LOG("first frame: %zux%zu", CVPixelBufferGetWidth(pixel), CVPixelBufferGetHeight(pixel));
        ((FrameHandler)output[@"PixelBufferHandler"])(pixel, pts);
        CFRelease(pixel);
        if (!running(s, session)) break;  // a handler may stop its own stream
      }
    }
  }
  [outputs release];
  [limits release];
  free(buf);
  LOG("%u frames, %u with a full pool", count, busy);
}

static void* pump(void* arg) {
  struct Pump p = *(struct Pump*)arg;
  free(arg);
  struct Stream* s = CMBaseObjectGetDerivedStorage(p.stream);
  pthread_mutex_lock(&s->lock);
  s->pumpThread = pthread_self();
  s->hasPumpThread = true;
  pthread_mutex_unlock(&s->lock);
  @autoreleasepool {
    if (running(s, p.session)) frames(s, p.fd, p.session);
  }
  close(p.fd);
  int stale = -1;
  pthread_mutex_lock(&s->lock);
  if (s->session == p.session) {
    if (s->control) stale = s->control - 1;
    s->control = 0;
    s->hasStill = false;
  }
  s->hasPumpThread = false;
  s->pumping = false;
  pthread_cond_broadcast(&s->done);
  pthread_mutex_unlock(&s->lock);
  if (stale >= 0) close(stale);
  CFRelease(p.stream);
  return NULL;
}

static int stream_start(CFTypeRef o) {
  struct Stream* s = CMBaseObjectGetDerivedStorage(o);
  pthread_mutex_lock(&s->lock);
  if (s->pumping && s->hasPumpThread && pthread_self() == s->pumpThread) {
    pthread_mutex_unlock(&s->lock);
    return kBadArgument;
  }
  while (!s->control && s->pumping) pthread_cond_wait(&s->done, &s->lock);
  if (s->control) {
    pthread_mutex_unlock(&s->lock);
    return 0;
  }
  bool hasStill = false;
  int fd = -1, control = -1, err = kBadArgument;
  // The open does not wait: androk only connects to the app's socket.
  unsigned long outputs = [stream_outputs(s->properties, &hasStill) count];
  if ((fd = open(s->device, O_RDWR | O_CLOEXEC)) < 0)
    LOG("the app's camera does not open: %d", errno);
  else if ((control = dup(fd)) >= 0) {
    struct Pump* p = malloc(sizeof *p);
    *p = (struct Pump){CFRetain(o), fd, ++s->session};
    s->hasStill = hasStill;
    s->control = control + 1;
    s->pumping = true;
    s->hasPumpThread = false;
    pthread_t t;
    if (!pthread_create(&t, NULL, pump, p)) {
      pthread_detach(t);
      err = 0;
    } else {
      s->control = 0;
      s->pumping = false;
      CFRelease(o);
      free(p);
    }
  }
  pthread_mutex_unlock(&s->lock);
  if (err) {
    if (control >= 0) close(control);
    if (fd >= 0) close(fd);
  }
  LOG("%{public}s starts for %lu outputs: %d", s->device, outputs, err);
  return err;
}

static void stream_finalize(CFTypeRef o) {
  stream_stop(o);
  struct Stream* s = CMBaseObjectGetDerivedStorage(o);
  [s->properties release];
  if (s->port) CFRelease(s->port);
  if (s->unique) CFRelease(s->unique);
  pthread_cond_destroy(&s->done);
  pthread_mutex_destroy(&s->lock);
}

static const struct { uintptr_t version; int (*start)(CFTypeRef); int (*stop)(CFTypeRef); void* more[21]; }
    stream_methods = {1, stream_start, stream_stop, {0}};
static const struct Base stream_base = {.version = 1, .storage = sizeof(struct Stream), .invalidate = stream_stop,
                                        .finalize = stream_finalize, .copy = stream_copy, .set = stream_set};
static const struct Table stream_table = {NULL, &stream_base, &stream_methods};

static int device_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a, CFTypeRef* out) {
  *out = NULL;
  if (CFEqual(k, CFSTR("SupportedPropertiesDictionary")))
    *out = CFRetain(@{@"StreamArray" : [NSDictionary dictionary], @"Clock" : [NSDictionary dictionary]});
  else if (CFEqual(k, CFSTR("Clock")))
    *out = CFRetain(CMClockGetHostTimeClock());
  else if (CFEqual(k, CFSTR("StreamArray")))
    *out = CFRetain(*(CFArrayRef*)CMBaseObjectGetDerivedStorage(o));
  else
    LOG("device property %{public}@: none", k);
  return *out ? 0 : kNoProperty;
}
static int device_invalidate(CFTypeRef o) { return 0; }
static void device_finalize(CFTypeRef o) {
  CFArrayRef streams = *(CFArrayRef*)CMBaseObjectGetDerivedStorage(o);
  if (streams) CFRelease(streams);
}
// Both streams are the client's as soon as it asks.
static int device_streams(CFTypeRef o, CFArrayRef streams, CFDictionaryRef options) { return 0; }

static const struct { uintptr_t version; void* processing; int (*request)(CFTypeRef, CFArrayRef, CFDictionaryRef);
                      int (*relinquish)(CFTypeRef, CFArrayRef, CFDictionaryRef); void* more[20]; }
    device_methods = {3, NULL, device_streams, device_streams, {0}};
static const struct Base device_base = {.version = 1, .storage = sizeof(CFArrayRef), .invalidate = device_invalidate,
                                        .finalize = device_finalize, .copy = device_copy};
static const struct Table device_table = {NULL, &device_base, &device_methods};

__attribute__((visibility("default"))) int H16ISPCaptureDeviceCreate(CFAllocatorRef alloc, CFTypeRef deviceID, CFTypeRef* out) {
  loaded();
  // The app rewrites the profile for the phone's lenses (rust/src/camera.rs) and names each stream.
  NSDictionary* profile = [NSDictionary dictionaryWithContentsOfFile:PROFILE_V63];
  if (!profile) profile = [NSDictionary dictionaryWithContentsOfFile:PROFILE];
  NSMutableArray* streams = [NSMutableArray array];
  for (NSDictionary* device in (NSArray*)profile[@"AVCaptureDevices"]) {
    NSString *name = device[@"uniqueName"], *port = device[@"AndroiPortType"];
    NSDictionary* formats = ((NSDictionary*)device[@"MultiStream"])[@"FigCaptureStreamFormats"];
    if (!name || !port || [formats count] != 1) continue;
    NSDictionary* format = [formats allValues][0];
    CFTypeRef stream = NULL;
    int err = CMDerivedObjectCreate(alloc, &stream_table, FigCaptureStreamGetClassID(), &stream);
    if (err) return err;
    struct Stream* s = CMBaseObjectGetDerivedStorage(stream);
    pthread_mutex_init(&s->lock, NULL);
    pthread_cond_init(&s->done, NULL);
    s->width = [(NSNumber*)format[@"SensorWidth"] intValue];
    s->height = [(NSNumber*)format[@"SensorHeight"] intValue];
    s->device = [port isEqualToString:@"PortTypeFront"]           ? "/dev/androi-camera-front"
                : [port isEqualToString:@"PortTypeBackSuperWide"] ? "/dev/androi-camera-wide"
                                                                  : "/dev/androi-camera";
    s->port = CFRetain(port);
    s->unique = CFRetain(name);
    s->properties = [device[@"AndroiLens"] mutableCopy];
    [streams addObject:(id)stream];
    CFRelease(stream);
  }
  if (![streams count]) {
    LOG("no lens in the capture profile");
    return kBadArgument;
  }
  int err = CMDerivedObjectCreate(alloc, &device_table, FigCaptureDeviceGetClassID(), out);
  if (!err) *(CFArrayRef*)CMBaseObjectGetDerivedStorage(*out) = CFArrayCreateCopy(alloc, (CFArrayRef)streams);
  LOG("camera with %lu lenses: %d", [streams count], err);
  return err;
}

// iOS 27 asks ISP.mediacapture, beside the IOKit class AppleCamera, for this name.
__attribute__((visibility("default"))) int ISPCaptureDeviceCreate(CFAllocatorRef alloc, CFTypeRef deviceID, CFTypeRef* out) {
  return H16ISPCaptureDeviceCreate(alloc, deviceID, out);
}

// ---- The viewfinder ----
// The compositor draws a preview's YCbCr buffers black: each image queue that shows frames gets a
// BGRA copy, made on the CPU. A transfer on the GPU could wait for the GPU that runs the graph.
extern OSStatus BWCMSampleBufferCreateCopyWithNewPixelBuffer(CMSampleBufferRef, CVPixelBufferRef,
                                                             CMVideoFormatDescriptionRef* format, CMSampleBufferRef* copy);

struct Preview { const void* sink; CVPixelBufferPoolRef pool; CMVideoFormatDescriptionRef format; size_t width, height; double last; };
static pthread_mutex_t gPreviews = {0x32AAABA7, {0}};  // PTHREAD_MUTEX_INITIALIZER

// shortcut: eight sinks at a time, the oldest gives way; one per sink when an app shows more.
static struct Preview* preview_of(const void* sink) {
  static struct Preview all[8];
  static unsigned next;
  for (int i = 0; i < 8; i++)
    if (all[i].sink == sink) return &all[i];
  struct Preview* p = &all[next++ % 8];
  if (p->pool) CFRelease(p->pool);
  if (p->format) CFRelease(p->format);
  *p = (struct Preview){.sink = sink};
  return p;
}

static bool to_bgra(CVPixelBufferRef from, CVPixelBufferRef to) {
  const vImage_YpCbCrToARGBMatrix* matrix = kvImage_YpCbCrToARGBMatrix_ITU_R_601_4;
  CFTypeRef named = CVBufferCopyAttachment(from, kCVImageBufferYCbCrMatrixKey, NULL);
  if (named) {
    if (CFEqual(named, kCVImageBufferYCbCrMatrix_ITU_R_709_2)) matrix = kvImage_YpCbCrToARGBMatrix_ITU_R_709_2;
    CFRelease(named);
  }
  bool full = CVPixelBufferGetPixelFormatType(from) == k420f;
  vImage_YpCbCrPixelRange range = {full ? 0 : 16, 128, full ? 255 : 235, full ? 255 : 240, 255, 0, 255, 0};
  vImage_YpCbCrToARGB how;
  if (vImageConvert_YpCbCrToARGB_GenerateConversion(matrix, &range, &how, kvImage420Yp8_CbCr8, kvImageARGB8888, 0)) return false;
  if (CVPixelBufferLockBaseAddress(from, kReadOnly)) return false;
  bool ok = false;
  if (!CVPixelBufferLockBaseAddress(to, 0)) {
    vImage_Buffer in[2];
    for (size_t i = 0; i < 2; i++)
      in[i] = (vImage_Buffer){CVPixelBufferGetBaseAddressOfPlane(from, i), CVPixelBufferGetHeightOfPlane(from, i),
                              CVPixelBufferGetWidthOfPlane(from, i), CVPixelBufferGetBytesPerRowOfPlane(from, i)};
    vImage_Buffer out = {CVPixelBufferGetBaseAddress(to), CVPixelBufferGetHeight(to), CVPixelBufferGetWidth(to),
                         CVPixelBufferGetBytesPerRow(to)};
    const uint8_t bgra[4] = {3, 2, 1, 0};
    ok = !vImageConvert_420Yp8_CbCr8ToARGB8888(&in[0], &in[1], &out, &how, bgra, 255, kvImageDoNotTile);
    CVPixelBufferUnlockBaseAddress(to, 0);
  }
  CVPixelBufferUnlockBaseAddress(from, kReadOnly);
  return ok;
}

// The sample to show, or NULL to skip it: three frames behind, the viewfinder shows every other one.
static CMSampleBufferRef preview_copy(const void* sink, CMSampleBufferRef sample, CVPixelBufferRef source, bool* skip) {
  CMSampleBufferRef copy = NULL;
  pthread_mutex_lock(&gPreviews);
  struct Preview* p = preview_of(sink);
  double now = CMTimeGetSeconds(CMClockGetTime(CMClockGetHostTimeClock()));
  double pts = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(sample));
  *skip = now - pts > 0.100 && now - p->last < 0.060;
  if (!*skip) {
    p->last = now;
    size_t w = CVPixelBufferGetWidth(source), h = CVPixelBufferGetHeight(source);
    if (!p->pool || w != p->width || h != p->height) {
      if (p->pool) CFRelease(p->pool);
      p->pool = NULL;
      CVPixelBufferPoolCreate(NULL, NULL, (CFDictionaryRef)@{
        (id)kCVPixelBufferWidthKey : @(w), (id)kCVPixelBufferHeightKey : @(h),
        (id)kCVPixelBufferPixelFormatTypeKey : @(kBGRA), (id)kCVPixelBufferIOSurfacePropertiesKey : [NSDictionary dictionary]
      }, &p->pool);
      p->width = w, p->height = h;
      LOG("viewfinder of %zux%zu", w, h);
    }
    CVPixelBufferRef image = NULL;
    if (p->pool && !CVPixelBufferPoolCreatePixelBuffer(NULL, p->pool, &image)) {
      if (to_bgra(source, image)) BWCMSampleBufferCreateCopyWithNewPixelBuffer(sample, image, &p->format, &copy);
      CFRelease(image);
    }
  }
  pthread_mutex_unlock(&gPreviews);
  return copy;
}

static void (*gRender)(id, SEL, CMSampleBufferRef, id);

static void render(id sink, SEL selector, CMSampleBufferRef sample, id input) {
  CMSampleBufferRef copy = NULL;
  CVPixelBufferRef source = sample ? CMSampleBufferGetImageBuffer(sample) : NULL;
  uint32_t format = source ? CVPixelBufferGetPixelFormatType(source) : 0;
  if (format == k420v || format == k420f) {
    bool skip = false;
    copy = preview_copy(sink, sample, source, &skip);
    if (skip) return;
  }
  gRender(sink, selector, copy ? copy : sample, input);
  if (copy) CFRelease(copy);
}

// A Live Photo's video before its shutter: iOS keeps the preview's last pictures as JPEGs, which only Apple's JPEG
// hardware makes ("Could not create intermediate JPEG"). They stay as they are: no JPEG of one is the picture itself,
// and what undoes the JPEG gives that back.
static CMSampleBufferRef (*gUncompress)(id, SEL, CMSampleBufferRef);

static CMSampleBufferRef no_jpeg(id compressor, SEL selector, CMSampleBufferRef sample) {
  return (CMSampleBufferRef)CFRetain(sample);
}

static CMSampleBufferRef uncompress(id decompressor, SEL selector, CMSampleBufferRef sample) {
  CVPixelBufferRef pixel = CMSampleBufferGetImageBuffer(sample);
  uint32_t format = pixel ? CVPixelBufferGetPixelFormatType(pixel) : 0;
  return format == k420v || format == k420f ? (CMSampleBufferRef)CFRetain(sample) : gUncompress(decompressor, selector, sample);
}

static void loaded(void) {
  if (gLog) return;
  gLog = os_log_create("com.androi.camera", "driver");
  // For a test of the GPU's own YCbCr textures: the viewfinder gets the lens's NV12 as it is.
  Method m = access("/private/var/db/androi-camera-nv12", 0) == 0 ? NULL : class_getInstanceMethod(objc_getClass("BWImageQueueSinkNode"), sel_registerName("renderSampleBuffer:forInput:"));
  if (m) gRender = (void*)method_setImplementation(m, (IMP)render);
  Method jpeg = class_getInstanceMethod(objc_getClass("BWIntermediateJPEGCompressor"), sel_registerName("newJPEGSampleBufferFromUncompressedSampleBuffer:"));
  Method back = class_getInstanceMethod(objc_getClass("BWPhotoDecompressor"), sel_registerName("newUncompressedSampleBufferFromSampleBuffer:"));
  if (jpeg && back) {
    gUncompress = (void*)method_setImplementation(back, (IMP)uncompress);
    method_setImplementation(jpeg, (IMP)no_jpeg);
  } else LOG("Live Photos' pictures not hooked");
  LOG("loaded, viewfinder %{public}s", m ? "hooked" : "not found");
}
