// SPDX-License-Identifier: GPL-3.0-or-later

// The few of Apple's declarations AndroiCamera.m needs, so that it builds without Xcode (build.sh):
// names, values and layouts of the public Foundation, CoreMedia, CoreVideo, Accelerate and libSystem.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef bool BOOL;
#define YES ((BOOL)1)
#define NO ((BOOL)0)
#define nil ((id)0)
typedef unsigned long NSUInteger;
typedef long NSInteger;
typedef struct { unsigned long state; id __unsafe_unretained* itemsPtr; unsigned long* mutationsPtr; unsigned long extra[5]; } NSFastEnumerationState;

// ---- Foundation ----
__attribute__((objc_root_class)) @interface NSObject
+ (id)alloc;
- (id)init;
- (id)retain;
- (void)release;
- (id)autorelease;
- (id)mutableCopy;
- (BOOL)isKindOfClass:(Class)c;
- (BOOL)respondsToSelector:(SEL)s;
@end
@interface NSString : NSObject
- (BOOL)isEqualToString:(NSString*)s;
@end
@interface NSNumber : NSObject
+ (NSNumber*)numberWithInt:(int)v;
+ (NSNumber*)numberWithUnsignedInt:(unsigned)v;
+ (NSNumber*)numberWithUnsignedLong:(unsigned long)v;
+ (NSNumber*)numberWithBool:(BOOL)v;
+ (NSNumber*)numberWithFloat:(float)v;
+ (NSNumber*)numberWithDouble:(double)v;
- (int)intValue;
- (float)floatValue;
- (double)doubleValue;
- (BOOL)boolValue;
@end
@interface NSArray : NSObject
+ (NSArray*)arrayWithObjects:(const id*)o count:(NSUInteger)n;
- (NSUInteger)count;
- (id)objectAtIndexedSubscript:(NSUInteger)i;
- (NSUInteger)countByEnumeratingWithState:(NSFastEnumerationState*)s objects:(id*)b count:(NSUInteger)n;
@end
@interface NSMutableArray : NSArray
+ (NSMutableArray*)array;
- (void)addObject:(id)o;
- (void)insertObject:(id)o atIndex:(NSUInteger)i;
@end
@interface NSDictionary : NSObject
+ (NSDictionary*)dictionary;
+ (NSDictionary*)dictionaryWithObjects:(const id*)o forKeys:(const id*)k count:(NSUInteger)n;
+ (NSDictionary*)dictionaryWithContentsOfFile:(NSString*)path;
- (NSUInteger)count;
- (id)objectForKeyedSubscript:(id)k;
- (NSArray*)allValues;
- (NSUInteger)countByEnumeratingWithState:(NSFastEnumerationState*)s objects:(id*)b count:(NSUInteger)n;
@end
@interface NSMutableDictionary : NSDictionary
- (void)setObject:(id)o forKeyedSubscript:(id)k;
- (void)removeObjectForKey:(id)k;
@end
typedef struct objc_method* Method;
typedef void (*IMP)(void);
Class objc_getClass(const char*);
SEL sel_registerName(const char*);
Method class_getInstanceMethod(Class, SEL);
IMP method_setImplementation(Method, IMP);

// ---- CoreFoundation ----
typedef const void* CFTypeRef;
typedef const struct __CFAllocator* CFAllocatorRef;
typedef const struct __CFString* CFStringRef;
typedef const struct __CFDictionary* CFDictionaryRef;
typedef const struct __CFArray* CFArrayRef;
#define CFSTR(s) ((CFStringRef)__builtin___CFStringMakeConstantString(s))
CFTypeRef CFRetain(CFTypeRef);
void CFRelease(CFTypeRef);
unsigned char CFEqual(CFTypeRef, CFTypeRef);
unsigned long CFGetTypeID(CFTypeRef);
unsigned long CFDictionaryGetTypeID(void);
extern const CFTypeRef kCFNull;
CFArrayRef CFArrayCreateCopy(CFAllocatorRef, CFArrayRef);

// ---- CoreMedia ----
typedef int32_t OSStatus;
typedef struct { int64_t value; int32_t timescale; uint32_t flags; int64_t epoch; } CMTime;
typedef struct opaqueCMSampleBuffer* CMSampleBufferRef;
typedef const struct opaqueCMFormatDescription* CMVideoFormatDescriptionRef;
typedef struct OpaqueCMClock* CMClockRef;
CMClockRef CMClockGetHostTimeClock(void);
CMTime CMClockGetTime(CMClockRef);
CMTime CMTimeAdd(CMTime, CMTime);
CMTime CMTimeMake(int64_t value, int32_t timescale);
double CMTimeGetSeconds(CMTime);
OSStatus CMVideoFormatDescriptionCreate(CFAllocatorRef, uint32_t codec, int32_t w, int32_t h, CFDictionaryRef, CMVideoFormatDescriptionRef*);

// ---- CoreVideo ----
typedef struct __CVBuffer* CVPixelBufferRef;
typedef struct __CVPixelBufferPool* CVPixelBufferPoolRef;
enum { k420v = 0x34323076, k420f = 0x34323066, kBGRA = 0x42475241, kReadOnly = 1, kPropagate = 1 };
extern const CFStringRef kCVPixelBufferPoolAllocationThresholdKey, kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_601_4,
    kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVPixelBufferWidthKey, kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelBufferIOSurfacePropertiesKey;
CVPixelBufferRef CMSampleBufferGetImageBuffer(CMSampleBufferRef);
CMTime CMSampleBufferGetPresentationTimeStamp(CMSampleBufferRef);
int CVPixelBufferLockBaseAddress(CVPixelBufferRef, uint64_t);
int CVPixelBufferUnlockBaseAddress(CVPixelBufferRef, uint64_t);
size_t CVPixelBufferGetWidth(CVPixelBufferRef);
size_t CVPixelBufferGetHeight(CVPixelBufferRef);
size_t CVPixelBufferGetBytesPerRow(CVPixelBufferRef);
void* CVPixelBufferGetBaseAddress(CVPixelBufferRef);
uint32_t CVPixelBufferGetPixelFormatType(CVPixelBufferRef);
size_t CVPixelBufferGetPlaneCount(CVPixelBufferRef);
size_t CVPixelBufferGetWidthOfPlane(CVPixelBufferRef, size_t);
size_t CVPixelBufferGetHeightOfPlane(CVPixelBufferRef, size_t);
size_t CVPixelBufferGetBytesPerRowOfPlane(CVPixelBufferRef, size_t);
void* CVPixelBufferGetBaseAddressOfPlane(CVPixelBufferRef, size_t);
void CVBufferSetAttachment(CVPixelBufferRef, CFStringRef, CFTypeRef, uint32_t mode);
CFTypeRef CVBufferCopyAttachment(CVPixelBufferRef, CFStringRef, uint32_t* mode);
int CVPixelBufferPoolCreate(CFAllocatorRef, CFDictionaryRef, CFDictionaryRef, CVPixelBufferPoolRef*);
int CVPixelBufferPoolCreatePixelBuffer(CFAllocatorRef, CVPixelBufferPoolRef, CVPixelBufferRef*);
int CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(CFAllocatorRef, CVPixelBufferPoolRef, CFDictionaryRef, CVPixelBufferRef*);

// ---- Accelerate (vImage) ----
typedef struct { void* data; NSUInteger height, width; size_t rowBytes; } vImage_Buffer;
typedef struct { float Yp, Cr_R, Cr_G, Cb_G, Cb_B; } vImage_YpCbCrToARGBMatrix;
typedef struct { int32_t Yp_bias, CbCr_bias, YpRangeMax, CbCrRangeMax, YpMax, YpMin, CbCrMax, CbCrMin; } vImage_YpCbCrPixelRange;
typedef struct { __attribute__((aligned(16))) uint8_t opaque[128]; } vImage_YpCbCrToARGB;
enum { kvImage420Yp8_CbCr8 = 4, kvImageARGB8888 = 0, kvImageDoNotTile = 16 };
extern const vImage_YpCbCrToARGBMatrix *kvImage_YpCbCrToARGBMatrix_ITU_R_601_4, *kvImage_YpCbCrToARGBMatrix_ITU_R_709_2;
long vImageScale_Planar8(const vImage_Buffer*, const vImage_Buffer*, void*, uint32_t);
long vImageScale_CbCr8(const vImage_Buffer*, const vImage_Buffer*, void*, uint32_t);
long vImageConvert_YpCbCrToARGB_GenerateConversion(const vImage_YpCbCrToARGBMatrix*, const vImage_YpCbCrPixelRange*,
                                                   vImage_YpCbCrToARGB*, uint32_t yuv, uint32_t rgb, uint32_t flags);
long vImageConvert_420Yp8_CbCr8ToARGB8888(const vImage_Buffer* y, const vImage_Buffer* c, const vImage_Buffer* out,
                                          const vImage_YpCbCrToARGB*, const uint8_t map[4], uint8_t alpha, uint32_t flags);

// ---- libSystem ----
typedef struct { long sig; char opaque[56]; } pthread_mutex_t;
typedef struct { long sig; char opaque[40]; } pthread_cond_t;
typedef struct _opaque_pthread_t* pthread_t;
int pthread_mutex_init(pthread_mutex_t*, const void*);
int pthread_mutex_destroy(pthread_mutex_t*);
int pthread_mutex_lock(pthread_mutex_t*);
int pthread_mutex_unlock(pthread_mutex_t*);
int pthread_cond_init(pthread_cond_t*, const void*);
int pthread_cond_destroy(pthread_cond_t*);
int pthread_cond_wait(pthread_cond_t*, pthread_mutex_t*);
int pthread_cond_broadcast(pthread_cond_t*);
int pthread_create(pthread_t*, const void*, void* (*)(void*), void*);
int pthread_detach(pthread_t);
pthread_t pthread_self(void);
int open(const char*, int, ...);
int close(int);
int dup(int);
long read(int, void*, size_t);
long send(int, const void*, size_t, int);
long write(int, const void*, size_t);
int access(const char*, int);
int shutdown(int, int);
int* __error(void);
void* malloc(size_t);
void* calloc(size_t, size_t);
void free(void*);
void* memcpy(void*, const void*, size_t);
enum { O_RDWR = 2, O_CLOEXEC = 0x1000000, EINTR = 4, MSG_DONTWAIT = 0x80, SHUT_RDWR = 2 };
#define errno (*__error())
typedef struct os_log_s* os_log_t;
extern const void* const __dso_handle;
os_log_t os_log_create(const char*, const char*);
bool os_log_type_enabled(os_log_t, uint8_t);
void _os_log_impl(const void*, os_log_t, uint8_t, const char*, uint8_t*, uint32_t);
#define os_log(log, fmt, ...)                                                                                    \
  do {                                                                                                           \
    static const char text[] __attribute__((section("__TEXT,__oslogstring,cstring_literals"))) = fmt;            \
    if (os_log_type_enabled(log, 0)) {                                                                           \
      _Alignas(16) uint8_t b[__builtin_os_log_format_buffer_size(fmt, ##__VA_ARGS__)];                           \
      _os_log_impl(&__dso_handle, log, 0, text, __builtin_os_log_format(b, fmt, ##__VA_ARGS__), sizeof b);        \
    }                                                                                                            \
  } while (0)
