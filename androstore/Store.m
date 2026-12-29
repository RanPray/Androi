// SPDX-License-Identifier: GPL-3.0-or-later

// Androi Store: apps from servers that publish an AltStore source (a JSON list of IPAs, docs at faq.altstore.io), installed
// with one tap. An IPA goes into DROP; Androi (rust/src/ipa.rs, serve) unpacks it and iOS's own job registers it (lsrebuild.c).
// What Androi says about X.ipa stands in X.said: a number (percent), "ok <identifier>" or "!<what is wrong>".
#include "apple.h"

#define DROP @"/private/var/db/androi-store/"
static NSString* const kServers = @"/changed/servers";
static NSString* const kJobs = @"/changed/jobs";

/// Where the store looks at first. The first server with an app counts, so those of the makers stand before the collection.
static NSArray* first_servers(void) {
  return @[
    @"https://apps.altstore.io/", @"https://alt.getutm.app/", @"https://provenance-emu.com/apps.json", @"https://altstore.oatmealdome.me/",
    @"https://xitrix.github.io/iTorrent/AltStore.json", @"https://ish.app/altstore.json", @"https://pokemmo.com/altstore/",
    @"https://alt.crystall1ne.dev/", @"https://community-apps.sidestore.io/sidecommunity.json"
  ];
}

/// In iOS's language, which is the one chosen in Androi's Settings (strings.json, by its English).
static NSString* tr(NSString* s) { return [[NSBundle mainBundle] localizedStringForKey:s value:nil table:nil]; }

/// A text of a server's list: it may hold anything.
static NSString* text(id d, NSString* key) {
  id v = [d isKindOfClass:[NSDictionary class]] ? d[key] : nil;
  return [v isKindOfClass:[NSString class]] && [v length] ? v : nil;
}
static NSArray* list(id d, NSString* key) {
  id v = [d isKindOfClass:[NSDictionary class]] ? d[key] : nil;
  return [v isKindOfClass:[NSArray class]] ? v : @[];
}
static BOOL web(NSString* s) {
  NSURL* u = s ? [NSURL URLWithString:s] : nil;
  return [u host] && ([[u scheme] isEqualToString:@"https"] || [[u scheme] isEqualToString:@"http"]);
}
static void on_main(void (^b)(void)) { [[NSOperationQueue mainQueue] addOperationWithBlock:b]; }

// ---- The servers and the downloads ----

@interface Store : NSObject
@property(strong) NSMutableArray<NSMutableDictionary*>* servers;  // url, name, state, apps
@property(strong) NSMutableDictionary* jobs;                      // an IPA's address: said, error, task, file
@property(strong) NSURLSession* session;
@property NSUInteger awake;
@end
static Store* store;

@implementation Store
- (instancetype)init {
  if (!(self = [super init])) return nil;
  self.jobs = [NSMutableDictionary dictionary];
  self.session = [NSURLSession sessionWithConfiguration:[NSURLSessionConfiguration defaultSessionConfiguration] delegate:self delegateQueue:[NSOperationQueue mainQueue]];
  self.servers = [NSMutableArray array];
  for (NSString* u in [[NSUserDefaults standardUserDefaults] arrayForKey:@"servers"] ?: first_servers()) [self add:u];
  [NSTimer scheduledTimerWithTimeInterval:0.5 repeats:YES block:^(NSTimer* t) { [self listen]; }];
  return self;
}

- (void)post:(NSString*)name { [[NSNotificationCenter defaultCenter] postNotificationName:name object:nil]; }

- (void)add:(NSString*)url {
  NSMutableDictionary* s = [NSMutableDictionary dictionary];
  s[@"url"] = url;
  s[@"name"] = [[NSURL URLWithString:url] host] ?: url;
  s[@"apps"] = @[];
  [self.servers addObject:s];
  [self load:s];
}

- (void)save {
  NSMutableArray* all = [NSMutableArray array];
  for (NSDictionary* s in self.servers) if (!s[@"file"]) [all addObject:s[@"url"]];
  [[NSUserDefaults standardUserDefaults] setObject:all forKey:@"servers"];
  [self post:kServers];
}

- (void)load:(NSMutableDictionary*)s {
  s[@"state"] = tr(@"Connecting…");
  s[@"wait"] = @"";
  NSURLRequest* r = [NSURLRequest requestWithURL:[NSURL URLWithString:s[@"url"]] cachePolicy:0 timeoutInterval:25];
  [[[NSURLSession sharedSession] dataTaskWithRequest:r completionHandler:^(NSData* data, NSURLResponse* answer, NSError* error) {
    NSInteger code = answer ? [(NSHTTPURLResponse*)answer statusCode] : 0;
    id all = data && code == 200 ? [NSJSONSerialization JSONObjectWithData:data options:0 error:NULL] : nil;
    NSMutableArray* apps = [NSMutableArray array];
    NSString* name = text(all, @"name") ?: s[@"name"];
    for (id a in list(all, @"apps")) {
      id v = [list(a, @"versions") firstObject] ?: a;  // the newest stands first
      NSString *url = text(v, @"downloadURL") ?: text(a, @"downloadURL"), *ident = text(a, @"bundleIdentifier"), *title = text(a, @"name");
      // A supporter's download at Patreon is a page to sign in to, not an app.
      if (!web(url) || !ident || !title || [[[NSURL URLWithString:url] host] hasSuffix:@"patreon.com"]) continue;
      NSMutableDictionary* app = [NSMutableDictionary dictionary];
      app[@"url"] = url;
      app[@"id"] = ident;
      app[@"name"] = title;
      app[@"by"] = text(a, @"developerName") ?: name;
      app[@"short"] = text(a, @"subtitle") ?: app[@"by"];
      app[@"text"] = text(a, @"localizedDescription") ?: text(a, @"subtitle") ?: @"";
      app[@"version"] = text(v, @"version") ?: text(a, @"version") ?: @"?";
      if (web(text(a, @"iconURL"))) app[@"icon"] = text(a, @"iconURL");
      if (text(v, @"minOSVersion")) app[@"min"] = text(v, @"minOSVersion");
      id size = ((NSDictionary*)v)[@"size"] ?: ((NSDictionary*)a)[@"size"];
      if ([size isKindOfClass:[NSNumber class]]) app[@"size"] = [NSByteCountFormatter stringFromByteCount:[size longLongValue] countStyle:0];
      app[@"server"] = name;
      [apps addObject:app];
    }
    NSString* state = [all isKindOfClass:[NSDictionary class]] ? nil : error ? [error localizedDescription] : code != 200 ? [NSString stringWithFormat:tr(@"The server answered %ld"), (long)code] : tr(@"This is not a list of apps");
    on_main(^{
      s[@"name"] = name;
      [s removeObjectForKey:@"wait"];
      if (!state) s[@"apps"] = apps, s[@"on"] = @"";
      else [s removeObjectForKey:@"on"];
      s[@"state"] = state ?: [NSString stringWithFormat:tr(@"Connected, %lu apps"), [apps count]];
      [self post:kServers];
    });
  }] resume];
}

/// What the button of an app says.
- (NSString*)button:(NSDictionary*)app {
  NSDictionary* job = self.jobs[app[@"url"]];
  if (job) return job[@"error"] ? tr(@"RETRY") : job[@"said"];
  return [self installed:app] ? tr(@"OPEN") : tr(@"GET");
}
/// An IPA may be of another identifier than its server says: the one that Androi found counts.
- (NSString*)identifier:(NSDictionary*)app {
  return [[NSUserDefaults standardUserDefaults] stringForKey:[@"id " stringByAppendingString:app[@"url"]]] ?: app[@"id"];
}
- (BOOL)installed:(NSDictionary*)app { return [[LSApplicationWorkspace defaultWorkspace] applicationIsInstalled:[self identifier:app]]; }

- (void)press:(NSDictionary*)app {
  NSDictionary* job = self.jobs[app[@"url"]];
  if (job[@"task"]) {  // its task ends with an error, which ends the job
    [(NSURLSessionTask*)job[@"task"] cancel];
    return;
  }
  if (job && !job[@"error"]) return;
  if (!job && [self installed:app]) [[LSApplicationWorkspace defaultWorkspace] openApplicationWithBundleID:[self identifier:app]];
  else [self get:app[@"url"]];
}

- (void)get:(NSString*)url {
  NSMutableDictionary* job = [NSMutableDictionary dictionary];
  NSURLSessionTask* task = [self.session downloadTaskWithURL:[NSURL URLWithString:url]];
  task.taskDescription = url;
  job[@"task"] = task;
  job[@"said"] = @"0%";
  self.jobs[url] = job;
  [task resume];
  [self busy];
}

- (void)fail:(NSString*)url why:(NSString*)why {
  NSMutableDictionary* job = [NSMutableDictionary dictionary];
  job[@"error"] = why;
  self.jobs[url] = job;
  [self busy];
}

/// While something is on its way the screen stays on, and iOS lets the app go on for a while behind others.
- (void)busy {
  BOOL any = NO;
  for (NSString* u in [self.jobs allKeys]) any |= !self.jobs[u][@"error"];
  UIApplication* app = [UIApplication sharedApplication];
  app.idleTimerDisabled = any;
  if (any && !self.awake) self.awake = [app beginBackgroundTaskWithExpirationHandler:^{ [self sleep]; }];
  if (!any) [self sleep];
  [self post:kJobs];
}
- (void)sleep {
  if (self.awake) [[UIApplication sharedApplication] endBackgroundTask:self.awake];
  self.awake = 0;
}

- (void)URLSession:(NSURLSession*)s downloadTask:(NSURLSessionTask*)t didWriteData:(int64_t)n totalBytesWritten:(int64_t)done totalBytesExpectedToWrite:(int64_t)all {
  NSMutableDictionary* job = self.jobs[t.taskDescription];
  NSString* now = all > 0 ? [NSString stringWithFormat:@"%d%%", (int)(done * 100 / all)] : [NSByteCountFormatter stringFromByteCount:done countStyle:0];
  if (!job[@"task"] || [now isEqualToString:job[@"said"]]) return;
  job[@"said"] = now;
  [self post:kJobs];
}
- (void)URLSession:(NSURLSession*)s downloadTask:(NSURLSessionTask*)t didFinishDownloadingToURL:(NSURL*)file {
  NSInteger code = [(NSHTTPURLResponse*)[t response] statusCode];
  if (code != 200) return [self fail:t.taskDescription why:[NSString stringWithFormat:tr(@"The server answered %ld"), (long)code]];
  NSMutableDictionary* job = self.jobs[t.taskDescription];
  NSString* at = [DROP stringByAppendingString:[[NSUUID new] UUIDString]];
  if (rename([[file path] fileSystemRepresentation], [[at stringByAppendingString:@".ipa"] fileSystemRepresentation])) return [self fail:t.taskDescription why:tr(@"The file could not be handed to Androi")];
  [job removeObjectForKey:@"task"];
  job[@"file"] = at;
  job[@"said"] = tr(@"Installing");
  [self busy];
}
- (void)URLSession:(NSURLSession*)s task:(NSURLSessionTask*)t didCompleteWithError:(NSError*)e {
  if (!e) return;
  if ([e code] != -999) return [self fail:t.taskDescription why:[e localizedDescription]];
  [self.jobs removeObjectForKey:t.taskDescription];  // cancelled
  [self busy];
}

/// What Androi says of the IPAs it has.
- (void)listen {
  for (NSString* url in [self.jobs allKeys]) {
    NSMutableDictionary* job = self.jobs[url];
    if (!job[@"file"]) continue;
    NSString* at = [job[@"file"] stringByAppendingString:@".said"];
    NSString* said = [NSString stringWithContentsOfFile:at encoding:4 error:NULL];
    if (![said length]) continue;
    if ([said hasPrefix:@"ok "]) {
      [[NSUserDefaults standardUserDefaults] setObject:[said substringFromIndex:3] forKey:[@"id " stringByAppendingString:url]];
      [self.jobs removeObjectForKey:url];
    } else if ([said hasPrefix:@"!"]) [self fail:url why:[said substringFromIndex:1]];
    else continue;
    unlink([at fileSystemRepresentation]);
    [self busy];
  }
}
@end

// ---- An app: in the list, and at the top of its sheet ----

@interface AppRow : UITableViewCell
@property(strong) NSDictionary* app;
@property(strong) UIImageView* icon;
@property(strong) UILabel *name, *note;
@property(strong) UIButton* get;
@end
@implementation AppRow
- (instancetype)initWithStyle:(NSInteger)s reuseIdentifier:(NSString*)r {
  if (!(self = [super initWithStyle:0 reuseIdentifier:r])) return nil;
  self.icon = [UIImageView new];
  self.icon.layer.cornerRadius = 13;
  self.icon.layer.cornerCurve = @"continuous";
  self.icon.clipsToBounds = YES;
  self.icon.tintColor = [UIColor secondaryLabelColor];
  self.icon.contentMode = 1;  // aspect fit
  self.name = [UILabel new];
  self.name.font = [UIFont systemFontOfSize:17];
  self.note = [UILabel new];
  self.note.font = [UIFont systemFontOfSize:13];
  self.note.textColor = [UIColor secondaryLabelColor];
  self.note.numberOfLines = 2;
  self.get = [UIButton buttonWithType:1];
  self.get.backgroundColor = [UIColor tertiarySystemFillColor];
  self.get.layer.cornerRadius = 15;
  [self.get titleLabel].font = [UIFont systemFontOfSize:14 weight:0.4];  // bold
  [self.get titleLabel].adjustsFontSizeToFitWidth = YES;
  [self.get addTarget:self action:@selector(press) forControlEvents:1 << 6];
  for (UIView* v in @[ self.icon, self.name, self.note, self.get ]) [self.contentView addSubview:v];
  [[NSNotificationCenter defaultCenter] addObserver:self selector:@selector(news) name:kJobs object:nil];
  return self;
}
- (void)layoutSubviews {
  [super layoutSubviews];
  CGSize b = self.contentView.bounds.size;
  CGFloat y = (b.height - 60) / 2, w = b.width - 88 - 116;
  self.icon.frame = rect(16, y, 60, 60);
  self.name.frame = rect(88, y + 2, w, 22);
  self.note.frame = rect(88, y + 25, w, 34);
  self.get.frame = rect(b.width - 104, (b.height - 30) / 2, 88, 30);
}
- (void)press { [store press:self.app]; }
- (void)news {
  if (!self.app) return;
  NSString* error = store.jobs[self.app[@"url"]][@"error"];
  [self.get setTitle:[store button:self.app] forState:0];
  self.note.text = error ?: self.app[@"short"];
  self.note.textColor = error ? [UIColor systemRedColor] : [UIColor secondaryLabelColor];
}
- (void)show:(NSDictionary*)app {
  static NSCache* icons;
  if (!icons) icons = [NSCache new];
  self.app = app;
  self.name.text = app[@"name"];
  [self news];
  NSString* url = app[@"icon"];
  UIImage* have = url ? [icons objectForKey:url] : nil;
  self.icon.image = have ?: [UIImage systemImageNamed:@"app.dashed"];
  if (have || !url) return;
  [[[NSURLSession sharedSession] dataTaskWithRequest:[NSURLRequest requestWithURL:[NSURL URLWithString:url] cachePolicy:2 timeoutInterval:30] completionHandler:^(NSData* d, NSURLResponse* r, NSError* e) {
    UIImage* i = d ? [UIImage imageWithData:d] : nil;
    if (!i) return;
    on_main(^{
      [icons setObject:i forKey:url];
      if ([self.app[@"icon"] isEqual:url]) self.icon.image = i;
    });
  }] resume];
}
@end

static void sheet(UIViewController* from, UIViewController* page, NSArray* heights) {
  UINavigationController* n = [[UINavigationController alloc] initWithRootViewController:page];
  n.sheetPresentationController.detents = heights;
  n.sheetPresentationController.prefersGrabberVisible = YES;
  [(from.presentedViewController ?: from) presentViewController:n animated:YES completion:nil];
}

// ---- The sheet of an app ----

@interface AppPage : UIViewController
@property(strong) NSDictionary* app;
@property(strong) AppRow* row;
@property(strong) UITextView* about;
@end
@implementation AppPage
- (void)viewDidLoad {
  [super viewDidLoad];
  self.view.backgroundColor = [UIColor systemBackgroundColor];
  self.navigationItem.rightBarButtonItem = [[UIBarButtonItem alloc] initWithBarButtonSystemItem:24 target:self action:@selector(close)];
  if ([store installed:self.app]) self.navigationItem.leftBarButtonItem = [[UIBarButtonItem alloc] initWithImage:[UIImage systemImageNamed:@"arrow.clockwise"] style:0 target:self action:@selector(again)];
  self.row = [[AppRow alloc] initWithStyle:0 reuseIdentifier:nil];
  [self.row show:self.app];
  self.about = [UITextView new];
  self.about.editable = NO;
  self.about.alwaysBounceVertical = YES;
  self.about.font = [UIFont systemFontOfSize:15];
  self.about.textContainerInset = (UIEdgeInsets){8, 12, 40, 12};
  NSMutableArray* facts = [NSMutableArray array];
  [facts addObject:[NSString stringWithFormat:tr(@"Version %@"), self.app[@"version"]]];
  if (self.app[@"size"]) [facts addObject:self.app[@"size"]];
  if (self.app[@"min"]) [facts addObject:[NSString stringWithFormat:tr(@"iOS %@ or later"), self.app[@"min"]]];
  NSString* line = @"";
  for (NSString* f in facts) line = [line length] ? [NSString stringWithFormat:@"%@ · %@", line, f] : f;
  self.about.text = [NSString stringWithFormat:@"%@\n%@\n\n%@\n%@\n\n%@", line, [NSString stringWithFormat:tr(@"By %@"), self.app[@"by"]],
    [NSString stringWithFormat:tr(@"Server: %@"), self.app[@"server"]], [NSString stringWithFormat:tr(@"Download: %@"), [[NSURL URLWithString:self.app[@"url"]] host]], self.app[@"text"]];
  [self.view addSubview:self.row];
  [self.view addSubview:self.about];
}
- (void)viewDidLayoutSubviews {
  [super viewDidLayoutSubviews];
  CGSize b = self.view.bounds.size;
  CGFloat top = self.view.safeAreaInsets.top;
  self.row.frame = rect(0, top, b.width, 84);
  self.about.frame = rect(0, top + 84, b.width, b.height - top - 84);
}
- (void)close { [self dismissViewControllerAnimated:YES completion:nil]; }
- (void)again { if (!store.jobs[self.app[@"url"]]) [store get:self.app[@"url"]]; }
@end

// ---- The sheet of the servers ----

@interface ServersPage : UITableViewController
@end
@implementation ServersPage
- (void)viewDidLoad {
  [super viewDidLoad];
  self.title = tr(@"Servers");
  self.navigationItem.leftBarButtonItem = [[UIBarButtonItem alloc] initWithBarButtonSystemItem:4 target:self action:@selector(add)];
  self.navigationItem.rightBarButtonItem = [[UIBarButtonItem alloc] initWithBarButtonSystemItem:24 target:self action:@selector(close)];
  [[NSNotificationCenter defaultCenter] addObserver:self.tableView selector:@selector(reloadData) name:kServers object:nil];
}
- (void)close { [self dismissViewControllerAnimated:YES completion:nil]; }
- (void)add {
  UIAlertController* a = [UIAlertController alertControllerWithTitle:tr(@"Add") message:tr(@"The address of a server (an AltStore source), or of an IPA to install.") preferredStyle:1];
  [a addTextFieldWithConfigurationHandler:^(UITextField* f) {
    f.placeholder = @"https://";
    f.keyboardType = 3;  // URL
    f.autocapitalizationType = 0;
    f.autocorrectionType = 1;  // no
  }];
  [a addAction:[UIAlertAction actionWithTitle:tr(@"Cancel") style:1 handler:nil]];
  __weak UIAlertController* weak = a;
  [a addAction:[UIAlertAction actionWithTitle:tr(@"Add") style:0 handler:^(UIAlertAction* x) {
    NSString* u = [[[weak textFields] firstObject].text stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]];
    if (!web(u)) return;
    NSURL* url = [NSURL URLWithString:u];
    if ([[[url path] lowercaseString] hasSuffix:@".ipa"]) {  // a server of its own in the list, which is not kept
      NSMutableDictionary* s = [NSMutableDictionary dictionary];
      s[@"url"] = u;
      s[@"name"] = tr(@"By address");
      s[@"file"] = @"";
      s[@"state"] = tr(@"An IPA");
      s[@"on"] = @"";
      s[@"apps"] = @[ @{@"url" : u, @"id" : u, @"name" : [url lastPathComponent], @"by" : [url host], @"short" : [url host], @"text" : @"", @"version" : @"?", @"server" : [url host]} ];
      [store.servers addObject:s];
      [store get:u];
      [store post:kServers];
      [self close];
      return;
    }
    for (NSDictionary* s in store.servers) if ([s[@"url"] isEqual:u]) return;
    [store add:u];
    [store save];
  }]];
  [self presentViewController:a animated:YES completion:nil];
}
- (NSInteger)tableView:(UITableView*)t numberOfRowsInSection:(NSInteger)s { return [store.servers count]; }
- (NSString*)tableView:(UITableView*)t titleForFooterInSection:(NSInteger)s { return tr(@"Any AltStore source can be added with +. Swipe a server to remove it. Androi does not run these servers: the apps belong to their makers."); }
- (UITableViewCell*)tableView:(UITableView*)t cellForRowAtIndexPath:(NSIndexPath*)p {
  UITableViewCell* c = [t dequeueReusableCellWithIdentifier:@"server"] ?: [[UITableViewCell alloc] initWithStyle:3 reuseIdentifier:@"server"];
  NSDictionary* s = store.servers[[p row]];
  c.selectionStyle = 0;
  c.textLabel.text = s[@"name"];
  c.detailTextLabel.numberOfLines = 0;
  c.detailTextLabel.textColor = [UIColor secondaryLabelColor];
  c.detailTextLabel.text = [NSString stringWithFormat:@"%@\n%@", [[NSURL URLWithString:s[@"url"]] host], s[@"state"]];
  c.imageView.image = [UIImage systemImageNamed:s[@"on"] ? @"checkmark.circle.fill" : s[@"wait"] ? @"ellipsis.circle" : @"xmark.circle.fill"];
  c.imageView.tintColor = s[@"on"] ? [UIColor systemGreenColor] : s[@"wait"] ? [UIColor secondaryLabelColor] : [UIColor systemRedColor];
  return c;
}
- (void)tableView:(UITableView*)t commitEditingStyle:(NSInteger)e forRowAtIndexPath:(NSIndexPath*)p {
  [store.servers removeObjectAtIndex:[p row]];
  [store save];
}
@end

// ---- The list of apps ----

@interface AppsPage : UITableViewController
@property(strong) NSArray* shown;  // of {name, apps}
@property(copy) NSString* wanted;
@end
@implementation AppsPage
- (void)viewDidLoad {
  [super viewDidLoad];
  self.title = tr(@"Store");
  self.tableView.keyboardDismissMode = 1;
  UISearchController* s = [[UISearchController alloc] initWithSearchResultsController:nil];
  s.searchResultsUpdater = self;
  s.obscuresBackgroundDuringPresentation = NO;
  s.searchBar.placeholder = tr(@"Apps on all servers");
  self.navigationItem.searchController = s;
  self.navigationItem.hidesSearchBarWhenScrolling = NO;
  self.navigationItem.rightBarButtonItem = [[UIBarButtonItem alloc] initWithImage:[UIImage systemImageNamed:@"server.rack"] style:0 target:self action:@selector(servers)];
  UIRefreshControl* r = [UIRefreshControl new];
  [r addTarget:self action:@selector(reload) forControlEvents:1 << 12];
  self.refreshControl = r;
  [[NSNotificationCenter defaultCenter] addObserver:self selector:@selector(fill) name:kServers object:nil];
  // An app may have been removed meanwhile.
  [[NSNotificationCenter defaultCenter] addObserver:self.tableView selector:@selector(reloadData) name:@"UIApplicationDidBecomeActiveNotification" object:nil];
  [self fill];
}
- (void)servers { sheet(self, [[ServersPage alloc] initWithStyle:2], @[ [UISheetPresentationControllerDetent mediumDetent], [UISheetPresentationControllerDetent largeDetent] ]); }
- (void)reload {
  for (NSMutableDictionary* s in store.servers) if (!s[@"file"]) [store load:s];
  [self.refreshControl endRefreshing];
}
- (void)updateSearchResultsForSearchController:(UISearchController*)c {
  self.wanted = c.searchBar.text;
  [self fill];
}
- (void)fill {
  NSMutableArray* all = [NSMutableArray array];
  NSMutableSet* seen = [NSMutableSet set];
  NSString* q = [self.wanted length] ? self.wanted : nil;
  for (NSDictionary* s in store.servers) {
    NSMutableArray* some = [NSMutableArray array];
    for (NSDictionary* a in s[@"apps"]) {
      if ([seen containsObject:a[@"id"]] || (q && ![a[@"name"] localizedCaseInsensitiveContainsString:q] && ![a[@"by"] localizedCaseInsensitiveContainsString:q] && ![a[@"short"] localizedCaseInsensitiveContainsString:q])) continue;
      [seen addObject:a[@"id"]];
      [some addObject:a];
    }
    if ([some count]) [all addObject:@{@"name" : s[@"name"], @"apps" : some}];
  }
  self.shown = all;
  [self.tableView reloadData];
}
- (NSInteger)numberOfSectionsInTableView:(UITableView*)t { return [self.shown count] + 1; }
- (NSInteger)tableView:(UITableView*)t numberOfRowsInSection:(NSInteger)s { return s ? [self.shown[s - 1][@"apps"] count] : 1; }
- (NSString*)tableView:(UITableView*)t titleForHeaderInSection:(NSInteger)s { return s ? self.shown[s - 1][@"name"] : nil; }
- (CGFloat)tableView:(UITableView*)t heightForRowAtIndexPath:(NSIndexPath*)p { return [p section] ? 84 : 56; }
- (UITableViewCell*)tableView:(UITableView*)t cellForRowAtIndexPath:(NSIndexPath*)p {
  if ([p section]) {
    AppRow* c = [t dequeueReusableCellWithIdentifier:@"app"] ?: [[AppRow alloc] initWithStyle:0 reuseIdentifier:@"app"];
    [c show:self.shown[[p section] - 1][@"apps"][[p row]]];
    return c;
  }
  UITableViewCell* c = [t dequeueReusableCellWithIdentifier:@"state"] ?: [[UITableViewCell alloc] initWithStyle:3 reuseIdentifier:@"state"];
  NSUInteger on = 0, apps = 0;
  for (NSDictionary* s in store.servers) on += s[@"on"] != nil, apps += [s[@"apps"] count];
  c.accessoryType = 1;
  c.textLabel.text = [NSString stringWithFormat:tr(@"Connected to %1$lu of %2$lu servers"), on, [store.servers count]];
  c.detailTextLabel.text = [NSString stringWithFormat:tr(@"%lu apps"), apps];
  c.detailTextLabel.textColor = [UIColor secondaryLabelColor];
  return c;
}
- (void)tableView:(UITableView*)t didSelectRowAtIndexPath:(NSIndexPath*)p {
  [t deselectRowAtIndexPath:p animated:YES];
  if (![p section]) return [self servers];
  AppPage* a = [AppPage new];
  a.app = self.shown[[p section] - 1][@"apps"][[p row]];
  sheet(self, a, @[ [UISheetPresentationControllerDetent mediumDetent], [UISheetPresentationControllerDetent largeDetent] ]);
}
@end

@interface StoreApp : NSObject
@property(strong) UIWindow* window;
@end
@implementation StoreApp
- (BOOL)application:(UIApplication*)a didFinishLaunchingWithOptions:(NSDictionary*)o {
  store = [Store new];
  self.window = [[UIWindow alloc] initWithFrame:[[UIScreen mainScreen] bounds]];
  UINavigationController* n = [[UINavigationController alloc] initWithRootViewController:[[AppsPage alloc] initWithStyle:2]];
  [n navigationBar].prefersLargeTitles = YES;
  self.window.rootViewController = n;
  [self.window makeKeyAndVisible];
  return YES;
}
@end

int main(int argc, char** argv) {
  @autoreleasepool { return UIApplicationMain(argc, argv, nil, @"StoreApp"); }
}
