// SPDX-License-Identifier: GPL-3.0-or-later
// The NDK calls gpu-host's display link makes, for a build on Linux (tests with lavapipe): no
// screen is there, so every call says so and the host runs without --display.
#pragma once
#include <stdint.h>

typedef struct AHardwareBuffer AHardwareBuffer;
typedef struct ANativeWindow ANativeWindow;
typedef struct AImage AImage;
typedef struct AImageReader AImageReader;
typedef int32_t media_status_t;
typedef struct { uint32_t width, height, layers, format; uint64_t usage; uint32_t stride, rfu0; uint64_t rfu1; } AHardwareBuffer_Desc;
typedef struct { void* context; void (*onImageAvailable)(void*, AImageReader*); } AImageReader_ImageListener;
typedef struct { void* context; void (*onBufferRemoved)(void*, AImageReader*, AHardwareBuffer*); } AImageReader_BufferRemovedListener;

enum { AMEDIA_OK = 0, AIMAGE_FORMAT_RGBA_8888 = 1, ADATASPACE_SRGB = 142671872 };
enum : uint64_t {
  AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN = 3,
  AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE = 1u << 8,
  AHARDWAREBUFFER_USAGE_GPU_FRAMEBUFFER = 1u << 9,
  AHARDWAREBUFFER_USAGE_COMPOSER_OVERLAY = 1u << 11,
};

static inline void AHardwareBuffer_acquire(AHardwareBuffer*) {}
static inline void AHardwareBuffer_release(AHardwareBuffer*) {}
static inline void AHardwareBuffer_describe(const AHardwareBuffer*, AHardwareBuffer_Desc* d) { *d = {}; }
static inline int AHardwareBuffer_getId(const AHardwareBuffer*, uint64_t*) { return -1; }
static inline int AHardwareBuffer_sendHandleToUnixSocket(const AHardwareBuffer*, int) { return -1; }
static inline int32_t ANativeWindow_setBuffersDataSpace(ANativeWindow*, int32_t) { return -1; }
static inline media_status_t AImageReader_newWithUsage(int32_t, int32_t, int32_t, uint64_t, int32_t, AImageReader**) { return -1; }
static inline media_status_t AImageReader_getWindow(AImageReader*, ANativeWindow**) { return -1; }
static inline media_status_t AImageReader_setImageListener(AImageReader*, AImageReader_ImageListener*) { return -1; }
static inline media_status_t AImageReader_setBufferRemovedListener(AImageReader*, AImageReader_BufferRemovedListener*) { return -1; }
static inline media_status_t AImageReader_acquireNextImageAsync(AImageReader*, AImage**, int*) { return -1; }
static inline void AImageReader_delete(AImageReader*) {}
static inline media_status_t AImage_getTimestamp(const AImage*, int64_t*) { return -1; }
static inline media_status_t AImage_getHardwareBuffer(const AImage*, AHardwareBuffer**) { return -1; }
static inline void AImage_deleteAsync(AImage*, int) {}
