// SPDX-License-Identifier: GPL-3.0-or-later

// The few of Apple's declarations Store.m needs, so that it builds without Xcode (build.sh): names, values and
// layouts of the public UIKit and Foundation, and two classes of CoreServices.
#pragma once
#include <stdbool.h>
#include <stdint.h>

typedef bool BOOL;
#define YES ((BOOL)1)
#define NO ((BOOL)0)
#define nil ((id)0)
#define NULL ((void*)0)
typedef unsigned long NSUInteger;
typedef long NSInteger;
typedef double CGFloat;
typedef struct { CGFloat x, y; } CGPoint;
typedef struct { CGFloat width, height; } CGSize;
typedef struct { CGPoint origin; CGSize size; } CGRect;
typedef struct { CGFloat top, left, bottom, right; } UIEdgeInsets;
typedef struct { unsigned long state; id __unsafe_unretained* itemsPtr; unsigned long* mutationsPtr; unsigned long extra[5]; } NSFastEnumerationState;
static inline CGRect rect(CGFloat x, CGFloat y, CGFloat w, CGFloat h) { return (CGRect){{x, y}, {w, h}}; }

@protocol NSObject
@end
__attribute__((objc_root_class)) // Without isa clang puts a subclass's first property at offset 0, over the object's class.
@interface NSObject <NSObject> { Class isa; }
+ (instancetype)alloc;
+ (instancetype)new;
- (instancetype)init;
- (id)copy;
- (id)mutableCopy;
- (BOOL)isKindOfClass:(Class)c;
- (BOOL)isEqual:(id)o;
+ (Class)class;
@end
@class NSArray, NSData, NSURL, UIViewController;
@interface NSString : NSObject
+ (instancetype)stringWithFormat:(NSString*)f, ...;
+ (instancetype)stringWithContentsOfFile:(NSString*)p encoding:(NSUInteger)e error:(id*)err;
- (NSUInteger)length;
- (BOOL)isEqualToString:(NSString*)s;
- (BOOL)hasPrefix:(NSString*)s;
- (BOOL)hasSuffix:(NSString*)s;
- (BOOL)localizedCaseInsensitiveContainsString:(NSString*)s;
- (instancetype)initWithData:(NSData*)d encoding:(NSUInteger)e;
- (NSArray*)componentsSeparatedByString:(NSString*)s;
- (NSString*)substringFromIndex:(NSUInteger)i;
- (NSString*)lowercaseString;
- (NSString*)uppercaseString;
- (const char*)UTF8String;
- (NSInteger)compare:(NSString*)s;
- (NSInteger)compare:(NSString*)s options:(NSUInteger)o;
- (NSArray*)componentsSeparatedByCharactersInSet:(id)s;
- (NSString*)stringByTrimmingCharactersInSet:(id)s;
- (NSString*)stringByAppendingString:(NSString*)s;
- (const char*)fileSystemRepresentation;
- (int)intValue;
@end
@interface NSCharacterSet : NSObject
+ (id)whitespaceAndNewlineCharacterSet;
+ (id)characterSetWithCharactersInString:(NSString*)s;
@end
@interface NSNumber : NSObject
+ (NSNumber*)numberWithInt:(int)v;
- (long long)longLongValue;
@end
typedef struct { NSUInteger location, length; } NSRange;
@interface NSArray<T> : NSObject
+ (NSArray*)array;
+ (NSArray*)arrayWithObjects:(const id*)o count:(NSUInteger)n;
- (NSArray*)subarrayWithRange:(NSRange)r;
- (NSString*)componentsJoinedByString:(NSString*)s;
- (NSArray*)arrayByAddingObjectsFromArray:(NSArray*)a;
- (NSUInteger)count;
- (T)firstObject;
- (T)objectAtIndexedSubscript:(NSUInteger)i;
- (BOOL)containsObject:(id)o;
- (NSArray*)sortedArrayUsingComparator:(NSInteger (^)(id, id))c;
- (NSUInteger)countByEnumeratingWithState:(NSFastEnumerationState*)s objects:(id __unsafe_unretained*)b count:(NSUInteger)n;
@end
@interface NSMutableArray<T> : NSArray<T>
+ (NSMutableArray*)array;
- (void)addObject:(T)o;
- (void)removeObjectAtIndex:(NSUInteger)i;
@end
@interface NSDictionary : NSObject
+ (NSDictionary*)dictionaryWithObjects:(const id*)o forKeys:(const id*)k count:(NSUInteger)n;
- (id)objectForKeyedSubscript:(id)k;
- (NSArray*)allKeys;
@end
@interface NSMutableDictionary : NSDictionary
+ (NSMutableDictionary*)dictionary;
- (void)setObject:(id)o forKeyedSubscript:(id)k;
- (void)removeObjectForKey:(id)k;
@end
@interface NSMutableSet : NSObject
+ (NSMutableSet*)set;
- (void)addObject:(id)o;
- (BOOL)containsObject:(id)o;
@end
@interface NSCache : NSObject
- (id)objectForKey:(id)k;
- (void)setObject:(id)o forKey:(id)k;
@end
@interface NSURL : NSObject
+ (NSURL*)URLWithString:(NSString*)s;
- (NSString*)host;
- (NSString*)path;
- (NSString*)scheme;
- (NSString*)lastPathComponent;
- (NSString*)absoluteString;
@end
@interface NSURLQueryItem : NSObject
- (NSString*)name;
- (NSString*)value;
@end
@interface NSURLComponents : NSObject
+ (NSURLComponents*)componentsWithString:(NSString*)s;
@property(copy) NSArray* queryItems;
@end
@interface NSDate : NSObject
+ (NSDate*)date;
- (double)timeIntervalSince1970;
@end
@interface NSBundle : NSObject
+ (NSBundle*)mainBundle;
- (NSArray*)preferredLocalizations;
- (NSString*)localizedStringForKey:(NSString*)k value:(NSString*)v table:(NSString*)t;
@end
@interface NSUUID : NSObject
- (NSString*)UUIDString;
@end
@interface NSError : NSObject
- (NSString*)localizedDescription;
- (NSInteger)code;
@end
@interface NSJSONSerialization : NSObject
+ (id)JSONObjectWithData:(NSData*)d options:(NSUInteger)o error:(id*)e;
@end
@interface NSByteCountFormatter : NSObject
+ (NSString*)stringFromByteCount:(long long)n countStyle:(NSInteger)s;
@end
@interface NSUserDefaults : NSObject
+ (NSUserDefaults*)standardUserDefaults;
- (id)objectForKey:(NSString*)k;
- (NSArray*)arrayForKey:(NSString*)k;
- (NSString*)stringForKey:(NSString*)k;
- (void)setObject:(id)o forKey:(NSString*)k;
@end
@interface NSNotificationCenter : NSObject
+ (NSNotificationCenter*)defaultCenter;
- (void)addObserver:(id)o selector:(SEL)s name:(NSString*)n object:(id)x;
- (void)postNotificationName:(NSString*)n object:(id)x;
@end
@interface NSTimer : NSObject
+ (NSTimer*)scheduledTimerWithTimeInterval:(double)t repeats:(BOOL)r block:(void (^)(NSTimer*))b;
@end
@interface NSOperationQueue : NSObject
+ (NSOperationQueue*)mainQueue;
- (void)addOperationWithBlock:(void (^)(void))b;
@end
@interface NSURLResponse : NSObject
@end
@interface NSHTTPURLResponse : NSURLResponse
- (NSInteger)statusCode;
@end
@interface NSURLRequest : NSObject
+ (NSURLRequest*)requestWithURL:(NSURL*)u cachePolicy:(NSUInteger)p timeoutInterval:(double)t;
@end
@interface NSURLSessionTask : NSObject
@property(copy) NSString* taskDescription;
- (NSURLResponse*)response;
- (void)resume;
- (void)cancel;
@end
@interface NSURLSessionConfiguration : NSObject
+ (NSURLSessionConfiguration*)defaultSessionConfiguration;
@end
@interface NSURLSession : NSObject
+ (NSURLSession*)sharedSession;
+ (NSURLSession*)sessionWithConfiguration:(id)c delegate:(id)d delegateQueue:(id)q;
- (NSURLSessionTask*)dataTaskWithRequest:(NSURLRequest*)r completionHandler:(void (^)(NSData*, NSURLResponse*, NSError*))b;
- (NSURLSessionTask*)downloadTaskWithURL:(NSURL*)u;
@end
@interface NSIndexPath : NSObject
- (NSInteger)section;
- (NSInteger)row;
@end

@interface UIColor : NSObject
+ (UIColor*)systemBlueColor;
+ (UIColor*)systemRedColor;
+ (UIColor*)systemGreenColor;
+ (UIColor*)secondaryLabelColor;
+ (UIColor*)separatorColor;
+ (UIColor*)whiteColor;
+ (UIColor*)colorWithRed:(CGFloat)r green:(CGFloat)g blue:(CGFloat)b alpha:(CGFloat)a;
- (UIColor*)colorWithAlphaComponent:(CGFloat)a;
+ (UIColor*)tertiarySystemFillColor;
+ (UIColor*)systemBackgroundColor;
@end
@interface UIFont : NSObject
+ (UIFont*)systemFontOfSize:(CGFloat)s;
+ (UIFont*)systemFontOfSize:(CGFloat)s weight:(CGFloat)w;
@end
@interface UIImage : NSObject
+ (UIImage*)imageWithData:(NSData*)d;
+ (UIImage*)systemImageNamed:(NSString*)n;
- (CGSize)size;
@end
@interface CALayer : NSObject
@property CGFloat cornerRadius;
@property(copy) NSString* cornerCurve;
@end
@interface UIView : NSObject
- (instancetype)initWithFrame:(CGRect)f;
@property CGRect frame;
@property(readonly) CGRect bounds;
@property(readonly) CALayer* layer;
@property(readonly) UIEdgeInsets safeAreaInsets;
@property(strong) UIColor* backgroundColor;
@property(strong) UIColor* tintColor;
@property BOOL clipsToBounds;
@property BOOL hidden;
@property NSUInteger autoresizingMask;
@property NSInteger tag;
- (NSArray*)subviews;
- (CGSize)sizeThatFits:(CGSize)s;
- (void)setNeedsLayout;
- (void)addSubview:(UIView*)v;
- (void)layoutSubviews;
@end
@interface UIImageView : UIView
@property(strong) UIImage* image;
@property NSInteger contentMode;
@end
@interface UIScrollView : UIView
@property CGSize contentSize;
@property BOOL alwaysBounceVertical;
@property BOOL showsHorizontalScrollIndicator;
@end
@interface UILabel : UIView
@property(copy) NSString* text;
@property(strong) UIFont* font;
@property(strong) UIColor* textColor;
@property NSInteger numberOfLines;
@property NSInteger textAlignment;
@property BOOL adjustsFontSizeToFitWidth;
@end
@interface UITextField : UIView
@property(copy) NSString* text;
@property(copy) NSString* placeholder;
@property NSInteger keyboardType;
@property NSInteger autocapitalizationType;
@property NSInteger autocorrectionType;
@end
@interface UIButton : UIView
+ (instancetype)buttonWithType:(NSInteger)t;
- (void)setTitle:(NSString*)t forState:(NSUInteger)s;
- (void)setTitleColor:(UIColor*)c forState:(NSUInteger)s;
- (UILabel*)titleLabel;
@property BOOL enabled;
@property NSInteger contentHorizontalAlignment;
@property UIEdgeInsets contentEdgeInsets;
- (void)addTarget:(id)t action:(SEL)a forControlEvents:(NSUInteger)e;
@end
@interface UITableViewCell : UIView
- (instancetype)initWithStyle:(NSInteger)s reuseIdentifier:(NSString*)r;
@property(readonly) UIView* contentView;
@property(readonly) UILabel* textLabel;
@property(readonly) UILabel* detailTextLabel;
@property(readonly) UIImageView* imageView;
@property NSInteger accessoryType;
@property NSInteger selectionStyle;
@property UIEdgeInsets separatorInset;
@end
@interface UITableView : UIView
- (id)dequeueReusableCellWithIdentifier:(NSString*)i;
- (void)reloadData;
- (void)deselectRowAtIndexPath:(NSIndexPath*)p animated:(BOOL)a;
@property(strong) UIView* backgroundView;
@property NSInteger separatorStyle;
@property NSInteger keyboardDismissMode;
@end
@interface UISheetPresentationControllerDetent : NSObject
+ (id)mediumDetent;
+ (id)largeDetent;
@end
@interface UISheetPresentationController : NSObject
@property(copy) NSArray* detents;
@property BOOL prefersGrabberVisible;
@end
@class UISearchController;
@interface UINavigationItem : NSObject
@property(copy) NSString* title;
@property(strong) id rightBarButtonItem;
@property(strong) id leftBarButtonItem;
@property(strong) UISearchController* searchController;
@property BOOL hidesSearchBarWhenScrolling;
@end
@interface UIBarButtonItem : NSObject
- (instancetype)initWithBarButtonSystemItem:(NSInteger)i target:(id)t action:(SEL)a;
- (instancetype)initWithImage:(UIImage*)i style:(NSInteger)s target:(id)t action:(SEL)a;
@end
@interface UINavigationBar : UIView
@property BOOL prefersLargeTitles;
@end
@interface UITabBarItem : NSObject
- (instancetype)initWithTitle:(NSString*)t image:(UIImage*)i tag:(NSInteger)n;
@property(copy) NSString* badgeValue;
@end
@class UINavigationController, UITabBarController;
@interface UIViewController : NSObject
@property(strong) UIView* view;
@property(copy) NSString* title;
@property(readonly) UINavigationItem* navigationItem;
@property(readonly) UISheetPresentationController* sheetPresentationController;
@property(readonly) UIViewController* presentedViewController;
@property(readonly) UINavigationController* navigationController;
@property(readonly) UITabBarController* tabBarController;
@property(strong) UITabBarItem* tabBarItem;
@property(getter=isModalInPresentation) BOOL modalInPresentation;
- (void)viewDidLoad;
- (void)viewDidLayoutSubviews;
- (void)presentViewController:(UIViewController*)v animated:(BOOL)a completion:(void (^)(void))b;
- (void)dismissViewControllerAnimated:(BOOL)a completion:(void (^)(void))b;
@end
@interface UINavigationController : UIViewController
- (instancetype)initWithRootViewController:(UIViewController*)v;
- (UINavigationBar*)navigationBar;
- (void)pushViewController:(UIViewController*)v animated:(BOOL)a;
@end
@interface UITabBarController : UIViewController
@property(copy) NSArray* viewControllers;
@property NSUInteger selectedIndex;
@end
@interface UITableViewController : UIViewController
- (instancetype)initWithStyle:(NSInteger)s;
@property(strong) UITableView* tableView;
@property(strong) id refreshControl;
@end
@interface UIRefreshControl : UIView
- (void)addTarget:(id)t action:(SEL)a forControlEvents:(NSUInteger)e;
- (void)endRefreshing;
@end
@interface UISearchBar : UIView
@property(copy) NSString* text;
@property(copy) NSString* placeholder;
@end
@interface UISearchController : UIViewController
- (instancetype)initWithSearchResultsController:(id)c;
@property(readonly) UISearchBar* searchBar;
@property(weak) id searchResultsUpdater;
@property BOOL obscuresBackgroundDuringPresentation;
@end
@interface UIAlertAction : NSObject
+ (instancetype)actionWithTitle:(NSString*)t style:(NSInteger)s handler:(void (^)(UIAlertAction*))b;
@end
@interface UIAlertController : UIViewController
+ (instancetype)alertControllerWithTitle:(NSString*)t message:(NSString*)m preferredStyle:(NSInteger)s;
- (void)addAction:(UIAlertAction*)a;
- (void)addTextFieldWithConfigurationHandler:(void (^)(UITextField*))b;
- (NSArray<UITextField*>*)textFields;
@end
@interface UIDevice : NSObject
+ (UIDevice*)currentDevice;
- (NSString*)systemVersion;
@end
@interface UIScreen : NSObject
+ (UIScreen*)mainScreen;
- (CGRect)bounds;
@end
@interface UIWindow : UIView
@property(strong) UIViewController* rootViewController;
- (void)makeKeyAndVisible;
@end
@interface UIApplication : NSObject
+ (UIApplication*)sharedApplication;
- (NSUInteger)beginBackgroundTaskWithExpirationHandler:(void (^)(void))b;
- (void)endBackgroundTask:(NSUInteger)t;
- (void)openURL:(NSURL*)u options:(NSDictionary*)o completionHandler:(void (^)(BOOL))b;
@property BOOL idleTimerDisabled;
@end
int UIApplicationMain(int, char**, NSString*, NSString*);

// UserNotifications
@interface UNMutableNotificationContent : NSObject
@property(copy) NSString* title;
@property(copy) NSString* body;
@end
@interface UNNotificationRequest : NSObject
+ (instancetype)requestWithIdentifier:(NSString*)i content:(id)c trigger:(id)t;
@end
@interface UNUserNotificationCenter : NSObject
+ (UNUserNotificationCenter*)currentNotificationCenter;
- (void)requestAuthorizationWithOptions:(NSUInteger)o completionHandler:(void (^)(BOOL, NSError*))b;
- (void)addNotificationRequest:(UNNotificationRequest*)r withCompletionHandler:(void (^)(NSError*))b;
@end

// CoreServices
@interface LSApplicationWorkspace : NSObject
+ (LSApplicationWorkspace*)defaultWorkspace;
- (BOOL)applicationIsInstalled:(NSString*)i;
- (BOOL)openApplicationWithBundleID:(NSString*)i;
@end

int rename(const char*, const char*);
int unlink(const char*);
unsigned long strtoul(const char*, char**, int);
