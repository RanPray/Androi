// For the CI's trial of one app (the workflow's `ipa` input) that shows an error and does not say why: tells the errors
// it makes, with the code that made them, and the short protocol buffer messages it reads. It changes nothing.
// androk loads it as the tweak injector, so it is in every app; it speaks up only in one with GPBMessage.
typedef void *id;
typedef const char *SEL;
extern unsigned long long clock_gettime_nsec_np(int);
extern id object_getClass(id), class_getSuperclass(id);
extern int dprintf(int, const char *, ...);
extern int backtrace(void **, int);
extern const void *_dyld_get_image_header(unsigned);
extern const char *_dyld_get_image_name(unsigned);
extern int snprintf(char *, unsigned long, const char *, ...);
extern char *strstr(const char *, const char *);
extern unsigned long strlen(const char *);
extern id objc_getClass(const char *);
extern SEL sel_registerName(const char *);
extern id objc_msgSend(void);
extern const char *object_getClassName(id);
extern void *class_getInstanceMethod(id, SEL);
extern void *method_setImplementation(void *, void *);

#define SEND(T, ...) ((T(*)(id, SEL, ##__VA_ARGS__))objc_msgSend)
static const char *text(id o) {
  id d = o ? SEND(id)(o, sel_registerName("description")) : 0;
  const char *s = d ? SEND(const char *)(d, sel_registerName("UTF8String")) : 0;
  return s ? s : "";
}

static int errors, messages;
static const char *base;  // of the app: image 0 is this library, dyld put it in
static _Thread_local int busy;  // the text of an error may make another

static void places(char *from, int size) {  // the callers in the app itself
  void *at[24];
  int n = backtrace(at, 24), used = 0;
  from[0] = 0;
  for (int i = 1; i < n && used < size - 40; ++i) {
    long off = ((long)at[i] & 0xffffffffffL) - (long)base;  // without a signature
    if (off > 0 && off < 0x20000000) used += snprintf(from + used, size - used, " %lx", off);
  }
}

// The methods whose calls are told, and which argument (1 or 2) is an object to describe. No two of one selector may
// be of related classes.
static struct { const char *class, *method; int show; id c; SEL s; void *real; } calls[] = {
  {"MLHAMQueuePlayer", "load"}, {"MLHAMQueuePlayer", "play"}, {"MLHAMQueuePlayer", "pauseWithStoppageReason:"},
  {"MLHAMQueuePlayer", "terminateWithStoppageReason:"}, {"MLHAMQueuePlayer", "terminatePlayerWithError:", 1},
  {"MLHAMQueuePlayer", "failWithError:", 1}, {"MLHAMQueuePlayer", "trackRenderer:didFailWithError:", 2},
  {"MLHAMQueuePlayer", "setStatus:"}, {"MLHAMQueuePlayer", "setState:"}, {"MLHAMQueuePlayer", "setSegments:"},
  {"MLHAMQueuePlayer", "updateActiveTrackRenderers:", 1}, {"MLHAMQueuePlayer", "outputRouteDidChange"},
  {"MLHAMQueuePlayer", "outputDeviceDidBecomeUnavailable"}, {"MLHAMQueuePlayer", "maybeSwitchToAVPlayer"},
  {"MLHAMQueuePlayer", "didReceiveAudioSessionInterruptionWithType:options:"}, {"MLHAMQueuePlayer", "setupAudio"},
  {"MLHAMQueuePlayer", "playerItem:didFailWithError:", 2}, {"MLHAMQueuePlayer", "playerItem:requestPlayerReloadWithContext:", 2},
  {"MLHAMPlayerItem", "terminateWithStoppageReason:"}, {"MLHAMPlayerItem", "load"},
  {"HAMPlayerInternal", "prepare"}, {"HAMPlayerInternal", "terminate"}, {"HAMPlayerInternal", "terminateWithError:", 1},
  {"HAMPlayerInternal", "setStatus:"}, {"HAMPlayerInternal", "setActiveTrackRenderers:", 1},
  {"HAMPlayerInternal", "trackRendererMustStop:resumeAutomatically:"}, {"HAMBaseTrackRenderer", "failWithError:", 1},
  {"HAMSBARAudioTrackRenderer", "createRendererAndReturnError:"}, {"HAMSBARAudioTrackRenderer", "setStatus:"},
  {"HAMSBARAudioTrackRenderer", "rendererWasFlushedAutomatically:", 1}, {"HAMSBARAudioTrackRenderer", "statusDidChange:renderer:"},
  {"HAMSBARAudioTrackRenderer", "onAudioSessionInterruption:", 1}, {"HAMSBARAudioTrackRenderer", "onAudioSessionMediaServicesReset:", 1},
  {"MLAudioSession", "onAudioSessionRouteChange:", 1}, {"MLAudioSession", "onAudioSessionInterruption:", 1},
  {"MLAudioSession", "onAudioSessionMediaServicesReset:", 1}, {"YTSingleVideoController", "reloadPlayerWithContext:", 1},
};
static int told;

__attribute__((used)) static void *note(unsigned long *x) {
  for (id c = object_getClass((id)x[0]); c; c = class_getSuperclass(c))
    for (unsigned i = 0; i < sizeof calls / sizeof *calls; ++i) {
      if (calls[i].c != c || calls[i].s != (SEL)x[1] || !calls[i].real) continue;
      if (!busy && told < 2500) {
        busy = 1;
        ++told;
        char from[200];
        places(from, sizeof from);
        dprintf(2, "app-tell: %llu ms %lx %s %s %lx %lx from%s %.300s\n", clock_gettime_nsec_np(8) / 1000000, x[0] & 0xffffff, calls[i].class,
                calls[i].method, x[2], x[3], from, calls[i].show ? text((id)x[1 + calls[i].show]) : "");
        busy = 0;
      }
      return calls[i].real;
    }
  __builtin_trap();
}

// Stands in for each of them: keeps the arguments, tells the call, goes on to the real one.
extern void trap(void);
__asm__(".text\n.p2align 2\n_trap:\n"
        "stp x29, x30, [sp, #-16]!\nmov x29, sp\nsub sp, sp, #224\n"
        "stp x0, x1, [sp]\nstp x2, x3, [sp, #16]\nstp x4, x5, [sp, #32]\nstp x6, x7, [sp, #48]\nstr x8, [sp, #64]\n"
        "stp q0, q1, [sp, #80]\nstp q2, q3, [sp, #112]\nstp q4, q5, [sp, #144]\nstp q6, q7, [sp, #176]\n"
        "mov x0, sp\nbl _note\nmov x16, x0\n"
        "ldp x0, x1, [sp]\nldp x2, x3, [sp, #16]\nldp x4, x5, [sp, #32]\nldp x6, x7, [sp, #48]\nldr x8, [sp, #64]\n"
        "ldp q0, q1, [sp, #80]\nldp q2, q3, [sp, #112]\nldp q4, q5, [sp, #144]\nldp q6, q7, [sp, #176]\n"
        "mov sp, x29\nldp x29, x30, [sp], #16\nbr x16\n");

static id (*real_error)(id, SEL, id, long, id);
static id error(id self, SEL s, id domain, long code, id info) {
  id e = real_error(self, s, domain, code, info);
  if (busy || errors >= 600) return e;
  busy = 1;
  ++errors;
  char from[400];
  places(from, sizeof from);
  const char *said = text(info);
  unsigned long len = strlen(said);  // the reason follows a request's long address
  dprintf(2, "app-tell: error %.80s %ld from%s: %.200s ... %s\n", text(domain), code, from, said, len > 200 ? said + (len > 900 ? len - 700 : 200) : "");
  busy = 0;
  return e;
}

static void (*real_merge)(id, SEL, id, id, unsigned);
static void merge(id self, SEL s, id stream, id registry, unsigned end) {
  real_merge(self, s, stream, registry, end);
  const char *name = object_getClassName(self);
  if (busy || messages >= 400 || !(strstr(name, "Playability") || strstr(name, "PlaybackError") || strstr(name, "ErrorMessage") || strstr(name, "Attestation") || strstr(name, "Protection") || strstr(name, "Sabr") || strstr(name, "SABR"))) return;
  busy = 1;
  ++messages;
  dprintf(2, "app-tell: message %s: %.900s\n", name, text(self));
  busy = 0;
}

static void *hook(const char *class, const char *method, void *with) {
  id c = objc_getClass(class);
  void *m = c ? class_getInstanceMethod(c, sel_registerName(method)) : 0;
  return m ? method_setImplementation(m, with) : 0;
}

__attribute__((constructor)) static void loaded(void) {
  if (!objc_getClass("GPBMessage")) return;
  for (unsigned i = 0; _dyld_get_image_name(i); ++i)
    if (strstr(_dyld_get_image_name(i), ".app/")) { base = _dyld_get_image_header(i); break; }
  for (unsigned i = 0; i < sizeof calls / sizeof *calls; ++i) {
    calls[i].c = objc_getClass(calls[i].class);
    calls[i].s = sel_registerName(calls[i].method);
    calls[i].real = hook(calls[i].class, calls[i].method, trap);
    if (!calls[i].real) dprintf(2, "app-tell: no %s %s\n", calls[i].class, calls[i].method);
  }
  real_merge = hook("GPBMessage", "mergeFromCodedInputStream:extensionRegistry:endingTag:", merge);
  real_error = hook("NSError", "initWithDomain:code:userInfo:", error);
  dprintf(2, "app-tell: in %s, messages %d, errors %d\n", _dyld_get_image_name(0), real_merge != 0, real_error != 0);
}
