// Mac test program for web pages inside the game: a WKWebView over a window,
// as Roblox opens one, on a page of roblox.com that talks back to the program.
// Returns 100; 90 where no page can be shown (no WebView2, as under Wine).
typedef void* id;
typedef struct { double x, y, width, height; } Rect;
extern id objc_getClass(const char* name);
extern id sel_registerName(const char* name);
extern void objc_msgSend(void);
extern id objc_allocateClassPair(id superclass, const char* name, unsigned long extra);
extern signed char class_addMethod(id cls, id selector, void* implementation, const char* types);
extern void objc_registerClassPair(id cls);
extern int printf(const char* format, ...);
extern int strcmp(const char* a, const char* b);
extern int CFRunLoopRunInMode(const void* mode, double seconds, unsigned char once);
extern const void* kCFRunLoopDefaultMode;

#define SEL(name) sel_registerName(name)
#define SEND(type, to, ...) ((type)objc_msgSend)(to, __VA_ARGS__)
#define CALL(to, name) SEND(id (*)(id, id), to, SEL(name))
#define NEW(name) CALL(CALL(objc_getClass(name), "alloc"), "init")

static int finished, failed, answered, passed;

static id text(const char* utf8) {
    return SEND(id (*)(id, id, const char*), objc_getClass("NSString"), SEL("stringWithUTF8String:"), utf8);
}
static void did_finish(id self, id selector, id web, id navigation) { finished = 1; }
static void did_fail(id self, id selector, id web, id navigation, id error) { failed = 1; }
static void did_receive(id self, id selector, id controller, id message) {
    id body = CALL(message, "body");
    id command = SEND(id (*)(id, id, id), body, SEL("objectForKey:"), text("command"));
    const char* said = SEND(const char* (*)(id, id), command, SEL("UTF8String"));
    printf("the page said %s\n", said);
    answered = 1;
    passed = strcmp(said, "cookie=1 agent=1") == 0;
}
static void wait_for(int* done, int seconds) {
    for (int i = 0; i < seconds * 10 && !*done && !failed; ++i) CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, 0);
}

int main(void) {
    CALL(objc_getClass("NSApplication"), "sharedApplication");
    Rect frame = {100, 100, 800, 600};
    id window = SEND(id (*)(id, id, Rect, unsigned long, unsigned long, signed char),
                     CALL(objc_getClass("NSWindow"), "alloc"),
                     SEL("initWithContentRect:styleMask:backing:defer:"), frame, 15, 2, 0);
    id content = SEND(id (*)(id, id, Rect), CALL(objc_getClass("NSView"), "alloc"), SEL("initWithFrame:"), frame);
    SEND(void (*)(id, id, id), window, SEL("setContentView:"), content);
    SEND(void (*)(id, id, id), window, SEL("makeKeyAndOrderFront:"), 0);

    id delegate_class = objc_allocateClassPair(objc_getClass("NSObject"), "WebTestDelegate", 0);
    class_addMethod(delegate_class, SEL("webView:didFinishNavigation:"), (void*)did_finish, "v@:@@");
    class_addMethod(delegate_class, SEL("webView:didFailProvisionalNavigation:withError:"), (void*)did_fail, "v@:@@@");
    class_addMethod(delegate_class, SEL("userContentController:didReceiveScriptMessage:"), (void*)did_receive, "v@:@@");
    objc_registerClassPair(delegate_class);
    id delegate = CALL(CALL(delegate_class, "alloc"), "init");

    id configuration = NEW("WKWebViewConfiguration");
    if (!configuration) return 1;
    SEND(void (*)(id, id, id), configuration, SEL("setApplicationNameForUserAgent:"), text("TonicTest/1.0"));
    id controller = CALL(configuration, "userContentController");
    SEND(void (*)(id, id, id, id), controller, SEL("addScriptMessageHandler:name:"), delegate, text("RobloxWKHybrid"));

    id properties = CALL(objc_getClass("NSMutableDictionary"), "dictionary");
    const char* fields[][2] = {{"Name", "tonictest"}, {"Value", "1"}, {"Domain", ".roblox.com"}, {"Path", "/"}};
    for (int i = 0; i < 4; ++i)
        SEND(void (*)(id, id, id, id), properties, SEL("setObject:forKey:"), text(fields[i][1]), text(fields[i][0]));
    id cookie = SEND(id (*)(id, id, id), objc_getClass("NSHTTPCookie"), SEL("cookieWithProperties:"), properties);
    if (!cookie) return 2;
    id store = CALL(CALL(configuration, "websiteDataStore"), "httpCookieStore");
    SEND(void (*)(id, id, id, id), store, SEL("setCookie:completionHandler:"), cookie, 0);

    id web = SEND(id (*)(id, id, Rect, id), CALL(objc_getClass("WKWebView"), "alloc"),
                  SEL("initWithFrame:configuration:"), frame, configuration);
    if (!web) return 3;
    SEND(void (*)(id, id, id), web, SEL("setNavigationDelegate:"), delegate);
    SEND(void (*)(id, id, id, long, id), content, SEL("addSubview:positioned:relativeTo:"), web, 1, 0);
    id url = SEND(id (*)(id, id, id), objc_getClass("NSURL"), SEL("URLWithString:"),
                  text("https://www.roblox.com/robots.txt"));
    id request = SEND(id (*)(id, id, id), objc_getClass("NSURLRequest"), SEL("requestWithURL:"), url);
    if (!request) return 4;
    SEND(void (*)(id, id, id), web, SEL("loadRequest:"), request);

    wait_for(&finished, 90);
    if (failed) return 90;
    if (!finished) return 5;
    SEND(void (*)(id, id, id, id), web, SEL("evaluateJavaScript:completionHandler:"),
         text("window.webkit.messageHandlers.RobloxWKHybrid.postMessage({command:"
              "'cookie='+(document.cookie.includes('tonictest=1')?1:0)+"
              "' agent='+(navigator.userAgent.includes('TonicTest/1.0')?1:0)})"),
         0);
    wait_for(&answered, 30);
    if (!answered) return 6;
    if (!passed) return 7;
    // Taking the view off the window closes the page.
    CALL(web, "removeFromSuperview");
    int never = 0;
    wait_for(&never, 2);
    return 100;
}
