// A tweak for the test of tweak injection: says where it was loaded, and hooks two C functions through
// ElleKit's MSHookFunction, one of them a system call that can fail, and a method of NSObject through MSHookMessageEx.
extern int dprintf(int, const char *, ...);
extern const char *getprogname(void);
extern int getpgid(int);
extern int *__error(void);
extern long strtol(const char *, char **, int);
extern void *objc_getClass(const char *);
extern void *sel_registerName(const char *);
extern void *objc_msgSend(void *, void *);
extern void MSHookFunction(void *symbol, void *replace, void **result);
extern void MSHookMessageEx(void *cls, void *sel, void *replace, void **result);

static int more; // the hooks change what they answer only during the test: the process lives on with them
static int (*real_getpgid)(int);
static int my_getpgid(int pid) { return more + real_getpgid(pid); }
static long (*real_strtol)(const char *, char **, int);
static long my_strtol(const char *s, char **end, int base) { return more + real_strtol(s, end, base); }
static unsigned long (*real_hash)(void *, void *);
static unsigned long my_hash(void *self, void *sel) { return real_hash(self, sel) + more; }

__attribute__((constructor)) static void loaded(void) {
    void *object = objc_getClass("NSObject"), *hash = sel_registerName("hash");
    void *one = objc_msgSend(object, sel_registerName("new"));
    unsigned long was = one ? (unsigned long)objc_msgSend(one, hash) : 0;
    int before = getpgid(0);
    MSHookFunction((void *)strtol, (void *)my_strtol, (void **)&real_strtol);
    MSHookFunction((void *)getpgid, (void *)my_getpgid, (void **)&real_getpgid);
    if (one) MSHookMessageEx(object, hash, (void *)my_hash, (void **)&real_hash);
    more = 1000000;
    int function = strtol("42", 0, 10) == 1000042;
    int call = before > 0 && getpgid(0) == before + 1000000;
    *__error() = 0;
    call = call && getpgid(0x7fffffff) == 999999 && *__error() == 3; // ESRCH
    int method = one && (unsigned long)objc_msgSend(one, hash) == was + 1000000;
    more = 0;
    dprintf(2, "androi-tweak: in %s, function hook %s, system call hook %s, method hook %s\n", getprogname(),
            function ? "works" : "FAILS", call ? "works" : "FAILS", method ? "works" : "FAILS");
}
