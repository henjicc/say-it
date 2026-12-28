// 原生插件浏览器登录桥接（WKWebView + WKHTTPCookieStore，无 Tauri 依赖，供 sayit-sdk-host 独立编译链接）
// WebKit 框架按需 dlopen 延迟加载，不直接依赖静态符号，仅链接 AppKit 与 Foundation。

#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#import <WebKit/WebKit.h>
#import <dlfcn.h>
#import <pthread.h>
#import <stdbool.h>
#import <stdint.h>
#import <stdlib.h>
#import <string.h>

typedef void (*SayItSdkMacOnClosedFn)(void *ctx);
typedef void (*SayItSdkMacFreeCtxFn)(void *ctx);

static char *SayItSdkCopyString(NSString *value) {
    if (value == nil) {
        return NULL;
    }
    return strdup(value.UTF8String ?: "");
}

static void SayItSdkSetError(char **error, NSString *message) {
    if (error != NULL) {
        *error = SayItSdkCopyString(message ?: @"未知 macOS 原生错误");
    }
}

static char *SayItSdkCopyJSON(id value, char **error) {
    NSError *jsonError = nil;
    NSData *data = [NSJSONSerialization dataWithJSONObject:value options:0 error:&jsonError];
    if (data == nil) {
        SayItSdkSetError(error, [NSString stringWithFormat:@"编码原生结果失败：%@", jsonError.localizedDescription]);
        return NULL;
    }
    NSString *json = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    return SayItSdkCopyString(json);
}

static BOOL SayItSdkIsMainThread(void) {
    return NSThread.isMainThread || pthread_main_np() != 0;
}

static void SayItSdkRunOnMainThread(dispatch_block_t block) {
    if (block == nil) {
        return;
    }
    if (SayItSdkIsMainThread()) {
        block();
    } else {
        dispatch_sync(dispatch_get_main_queue(), block);
    }
}

static Class SayItSdkWebKitClass(NSString *className) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        dlopen("/System/Library/Frameworks/WebKit.framework/WebKit", RTLD_LAZY);
    });
    return NSClassFromString(className);
}

static void SayItSdkActivateSelfApp(void) {
    if (@available(macOS 14.0, *)) {
        [NSApp activate];
    } else {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
        [NSApp activateIgnoringOtherApps:YES];
#pragma clang diagnostic pop
    }
}

static BOOL SayItSdkHostMatchesRecordName(NSString *host, NSString *displayName) {
    NSString *h = [[host stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]] lowercaseString];
    NSString *d = [[displayName stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]] lowercaseString];
    if (h.length == 0 || d.length == 0) {
        return NO;
    }
    if ([h isEqualToString:d]) {
        return YES;
    }
    NSString *dotSuffix = [@"." stringByAppendingString:d];
    if ([h hasSuffix:dotSuffix]) {
        return YES;
    }
    NSString *dotHost = [@"." stringByAppendingString:h];
    return [d hasSuffix:dotHost];
}

@interface SayItSdkAsyncGate : NSObject
@property (nonatomic, strong) dispatch_semaphore_t sem;
@property (atomic, assign) BOOL completed;
- (void)signalOnce;
@end

@implementation SayItSdkAsyncGate {
    BOOL _signaled;
}

- (instancetype)init {
    self = [super init];
    if (self != nil) {
        _sem = dispatch_semaphore_create(0);
        _signaled = NO;
        _completed = NO;
    }
    return self;
}

- (void)signalOnce {
    BOOL shouldSignal = NO;
    @synchronized(self) {
        if (!_signaled) {
            _signaled = YES;
            shouldSignal = YES;
        }
    }
    if (shouldSignal) {
        self.completed = YES;
        dispatch_semaphore_signal(self.sem);
    }
}

@end

static BOOL SayItSdkWaitOnMainQueueAsync(
    NSTimeInterval timeoutSeconds,
    void (^work)(void (^done)(void))
) {
    SayItSdkAsyncGate *gate = [[SayItSdkAsyncGate alloc] init];
    void (^done)(void) = ^{
        [gate signalOnce];
    };
    if (SayItSdkIsMainThread()) {
        work(done);
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:timeoutSeconds];
        while (!gate.completed && [[NSDate date] compare:deadline] == NSOrderedAscending) {
            if (dispatch_semaphore_wait(gate.sem, DISPATCH_TIME_NOW) == 0) {
                break;
            }
            [[NSRunLoop currentRunLoop] runMode:NSDefaultRunLoopMode
                                     beforeDate:[NSDate dateWithTimeIntervalSinceNow:0.02]];
        }
        return gate.completed;
    }
    dispatch_async(dispatch_get_main_queue(), ^{
        work(done);
    });
    int64_t timeoutNs = (int64_t)(timeoutSeconds * (double)NSEC_PER_SEC);
    (void)dispatch_semaphore_wait(gate.sem, dispatch_time(DISPATCH_TIME_NOW, timeoutNs));
    return gate.completed;
}

static NSString *SayItSdkRegistrableDomain(NSString *host) {
    static NSSet<NSString *> *multiPartSuffixes = nil;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        multiPartSuffixes = [NSSet setWithArray:@[
            @"com.cn", @"net.cn", @"org.cn", @"gov.cn", @"edu.cn", @"ac.cn",
            @"co.uk", @"org.uk", @"ac.uk", @"co.jp", @"ne.jp", @"or.jp",
            @"com.au", @"com.hk", @"com.tw", @"com.sg", @"co.kr", @"com.br",
        ]];
    });
    NSString *lower = [[host stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]] lowercaseString];
    if (lower.length == 0) {
        return nil;
    }
    // IPv4 / IPv6 字面量仅允许精确匹配，不参与主域后缀推导。
    if ([lower hasPrefix:@"["] || [lower containsString:@":"]) {
        return nil;
    }
    NSCharacterSet *nonDigits = [[NSCharacterSet decimalDigitCharacterSet] invertedSet];
    NSMutableArray<NSString *> *parts = [NSMutableArray array];
    BOOL allDigits = YES;
    for (NSString *part in [lower componentsSeparatedByString:@"."]) {
        if (part.length == 0) {
            continue;
        }
        [parts addObject:part];
        if ([part rangeOfCharacterFromSet:nonDigits].location != NSNotFound) {
            allDigits = NO;
        }
    }
    if (parts.count < 2 || allDigits) {
        return nil;
    }
    NSString *lastTwo = [NSString stringWithFormat:@"%@.%@", parts[parts.count - 2], parts[parts.count - 1]];
    if ([multiPartSuffixes containsObject:lastTwo]) {
        if (parts.count >= 3) {
            return [NSString stringWithFormat:@"%@.%@", parts[parts.count - 3], lastTwo];
        }
        return nil;
    }
    return lastTwo;
}

static BOOL SayItSdkHostMatchesAllowed(NSString *host, NSArray<NSString *> *allowedHosts) {
    NSString *lowerHost = [[host stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]] lowercaseString];
    if ([lowerHost hasPrefix:@"."]) {
        lowerHost = [lowerHost substringFromIndex:1];
    }
    if (lowerHost.length == 0) {
        return NO;
    }
    for (NSString *rawAllowed in allowedHosts) {
        NSString *allowed = [[rawAllowed stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]] lowercaseString];
        if (allowed.length == 0) {
            continue;
        }
        if ([lowerHost isEqualToString:allowed]) {
            return YES;
        }
        // 允许同主域下的根域与 OAuth/SSO 子域（如 login.example.com <-> example.com / auth.example.com）。
        NSString *root = SayItSdkRegistrableDomain(allowed);
        if (root == nil) {
            continue;
        }
        if ([lowerHost isEqualToString:root] || [lowerHost hasSuffix:[@"." stringByAppendingString:root]]) {
            return YES;
        }
    }
    return NO;
}

static BOOL SayItSdkIsNavigationAllowed(NSURL *url, NSArray<NSString *> *allowedHosts) {
    if (url == nil) {
        return NO;
    }
    NSString *scheme = [url.scheme lowercaseString];
    if ([scheme isEqualToString:@"about"]) {
        return [url.resourceSpecifier isEqualToString:@"blank"];
    }
    if (![scheme isEqualToString:@"https"]) {
        return NO;
    }
    NSString *host = url.host;
    if (host == nil || host.length == 0) {
        return NO;
    }
    return SayItSdkHostMatchesAllowed(host, allowedHosts);
}

static BOOL SayItSdkCookieMatchesURL(NSHTTPCookie *cookie, NSURL *url, NSDate *now) {
    if (cookie == nil || url == nil) {
        return NO;
    }
    if (cookie.expiresDate != nil && [cookie.expiresDate compare:now] == NSOrderedAscending) {
        return NO;
    }
    NSString *scheme = [url.scheme lowercaseString];
    if (cookie.isSecure && ![scheme isEqualToString:@"https"]) {
        return NO;
    }
    NSString *targetHost = [url.host lowercaseString];
    NSString *cookieDomain = [cookie.domain lowercaseString];
    if (targetHost.length == 0 || cookieDomain.length == 0) {
        return NO;
    }
    BOOL domainMatches = NO;
    if ([cookieDomain hasPrefix:@"."]) {
        NSString *bare = [cookieDomain substringFromIndex:1];
        domainMatches = [targetHost isEqualToString:bare] || [targetHost hasSuffix:cookieDomain];
    } else {
        NSString *dotted = [@"." stringByAppendingString:cookieDomain];
        domainMatches = [targetHost isEqualToString:cookieDomain] || [targetHost hasSuffix:dotted];
    }
    if (!domainMatches) {
        return NO;
    }
    NSString *targetPath = url.path.length > 0 ? url.path : @"/";
    NSString *cookiePath = cookie.path.length > 0 ? cookie.path : @"/";
    if ([targetPath isEqualToString:cookiePath]) {
        return YES;
    }
    if ([cookiePath hasSuffix:@"/"]) {
        return [targetPath hasPrefix:cookiePath];
    }
    return [targetPath hasPrefix:cookiePath]
        && targetPath.length > cookiePath.length
        && [targetPath characterAtIndex:cookiePath.length] == '/';
}

static NSArray<NSString *> *SayItSdkParseStringArrayJSON(const char *jsonText, char **out_err) {
    if (jsonText == NULL || jsonText[0] == '\0') {
        return @[];
    }
    NSData *data = [NSData dataWithBytes:jsonText length:strlen(jsonText)];
    NSError *parseError = nil;
    id parsed = [NSJSONSerialization JSONObjectWithData:data options:0 error:&parseError];
    if (parseError != nil || ![parsed isKindOfClass:[NSArray class]]) {
        SayItSdkSetError(out_err, [NSString stringWithFormat:@"解析浏览器登录列表 JSON 失败：%@",
            parseError.localizedDescription ?: @"预期 JSON 字符串数组"]);
        return nil;
    }
    NSMutableArray<NSString *> *items = [NSMutableArray array];
    for (id elem in (NSArray *)parsed) {
        if ([elem isKindOfClass:[NSString class]]) {
            [items addObject:(NSString *)elem];
        }
    }
    return items;
}

@interface SayItSdkBrowserLoginController : NSObject <NSWindowDelegate, WKNavigationDelegate, WKUIDelegate>
@property (nonatomic, strong) NSWindow *window;
@property (nonatomic, strong) WKWebView *webView;
@property (nonatomic, strong) WKWebsiteDataStore *dataStore;
@property (nonatomic, assign) BOOL isolatedDataStore;
@property (nonatomic, copy) NSArray<NSString *> *allowedHosts;
@property (nonatomic, strong) SayItSdkAsyncGate *readyGate;
@property (atomic, assign) BOOL closed;
@property (nonatomic, assign) SayItSdkMacOnClosedFn onClosedFn;
@property (nonatomic, assign) SayItSdkMacFreeCtxFn freeCtxFn;
@property (nonatomic, assign) void *onClosedCtx;
- (void)fireOnClosedAsyncAndReleaseContext;
- (void)releaseOnClosedContextOnly;
@end

@implementation SayItSdkBrowserLoginController

- (instancetype)init {
    self = [super init];
    if (self != nil) {
        _readyGate = [[SayItSdkAsyncGate alloc] init];
        _closed = NO;
        _onClosedFn = NULL;
        _freeCtxFn = NULL;
        _onClosedCtx = NULL;
    }
    return self;
}

- (void)fireOnClosedAsyncAndReleaseContext {
    SayItSdkMacOnClosedFn cb = NULL;
    SayItSdkMacFreeCtxFn freeFn = NULL;
    void *ctx = NULL;
    @synchronized(self) {
        cb = _onClosedFn;
        freeFn = _freeCtxFn;
        ctx = _onClosedCtx;
        _onClosedFn = NULL;
        _freeCtxFn = NULL;
        _onClosedCtx = NULL;
    }
    if (cb != NULL && ctx != NULL) {
        // 异步切到后台队列执行关闭回调，避免回调内清理会话或获取会话锁时与主线程死锁。
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            cb(ctx);
            if (freeFn != NULL) {
                freeFn(ctx);
            }
        });
    } else if (freeFn != NULL && ctx != NULL) {
        freeFn(ctx);
    }
}

- (void)releaseOnClosedContextOnly {
    SayItSdkMacFreeCtxFn freeFn = NULL;
    void *ctx = NULL;
    @synchronized(self) {
        freeFn = _freeCtxFn;
        ctx = _onClosedCtx;
        _onClosedFn = NULL;
        _freeCtxFn = NULL;
        _onClosedCtx = NULL;
    }
    if (freeFn != NULL && ctx != NULL) {
        freeFn(ctx);
    }
}

- (void)dealloc {
    [self releaseOnClosedContextOnly];
}

- (void)webView:(WKWebView *)webView
    decidePolicyForNavigationAction:(WKNavigationAction *)navigationAction
                    decisionHandler:(void (^)(WKNavigationActionPolicy))decisionHandler {
    (void)webView;
    if (@available(macOS 11.3, *)) {
        if (navigationAction.shouldPerformDownload) {
            decisionHandler(WKNavigationActionPolicyCancel);
            return;
        }
    }
    NSURL *url = navigationAction.request.URL;
    BOOL allowed = SayItSdkIsNavigationAllowed(url, self.allowedHosts);
    decisionHandler(allowed ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
}

- (WKWebView *)webView:(WKWebView *)webView
    createWebViewWithConfiguration:(WKWebViewConfiguration *)configuration
               forNavigationAction:(WKNavigationAction *)navigationAction
                    windowFeatures:(WKWindowFeatures *)windowFeatures {
    (void)configuration;
    (void)windowFeatures;
    NSURL *url = navigationAction.request.URL;
    if (SayItSdkIsNavigationAllowed(url, self.allowedHosts)) {
        [webView loadRequest:navigationAction.request];
    }
    return nil;
}

- (void)webView:(WKWebView *)webView didFinishNavigation:(WKNavigation *)navigation {
    (void)webView;
    (void)navigation;
    [self.readyGate signalOnce];
}

- (void)webView:(WKWebView *)webView
    didFailNavigation:(WKNavigation *)navigation
            withError:(NSError *)error {
    (void)webView;
    (void)navigation;
    (void)error;
    [self.readyGate signalOnce];
}

- (void)webView:(WKWebView *)webView
    didFailProvisionalNavigation:(WKNavigation *)navigation
                       withError:(NSError *)error {
    (void)webView;
    (void)navigation;
    (void)error;
    [self.readyGate signalOnce];
}

- (void)windowWillClose:(NSNotification *)notification {
    (void)notification;
    self.closed = YES;
    self.webView.navigationDelegate = nil;
    self.webView.UIDelegate = nil;
    self.window.delegate = nil;
    self.webView = nil;
    self.window = nil;
    self.dataStore = nil;
    [self.readyGate signalOnce];
    [self fireOnClosedAsyncAndReleaseContext];
}

@end

void sayit_sdk_mac_free_string(char *value) {
    free(value);
}

void *sayit_sdk_mac_browser_login_open(
    const char *title,
    const char *login_url,
    const char *allowed_hosts_json,
    const char *user_agent,
    const char *init_script,
    const char *data_store_uuid,
    bool visible,
    SayItSdkMacOnClosedFn on_closed,
    SayItSdkMacFreeCtxFn free_ctx,
    void *on_closed_ctx,
    char **out_err
) {
    @autoreleasepool {
        // 任何提前失败路径都负责释放 Rust 传入的 on_closed_ctx，避免泄漏。
        void (^releaseUnusedCtx)(void) = ^{
            if (on_closed_ctx != NULL && free_ctx != NULL) {
                free_ctx(on_closed_ctx);
            }
        };
        if (out_err != NULL) {
            *out_err = NULL;
        }
        if (login_url == NULL || login_url[0] == '\0') {
            releaseUnusedCtx();
            SayItSdkSetError(out_err, @"插件登录地址为空");
            return NULL;
        }
        NSString *nsUrl = [[NSString alloc] initWithUTF8String:login_url];
        NSURL *url = (nsUrl != nil) ? [NSURL URLWithString:nsUrl] : nil;
        if (url == nil) {
            releaseUnusedCtx();
            SayItSdkSetError(out_err, @"插件登录地址非法");
            return NULL;
        }
        NSArray<NSString *> *allowedHosts = SayItSdkParseStringArrayJSON(allowed_hosts_json, out_err);
        if (allowedHosts == nil) {
            releaseUnusedCtx();
            return NULL;
        }
        if (!SayItSdkIsNavigationAllowed(url, allowedHosts)) {
            releaseUnusedCtx();
            SayItSdkSetError(out_err, @"插件登录地址不在允许的 HTTPS 域名白名单内");
            return NULL;
        }
        NSString *nsTitle = (title != NULL && title[0] != '\0')
            ? [[NSString alloc] initWithUTF8String:title]
            : nil;
        if (nsTitle.length == 0) {
            nsTitle = @"供应商登录";
        }
        NSString *nsUserAgent = (user_agent != NULL && user_agent[0] != '\0')
            ? [[NSString alloc] initWithUTF8String:user_agent]
            : nil;
        NSString *nsInitScript = (init_script != NULL && init_script[0] != '\0')
            ? [[NSString alloc] initWithUTF8String:init_script]
            : nil;
        NSUUID *storeIdentifier = nil;
        if (data_store_uuid != NULL && data_store_uuid[0] != '\0') {
            NSString *nsStoreUuid = [[NSString alloc] initWithUTF8String:data_store_uuid];
            storeIdentifier = (nsStoreUuid.length > 0)
                ? [[NSUUID alloc] initWithUUIDString:nsStoreUuid]
                : nil;
            if (storeIdentifier == nil) {
                releaseUnusedCtx();
                SayItSdkSetError(out_err, @"插件独立数据存储标识符 UUID 非法");
                return NULL;
            }
        }

        __block SayItSdkBrowserLoginController *controller = nil;
        __block NSString *openError = nil;
        SayItSdkRunOnMainThread(^{
            (void)[NSApplication sharedApplication];
            Class configClass = SayItSdkWebKitClass(@"WKWebViewConfiguration");
            Class dataStoreClass = SayItSdkWebKitClass(@"WKWebsiteDataStore");
            Class webViewClass = SayItSdkWebKitClass(@"WKWebView");
            Class userScriptClass = SayItSdkWebKitClass(@"WKUserScript");
            if (configClass == nil || dataStoreClass == nil || webViewClass == nil || userScriptClass == nil) {
                openError = @"加载 macOS WebKit 框架失败";
                return;
            }
            WKWebViewConfiguration *config = [[configClass alloc] init];
            WKWebsiteDataStore *dataStore = nil;
            BOOL isolated = NO;
            if (@available(macOS 14.0, *)) {
                if (storeIdentifier != nil
                    && [dataStoreClass respondsToSelector:@selector(dataStoreForIdentifier:)]) {
                    dataStore = [dataStoreClass dataStoreForIdentifier:storeIdentifier];
                    isolated = (dataStore != nil);
                }
            }
            if (dataStore == nil) {
                dataStore = [dataStoreClass defaultDataStore];
            }
            config.websiteDataStore = dataStore;
            if (nsInitScript.length > 0) {
                WKUserScript *script = [[userScriptClass alloc]
                    initWithSource:nsInitScript
                     injectionTime:WKUserScriptInjectionTimeAtDocumentStart
                  forMainFrameOnly:NO];
                [config.userContentController addUserScript:script];
            }
            NSRect frame = NSMakeRect(0.0, 0.0, 1200.0, 860.0);
            WKWebView *webView = [[webViewClass alloc] initWithFrame:frame configuration:config];
            webView.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
            if (nsUserAgent.length > 0) {
                webView.customUserAgent = nsUserAgent;
            }
            NSWindowStyleMask style = NSWindowStyleMaskTitled
                | NSWindowStyleMaskClosable
                | NSWindowStyleMaskMiniaturizable
                | NSWindowStyleMaskResizable;
            NSWindow *window = [[NSWindow alloc] initWithContentRect:frame
                                                           styleMask:style
                                                             backing:NSBackingStoreBuffered
                                                               defer:NO];
            window.releasedWhenClosed = NO;
            window.title = nsTitle;
            window.contentView = webView;

            SayItSdkBrowserLoginController *created = [[SayItSdkBrowserLoginController alloc] init];
            created.window = window;
            created.webView = webView;
            created.dataStore = dataStore;
            created.isolatedDataStore = isolated;
            created.allowedHosts = allowedHosts;
            created.onClosedFn = on_closed;
            created.freeCtxFn = free_ctx;
            created.onClosedCtx = on_closed_ctx;
            window.delegate = created;
            webView.navigationDelegate = created;
            webView.UIDelegate = created;

            [window center];
            [webView loadRequest:[NSURLRequest requestWithURL:url]];
            if (visible) {
                [window makeKeyAndOrderFront:nil];
                SayItSdkActivateSelfApp();
            } else {
                [window orderOut:nil];
            }
            controller = created;
        });

        if (controller == nil) {
            releaseUnusedCtx();
            SayItSdkSetError(out_err, openError ?: @"初始化 macOS 插件登录窗口失败");
            return NULL;
        }
        return (__bridge_retained void *)controller;
    }
}

void sayit_sdk_mac_browser_login_focus(void *handle) {
    if (handle == NULL) {
        return;
    }
    @autoreleasepool {
        SayItSdkBrowserLoginController *controller = (__bridge SayItSdkBrowserLoginController *)handle;
        SayItSdkRunOnMainThread(^{
            if (controller.closed || controller.window == nil) {
                return;
            }
            if ([controller.window isMiniaturized]) {
                [controller.window deminiaturize:nil];
            }
            [controller.window makeKeyAndOrderFront:nil];
            SayItSdkActivateSelfApp();
        });
    }
}

bool sayit_sdk_mac_browser_login_wait_ready(void *handle, uint64_t timeout_ms, char **out_err) {
    @autoreleasepool {
        if (out_err != NULL) {
            *out_err = NULL;
        }
        if (handle == NULL) {
            SayItSdkSetError(out_err, @"登录窗口已关闭，请重新打开登录窗口");
            return false;
        }
        SayItSdkBrowserLoginController *controller = (__bridge SayItSdkBrowserLoginController *)handle;
        if (controller.closed) {
            SayItSdkSetError(out_err, @"登录窗口已关闭，请重新打开登录窗口");
            return false;
        }
        if (!controller.readyGate.completed) {
            uint64_t clampedMs = timeout_ms > 300000 ? 300000 : timeout_ms;
            NSTimeInterval seconds = (double)clampedMs / 1000.0;
            if (SayItSdkIsMainThread()) {
                NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:seconds];
                while (!controller.readyGate.completed
                       && !controller.closed
                       && [[NSDate date] compare:deadline] == NSOrderedAscending) {
                    if (dispatch_semaphore_wait(controller.readyGate.sem, DISPATCH_TIME_NOW) == 0) {
                        dispatch_semaphore_signal(controller.readyGate.sem);
                        break;
                    }
                    [[NSRunLoop currentRunLoop] runMode:NSDefaultRunLoopMode
                                             beforeDate:[NSDate dateWithTimeIntervalSinceNow:0.02]];
                }
            } else {
                int64_t waitNs = (int64_t)(clampedMs * NSEC_PER_MSEC);
                if (dispatch_semaphore_wait(controller.readyGate.sem, dispatch_time(DISPATCH_TIME_NOW, waitNs)) == 0) {
                    dispatch_semaphore_signal(controller.readyGate.sem);
                }
            }
        }
        if (controller.closed) {
            SayItSdkSetError(out_err, @"登录窗口已关闭，请重新打开登录窗口");
            return false;
        }
        return true;
    }
}

bool sayit_sdk_mac_browser_login_eval(void *handle, const char *script, char **out_err) {
    @autoreleasepool {
        if (out_err != NULL) {
            *out_err = NULL;
        }
        if (handle == NULL) {
            SayItSdkSetError(out_err, @"登录窗口已关闭，请重新打开登录窗口");
            return false;
        }
        if (script == NULL) {
            SayItSdkSetError(out_err, @"待执行脚本无效");
            return false;
        }
        NSString *nsScript = [[NSString alloc] initWithUTF8String:script];
        if (nsScript == nil) {
            SayItSdkSetError(out_err, @"待执行脚本不是有效的 UTF-8");
            return false;
        }
        SayItSdkBrowserLoginController *controller = (__bridge SayItSdkBrowserLoginController *)handle;
        if (controller.closed) {
            SayItSdkSetError(out_err, @"登录窗口已关闭，请重新打开登录窗口");
            return false;
        }
        __block BOOL evalOk = NO;
        __block NSString *evalErrText = nil;
        BOOL finished = SayItSdkWaitOnMainQueueAsync(10.0, ^(void (^done)(void)) {
            if (controller.closed || controller.webView == nil) {
                evalErrText = @"登录窗口已关闭，请重新打开登录窗口";
                done();
                return;
            }
            [controller.webView evaluateJavaScript:nsScript
                                 completionHandler:^(id result, NSError *evalError) {
                (void)result;
                // WKErrorJavaScriptResultTypeIsUnsupported (code 5) 表示脚本本身已执行成功，仅返回值不可桥接。
                if (evalError != nil
                    && !([evalError.domain isEqualToString:@"WKErrorDomain"] && evalError.code == 5)) {
                    evalErrText = [NSString stringWithFormat:@"执行登录页脚本失败：%@",
                        evalError.localizedDescription ?: @"未知错误"];
                } else {
                    evalOk = YES;
                }
                done();
            }];
        });
        if (!finished) {
            SayItSdkSetError(out_err, @"执行登录页脚本超时");
            return false;
        }
        if (!evalOk) {
            SayItSdkSetError(out_err, evalErrText ?: @"执行登录页脚本失败");
            return false;
        }
        return true;
    }
}

char *sayit_sdk_mac_browser_login_get_cookies_json(
    void *handle,
    const char *allowed_urls_json,
    char **out_err
) {
    @autoreleasepool {
        if (out_err != NULL) {
            *out_err = NULL;
        }
        if (handle == NULL) {
            SayItSdkSetError(out_err, @"登录窗口已关闭，请重新打开登录窗口");
            return NULL;
        }
        NSArray<NSString *> *rawUrls = SayItSdkParseStringArrayJSON(allowed_urls_json, out_err);
        if (rawUrls == nil) {
            return NULL;
        }
        NSMutableArray<NSURL *> *allowedUrls = [NSMutableArray arrayWithCapacity:rawUrls.count];
        for (NSString *raw in rawUrls) {
            NSURL *parsed = [NSURL URLWithString:raw];
            if (parsed == nil || parsed.host.length == 0) {
                SayItSdkSetError(out_err, [NSString stringWithFormat:@"允许的 Cookie URL 非法：%@", raw]);
                return NULL;
            }
            [allowedUrls addObject:parsed];
        }
        SayItSdkBrowserLoginController *controller = (__bridge SayItSdkBrowserLoginController *)handle;
        if (controller.closed) {
            SayItSdkSetError(out_err, @"登录窗口已关闭，请重新打开登录窗口");
            return NULL;
        }
        __block NSArray<NSDictionary *> *cookieItems = nil;
        __block NSString *readErrText = nil;
        BOOL finished = SayItSdkWaitOnMainQueueAsync(10.0, ^(void (^done)(void)) {
            if (controller.closed || controller.dataStore == nil) {
                readErrText = @"登录窗口已关闭，请重新打开登录窗口";
                done();
                return;
            }
            [controller.dataStore.httpCookieStore getAllCookies:^(NSArray<NSHTTPCookie *> *cookies) {
                NSDate *now = [NSDate date];
                NSMutableDictionary<NSString *, NSNumber *> *keyToIndex = [NSMutableDictionary dictionary];
                NSMutableArray<NSDictionary *> *matched = [NSMutableArray array];
                for (NSURL *targetUrl in allowedUrls) {
                    for (NSHTTPCookie *cookie in cookies) {
                        if (!SayItSdkCookieMatchesURL(cookie, targetUrl, now)) {
                            continue;
                        }
                        NSString *name = cookie.name ?: @"";
                        NSString *value = cookie.value ?: @"";
                        NSString *domain = cookie.domain ?: @"";
                        NSString *path = (cookie.path.length > 0) ? cookie.path : @"/";
                        NSString *dedupKey = [NSString stringWithFormat:@"%@|%@|%@", name, domain, path];
                        NSDictionary *entry = @{
                            @"name": name,
                            @"value": value,
                            @"domain": domain,
                            @"path": path,
                            @"httpOnly": @(cookie.isHTTPOnly),
                            @"secure": @(cookie.isSecure),
                        };
                        NSNumber *existingIdx = keyToIndex[dedupKey];
                        if (existingIdx != nil) {
                            matched[existingIdx.unsignedIntegerValue] = entry;
                        } else {
                            keyToIndex[dedupKey] = @(matched.count);
                            [matched addObject:entry];
                        }
                    }
                }
                cookieItems = matched;
                done();
            }];
        });
        if (!finished) {
            SayItSdkSetError(out_err, @"读取 macOS 登录 Cookie 超时");
            return NULL;
        }
        if (cookieItems == nil) {
            SayItSdkSetError(out_err, readErrText ?: @"读取 macOS 登录 Cookie 失败");
            return NULL;
        }
        return SayItSdkCopyJSON(cookieItems, out_err);
    }
}

bool sayit_sdk_mac_browser_login_clear_data(void *handle, char **out_err) {
    @autoreleasepool {
        if (out_err != NULL) {
            *out_err = NULL;
        }
        if (handle == NULL) {
            SayItSdkSetError(out_err, @"无效的登录窗口句柄");
            return false;
        }
        SayItSdkBrowserLoginController *controller = (__bridge SayItSdkBrowserLoginController *)handle;
        __block NSString *clearErrText = nil;
        __block BOOL clearOk = NO;
        BOOL finished = SayItSdkWaitOnMainQueueAsync(10.0, ^(void (^done)(void)) {
            Class dataStoreClass = SayItSdkWebKitClass(@"WKWebsiteDataStore");
            WKWebsiteDataStore *store = controller.dataStore ?: [dataStoreClass defaultDataStore];
            NSSet<NSString *> *allTypes = [dataStoreClass allWebsiteDataTypes];
            if (store == nil || allTypes == nil) {
                clearErrText = @"无法访问 macOS WebKit 数据存储";
                done();
                return;
            }
            BOOL clearAllInStore = controller.isolatedDataStore || (controller.allowedHosts.count == 0);
            NSArray<NSString *> *allowedHosts = controller.allowedHosts ?: @[];
            dispatch_group_t group = dispatch_group_create();

            // 显式删除匹配域名的内存与持久化 Cookie，避免新写入的会话 Cookie 未出现在 dataRecords 中。
            dispatch_group_enter(group);
            [store.httpCookieStore getAllCookies:^(NSArray<NSHTTPCookie *> *cookies) {
                for (NSHTTPCookie *cookie in cookies) {
                    BOOL shouldDelete = clearAllInStore
                        || SayItSdkHostMatchesAllowed(cookie.domain ?: @"", allowedHosts);
                    if (!shouldDelete) {
                        continue;
                    }
                    dispatch_group_enter(group);
                    [store.httpCookieStore deleteCookie:cookie completionHandler:^{
                        dispatch_group_leave(group);
                    }];
                }
                dispatch_group_leave(group);
            }];

            dispatch_group_enter(group);
            if (!clearAllInStore) {
                [store fetchDataRecordsOfTypes:allTypes
                             completionHandler:^(NSArray<WKWebsiteDataRecord *> *records) {
                    NSMutableArray<WKWebsiteDataRecord *> *matched = [NSMutableArray array];
                    for (WKWebsiteDataRecord *rec in records) {
                        NSString *displayName = rec.displayName;
                        if (displayName.length == 0) {
                            continue;
                        }
                        BOOL hit = SayItSdkHostMatchesAllowed(displayName, allowedHosts);
                        if (!hit) {
                            for (NSString *host in allowedHosts) {
                                if (SayItSdkHostMatchesRecordName(host, displayName)) {
                                    hit = YES;
                                    break;
                                }
                            }
                        }
                        if (hit) {
                            [matched addObject:rec];
                        }
                    }
                    if (matched.count == 0) {
                        dispatch_group_leave(group);
                        return;
                    }
                    [store removeDataOfTypes:allTypes
                              forDataRecords:matched
                           completionHandler:^{
                        dispatch_group_leave(group);
                    }];
                }];
            } else {
                [store removeDataOfTypes:allTypes
                           modifiedSince:[NSDate distantPast]
                       completionHandler:^{
                    dispatch_group_leave(group);
                }];
            }

            dispatch_group_notify(group, dispatch_get_main_queue(), ^{
                clearOk = YES;
                done();
            });
        });
        if (!finished) {
            SayItSdkSetError(out_err, @"清除 macOS 登录浏览数据超时");
            return false;
        }
        if (!clearOk) {
            SayItSdkSetError(out_err, clearErrText ?: @"清除 macOS 登录浏览数据失败");
            return false;
        }
        return true;
    }
}

void sayit_sdk_mac_browser_login_close(void *handle) {
    if (handle == NULL) {
        return;
    }
    @autoreleasepool {
        SayItSdkBrowserLoginController *controller =
            (__bridge_transfer SayItSdkBrowserLoginController *)handle;
        SayItSdkRunOnMainThread(^{
            controller.closed = YES;
            [controller.readyGate signalOnce];
            controller.webView.navigationDelegate = nil;
            controller.webView.UIDelegate = nil;
            controller.window.delegate = nil;
            if (controller.window != nil) {
                [controller.window orderOut:nil];
                [controller.window close];
            }
            controller.webView = nil;
            controller.window = nil;
            controller.dataStore = nil;
            [controller releaseOnClosedContextOnly];
        });
    }
}

bool sayit_sdk_mac_browser_login_remove_data_store(
    const char *data_store_uuid,
    char **out_err
) {
    @autoreleasepool {
        if (out_err != NULL) {
            *out_err = NULL;
        }
        if (data_store_uuid == NULL || data_store_uuid[0] == '\0') {
            return true;
        }
        NSString *nsUuid = [[NSString alloc] initWithUTF8String:data_store_uuid];
        NSUUID *storeIdentifier = (nsUuid.length > 0)
            ? [[NSUUID alloc] initWithUUIDString:nsUuid]
            : nil;
        if (storeIdentifier == nil) {
            SayItSdkSetError(out_err, @"插件独立数据存储标识符 UUID 非法");
            return false;
        }
        if (@available(macOS 14.0, *)) {
            __block BOOL removeOk = NO;
            __block NSString *removeErrText = nil;
            BOOL finished = SayItSdkWaitOnMainQueueAsync(10.0, ^(void (^done)(void)) {
                Class dataStoreClass = SayItSdkWebKitClass(@"WKWebsiteDataStore");
                if (dataStoreClass == nil
                    || ![dataStoreClass respondsToSelector:@selector(removeDataStoreForIdentifier:completionHandler:)]) {
                    removeOk = YES;
                    done();
                    return;
                }
                void (^performRemove)(void) = ^{
                    [dataStoreClass removeDataStoreForIdentifier:storeIdentifier
                                               completionHandler:^(NSError * _Nullable error) {
                        if (error != nil) {
                            removeErrText = [NSString stringWithFormat:@"删除 macOS 插件独立浏览数据存储失败（%@:%ld）：%@",
                                error.domain ?: @"WebKit",
                                (long)error.code,
                                error.localizedDescription ?: @"未知错误"];
                        } else {
                            removeOk = YES;
                        }
                        done();
                    }];
                };
                if ([dataStoreClass respondsToSelector:@selector(fetchAllDataStoreIdentifiers:)]) {
                    [dataStoreClass fetchAllDataStoreIdentifiers:^(NSArray<NSUUID *> *identifiers) {
                        if (![identifiers containsObject:storeIdentifier]) {
                            removeOk = YES;
                            done();
                            return;
                        }
                        performRemove();
                    }];
                } else {
                    performRemove();
                }
            });
            if (!finished) {
                SayItSdkSetError(out_err, @"删除 macOS 插件独立浏览数据存储超时");
                return false;
            }
            if (!removeOk) {
                SayItSdkSetError(out_err, removeErrText ?: @"删除 macOS 插件独立浏览数据存储失败");
                return false;
            }
        }
        return true;
    }
}
