// Androi's own job in iOS, after iDroid's idroid-installd (GPL-3.0). It asks LaunchServices to register the
// system apps: iOS does this during its first-boot migration, which Androi skips, so without
// it SpringBoard finds no apps and stays at the Apple logo. System apps only, as iDroid: asking
// for user apps too left lsd's rebuild waiting, with SpringBoard behind it. The scan takes minutes and holds SpringBoard, and LaunchServices
// keeps its database: DONE says a boot finished it (ios.rs removes it when it stages apps), and the
// database must still know Settings. Then it stays, and installs what Import IPA (ipa.rs) puts into
// INBOX: a folder named after the app's identifier, with the app and record.plist, what LaunchServices
// is told of it; the answer goes into a file beside it. Built by build.sh on Linux.
typedef void *id;
typedef void *SEL;
typedef signed char BOOL;
extern void *dlopen(const char *, int);
extern void *dlsym(void *, const char *);
extern long write(int, const void *, unsigned long);
extern int open(const char *, int, ...);
extern int access(const char *, int);
extern int close(int);
extern int rename(const char *, const char *);
extern int unlink(const char *);
extern unsigned sleep(unsigned);
#define DONE "/private/var/db/.androi-apps-registered"
#define INBOX "/private/var/db/androi-inbox"

static void say(const char *s) { unsigned long n = 0; while (s[n]) n++; write(2, s, n); }

static id (*cls)(const char *);
static SEL (*sel)(const char *);
static void *send;
static id ws;

static id m0(id o, const char *s) { return ((id (*)(id, SEL))send)(o, sel(s)); }
static id m1(id o, const char *s, id a) { return ((id (*)(id, SEL, id))send)(o, sel(s), a); }
static id m2(id o, const char *s, id a, id b) { return ((id (*)(id, SEL, id, id))send)(o, sel(s), a, b); }
static BOOL ask(id o, const char *s, id a) { return ((BOOL (*)(id, SEL, id))send)(o, sel(s), a); }
static id at(id list, unsigned long i) { return ((id (*)(id, SEL, unsigned long))send)(list, sel("objectAtIndex:"), i); }
static unsigned long count(id list) { return (unsigned long)m0(list, "count"); }
static id str(const char *s) { return ((id (*)(id, SEL, const char *))send)(cls("NSString"), sel("stringWithUTF8String:"), s); }
static id join(id dir, id name) { return m1(dir, "stringByAppendingPathComponent:", name); }
static id get(id d, const char *k) { return m1(d, "objectForKey:", str(k)); }
static void set(id d, const char *k, id v) { if (v) m2(d, "setObject:forKey:", v, str(k)); }
static id dictionary(void) { return m0(cls("NSMutableDictionary"), "dictionary"); }
static BOOL move(id from, id to) { return !rename((const char *)m0(from, "fileSystemRepresentation"), (const char *)m0(to, "fileSystemRepresentation")); }

/// The path of an identifier's container, made if there is none.
static id container(const char *kind, id ident) {
    BOOL existed = 0;
    id err = 0;
    id c = ((id (*)(id, SEL, id, BOOL, BOOL *, id *))send)(cls(kind), sel("containerWithIdentifier:createIfNecessary:existed:error:"), ident, 1, &existed, &err);
    return m0(m0(c, "url"), "path");
}

/// Adds to a bundle's record what only iOS knows: its data container and app groups, and its full path.
static BOOL place(id record, const char *data, id bundle) {
    id home = container(data, get(record, "CFBundleIdentifier"));
    if (!home) return 0;
    set(record, "Container", home);
    set(record, "Path", join(bundle, get(record, "Path")));
    id env = dictionary(), groups = get(get(record, "Entitlements"), "com.apple.security.application-groups"), paths = dictionary();
    set(env, "HOME", home);
    set(env, "CFFIXED_USER_HOME", home);
    set(env, "TMPDIR", join(home, str("tmp")));
    set(record, "EnvironmentVariables", env);
    if (groups && ask(groups, "isKindOfClass:", cls("NSArray"))) for (unsigned long i = 0; i < count(groups); i++) {
        id path = container("MCMSharedDataContainer", at(groups, i));
        if (path) m2(paths, "setObject:forKey:", path, at(groups, i));
    }
    if (count(paths)) {
        set(record, "GroupContainers", paths);
        set(record, "HasAppGroupContainers", ((id (*)(id, SEL, BOOL))send)(cls("NSNumber"), sel("numberWithBool:"), 1));
    }
    return 1;
}

static const char *install(id work, id fm) {
    id data = m1(cls("NSData"), "dataWithContentsOfFile:", join(work, str("record.plist")));
    // 1: containers that can be changed, as the paths go in.
    id record = data ? ((id (*)(id, SEL, id, unsigned long, void *, id *))send)(cls("NSPropertyListSerialization"), sel("propertyListWithData:options:format:error:"), data, 1, 0, 0) : 0;
    id name = get(record, "Path"), ident = get(record, "CFBundleIdentifier");
    if (!name || !ident) return "its record cannot be read";
    id bundle = container("MCMAppContainer", ident);
    if (!bundle) return "iOS has no container for it";
    // An older version stands aside until the new one is in its place.
    id there = m2(fm, "contentsOfDirectoryAtPath:error:", bundle, 0), old = 0;
    for (unsigned long i = 0; i < count(there); i++) if (ask(at(there, i), "hasSuffix:", str(".app"))) old = at(there, i);
    if (old) move(join(bundle, old), join(work, str("old.app")));
    if (!move(join(work, name), join(bundle, name))) {
        if (old) move(join(work, str("old.app")), join(bundle, old));
        return "iOS could not move it into its container";
    }
    if (!place(record, "MCMAppDataContainer", bundle)) return "iOS has no data container for it";
    id plugins = m0(get(record, "_LSBundlePlugins"), "allValues");
    for (unsigned long i = 0; i < count(plugins); i++) place(at(plugins, i), "MCMPluginKitPluginDataContainer", bundle);
    return ask(ws, "registerApplicationDictionary:", record) ? "ok" : "iOS did not register it";
}

/// Installs what is in the inbox. One at a time, under a name of its own: an app that ends this
/// program is thrown away by the next one.
static void take(id fm) {
    id inbox = str(INBOX), work = join(inbox, str(".work"));
    m2(fm, "removeItemAtPath:error:", work, 0);
    id names = m2(fm, "contentsOfDirectoryAtPath:error:", inbox, 0);
    for (unsigned long i = 0; i < count(names); i++) {
        id name = at(names, i);
        if (ask(name, "hasPrefix:", str(".")) || ask(name, "hasSuffix:", str(".said")) || !move(join(inbox, name), work)) continue;
        const char *said = install(work, fm);
        m2(fm, "removeItemAtPath:error:", work, 0);
        say("lsrebuild: "); say((const char *)m0(name, "UTF8String")); say(": "); say(said); say("\n");
        int fd = open((const char *)m0(join(inbox, m1(name, "stringByAppendingString:", str(".said"))), "fileSystemRepresentation"), 0x600 | 1, 0644); // O_CREAT | O_TRUNC | O_WRONLY
        unsigned long n = 0;
        while (said[n]) n++;
        if (fd >= 0) { write(fd, said, n); close(fd); }
    }
}

int main(void) {
    void *objc = dlopen("/usr/lib/libobjc.A.dylib", 2);
    dlopen("/System/Library/Frameworks/CoreServices.framework/CoreServices", 2);
    dlopen("/System/Library/PrivateFrameworks/MobileContainerManager.framework/MobileContainerManager", 2);
    if (!objc) { say("lsrebuild: no libobjc\n"); return 1; }
    cls = (id (*)(const char *))dlsym(objc, "objc_getClass");
    sel = (SEL (*)(const char *))dlsym(objc, "sel_registerName");
    send = dlsym(objc, "objc_msgSend");
    void *(*push)(void) = (void *(*)(void))dlsym(objc, "objc_autoreleasePoolPush");
    void (*pop)(void *) = (void (*)(void *))dlsym(objc, "objc_autoreleasePoolPop");
    if (!cls || !sel || !send || !push || !pop || !cls("LSApplicationWorkspace")) { say("lsrebuild: no LSApplicationWorkspace\n"); return 1; }
    void *pool = push();
    ws = m0(cls("LSApplicationWorkspace"), "defaultWorkspace");
    id fm = m0(cls("NSFileManager"), "defaultManager");
    if (access(DONE, 0) == 0 && ask(ws, "applicationIsInstalled:", str("com.apple.Preferences"))) {
        say("lsrebuild: apps known from an earlier boot\n");
    } else {
        BOOL ok = ((BOOL (*)(id, SEL, BOOL, BOOL, BOOL))send)(ws, sel("_LSPrivateRebuildApplicationDatabasesForSystemApps:internal:user:"), 1, 0, 0);
        say(ok ? "lsrebuild: system apps registered\n" : "lsrebuild: rebuild failed\n");
        if (ok) { int fd = open(DONE, 0x200 | 1, 0644); if (fd >= 0) close(fd); } // O_CREAT | O_WRONLY
    }
    take(fm);
    pop(pool);
    for (;;) {
        sleep(1);
        if (unlink(INBOX "/.new")) continue;
        pool = push();
        take(fm);
        pop(pool);
    }
}
