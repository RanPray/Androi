// SPDX-License-Identifier: GPL-3.0-or-later
// What the video encoder and the decoder share: Core Media's object tables and the connection to the app.
#include "../androcam/apple.h"

typedef struct OpaqueCMBlockBuffer* CMBlockBufferRef;
extern int CMDerivedObjectCreate(CFAllocatorRef, const void* table, const void* classID, CFTypeRef*);
extern void* CMBaseObjectGetDerivedStorage(CFTypeRef);

// CMBaseObject's tables, as for the camera (androcam/AndroiCamera.m).
struct Base {
  uintptr_t version;
  size_t storage;
  void* equal;
  int (*invalidate)(CFTypeRef);
  void (*finalize)(CFTypeRef);
  void *description, *copy, *set, *barrier, *more[3];
};
struct Table { const void* reserved; const struct Base* base; const void* methods; };

static bool put(int fd, const void* bytes, size_t n) {
  for (const char* p = bytes; n;) {
    long k = send(fd, p, n, 0);
    if (k < 0 && errno == EINTR) continue;
    if (k <= 0) return false;
    p += k, n -= k;
  }
  return true;
}

static bool get(int fd, void* bytes, size_t n) {
  for (char* p = bytes; n;) {
    long k = read(fd, p, n);
    if (k < 0 && errno == EINTR) continue;
    if (k <= 0) return false;
    p += k, n -= k;
  }
  return true;
}
