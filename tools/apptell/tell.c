// For the CI's trial of one app (the workflow's `ipa` input) that shows an error and does not say why: tells the errors
// it makes, with the code that made them, and the short protocol buffer messages it reads. It changes nothing.
// androk loads it as the tweak injector, so it is in every app; it speaks up only in one with GPBMessage.
typedef void *id;
typedef const char *SEL;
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

static id (*real_error)(id, SEL, id, long, id);
static id error(id self, SEL s, id domain, long code, id info) {
  id e = real_error(self, s, domain, code, info);
  if (busy || errors >= 600) return e;
  busy = 1;
  ++errors;
  void *at[24];
  char from[400];
  int n = backtrace(at, 24), used = 0;
  from[0] = 0;
  for (int i = 1; i < n && used < 360; ++i) {
    long off = ((long)at[i] & 0xffffffffffL) - (long)base;  // without a signature
    if (off > 0 && off < 0x20000000) used += snprintf(from + used, sizeof from - used, " %lx", off);
  }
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
  real_merge = hook("GPBMessage", "mergeFromCodedInputStream:extensionRegistry:endingTag:", merge);
  real_error = hook("NSError", "initWithDomain:code:userInfo:", error);
  dprintf(2, "app-tell: in %s, messages %d, errors %d\n", _dyld_get_image_name(0), real_merge != 0, real_error != 0);
}
