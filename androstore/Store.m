// SPDX-License-Identifier: GPL-3.0-or-later

// Androi Store: apps from servers that publish an AltStore source (a JSON list of IPAs, docs at faq.altstore.io), installed
// with one tap. An IPA goes into DROP; Androi (rust/src/ipa.rs, serve) unpacks it and iOS's own job registers it (lsrebuild.c).
// What Androi says about X.ipa stands in X.said: a number (percent), "ok <identifier>" or "!<what is wrong>".
#include "apple.h"

#define DROP @"/private/var/db/androi-store/"
#define GALLERY @"https://raw.githubusercontent.com/bebound/AltGallery/refs/heads/master/all-apps.json"
static NSString* const kServers = @"/changed/servers";
static NSString* const kJobs = @"/changed/jobs";

/// Where the store looks at first. The first server with an app counts, so those of the makers stand before the collection.
static NSArray* first_servers(void) {
  return @[
    @"https://raw.githubusercontent.com/RanPray/Androi/androi-store/apps.json",  // ours: the branch androi-store of this repository
    @"https://apps.altstore.io/", @"https://alt.getutm.app/", @"https://provenance-emu.com/apps.json", @"https://altstore.oatmealdome.me/",
    @"https://xitrix.github.io/iTorrent/AltStore.json", @"https://ish.app/altstore.json", @"https://pokemmo.com/altstore/",
    @"https://alt.crystall1ne.dev/", @"https://community-apps.sidestore.io/sidecommunity.json", GALLERY
  ];
}
/// AltGallery also lists changed copies of paid and closed apps, tools against iOS and pirate players. These are the ones
/// that are the work of their makers and run here; nil for a server that is shown whole.
static NSArray* only(NSString* server) {
  if (![server isEqual:GALLERY]) return nil;
  return @[
    @"app.aidoku.Aidoku", @"com.suwayomi.tachideskSorayomi", @"nl.jknaapen.fladder", @"app.altriayu.jellume", @"com.dddevid.musly", @"com.nuvio.media",
    @"com.music.bitchord", @"org.spotube.spotube.Spotube", @"com.kyumin.Music.Luma", @"com.epiboly.legado",
    @"com.liuliuya.PiliNative", @"com.example.piliplus", @"dev.bilisail.bilisail", @"com.coolapk.desktop", @"com.naine.doer",
    @"org.eu.eslzzyl.Pixiv-SwiftUI", @"dev.infinityf4p.tiebapure", @"com.huamurui.ZhihuMinusMinus", @"io.github.vrcmteam.vrcm", @"com.mcxen.ZFeed",
    @"com.weiranzhang.Hackers", @"com.dtl21.Recon-Bolt", @"com.rushhours.app", @"com.armsx2.ios", @"com.aoshuang.manicemu", @"com.neogamelab.neostation",
    @"com.miguel.psx3ios", @"com.mafty.dukex", @"dev.linuxrunner.app", @"com.lollipopkit.toolbox", @"com.ishtiaqsyed.StatsForIOS", @"com.wm0104.RepoPocket",
    @"MikeMichael225.qBitControl", @"com.aigch.OpenParsec", @"io.nekohasekai.screensharing", @"com.twindesk.ios", @"com.jeetraj.tdrive",
    @"com.g8row.photosbackup", @"com.iky.dsmgr", @"org.zhaohe.MiniWatts", @"com.silverphase.editor", @"com.utmapp.UTM", @"com.xitrix.iTorrent2",
    @"me.oatmealdome.DolphiniOS-njb-patreon-beta", @"io.github.johnny901901901.applesauce"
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
/// The same in iOS's language where the list has it: "translations": { "id": { "subtitle": "…" } }, by the codes of strings.json.
static NSString* said(id d, NSString* key) {
  id all = [d isKindOfClass:[NSDictionary class]] ? d[@"translations"] : nil;
  id mine = [all isKindOfClass:[NSDictionary class]] ? all[[[[NSBundle mainBundle] preferredLocalizations] firstObject] ?: @"en"] : nil;
  return text(mine, key) ?: text(d, key);
}
static BOOL web(NSString* s) {
  NSURL* u = s ? [NSURL URLWithString:s] : nil;
  return [u host] && ([[u scheme] isEqualToString:@"https"] || [[u scheme] isEqualToString:@"http"]);
}
/// The address in a link such as altstore://source?url=https://…, and https:// where nothing says another; nil if it is none.
static NSString* address(NSString* s) {
  NSString* scheme = [[NSURL URLWithString:s] scheme];
  if ([@[ @"altstore", @"sidestore", @"androi-store" ] containsObject:scheme]) {
    NSString* in = nil;
    for (NSURLQueryItem* q in [NSURLComponents componentsWithString:s].queryItems) if ([[q name] isEqualToString:@"url"]) in = [q value];
    s = in;
  } else if (!scheme && [s length]) s = [@"https://" stringByAppendingString:s];
  return web(s) ? s : nil;
}
/// The big networks give their IPAs to Apple's store alone, so these rows open their own websites.
static NSArray* sites(void) {
  static NSMutableArray* all;
  if (all) return all;
  all = [NSMutableArray array];
  for (NSArray* s in @[
         @[ @"Instagram", @"https://www.instagram.com/", @"https://static.cdninstagram.com/rsrc.php/yw/r/icwX0xAk0pz.webp" ],
         @[ @"TikTok", @"https://www.tiktok.com/", @"https://www.tiktok.com/apple-touch-icon.png" ],
         @[ @"YouTube", @"https://m.youtube.com/", @"https://m.youtube.com/static/apple-touch-icon-180x180-precomposed.png" ],
         @[ @"Facebook", @"https://www.facebook.com/", @"https://www.facebook.com/apple-touch-icon.png" ],
         @[ @"X", @"https://x.com/", @"https://x.com/apple-touch-icon.png" ],
         @[ @"Threads", @"https://www.threads.com/", @"https://www.threads.com/apple-touch-icon.png" ],
         @[ @"Telegram", @"https://web.telegram.org/", @"https://web.telegram.org/apple-touch-icon.png" ],
         @[ @"Reddit", @"https://www.reddit.com/", @"https://www.reddit.com/apple-touch-icon.png" ],
         @[ @"Pinterest", @"https://www.pinterest.com/", @"https://www.pinterest.com/apple-touch-icon.png" ],
         @[ @"Twitch", @"https://m.twitch.tv/", @"https://www.twitch.tv/apple-touch-icon.png" ],
         @[ @"Bluesky", @"https://bsky.app/", @"https://web-cdn.bsky.app/static/apple-touch-icon.png" ]
       ]) [all addObject:@{@"name" : s[0], @"site" : s[1], @"url" : s[1], @"id" : s[1], @"icon" : s[2], @"by" : s[0], @"short" : tr(@"Official website, opens in Safari")}];
  return all;
}
/// The source that a website offers with its "Add to AltStore" button; nil if there is none.
static NSString* offered(NSData* page) {
  NSString* s = page ? [[NSString alloc] initWithData:page encoding:4] ?: [[NSString alloc] initWithData:page encoding:5] : nil;
  for (NSString* in in @[ @"altstore://source?", @"sidestore://source?" ]) {
    NSArray* parts = [s componentsSeparatedByString:in];
    if ([parts count] < 2) continue;
    NSString* rest = [[parts[1] componentsSeparatedByCharactersInSet:[NSCharacterSet characterSetWithCharactersInString:@"\"'<> \n\\"]] firstObject];
    return address([in stringByAppendingString:rest]);
  }
  return nil;
}
/// The same file from jsDelivr, for a list on raw.githubusercontent.com: GitHub refuses (429) when many ask from one address, as
/// behind a mobile network's, and some networks block it. Up to 12 hours old, so only the second choice. nil for other servers.
static NSString* mirror(NSString* url) {
  NSString* raw = @"https://raw.githubusercontent.com/";
  NSMutableArray* p = [url hasPrefix:raw] ? [[[url substringFromIndex:[raw length]] componentsSeparatedByString:@"/"] mutableCopy] : nil;
  if ([p count] > 5 && [p[2] isEqual:@"refs"]) [p removeObjectAtIndex:2], [p removeObjectAtIndex:2];
  if ([p count] < 4) return nil;
  NSString* repo = [NSString stringWithFormat:@"https://cdn.jsdelivr.net/gh/%@/%@@%@/", p[0], p[1], p[2]];
  return [repo stringByAppendingString:[[p subarrayWithRange:(NSRange){3, [p count] - 3}] componentsJoinedByString:@"/"]];
}
static void on_main(void (^b)(void)) { [[NSOperationQueue mainQueue] addOperationWithBlock:b]; }

// ---- The servers and the downloads ----

@interface Store : NSObject
@property(strong) NSMutableArray<NSMutableDictionary*>* servers;  // url, name, state, apps, news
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
  // The servers of a user's own list, and those that came with a newer Androi Store; one that the user removed stays away.
  NSUserDefaults* d = [NSUserDefaults standardUserDefaults];
  NSArray *own = [d arrayForKey:@"servers"], *first = first_servers();
  NSArray* known = [d arrayForKey:@"offered"] ?: [first subarrayWithRange:(NSRange){1, 9}];  // 0.4.1's first builds had nine, without ours
  for (NSString* u in own ?: first) [self add:u];
  for (NSString* u in own ? first : @[]) if (![known containsObject:u] && ![own containsObject:u]) [self add:u];
  [d setObject:first forKey:@"offered"];
  if (own) [self save];
  [NSTimer scheduledTimerWithTimeInterval:0.5 repeats:YES block:^(NSTimer* t) { [self listen]; }];
  return self;
}

- (void)post:(NSString*)name { [[NSNotificationCenter defaultCenter] postNotificationName:name object:nil]; }

- (void)add:(NSString*)url {
  NSMutableDictionary* s = [NSMutableDictionary dictionary];
  s[@"url"] = url;
  s[@"name"] = [[NSURL URLWithString:url] host] ?: url;
  s[@"apps"] = @[];
  s[@"news"] = @[];
  [self.servers addObject:s];
  [self load:s];
}

- (void)save {
  NSMutableArray* all = [NSMutableArray array];
  for (NSDictionary* s in self.servers) if (!s[@"file"]) [all addObject:s[@"url"]];
  [[NSUserDefaults standardUserDefaults] setObject:all forKey:@"servers"];
  [self post:kServers];
}

/// Takes an address that somebody gave; returns what is wrong with it.
- (NSString*)import:(NSString*)given {
  NSString* u = address(given);
  if (!u) return tr(@"This is not an address");
  for (NSDictionary* s in self.servers) if ([s[@"url"] isEqual:u]) return tr(@"This server is already there");
  NSURL* url = [NSURL URLWithString:u];
  if (![[[url path] lowercaseString] hasSuffix:@".ipa"]) {
    [self add:u];
    [self save];
    return nil;
  }
  NSMutableDictionary* s = [NSMutableDictionary dictionary];  // a server of its own in the list, which is not kept
  s[@"url"] = u;
  s[@"name"] = tr(@"By address");
  s[@"file"] = @"";
  s[@"state"] = tr(@"An IPA");
  s[@"on"] = @"";
  s[@"apps"] = @[ @{@"url" : u, @"from" : u, @"id" : u, @"name" : [url lastPathComponent], @"by" : [url host], @"short" : [url host], @"text" : @"", @"version" : @"?", @"server" : [url host]} ];
  [self.servers addObject:s];
  [self get:[s[@"apps"] firstObject]];
  [self post:kServers];
  return nil;
}

- (void)reload { for (NSMutableDictionary* s in self.servers) if (!s[@"file"]) [self load:s]; }
- (BOOL)waiting {
  for (NSDictionary* s in self.servers) if (s[@"wait"]) return YES;
  return NO;
}
/// The servers with their apps, each app once; with `q` only those that it is in.
- (NSArray*)sections:(NSString*)q {
  NSMutableArray* all = [NSMutableArray array];
  NSMutableSet* seen = [NSMutableSet set];
  for (NSDictionary* s in [@[ @{@"name" : tr(@"Social"), @"apps" : sites()} ] arrayByAddingObjectsFromArray:self.servers]) {
    NSMutableArray* some = [NSMutableArray array];
    for (NSDictionary* a in s[@"apps"]) {
      if ([seen containsObject:a[@"id"]] || (q && ![a[@"name"] localizedCaseInsensitiveContainsString:q] && ![a[@"by"] localizedCaseInsensitiveContainsString:q] && ![a[@"short"] localizedCaseInsensitiveContainsString:q])) continue;
      [seen addObject:a[@"id"]];
      [some addObject:a];
    }
    if ([some count]) [all addObject:@{@"name" : s[@"name"], @"apps" : some}];
  }
  return all;
}

- (void)load:(NSMutableDictionary*)s { [self load:s from:s[@"url"]]; }
- (void)load:(NSMutableDictionary*)s from:(NSString*)url {
  s[@"state"] = tr(@"Connecting…");
  s[@"wait"] = @"";
  NSURLRequest* r = [NSURLRequest requestWithURL:[NSURL URLWithString:url] cachePolicy:0 timeoutInterval:25];
  [[[NSURLSession sharedSession] dataTaskWithRequest:r completionHandler:^(NSData* data, NSURLResponse* answer, NSError* error) {
    NSInteger code = answer ? [(NSHTTPURLResponse*)answer statusCode] : 0;
    if (code != 200 && mirror(url)) return on_main(^{ [self load:s from:mirror(url)]; });
    id all = data && code == 200 ? [NSJSONSerialization JSONObjectWithData:data options:0 error:NULL] : nil;
    NSMutableArray* apps = [NSMutableArray array];
    NSString* name = text(all, @"name") ?: s[@"name"];
    NSArray* only_these = only(s[@"url"]);
    NSString* ios = [[UIDevice currentDevice] systemVersion];
    for (id a in list(all, @"apps")) {
      NSString *site = text(a, @"websiteURL"), *called = text(a, @"name");
      if (!only_these && web(site) && called && !text(a, @"downloadURL") && ![list(a, @"versions") count]) {  // an app for Safari
        NSMutableDictionary* page = [NSMutableDictionary dictionary];
        page[@"name"] = called;
        page[@"site"] = page[@"url"] = page[@"id"] = site;
        page[@"by"] = text(a, @"developerName") ?: name;
        page[@"short"] = said(a, @"subtitle") ?: page[@"by"];
        if (web(text(a, @"iconURL"))) page[@"icon"] = text(a, @"iconURL");
        [apps addObject:page];
        continue;
      }
      id v = nil;  // the newest that runs on this iOS; the newest stands first
      for (id one in [list(a, @"versions") count] ? list(a, @"versions") : @[ a ]) {
        NSString* min = text(one, @"minOSVersion");
        if (!v && (!min || [ios compare:min options:64] != -1)) v = one;  // 64: numbers as numbers
      }
      if (!v || (only_these && ![only_these containsObject:text(a, @"bundleIdentifier") ?: @""])) continue;
      NSString *url = text(v, @"downloadURL") ?: text(a, @"downloadURL"), *ident = text(a, @"bundleIdentifier"), *title = text(a, @"name");
      // A supporter's download at Patreon is a page to sign in to, not an app.
      if (!web(url) || !ident || !title || [[[NSURL URLWithString:url] host] hasSuffix:@"patreon.com"]) continue;
      NSMutableDictionary* app = [NSMutableDictionary dictionary];
      app[@"url"] = url;
      app[@"id"] = ident;
      // A maker's test version has the name of the finished one.
      id beta = ((NSDictionary*)a)[@"beta"];
      BOOL test = [beta isKindOfClass:[NSNumber class]] && [beta longLongValue] && ![title localizedCaseInsensitiveContainsString:@"beta"];
      app[@"name"] = test ? [title stringByAppendingString:@" Beta"] : title;
      app[@"by"] = text(a, @"developerName") ?: name;
      app[@"short"] = said(a, @"subtitle") ?: app[@"by"];
      app[@"text"] = said(a, @"localizedDescription") ?: said(a, @"subtitle") ?: @"";
      app[@"version"] = text(v, @"version") ?: text(a, @"version") ?: @"?";
      if (text(v, @"localizedDescription") && v != a) app[@"new"] = said(v, @"localizedDescription");
      if (text(a, @"versionDescription") && !app[@"new"]) app[@"new"] = text(a, @"versionDescription");
      if (text(a, @"tintColor")) app[@"tint"] = text(a, @"tintColor");
      NSMutableArray* shots = [NSMutableArray array];
      id many = ((NSDictionary*)a)[@"screenshots"];  // a list, or one for each kind of device
      if ([many isKindOfClass:[NSDictionary class]]) many = list(many, @"iphone");
      if (![many isKindOfClass:[NSArray class]] || ![many count]) many = list(a, @"screenshotURLs");
      for (id one in many) {
        NSString* at = [one isKindOfClass:[NSString class]] ? one : text(one, @"imageURL");
        if (web(at) && [shots count] < 8) [shots addObject:at];
      }
      app[@"shots"] = shots;
      app[@"from"] = s[@"url"];
      if (web(text(a, @"iconURL"))) app[@"icon"] = text(a, @"iconURL");
      if (text(v, @"minOSVersion")) app[@"min"] = text(v, @"minOSVersion");
      id size = ((NSDictionary*)v)[@"size"] ?: ((NSDictionary*)a)[@"size"];
      if ([size isKindOfClass:[NSNumber class]]) app[@"size"] = [NSByteCountFormatter stringFromByteCount:[size longLongValue] countStyle:0];
      app[@"server"] = name;
      [apps addObject:app];
    }
    NSMutableArray* news = [NSMutableArray array];
    for (id n in list(all, @"news")) {
      NSString *title = said(n, @"title"), *image = text(n, @"imageURL"), *link = text(n, @"url");
      if (!title || [news count] == 16 || (only_these && ![only_these containsObject:text(n, @"appID") ?: @""])) continue;
      NSMutableDictionary* story = [NSMutableDictionary dictionary];
      story[@"title"] = title;
      story[@"small"] = name;
      story[@"text"] = said(n, @"caption") ?: @"";
      story[@"date"] = text(n, @"date") ?: @"";
      story[@"tint"] = text(n, @"tintColor") ?: @"";
      if (web(image)) story[@"image"] = image;
      if (web(link)) story[@"link"] = link;
      if (text(n, @"appID")) story[@"id"] = text(n, @"appID");
      [news addObject:story];
    }
    NSString* state = [all isKindOfClass:[NSDictionary class]] ? nil : error ? [error localizedDescription] : code != 200 ? [NSString stringWithFormat:tr(@"The server answered %ld"), (long)code] : tr(@"This is a website, not a list of apps. Import the address of an AltStore source, which its makers give.");
    NSString* other = state && code == 200 && !s[@"via"] ? offered(data) : nil;
    on_main(^{
      if (other && [self.servers containsObject:s]) {  // the button's address takes the website's place
        for (NSDictionary* o in self.servers) if ([o[@"url"] isEqual:other]) {
          [s removeObjectForKey:@"wait"];
          s[@"state"] = tr(@"This server is already there");
          return [self post:kServers];
        }
        s[@"via"] = @"";
        s[@"url"] = other;
        [self save];
        return [self load:s];
      }
      s[@"name"] = name;
      [s removeObjectForKey:@"wait"];
      if (!state) s[@"apps"] = apps, s[@"news"] = news, s[@"on"] = @"";
      else [s removeObjectForKey:@"on"];
      s[@"state"] = state ?: [NSString stringWithFormat:tr(@"Connected, %lu apps"), [apps count]];
      [self post:kServers];
    });
  }] resume];
}

/// What the button of an app says.
- (NSString*)button:(NSDictionary*)app {
  if (app[@"site"]) return tr(@"OPEN");
  NSDictionary* job = self.jobs[app[@"url"]];
  if (job) return job[@"error"] ? tr(@"RETRY") : job[@"said"];
  return ![self installed:app] ? tr(@"GET") : [self outdated:app] ? tr(@"UPDATE") : tr(@"OPEN");
}
/// What this store installed of an app of a server: its identifier, which may be another than the server says, and its version.
- (NSString*)key:(NSDictionary*)app { return [NSString stringWithFormat:@"app %@ %@", app[@"from"], app[@"id"]]; }
- (NSDictionary*)have:(NSDictionary*)app { return [[NSUserDefaults standardUserDefaults] objectForKey:[self key:app]]; }
- (NSString*)identifier:(NSDictionary*)app { return [self have:app][@"id"] ?: app[@"id"]; }
- (BOOL)installed:(NSDictionary*)app { return [[LSApplicationWorkspace defaultWorkspace] applicationIsInstalled:[self identifier:app]]; }
- (BOOL)outdated:(NSDictionary*)app {
  NSDictionary* have = [self have:app];
  return have && ![have[@"version"] isEqual:app[@"version"]];
}

- (void)press:(NSDictionary*)app {
  if (app[@"site"]) return [[UIApplication sharedApplication] openURL:[NSURL URLWithString:app[@"site"]] options:@{} completionHandler:nil];
  NSDictionary* job = self.jobs[app[@"url"]];
  if (job[@"task"]) {  // its task ends with an error, which ends the job
    [(NSURLSessionTask*)job[@"task"] cancel];
    return;
  }
  if (job && !job[@"error"]) return;
  if (!job && [self installed:app] && ![self outdated:app]) [[LSApplicationWorkspace defaultWorkspace] openApplicationWithBundleID:[self identifier:app]];
  else [self get:app];
}

- (void)get:(NSDictionary*)app {
  NSString* url = app[@"url"];
  NSMutableDictionary* job = [NSMutableDictionary dictionary];
  NSURLSessionTask* task = [self.session downloadTaskWithURL:[NSURL URLWithString:url]];
  task.taskDescription = url;
  job[@"task"] = task;
  job[@"app"] = app;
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
      NSDictionary* app = job[@"app"];
      [[NSUserDefaults standardUserDefaults] setObject:@{@"id" : [said substringFromIndex:3], @"version" : app[@"version"]} forKey:[self key:app]];
      [self.jobs removeObjectForKey:url];
      [self post:kServers];
      UNMutableNotificationContent* c = [UNMutableNotificationContent new];  // iOS shows it when another app is in front
      c.title = app[@"name"];
      c.body = tr(@"Installed and ready to open");
      [[UNUserNotificationCenter currentNotificationCenter] addNotificationRequest:[UNNotificationRequest requestWithIdentifier:url content:c trigger:nil] withCompletionHandler:nil];
    } else if ([said hasPrefix:@"!"]) [self fail:url why:[said substringFromIndex:1]];
    else continue;
    unlink([at fileSystemRepresentation]);
    [self busy];
  }
}
@end

// ---- What the pages share ----

static NSCache* pictures;
/// A server's picture, at once if it was there before.
static void picture(NSString* url, void (^use)(UIImage*)) {
  if (!web(url)) return;
  if (!pictures) pictures = [NSCache new];
  UIImage* have = [pictures objectForKey:url];
  if (have) return use(have);
  NSURLRequest* r = [NSURLRequest requestWithURL:[NSURL URLWithString:url] cachePolicy:2 timeoutInterval:30];
  [[[NSURLSession sharedSession] dataTaskWithRequest:r completionHandler:^(NSData* d, NSURLResponse* a, NSError* e) {
    UIImage* i = d ? [UIImage imageWithData:d] : nil;
    if (i) on_main(^{
      [pictures setObject:i forKey:url];
      use(i);
    });
  }] resume];
}
/// "#F54F32" or "F54F32", dark enough for white text on it.
static UIColor* colour(NSString* hex) {
  if ([hex hasPrefix:@"#"]) hex = [hex substringFromIndex:1];
  unsigned long v = [hex length] == 6 ? strtoul([hex UTF8String], NULL, 16) : 0x3A6EA5;
  CGFloat r = (v >> 16 & 255) / 255.0, g = (v >> 8 & 255) / 255.0, b = (v & 255) / 255.0, light = 0.3 * r + 0.6 * g + 0.1 * b;
  CGFloat by = light > 0.45 ? 0.45 / light : 1;
  return [UIColor colorWithRed:r * by green:g * by blue:b * by alpha:1];
}
static UILabel* label(CGFloat size, CGFloat weight, UIColor* c, NSInteger lines) {
  UILabel* l = [UILabel new];
  l.font = [UIFont systemFontOfSize:size weight:weight];
  if (c) l.textColor = c;
  l.numberOfLines = lines;
  return l;
}
/// Puts `v` at y, as high as its text needs; returns where it ends.
static CGFloat put(UIView* v, CGFloat x, CGFloat y, CGFloat w) {
  CGFloat h = [v sizeThatFits:(CGSize){w, 1e5}].height;
  v.frame = rect(x, y, w, h);
  return y + h;
}
static UIImageView* icon_view(CGFloat radius) {
  UIImageView* i = [UIImageView new];
  i.layer.cornerRadius = radius;
  i.layer.cornerCurve = @"continuous";
  i.clipsToBounds = YES;
  i.tintColor = [UIColor secondaryLabelColor];
  i.contentMode = 1;  // aspect fit
  return i;
}
static UIButton* pill(void) {
  UIButton* b = [UIButton buttonWithType:1];
  b.backgroundColor = [UIColor tertiarySystemFillColor];
  b.layer.cornerRadius = 15;
  [b titleLabel].font = [UIFont systemFontOfSize:15 weight:0.4];
  [b titleLabel].adjustsFontSizeToFitWidth = YES;
  b.contentEdgeInsets = (UIEdgeInsets){0, 12, 0, 12};
  return b;
}
/// As wide as its word needs, in every language.
static CGFloat pill_width(UIButton* b) {
  CGFloat w = [b sizeThatFits:(CGSize){1e5, 30}].width;
  return w < 80 ? 80 : w > 130 ? 130 : w;
}
static void sheet(UIViewController* from, UIViewController* page) {
  UINavigationController* n = [[UINavigationController alloc] initWithRootViewController:page];
  n.sheetPresentationController.detents = @[ [UISheetPresentationControllerDetent mediumDetent], [UISheetPresentationControllerDetent largeDetent] ];
  n.sheetPresentationController.prefersGrabberVisible = YES;
  [(from.presentedViewController ?: from) presentViewController:n animated:YES completion:nil];
}

// ---- An app in a list ----

@interface AppRow : UITableViewCell
@property(strong) NSDictionary* app;
@property(strong) UIImageView* icon;
@property(strong) UILabel *name, *note;
@property(strong) UIButton* get;
@end
@implementation AppRow
- (instancetype)initWithStyle:(NSInteger)s reuseIdentifier:(NSString*)r {
  if (!(self = [super initWithStyle:0 reuseIdentifier:r])) return nil;
  self.separatorInset = (UIEdgeInsets){0, 92, 0, 20};
  self.icon = icon_view(14);
  self.name = label(16, 0, nil, 1);
  self.note = label(13, 0, [UIColor secondaryLabelColor], 2);
  self.get = pill();
  [self.get addTarget:self action:@selector(press) forControlEvents:1 << 6];
  for (UIView* v in @[ self.icon, self.name, self.note, self.get ]) [self.contentView addSubview:v];
  [[NSNotificationCenter defaultCenter] addObserver:self selector:@selector(news) name:kJobs object:nil];
  return self;
}
- (void)layoutSubviews {
  [super layoutSubviews];
  CGSize b = self.contentView.bounds.size;
  CGFloat get = pill_width(self.get), w = b.width - 92 - get - 36, h = [self.note sizeThatFits:(CGSize){w, 1e5}].height, y = (b.height - 21 - h) / 2;
  self.icon.frame = rect(20, (b.height - 60) / 2, 60, 60);
  self.name.frame = rect(92, y, w, 20);
  self.note.frame = rect(92, y + 21, w, h);
  self.get.frame = rect(b.width - 20 - get, (b.height - 30) / 2, get, 30);
}
- (void)press { [store press:self.app]; }
- (void)news {
  if (!self.app) return;
  NSString* error = store.jobs[self.app[@"url"]][@"error"];
  [self.get setTitle:[store button:self.app] forState:0];
  self.note.text = error ?: self.app[@"short"];
  self.note.textColor = error ? [UIColor systemRedColor] : [UIColor secondaryLabelColor];
  [self setNeedsLayout];
}
- (void)show:(NSDictionary*)app {
  self.app = app;
  self.name.text = app[@"name"];
  [self news];
  self.icon.image = [UIImage systemImageNamed:@"app.dashed"];
  picture(app[@"icon"], ^(UIImage* i) { if (self.app == app) self.icon.image = i; });
}
@end

// ---- The page of an app, a sheet ----

@interface AppPage : UIViewController
@property(strong) NSDictionary* app;
@property(strong) UIScrollView *scroll, *shots;
@property(strong) UIImageView* icon;
@property(strong) UILabel *name, *note;
@property(strong) UIButton* get;
@property(strong) NSMutableArray *facts, *texts, *info;  // the strip of facts, headings and texts, the table at the end
@end
@implementation AppPage
- (void)viewDidLoad {
  [super viewDidLoad];
  NSDictionary* a = self.app;
  self.view.backgroundColor = [UIColor systemBackgroundColor];
  self.navigationItem.rightBarButtonItem = [[UIBarButtonItem alloc] initWithBarButtonSystemItem:24 target:self action:@selector(close)];
  if ([store installed:a]) self.navigationItem.leftBarButtonItem = [[UIBarButtonItem alloc] initWithImage:[UIImage systemImageNamed:@"arrow.clockwise"] style:0 target:self action:@selector(again)];
  self.scroll = [UIScrollView new];
  self.scroll.alwaysBounceVertical = YES;
  [self.view addSubview:self.scroll];
  self.icon = icon_view(26);
  self.icon.image = [UIImage systemImageNamed:@"app.dashed"];
  picture(a[@"icon"], ^(UIImage* i) { self.icon.image = i; });
  self.name = label(22, 0.4, nil, 2);
  self.name.text = a[@"name"];
  self.note = label(15, 0, [UIColor secondaryLabelColor], 3);
  self.get = pill();
  self.get.backgroundColor = [UIColor systemBlueColor];
  [self.get setTitleColor:[UIColor whiteColor] forState:0];
  [self.get addTarget:self action:@selector(press) forControlEvents:1 << 6];
  for (UIView* v in @[ self.icon, self.name, self.note, self.get ]) [self.scroll addSubview:v];

  self.facts = [NSMutableArray array];
  self.texts = [NSMutableArray array];
  self.info = [NSMutableArray array];
  [self fact:tr(@"Version") is:a[@"version"]];
  if (a[@"size"]) [self fact:tr(@"Size") is:a[@"size"]];
  if (a[@"min"]) [self fact:@"iOS" is:[a[@"min"] stringByAppendingString:@"+"]];
  [self fact:tr(@"Server") is:a[@"server"]];

  if ([a[@"shots"] count]) {
    self.shots = [UIScrollView new];
    self.shots.showsHorizontalScrollIndicator = NO;
    [self.scroll addSubview:self.shots];
    for (NSString* url in a[@"shots"]) {
      UIImageView* v = icon_view(18);
      v.backgroundColor = [UIColor tertiarySystemFillColor];
      [self.shots addSubview:v];
      __weak AppPage* page = self;
      picture(url, ^(UIImage* i) {
        v.image = i;
        [page.view setNeedsLayout];
      });
    }
  }
  if (a[@"new"]) [self heading:tr(@"What’s New") text:a[@"new"]];
  if ([a[@"text"] length]) [self heading:tr(@"Description") text:a[@"text"]];
  [self heading:tr(@"Information") text:nil];
  [self row:tr(@"Developer") is:a[@"by"]];
  [self row:tr(@"Server") is:a[@"server"]];
  [self row:tr(@"Download") is:[[NSURL URLWithString:a[@"url"]] host]];
  if (a[@"min"]) [self row:tr(@"Compatibility") is:[NSString stringWithFormat:tr(@"iOS %@ or later"), a[@"min"]]];
  [[NSNotificationCenter defaultCenter] addObserver:self selector:@selector(news) name:kJobs object:nil];
  [self news];
}
- (void)fact:(NSString*)what is:(NSString*)it {
  UILabel *k = label(11, 0.23, [UIColor secondaryLabelColor], 1), *v = label(17, 0.3, [UIColor secondaryLabelColor], 1);
  k.text = [what uppercaseString];
  v.text = it;
  k.textAlignment = v.textAlignment = 1;  // centre
  k.adjustsFontSizeToFitWidth = v.adjustsFontSizeToFitWidth = YES;
  for (UILabel* l in @[ k, v ]) [self.scroll addSubview:l], [self.facts addObject:l];
}
- (void)heading:(NSString*)h text:(NSString*)t {
  UILabel *a = label(20, 0.4, nil, 0), *b = label(15, 0, nil, 0);
  a.text = h;
  b.text = t;
  for (UILabel* l in @[ a, b ]) [self.scroll addSubview:l], [self.texts addObject:l];
}
- (void)row:(NSString*)what is:(NSString*)it {
  UILabel *k = label(14, 0, [UIColor secondaryLabelColor], 1), *v = label(14, 0, nil, 0);
  UIView* line = [UIView new];
  line.backgroundColor = [UIColor separatorColor];
  k.text = what;
  v.text = it;
  v.textAlignment = 2;  // right
  for (UIView* l in @[ k, v, line ]) [self.scroll addSubview:l], [self.info addObject:l];
}
- (void)news {
  NSString* error = store.jobs[self.app[@"url"]][@"error"];
  [self.get setTitle:[store button:self.app] forState:0];
  self.note.text = error ?: self.app[@"short"];
  self.note.textColor = error ? [UIColor systemRedColor] : [UIColor secondaryLabelColor];
  [self.view setNeedsLayout];
}
- (void)viewDidLayoutSubviews {
  [super viewDidLayoutSubviews];
  CGSize b = self.view.bounds.size;
  self.scroll.frame = rect(0, 0, b.width, b.height);
  CGFloat w = b.width - 40, y = 8, x = 0;
  self.icon.frame = rect(20, y, 118, 118);
  put(self.note, 154, put(self.name, 154, y, b.width - 174) + 2, b.width - 174);
  self.get.frame = rect(154, y + 88, pill_width(self.get), 30);
  y += 118 + 20;
  CGFloat each = w / ([self.facts count] / 2);
  for (NSUInteger i = 0; i < [self.facts count]; i++) [self.facts[i] setFrame:rect(20 + each * (i / 2) + 4, y + (i % 2 ? 18 : 0), each - 8, i % 2 ? 24 : 16)];
  y += 62;
  if (self.shots) {
    CGFloat h = 380;
    self.shots.frame = rect(0, y, b.width, h);
    x = 20;
    for (UIImageView* v in [self.shots subviews]) {
      if (![v isKindOfClass:[UIImageView class]]) continue;
      CGSize s = v.image ? v.image.size : (CGSize){390, 844};
      CGFloat wide = s.height > 0 ? h * s.width / s.height : 175;
      if (wide > w) wide = w;
      v.frame = rect(x, 0, wide, h);
      x += wide + 12;
    }
    self.shots.contentSize = (CGSize){x + 8, h};
    y += h + 24;
  }
  for (NSUInteger i = 0; i < [self.texts count]; i += 2) y = put(self.texts[i + 1], 20, put(self.texts[i], 20, y, w) + 8, w) + 24;
  y -= 16;
  for (NSUInteger i = 0; i < [self.info count]; i += 3) {
    [self.info[i] setFrame:rect(20, y + 12, w * 0.4, 18)];
    CGFloat h = [self.info[i + 1] sizeThatFits:(CGSize){w * 0.6, 1e5}].height;
    [self.info[i + 1] setFrame:rect(20 + w * 0.4, y + 12, w * 0.6, h)];
    y += (h > 18 ? h : 18) + 24;
    [self.info[i + 2] setFrame:rect(20, y, w, 0.5)];
  }
  self.scroll.contentSize = (CGSize){b.width, y + 40};
}
- (void)press { [store press:self.app]; }
- (void)close { [self dismissViewControllerAnimated:YES completion:nil]; }
- (void)again { if (!store.jobs[self.app[@"url"]]) [store get:self.app]; }
@end

// ---- Lists of apps: of all servers, of one, the installed ones, the found ones ----

@interface ListPage : UITableViewController
@property(strong) NSArray* shown;  // of {name, apps}
@property(copy) NSString* empty;   // what stands there without any
@property NSUInteger most;         // apps of a section, before "See All"
@end
@implementation ListPage
- (void)viewDidLoad {
  [super viewDidLoad];
  self.tableView.keyboardDismissMode = 1;
  NSNotificationCenter* c = [NSNotificationCenter defaultCenter];
  [c addObserver:self selector:@selector(fill) name:kServers object:nil];
  [c addObserver:self selector:@selector(fill) name:@"UIApplicationDidBecomeActiveNotification" object:nil];  // one may have been removed
  UIRefreshControl* r = [UIRefreshControl new];
  [r addTarget:self action:@selector(reload) forControlEvents:1 << 12];
  self.refreshControl = r;
  [self fill];
}
- (void)reload {
  [store reload];
  [self.refreshControl endRefreshing];
}
- (NSArray*)sections { return self.shown; }
- (void)fill {
  self.shown = [self sections];
  UILabel* none = label(17, 0, [UIColor secondaryLabelColor], 0);
  none.textAlignment = 1;
  none.text = [store waiting] ? tr(@"Connecting…") : self.empty;
  self.tableView.backgroundView = [self.shown count] ? nil : none;
  [self.tableView reloadData];
}
- (NSInteger)numberOfSectionsInTableView:(UITableView*)t { return [self.shown count]; }
- (NSInteger)tableView:(UITableView*)t numberOfRowsInSection:(NSInteger)s {
  NSUInteger n = [self.shown[s][@"apps"] count];
  return self.most && n > self.most ? self.most : n;
}
- (CGFloat)tableView:(UITableView*)t heightForRowAtIndexPath:(NSIndexPath*)p { return 84; }
- (CGFloat)tableView:(UITableView*)t heightForHeaderInSection:(NSInteger)s { return self.shown[s][@"name"] ? 48 : 0; }
- (UIView*)tableView:(UITableView*)t viewForHeaderInSection:(NSInteger)s {
  NSString* name = self.shown[s][@"name"];
  if (!name) return nil;
  CGFloat w = [t bounds].size.width;
  UIView* v = [[UIView alloc] initWithFrame:rect(0, 0, w, 48)];
  v.backgroundColor = [UIColor systemBackgroundColor];
  UILabel* l = label(22, 0.4, nil, 1);
  l.text = name;
  l.frame = rect(20, 10, w - 150, 30);
  l.adjustsFontSizeToFitWidth = YES;
  [v addSubview:l];
  if (self.most && [self.shown[s][@"apps"] count] > self.most) {
    UIButton* b = [UIButton buttonWithType:1];
    [b setTitle:tr(@"See All") forState:0];
    [b titleLabel].font = [UIFont systemFontOfSize:17];
    [b titleLabel].adjustsFontSizeToFitWidth = YES;
    b.contentHorizontalAlignment = 2;  // right
    b.frame = rect(w - 125, 10, 105, 30);
    b.autoresizingMask = 1;  // stays at the right
    b.tag = s;
    [b addTarget:self action:@selector(all:) forControlEvents:1 << 6];
    [v addSubview:b];
  }
  return v;
}
- (void)all:(UIButton*)b { [self open:self.shown[b.tag]]; }
- (void)open:(NSDictionary*)section {
  ListPage* p = [[ListPage alloc] initWithStyle:0];
  p.title = section[@"name"];
  p.shown = @[ @{@"apps" : section[@"apps"]} ];
  [self.navigationController pushViewController:p animated:YES];
}
- (UITableViewCell*)tableView:(UITableView*)t cellForRowAtIndexPath:(NSIndexPath*)p {
  AppRow* c = [t dequeueReusableCellWithIdentifier:@"app"] ?: [[AppRow alloc] initWithStyle:0 reuseIdentifier:@"app"];
  [c show:self.shown[[p section]][@"apps"][[p row]]];
  return c;
}
- (void)tableView:(UITableView*)t didSelectRowAtIndexPath:(NSIndexPath*)p {
  [t deselectRowAtIndexPath:p animated:YES];
  NSDictionary* app = self.shown[[p section]][@"apps"][[p row]];
  if (app[@"site"]) return [store press:app];
  AppPage* a = [AppPage new];
  a.app = app;
  sheet(self, a);
}
@end

@interface AppsPage : ListPage
@end
@implementation AppsPage
- (NSArray*)sections { return [store sections:nil]; }
@end

@interface UpdatesPage : ListPage
@end
@implementation UpdatesPage
- (NSArray*)sections {
  NSMutableArray *old = [NSMutableArray array], *rest = [NSMutableArray array], *all = [NSMutableArray array];
  for (NSDictionary* s in store.servers) for (NSDictionary* a in s[@"apps"]) if ([store have:a] && [store installed:a]) [([store outdated:a] ? old : rest) addObject:a];
  if ([old count]) [all addObject:@{@"name" : tr(@"Available"), @"apps" : old}];
  if ([rest count]) [all addObject:@{@"name" : tr(@"Installed"), @"apps" : rest}];
  self.navigationController.tabBarItem.badgeValue = [old count] ? [NSString stringWithFormat:@"%lu", [old count]] : nil;
  return all;
}
@end

@interface SearchPage : ListPage
@property(copy) NSString* wanted;
@end
@implementation SearchPage
- (void)viewDidLoad {
  UISearchController* s = [[UISearchController alloc] initWithSearchResultsController:nil];
  s.searchResultsUpdater = self;
  s.obscuresBackgroundDuringPresentation = NO;
  s.searchBar.placeholder = tr(@"Apps on all servers");
  self.navigationItem.searchController = s;
  self.navigationItem.hidesSearchBarWhenScrolling = NO;
  [super viewDidLoad];
}
- (void)updateSearchResultsForSearchController:(UISearchController*)c {
  if ([c.searchBar.text ?: @"" isEqualToString:self.wanted ?: @""]) return;
  self.wanted = c.searchBar.text;
  [self fill];
}
- (NSArray*)sections {
  NSMutableArray* found = [NSMutableArray array];
  BOOL some = [self.wanted length] > 0;
  for (NSDictionary* s in [store sections:some ? self.wanted : nil]) {
    if (some) for (NSDictionary* a in s[@"apps"]) [found addObject:a];
    else [found addObject:[s[@"apps"] firstObject]];
  }
  return ![found count] ? @[] : some ? @[ @{@"apps" : found} ] : @[ @{@"name" : tr(@"Suggested"), @"apps" : found} ];
}
@end

// ---- Today: an app a day and the servers' news ----

@interface Card : UITableViewCell
@property(strong) NSDictionary* story;
@property(strong) UIView* card;
@property(strong) UIImageView *art, *icon;
@property(strong) UILabel *small, *big, *note;
@end
@implementation Card
- (instancetype)initWithStyle:(NSInteger)s reuseIdentifier:(NSString*)r {
  if (!(self = [super initWithStyle:0 reuseIdentifier:r])) return nil;
  self.selectionStyle = 0;
  self.card = [UIView new];
  self.card.layer.cornerRadius = 18;
  self.card.layer.cornerCurve = @"continuous";
  self.card.clipsToBounds = YES;
  self.art = [UIImageView new];
  self.art.contentMode = 2;  // fills
  self.art.clipsToBounds = YES;
  self.icon = icon_view(30);
  self.small = label(13, 0.3, [[UIColor whiteColor] colorWithAlphaComponent:0.8], 1);
  self.big = label(26, 0.4, [UIColor whiteColor], 2);
  self.note = label(15, 0, [[UIColor whiteColor] colorWithAlphaComponent:0.9], 3);
  [self.contentView addSubview:self.card];
  for (UIView* v in @[ self.art, self.icon, self.small, self.big, self.note ]) [self.card addSubview:v];
  return self;
}
- (void)layoutSubviews {
  [super layoutSubviews];
  CGSize b = self.contentView.bounds.size;
  CGFloat w = b.width - 40, h = b.height - 20;
  self.card.frame = rect(20, 10, w, h);
  CGFloat text = w - 40, notes = [self.note sizeThatFits:(CGSize){text, 1e5}].height, title = [self.big sizeThatFits:(CGSize){text, 1e5}].height;
  self.note.frame = rect(20, h - 18 - notes, text, notes);
  self.big.frame = rect(20, h - 18 - notes - 4 - title, text, title);
  CGFloat y = h - 18 - notes - 4 - title - 20;
  self.small.frame = rect(20, y, text, 16);
  self.art.frame = rect(0, 0, w, y - 12);
  self.icon.frame = rect((w - 132) / 2, (y - 132) / 2, 132, 132);
}
- (void)show:(NSDictionary*)n {
  self.story = n;
  self.card.backgroundColor = colour(n[@"tint"]);
  self.small.text = [n[@"small"] uppercaseString];
  self.big.text = n[@"title"];
  self.note.text = n[@"text"];
  self.art.image = self.icon.image = nil;
  picture(n[@"image"], ^(UIImage* i) { if (self.story == n) self.art.image = i; });
  picture(n[@"icon"], ^(UIImage* i) { if (self.story == n) self.icon.image = i; });
  [self setNeedsLayout];
}
@end

@interface TodayPage : ListPage
@end
@implementation TodayPage
- (void)viewDidLoad {
  [super viewDidLoad];
  self.tableView.separatorStyle = 0;
}
/// One section, whose "apps" are the cards.
- (NSArray*)sections {
  NSMutableArray *cards = [NSMutableArray array], *news = [NSMutableArray array], *apps = [NSMutableArray array];
  for (NSDictionary* s in [store sections:nil]) for (NSDictionary* a in s[@"apps"]) if (a[@"icon"] && !a[@"site"]) [apps addObject:a];
  if ([apps count]) {
    NSDictionary* a = apps[(NSUInteger)([[NSDate date] timeIntervalSince1970] / 86400) % [apps count]];
    [cards addObject:@{@"small" : tr(@"App of the day"), @"title" : a[@"name"], @"text" : a[@"short"], @"icon" : a[@"icon"], @"tint" : a[@"tint"] ?: @"", @"app" : a}];
  }
  for (NSDictionary* s in store.servers) for (NSDictionary* n in s[@"news"]) [news addObject:n];
  for (NSDictionary* n in [news sortedArrayUsingComparator:^NSInteger(NSDictionary* a, NSDictionary* b) { return [b[@"date"] compare:a[@"date"]]; }]) if ([cards count] < 20) [cards addObject:n];
  return [cards count] ? @[ @{@"apps" : cards} ] : @[];
}
- (CGFloat)tableView:(UITableView*)t heightForRowAtIndexPath:(NSIndexPath*)p {
  NSDictionary* n = self.shown[0][@"apps"][[p row]];
  return n[@"image"] || n[@"icon"] ? 420 : 210;
}
- (UITableViewCell*)tableView:(UITableView*)t cellForRowAtIndexPath:(NSIndexPath*)p {
  Card* c = [t dequeueReusableCellWithIdentifier:@"card"] ?: [[Card alloc] initWithStyle:0 reuseIdentifier:@"card"];
  [c show:self.shown[0][@"apps"][[p row]]];
  return c;
}
- (void)tableView:(UITableView*)t didSelectRowAtIndexPath:(NSIndexPath*)p {
  NSDictionary *n = self.shown[0][@"apps"][[p row]], *app = n[@"app"];
  for (NSDictionary* s in app ? @[] : store.servers) for (NSDictionary* a in s[@"apps"]) if (!app && [a[@"id"] isEqual:n[@"id"]]) app = a;
  if (app) {
    AppPage* a = [AppPage new];
    a.app = app;
    sheet(self, a);
  } else if (n[@"link"]) [[UIApplication sharedApplication] openURL:[NSURL URLWithString:n[@"link"]] options:@{} completionHandler:nil];
}
@end

// ---- The servers ----

@interface ServersPage : UITableViewController
@end
@implementation ServersPage
- (void)viewDidLoad {
  [super viewDidLoad];
  self.navigationItem.rightBarButtonItem = [[UIBarButtonItem alloc] initWithBarButtonSystemItem:4 target:self action:@selector(add)];
  [[NSNotificationCenter defaultCenter] addObserver:self.tableView selector:@selector(reloadData) name:kServers object:nil];
}
- (void)add { [self ask:nil]; }
- (void)say:(NSString*)what {
  UIAlertController* a = [UIAlertController alertControllerWithTitle:nil message:what preferredStyle:1];
  [a addAction:[UIAlertAction actionWithTitle:@"OK" style:0 handler:nil]];
  [(self.presentedViewController ?: self) presentViewController:a animated:YES completion:nil];
}
/// Asks for addresses; `known` came with a link of a website, which also needs a yes.
- (void)ask:(NSString*)known {
  UIAlertController* a = [UIAlertController alertControllerWithTitle:tr(@"Import Server") message:tr(@"The address of an AltStore source, or of an IPA to install. Several addresses: with a space between them.") preferredStyle:1];
  [a addTextFieldWithConfigurationHandler:^(UITextField* f) {
    f.text = known;
    f.placeholder = @"https://";
    f.keyboardType = 3;  // URL
    f.autocapitalizationType = 0;
    f.autocorrectionType = 1;  // no
  }];
  [a addAction:[UIAlertAction actionWithTitle:tr(@"Cancel") style:1 handler:nil]];
  __weak UIAlertController* weak = a;
  [a addAction:[UIAlertAction actionWithTitle:tr(@"Add") style:0 handler:^(UIAlertAction* x) {
    NSString* wrong = nil;
    for (NSString* u in [[[weak textFields] firstObject].text componentsSeparatedByCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]]) if ([u length]) wrong = [store import:u] ?: wrong;
    if (wrong) [self say:wrong];
  }]];
  [(self.tabBarController.presentedViewController ?: self) presentViewController:a animated:YES completion:nil];
}
- (NSInteger)tableView:(UITableView*)t numberOfRowsInSection:(NSInteger)s { return [store.servers count]; }
- (NSString*)tableView:(UITableView*)t titleForHeaderInSection:(NSInteger)s {
  NSUInteger on = 0;
  for (NSDictionary* s in store.servers) on += s[@"on"] != nil;
  return [NSString stringWithFormat:tr(@"Connected to %1$lu of %2$lu servers"), on, [store.servers count]];
}
- (NSString*)tableView:(UITableView*)t titleForFooterInSection:(NSInteger)s { return tr(@"Any AltStore source can be added with +. Swipe a server to remove it. The apps belong to their makers."); }
- (UITableViewCell*)tableView:(UITableView*)t cellForRowAtIndexPath:(NSIndexPath*)p {
  UITableViewCell* c = [t dequeueReusableCellWithIdentifier:@"server"] ?: [[UITableViewCell alloc] initWithStyle:3 reuseIdentifier:@"server"];
  NSDictionary* s = store.servers[[p row]];
  c.accessoryType = [s[@"apps"] count] ? 1 : 0;
  c.textLabel.text = s[@"name"];
  c.detailTextLabel.numberOfLines = 0;
  c.detailTextLabel.textColor = [UIColor secondaryLabelColor];
  c.detailTextLabel.text = [NSString stringWithFormat:@"%@\n%@", [[NSURL URLWithString:s[@"url"]] host], s[@"state"]];
  c.imageView.image = [UIImage systemImageNamed:s[@"on"] ? @"checkmark.circle.fill" : s[@"wait"] ? @"ellipsis.circle" : @"xmark.circle.fill"];
  c.imageView.tintColor = s[@"on"] ? [UIColor systemGreenColor] : s[@"wait"] ? [UIColor secondaryLabelColor] : [UIColor systemRedColor];
  return c;
}
- (void)tableView:(UITableView*)t didSelectRowAtIndexPath:(NSIndexPath*)p {
  [t deselectRowAtIndexPath:p animated:YES];
  NSDictionary* s = store.servers[[p row]];
  if (![s[@"apps"] count]) return;
  ListPage* l = [[ListPage alloc] initWithStyle:0];
  l.title = s[@"name"];
  l.shown = @[ @{@"apps" : s[@"apps"]} ];
  [self.navigationController pushViewController:l animated:YES];
}
- (void)tableView:(UITableView*)t commitEditingStyle:(NSInteger)e forRowAtIndexPath:(NSIndexPath*)p {
  [store.servers removeObjectAtIndex:[p row]];
  [store save];
}
@end

// ---- The first start ----

@interface Welcome : UIViewController
@property(strong) UIScrollView* scroll;
@property(strong) UILabel *head, *privacy;
@property(strong) UIImageView* hands;
@property(strong) NSMutableArray* points;  // picture, heading and text of each
@property(strong) UIButton* go;
@end
@implementation Welcome
- (void)viewDidLoad {
  [super viewDidLoad];
  self.view.backgroundColor = [UIColor systemBackgroundColor];
  self.modalInPresentation = YES;
  self.scroll = [UIScrollView new];
  [self.view addSubview:self.scroll];
  self.head = label(34, 0.4, nil, 0);
  self.head.textAlignment = 1;
  self.head.text = tr(@"Welcome to Androi Store");
  [self.scroll addSubview:self.head];
  self.points = [NSMutableArray array];
  [self point:@"server.rack" head:tr(@"Many Servers, One Store") text:tr(@"Apps come from AltStore sources. See which are connected, and import your own.")];
  [self point:@"arrow.down.circle" head:tr(@"Installs by Itself") text:tr(@"Tap GET: the app is downloaded and installed without more questions.")];
  [self point:@"bell.badge" head:tr(@"Notifications") text:tr(@"Next, iOS asks whether Androi Store may tell you when an app is ready.")];
  self.hands = [[UIImageView alloc] initWithFrame:rect(0, 0, 30, 30)];
  self.hands.image = [UIImage systemImageNamed:@"hand.raised.fill"];
  self.hands.contentMode = 1;
  self.privacy = label(12, 0, [UIColor secondaryLabelColor], 0);
  self.privacy.textAlignment = 1;
  self.privacy.text = tr(@"Androi Store asks the servers for their lists directly, so they see your IP address. It needs no account and collects nothing.");
  self.go = [UIButton buttonWithType:1];
  self.go.backgroundColor = [UIColor systemBlueColor];
  self.go.layer.cornerRadius = 14;
  [self.go setTitleColor:[UIColor whiteColor] forState:0];
  [self.go titleLabel].font = [UIFont systemFontOfSize:17 weight:0.3];
  [self.go setTitle:tr(@"Continue") forState:0];
  [self.go addTarget:self action:@selector(next) forControlEvents:1 << 6];
  for (UIView* v in @[ self.hands, self.privacy, self.go ]) [self.view addSubview:v];
}
- (void)point:(NSString*)symbol head:(NSString*)h text:(NSString*)t {
  UIImageView* i = [UIImageView new];
  i.image = [UIImage systemImageNamed:symbol];
  i.contentMode = 1;
  UILabel *a = label(15, 0.3, nil, 0), *b = label(15, 0, [UIColor secondaryLabelColor], 0);
  a.text = h;
  b.text = t;
  for (UIView* v in @[ i, a, b ]) [self.scroll addSubview:v], [self.points addObject:v];
}
- (void)viewDidLayoutSubviews {
  [super viewDidLayoutSubviews];
  CGSize b = self.view.bounds.size;
  CGFloat bottom = b.height - self.view.safeAreaInsets.bottom - 24 - 50, w = b.width - 48;
  self.go.frame = rect(24, bottom, w, 50);
  CGFloat h = [self.privacy sizeThatFits:(CGSize){w, 1e5}].height;
  self.privacy.frame = rect(24, bottom - 16 - h, w, h);
  self.hands.frame = rect((b.width - 30) / 2, bottom - 16 - h - 38, 30, 30);
  self.scroll.frame = rect(0, 0, b.width, bottom - 16 - h - 50);
  CGFloat y = put(self.head, 32, 72, b.width - 64) + 44;
  for (NSUInteger i = 0; i < [self.points count]; i += 3) {
    [self.points[i] setFrame:rect(32, y + 2, 40, 40)];
    y = put(self.points[i + 2], 90, put(self.points[i + 1], 90, y, b.width - 90 - 32) + 2, b.width - 90 - 32) + 28;
  }
  self.scroll.contentSize = (CGSize){b.width, y};
}
- (void)next {
  self.go.enabled = NO;  // iOS's question comes once
  [[UNUserNotificationCenter currentNotificationCenter] requestAuthorizationWithOptions:7 completionHandler:^(BOOL yes, NSError* e) {
    on_main(^{
      [[NSUserDefaults standardUserDefaults] setObject:@"1" forKey:@"welcomed"];
      [self dismissViewControllerAnimated:YES completion:nil];
    });
  }];
}
@end

@interface StoreApp : NSObject
@property(strong) UIWindow* window;
@property(strong) UITabBarController* tabs;
@property(strong) ServersPage* servers;
@end
@implementation StoreApp
- (BOOL)application:(UIApplication*)a didFinishLaunchingWithOptions:(NSDictionary*)o {
  store = [Store new];
  ListPage *today = [[TodayPage alloc] initWithStyle:0], *apps = [[AppsPage alloc] initWithStyle:0], *updates = [[UpdatesPage alloc] initWithStyle:0], *search = [[SearchPage alloc] initWithStyle:0];
  self.servers = [[ServersPage alloc] initWithStyle:2];
  apps.most = 3;
  today.empty = apps.empty = tr(@"No server answers");
  updates.empty = tr(@"Apps from Androi Store and their updates stand here");
  search.empty = tr(@"Nothing found");
  NSArray* pages = @[ today, apps, updates, self.servers, search ];
  NSArray* names = @[ tr(@"Today"), tr(@"Apps"), tr(@"Updates"), tr(@"Servers"), tr(@"Search") ];
  NSArray* symbols = @[ @"doc.text.image", @"square.stack.3d.up.fill", @"arrow.down.app.fill", @"server.rack", @"magnifyingglass" ];
  NSMutableArray* all = [NSMutableArray array];
  for (NSUInteger i = 0; i < [pages count]; i++) {
    UIViewController* p = pages[i];
    p.navigationItem.title = names[i];
    UINavigationController* n = [[UINavigationController alloc] initWithRootViewController:p];
    [n navigationBar].prefersLargeTitles = YES;
    n.tabBarItem = [[UITabBarItem alloc] initWithTitle:names[i] image:[UIImage systemImageNamed:symbols[i]] tag:i];
    [all addObject:n];
  }
  self.tabs = [UITabBarController new];
  self.tabs.viewControllers = all;
  self.window = [[UIWindow alloc] initWithFrame:[[UIScreen mainScreen] bounds]];
  self.window.rootViewController = self.tabs;
  [self.window makeKeyAndVisible];
  (void)updates.view;  // so that its number shows before it is opened
  if (![[NSUserDefaults standardUserDefaults] stringForKey:@"welcomed"]) [self.tabs presentViewController:[Welcome new] animated:NO completion:nil];
  return YES;
}
/// "Add to AltStore" on a website: altstore://source?url=...
- (BOOL)application:(UIApplication*)a openURL:(NSURL*)u options:(NSDictionary*)o {
  self.tabs.selectedIndex = 3;
  [self.servers ask:address([u absoluteString]) ?: [u absoluteString]];
  return YES;
}
@end

int main(int argc, char** argv) {
  @autoreleasepool { return UIApplicationMain(argc, argv, nil, @"StoreApp"); }
}
