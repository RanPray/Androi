// A small UIKit app for CI's Import IPA test: a green page that says whether it has a home of its own.
// Built on Linux without a signature by build.sh, as many IPA files on the web are.
typedef void *id;
typedef void *SEL;
typedef signed char BOOL;
typedef struct { double x, y, w, h; } Rect;
extern void *dlopen(const char *, int);
extern void *dlsym(void *, const char *);

static id (*cls)(const char *);
static SEL (*sel)(const char *);
static void *send;
static id window;

static id m0(id o, const char *s) { return ((id (*)(id, SEL))send)(o, sel(s)); }
static id m1(id o, const char *s, id a) { return ((id (*)(id, SEL, id))send)(o, sel(s), a); }
static id str(const char *s) { return ((id (*)(id, SEL, const char *))send)(cls("NSString"), sel("stringWithUTF8String:"), s); }
static id framed(const char *kind, Rect r) { return ((id (*)(id, SEL, Rect))send)(m0(cls(kind), "alloc"), sel("initWithFrame:"), r); }

static BOOL launched(id self, SEL cmd, id app, id options) {
    Rect all = ((Rect (*)(id, SEL))send)(m0(cls("UIScreen"), "mainScreen"), sel("bounds"));
    window = framed("UIWindow", all);
    id page = m0(cls("UIViewController"), "new"), view = m0(page, "view");
    m1(view, "setBackgroundColor:", m0(cls("UIColor"), "systemGreenColor"));
    id home = m1(m0(m0(cls("NSProcessInfo"), "processInfo"), "environment"), "objectForKey:", str("HOME"));
    id file = m1(home, "stringByAppendingPathComponent:", str("Documents/note.txt"));
    BOOL kept = ((BOOL (*)(id, SEL, id, BOOL, unsigned long, id *))send)(str("hi"), sel("writeToFile:atomically:encoding:error:"), file, 1, 4, 0);
    id label = framed("UILabel", (Rect){16, all.h / 2 - 100, all.w - 32, 200});
    ((void (*)(id, SEL, long))send)(label, sel("setNumberOfLines:"), 0);
    m1(label, "setText:", m1(str(kept ? "Imported. Its home works:\n" : "No file can be written in\n"), "stringByAppendingString:", home ? home : str("no home")));
    m1(view, "addSubview:", label);
    m1(window, "setRootViewController:", page);
    m0(window, "makeKeyAndVisible");
    return 1;
}

int main(int argc, char **argv) {
    void *objc = dlopen("/usr/lib/libobjc.A.dylib", 2), *ui = dlopen("/System/Library/Frameworks/UIKit.framework/UIKit", 2);
    cls = (id (*)(const char *))dlsym(objc, "objc_getClass");
    sel = (SEL (*)(const char *))dlsym(objc, "sel_registerName");
    send = dlsym(objc, "objc_msgSend");
    id app = ((id (*)(id, const char *, unsigned long))dlsym(objc, "objc_allocateClassPair"))(cls("UIResponder"), "TestDelegate", 0);
    ((BOOL (*)(id, SEL, void *, const char *))dlsym(objc, "class_addMethod"))(app, sel("application:didFinishLaunchingWithOptions:"), (void *)launched, "c@:@@");
    ((void (*)(id))dlsym(objc, "objc_registerClassPair"))(app);
    return ((int (*)(int, char **, id, id))dlsym(ui, "UIApplicationMain"))(argc, argv, 0, str("TestDelegate"));
}
