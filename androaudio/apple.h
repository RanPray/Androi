// SPDX-License-Identifier: GPL-3.0-or-later

// The few of Apple's declarations AndroiAudio.c needs, so that it builds without Xcode
// (build.sh): names, values and layouts of the public CoreAudio, CoreFoundation and libSystem.
#pragma once
#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// ---- CoreFoundation ----
typedef uint8_t UInt8, Boolean;
typedef uint32_t UInt32;
typedef int32_t SInt32, OSStatus, HRESULT;
typedef uint64_t UInt64;
typedef float Float32;
typedef double Float64;
typedef uint32_t ULONG;
typedef void* LPVOID;
typedef const void *CFTypeRef, *CFPropertyListRef;
typedef const struct __CFAllocator* CFAllocatorRef;
typedef const struct __CFString* CFStringRef;
typedef const struct __CFDictionary* CFDictionaryRef;
typedef const struct __CFUUID* CFUUIDRef;
typedef const struct __CFNumber* CFNumberRef;
typedef unsigned long CFTypeID;
typedef struct { UInt8 b[16]; } CFUUIDBytes;
typedef CFUUIDBytes REFIID;
enum { S_OK = 0, E_NOINTERFACE = (int)0x80000004, kCFNumberFloat64Type = 6 };
#define CFSTR(s) ((CFStringRef)__builtin___CFStringMakeConstantString(s))
void CFRelease(CFTypeRef);
CFTypeRef CFRetain(CFTypeRef);
Boolean CFEqual(CFTypeRef, CFTypeRef);
CFTypeID CFGetTypeID(CFTypeRef);
CFTypeID CFDictionaryGetTypeID(void);
CFTypeID CFNumberGetTypeID(void);
const void* CFDictionaryGetValue(CFDictionaryRef, const void*);
Boolean CFNumberGetValue(CFNumberRef, long type, void*);
CFPropertyListRef CFPreferencesCopyAppValue(CFStringRef key, CFStringRef app);
CFUUIDRef CFUUIDCreateFromUUIDBytes(CFAllocatorRef, CFUUIDBytes);
CFUUIDRef CFUUIDGetConstantUUIDWithBytes(CFAllocatorRef, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8,
                                         UInt8, UInt8, UInt8, UInt8, UInt8, UInt8, UInt8);
#define IUnknownUUID CFUUIDGetConstantUUIDWithBytes(NULL, 0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46)

// ---- CoreAudio ----
typedef UInt32 AudioObjectID, AudioClassID, AudioObjectPropertySelector, AudioObjectPropertyScope,
    AudioObjectPropertyElement, AudioChannelLabel;
typedef struct { AudioObjectPropertySelector mSelector; AudioObjectPropertyScope mScope; AudioObjectPropertyElement mElement; }
    AudioObjectPropertyAddress;
typedef struct { Float64 mMinimum, mMaximum; } AudioValueRange;
typedef struct {
  Float64 mSampleRate;
  UInt32 mFormatID, mFormatFlags, mBytesPerPacket, mFramesPerPacket, mBytesPerFrame, mChannelsPerFrame, mBitsPerChannel, mReserved;
} AudioStreamBasicDescription;
typedef struct { AudioStreamBasicDescription mFormat; AudioValueRange mSampleRateRange; } AudioStreamRangedDescription;
typedef struct { AudioChannelLabel mChannelLabel; UInt32 mChannelFlags; Float32 mCoordinates[3]; } AudioChannelDescription;
typedef struct {
  UInt32 mChannelLayoutTag, mChannelBitmap, mNumberChannelDescriptions;
  AudioChannelDescription mChannelDescriptions[1];
} AudioChannelLayout;
enum {
  kAudioObjectUnknown = 0, kAudioObjectPlugInObject = 1, kAudioObjectPropertyElementMain = 0,
  kAudioObjectPropertyScopeGlobal = 'glob', kAudioObjectPropertyScopeInput = 'inpt', kAudioObjectPropertyScopeOutput = 'outp',
  kAudioObjectClassID = 'aobj', kAudioPlugInClassID = 'aplg', kAudioDeviceClassID = 'adev', kAudioStreamClassID = 'astr',
  kAudioSelectorControlClassID = 'slct', kAudioDataSourceControlClassID = 'dsrc',
  kAudioObjectPropertyBaseClass = 'bcls', kAudioObjectPropertyClass = 'clas', kAudioObjectPropertyOwner = 'stdv',
  kAudioObjectPropertyName = 'lnam', kAudioObjectPropertyManufacturer = 'lmak', kAudioObjectPropertyOwnedObjects = 'ownd',
  kAudioObjectPropertyControlList = 'ctrl',
  kAudioPlugInPropertyDeviceList = 'dev#', kAudioPlugInPropertyTranslateUIDToDevice = 'uidd',
  kAudioPlugInPropertyBoxList = 'box#', kAudioPlugInPropertyTranslateUIDToBox = 'uidb', kAudioPlugInPropertyResourceBundle = 'rsrc',
  kAudioDevicePropertyDeviceUID = 'uid ', kAudioDevicePropertyModelUID = 'muid', kAudioDevicePropertyTransportType = 'tran',
  kAudioDevicePropertyRelatedDevices = 'akin', kAudioDevicePropertyClockDomain = 'clkd', kAudioDevicePropertyDeviceIsAlive = 'livn',
  kAudioDevicePropertyDeviceIsRunning = 'goin', kAudioDevicePropertyDeviceCanBeDefaultDevice = 'dflt',
  kAudioDevicePropertyDeviceCanBeDefaultSystemDevice = 'sflt', kAudioDevicePropertyLatency = 'ltnc',
  kAudioDevicePropertyStreams = 'stm#', kAudioDevicePropertySafetyOffset = 'saft', kAudioDevicePropertyNominalSampleRate = 'nsrt',
  kAudioDevicePropertyAvailableNominalSampleRates = 'nsr#', kAudioDevicePropertyIsHidden = 'hidn',
  kAudioDevicePropertyPreferredChannelsForStereo = 'dch2', kAudioDevicePropertyPreferredChannelLayout = 'srnd',
  kAudioDevicePropertyZeroTimeStampPeriod = 'ring', kAudioDevicePropertyClockIsStable = 'cstb',
  kAudioDeviceTransportTypeBuiltIn = 'bltn',
  kAudioStreamPropertyIsActive = 'sact', kAudioStreamPropertyDirection = 'sdir', kAudioStreamPropertyTerminalType = 'term',
  kAudioStreamPropertyStartingChannel = 'schn', kAudioStreamPropertyLatency = kAudioDevicePropertyLatency,
  kAudioStreamPropertyVirtualFormat = 'sfmt', kAudioStreamPropertyAvailableVirtualFormats = 'sfma',
  kAudioStreamPropertyPhysicalFormat = 'pft ', kAudioStreamPropertyAvailablePhysicalFormats = 'pfta',
  kAudioStreamTerminalTypeUnknown = 0, kAudioStreamTerminalTypeSpeaker = 'spkr', kAudioStreamTerminalTypeMicrophone = 'micr',
  kAudioControlPropertyScope = 'cscp', kAudioControlPropertyElement = 'celm',
  kAudioSelectorControlPropertyCurrentItem = 'scci', kAudioSelectorControlPropertyAvailableItems = 'scai',
  kAudioSelectorControlPropertyItemName = 'scin', kAudioSelectorControlPropertyItemKind = 'clkk',
  kAudioFormatLinearPCM = 'lpcm', kAudioFormatFlagIsFloat = 1, kAudioFormatFlagIsSignedInteger = 4,
  kAudioFormatFlagIsPacked = 8, kAudioFormatFlagsNativeEndian = 0,
  kAudioChannelLayoutTag_UseChannelDescriptions = 0, kAudioChannelLabel_Left = 1, kAudioChannelLabel_Right = 2,
  kAudioChannelLabel_LeftSurround = 5, kAudioChannelLabel_RightSurround = 6, kAudioChannelLabel_Mono = 42,
  kAudioServerPlugInIOOperationReadInput = 'read', kAudioServerPlugInIOOperationWriteMix = 'rite',
};
enum {  // OSStatus
  kAudioHardwareNoError = 0, kAudioHardwareUnknownPropertyError = 'who?', kAudioHardwareBadPropertySizeError = '!siz',
  kAudioHardwareIllegalOperationError = 'nope', kAudioHardwareBadObjectError = '!obj',
  kAudioHardwareUnsupportedOperationError = 'unop', kAudioDeviceUnsupportedFormatError = '!dat',
};
typedef struct AudioServerPlugInIOCycleInfo AudioServerPlugInIOCycleInfo;  // only passed on
typedef struct AudioServerPlugInHostInterface AudioServerPlugInHostInterface;
typedef const AudioServerPlugInHostInterface* AudioServerPlugInHostRef;
typedef struct { UInt32 mClientID; int32_t mProcessID; Boolean mIsNativeEndian; CFStringRef mBundleID; } AudioServerPlugInClientInfo;
typedef struct AudioServerPlugInDriverInterface** AudioServerPlugInDriverRef;
typedef struct AudioServerPlugInDriverInterface {
  void* _reserved;
  HRESULT (*QueryInterface)(void*, REFIID, LPVOID*);
  ULONG (*AddRef)(void*);
  ULONG (*Release)(void*);
  OSStatus (*Initialize)(AudioServerPlugInDriverRef, AudioServerPlugInHostRef);
  OSStatus (*CreateDevice)(AudioServerPlugInDriverRef, CFDictionaryRef, const AudioServerPlugInClientInfo*, AudioObjectID*);
  OSStatus (*DestroyDevice)(AudioServerPlugInDriverRef, AudioObjectID);
  OSStatus (*AddDeviceClient)(AudioServerPlugInDriverRef, AudioObjectID, const AudioServerPlugInClientInfo*);
  OSStatus (*RemoveDeviceClient)(AudioServerPlugInDriverRef, AudioObjectID, const AudioServerPlugInClientInfo*);
  OSStatus (*PerformDeviceConfigurationChange)(AudioServerPlugInDriverRef, AudioObjectID, UInt64, void*);
  OSStatus (*AbortDeviceConfigurationChange)(AudioServerPlugInDriverRef, AudioObjectID, UInt64, void*);
  Boolean (*HasProperty)(AudioServerPlugInDriverRef, AudioObjectID, int32_t, const AudioObjectPropertyAddress*);
  OSStatus (*IsPropertySettable)(AudioServerPlugInDriverRef, AudioObjectID, int32_t, const AudioObjectPropertyAddress*, Boolean*);
  OSStatus (*GetPropertyDataSize)(AudioServerPlugInDriverRef, AudioObjectID, int32_t, const AudioObjectPropertyAddress*, UInt32,
                                  const void*, UInt32*);
  OSStatus (*GetPropertyData)(AudioServerPlugInDriverRef, AudioObjectID, int32_t, const AudioObjectPropertyAddress*, UInt32,
                              const void*, UInt32, UInt32*, void*);
  OSStatus (*SetPropertyData)(AudioServerPlugInDriverRef, AudioObjectID, int32_t, const AudioObjectPropertyAddress*, UInt32,
                              const void*, UInt32, const void*);
  OSStatus (*StartIO)(AudioServerPlugInDriverRef, AudioObjectID, UInt32);
  OSStatus (*StopIO)(AudioServerPlugInDriverRef, AudioObjectID, UInt32);
  OSStatus (*GetZeroTimeStamp)(AudioServerPlugInDriverRef, AudioObjectID, UInt32, Float64*, UInt64*, UInt64*);
  OSStatus (*WillDoIOOperation)(AudioServerPlugInDriverRef, AudioObjectID, UInt32, UInt32, Boolean*, Boolean*);
  OSStatus (*BeginIOOperation)(AudioServerPlugInDriverRef, AudioObjectID, UInt32, UInt32, UInt32, const AudioServerPlugInIOCycleInfo*);
  OSStatus (*DoIOOperation)(AudioServerPlugInDriverRef, AudioObjectID, AudioObjectID, UInt32, UInt32, UInt32,
                            const AudioServerPlugInIOCycleInfo*, void*, void*);
  OSStatus (*EndIOOperation)(AudioServerPlugInDriverRef, AudioObjectID, UInt32, UInt32, UInt32, const AudioServerPlugInIOCycleInfo*);
} AudioServerPlugInDriverInterface;
#define kAudioServerPlugInTypeUUID \
  CFUUIDGetConstantUUIDWithBytes(NULL, 0x44, 0x3A, 0xBA, 0xB8, 0xE7, 0xB3, 0x49, 0x1A, 0xB9, 0x85, 0xBE, 0xB9, 0x18, 0x70, 0x30, 0xDB)
#define kAudioServerPlugInDriverInterfaceUUID \
  CFUUIDGetConstantUUIDWithBytes(NULL, 0xEE, 0xA5, 0x77, 0x3D, 0xCC, 0x43, 0x49, 0xF1, 0x8E, 0x00, 0x8F, 0x96, 0xE7, 0xD2, 0x3B, 0x17)

// ---- libSystem and libobjc ----
typedef struct objc_class* Class;
typedef struct objc_object* id;
typedef struct objc_selector* SEL;
void objc_msgSend(void);
Class objc_getClass(const char*);
SEL sel_registerName(const char*);

int* __error(void);
#define errno (*__error())
enum { EINTR = 4, EAGAIN = 35 };
enum { O_RDONLY = 0, O_WRONLY = 1, O_RDWR = 2, O_NONBLOCK = 4, O_CLOEXEC = 0x1000000 };
int open(const char*, int, ...);
int close(int);
long read(int, void*, size_t);
long write(int, const void*, size_t);
typedef long ssize_t;
typedef int32_t pid_t;
struct timespec { long tv_sec, tv_nsec; };
int nanosleep(const struct timespec*, struct timespec*);
struct pollfd { int fd; short events, revents; };
enum { POLLIN = 1, POLLERR = 8, POLLHUP = 0x10, POLLNVAL = 0x20 };
int poll(struct pollfd*, unsigned, int);
int setsockopt(int, int, int, const void*, unsigned);
enum { SOL_SOCKET = 0xffff, SO_NOSIGPIPE = 0x1022, SIGPIPE = 13, RTLD_LAZY = 1 };
#define SIG_IGN ((void (*)(int))1)
void (*signal(int, void (*)(int)))(int);
int sysctlbyname(const char*, void*, size_t*, void*, size_t);
void* dlopen(const char*, int);
void* memcpy(void*, const void*, size_t);
void* memset(void*, int, size_t);
int strncmp(const char*, const char*, size_t);
uint64_t mach_absolute_time(void);
typedef struct { uint32_t numer, denom; } mach_timebase_info_data_t;
int mach_timebase_info(mach_timebase_info_data_t*);

typedef struct { long sig; char opaque[56]; } pthread_mutex_t;
typedef struct { long sig; char opaque[8]; } pthread_once_t;
typedef struct _opaque_pthread_t* pthread_t;
#define PTHREAD_MUTEX_INITIALIZER {0x32AAABA7, {0}}
#define PTHREAD_ONCE_INIT {0x30B1BCBA, {0}}
int pthread_mutex_lock(pthread_mutex_t*);
int pthread_mutex_unlock(pthread_mutex_t*);
int pthread_once(pthread_once_t*, void (*)(void));
int pthread_create(pthread_t*, const void*, void* (*)(void*), void*);
int pthread_detach(pthread_t);

typedef struct os_log_s* os_log_t;
extern const void* const __dso_handle;
os_log_t os_log_create(const char*, const char*);
bool os_log_type_enabled(os_log_t, uint8_t);
void _os_log_impl(const void*, os_log_t, uint8_t, const char*, uint8_t*, uint32_t);
#define OS_LOG(log, type, fmt, ...)                                                                              \
  do {                                                                                                           \
    static const char text[] __attribute__((section("__TEXT,__oslogstring,cstring_literals"))) = fmt;            \
    if (os_log_type_enabled(log, type)) {                                                                        \
      _Alignas(16) uint8_t b[__builtin_os_log_format_buffer_size(fmt, ##__VA_ARGS__)];                           \
      _os_log_impl(&__dso_handle, log, type, text, __builtin_os_log_format(b, fmt, ##__VA_ARGS__), sizeof b);     \
    }                                                                                                            \
  } while (0)
#define os_log(log, fmt, ...) OS_LOG(log, 0, fmt, ##__VA_ARGS__)
#define os_log_debug(log, fmt, ...) OS_LOG(log, 2, fmt, ##__VA_ARGS__)

// The build is plain arm64 made arm64e afterwards (arm64e.py): a function given to iOS to call
// has to be signed by hand, as arm64e code signs C function pointers (key IA, no discriminator).
#if defined(__ARM_FEATURE_PAUTH)
#define SIGNED(f) ({ __typeof__(&(f)) p = &(f); __asm__("paciza %0" : "+r"(p)); p; })
#else
// The A10's native arm64 ABI uses ordinary C function pointers.
#define SIGNED(f) (&(f))
#endif
