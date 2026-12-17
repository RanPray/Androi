// Asks LaunchServices to register the system apps, once per boot, as iDroid's idroid-installd
// does (GPL-3.0). iOS does this during its first-boot migration, which Androi skips, so without
// it SpringBoard finds no apps and stays at the Apple logo. System apps only, as iDroid: asking
// for user apps too left lsd's rebuild waiting, with SpringBoard behind it. Built by build.sh on Linux.
typedef void *id;
typedef void *SEL;
extern void *dlopen(const char *, int);
extern void *dlsym(void *, const char *);
extern long write(int, const void *, unsigned long);

static void say(const char *s) { unsigned long n = 0; while (s[n]) n++; write(2, s, n); }

int main(void) {
    void *objc = dlopen("/usr/lib/libobjc.A.dylib", 2);
    dlopen("/System/Library/Frameworks/CoreServices.framework/CoreServices", 2);
    if (!objc) { say("lsrebuild: no libobjc\n"); return 1; }
    id (*cls)(const char *) = (id (*)(const char *))dlsym(objc, "objc_getClass");
    SEL (*sel)(const char *) = (SEL (*)(const char *))dlsym(objc, "sel_registerName");
    void *send = dlsym(objc, "objc_msgSend");
    id ws = cls ? cls("LSApplicationWorkspace") : 0;
    if (!ws || !sel || !send) { say("lsrebuild: no LSApplicationWorkspace\n"); return 1; }
    ws = ((id (*)(id, SEL))send)(ws, sel("defaultWorkspace"));
    signed char ok = ((signed char (*)(id, SEL, signed char, signed char, signed char))send)(
        ws, sel("_LSPrivateRebuildApplicationDatabasesForSystemApps:internal:user:"), 1, 0, 0);
    say(ok ? "lsrebuild: system apps registered\n" : "lsrebuild: rebuild failed\n");
    return ok ? 0 : 2;
}
