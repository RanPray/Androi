#!/bin/sh
# Builds Store.ipa for iOS (arm64) with clang and lld; no Mac and no Xcode. ios.rs puts it into iOS.
# The icons are made of icon.svg: rsvg-convert -w 120 icon.svg -o icon-120.png (and 180).
set -eu
cd "$(dirname "$0")"
T=$(mktemp -d)
A="$T/Payload/Store.app"
mkdir -p "$A"
clang -x objective-c -target arm64-apple-ios15.0 -ffreestanding -nostdlibinc -fblocks -fobjc-arc -fno-exceptions -fno-objc-exceptions -O2 -Wall -Werror \
    -c Store.m -o "$T/store.o"

lib() {
    cat > "$T/$1.tbd" <<TBD
--- !tapi-tbd
tbd-version:     4
targets:         [ arm64-ios ]
install-name:    '$2'
exports:
  - targets:         [ arm64-ios ]
    symbols:         [ $(echo "$3" | tr -s ' \n' ',,' | sed 's/^,//;s/,$//;s/,/, /g') ]
...
TBD
}
classes() { for c in $1; do printf ' _OBJC_CLASS_$_%s _OBJC_METACLASS_$_%s' "$c" "$c"; done; }
F=/System/Library/Frameworks
lib libSystem /usr/lib/libSystem.B.dylib "_rename _unlink _strtoul ___stack_chk_fail ___stack_chk_guard __NSConcreteStackBlock __NSConcreteGlobalBlock
    __Block_object_assign __Block_object_dispose _memset _bzero dyld_stub_binder"
lib libobjc /usr/lib/libobjc.A.dylib "_objc_alloc _objc_alloc_init _objc_opt_new _objc_opt_class _objc_opt_isKindOfClass _objc_autoreleasePoolPop
    _objc_autoreleasePoolPush _objc_autoreleaseReturnValue _objc_retainAutoreleaseReturnValue _objc_retainAutorelease _objc_autorelease
    _objc_retainAutoreleasedReturnValue _objc_unsafeClaimAutoreleasedReturnValue _objc_claimAutoreleasedReturnValue _objc_enumerationMutation _objc_msgSend
    _objc_msgSendSuper2 _objc_retain _objc_release _objc_storeStrong _objc_retainBlock _objc_initWeak _objc_destroyWeak _objc_copyWeak
    _objc_loadWeakRetained _objc_getProperty _objc_setProperty_nonatomic_copy _objc_setProperty_atomic _objc_setProperty_atomic_copy
    $(for i in 0 1 2 3 4 5 6 7 8 9 10 11 12 19 20 21 22 23 24 25 26 27 28; do printf ' _objc_retain_x%s _objc_release_x%s' $i $i; done)
    __objc_empty_cache $(classes NSObject)"
lib CoreFoundation $F/CoreFoundation.framework/CoreFoundation "___CFConstantStringClassReference ___NSArray0__ ___NSDictionary0__
    $(classes 'NSArray NSDictionary NSMutableArray NSMutableDictionary NSMutableSet NSTimer NSURL NSDate')"
lib Foundation $F/Foundation.framework/Foundation "$(classes 'NSBundle NSString NSNumber NSCache NSCharacterSet NSUUID NSJSONSerialization NSByteCountFormatter NSUserDefaults NSNotificationCenter NSOperationQueue NSURLComponents')"
lib CFNetwork $F/CFNetwork.framework/CFNetwork "$(classes 'NSURLSession NSURLSessionConfiguration NSURLRequest')"
lib CoreServices $F/CoreServices.framework/CoreServices "$(classes LSApplicationWorkspace)"
lib UIKit $F/UIKit.framework/UIKit "_UIApplicationMain $(classes 'UIColor UIFont UIImage UIView UIImageView UILabel UIScrollView UIButton UITableViewCell
    UISheetPresentationControllerDetent UISearchController UIBarButtonItem UIViewController UINavigationController UITableViewController
    UIRefreshControl UITabBarItem UITabBarController UIAlertAction UIAlertController UIDevice UIScreen UIWindow UIApplication')"

lib UserNotifications $F/UserNotifications.framework/UserNotifications "$(classes 'UNUserNotificationCenter UNMutableNotificationContent UNNotificationRequest')"

# As if built with the SDK of iOS 26: later systems then draw it with Liquid Glass, iOS 18 as its own apps.
LD=$(command -v ld64.lld || ls /usr/lib/llvm-*/bin/ld64.lld | tail -1)
"$LD" -arch arm64 -platform_version ios 15.0 26.0 -headerpad 0x200 -e _main -o "$A/Store" "$T/store.o" "$T"/*.tbd
python3 -I ../rust/guest/sign.py "$A/Store" com.androi.store com.apple.springboard.launchapplications com.apple.private.coreservices.canmaplsdatabase
cp icon-120.png "$A/Icon60x60@2x.png"
cp icon-180.png "$A/Icon60x60@3x.png"
python3 -I - "$T" <<'PY'
import json, os, plistlib, sys, zipfile
top = sys.argv[1]
app = f"{top}/Payload/Store.app"
langs = json.load(open("strings.json", encoding="utf-8"))
for code, texts in langs.items():
    os.mkdir(f"{app}/{code}.lproj")
    with open(f"{app}/{code}.lproj/Localizable.strings", "wb") as f:
        plistlib.dump(dict(zip(langs["en"], texts)), f, fmt=plistlib.FMT_BINARY)
info = dict(CFBundleDevelopmentRegion="en", CFBundleLocalizations=list(langs), CFBundleIdentifier="com.androi.store", CFBundleExecutable="Store", CFBundleName="Store", CFBundleDisplayName="Androi Store",
    CFBundlePackageType="APPL", CFBundleVersion="1", CFBundleShortVersionString="1.0", CFBundleInfoDictionaryVersion="6.0",
    CFBundleSupportedPlatforms=["iPhoneOS"], MinimumOSVersion="15.0", LSRequiresIPhoneOS=True, UIDeviceFamily=[1, 2], UILaunchScreen={},
    CFBundleIcons=dict(CFBundlePrimaryIcon=dict(CFBundleIconFiles=["Icon60x60"], CFBundleIconName="Icon60x60")),
    UISupportedInterfaceOrientations=["UIInterfaceOrientationPortrait", "UIInterfaceOrientationLandscapeLeft", "UIInterfaceOrientationLandscapeRight"],
    CFBundleURLTypes=[dict(CFBundleURLName="com.androi.store", CFBundleURLSchemes=["androi-store", "altstore", "sidestore"])],
    # A server that someone adds may be without TLS.
    NSAppTransportSecurity=dict(NSAllowsArbitraryLoads=True))
with open(f"{app}/Info.plist", "wb") as f:
    plistlib.dump(info, f, fmt=plistlib.FMT_BINARY)
with zipfile.ZipFile("Store.ipa", "w", zipfile.ZIP_DEFLATED) as z:
    for n in sorted(os.path.relpath(f"{d}/{f}", app) for d, _, files in os.walk(app) for f in files):  # with one date, so that the same sources give the same file
        z.writestr(zipfile.ZipInfo(f"Payload/Store.app/{n}"), open(f"{app}/{n}", "rb").read(), zipfile.ZIP_DEFLATED)
PY
rm -r "$T"
