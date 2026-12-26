// Mac test program for staying signed in. A first start keeps a cookie and a
// keychain item and returns 101; a later start finds both and returns 100.
typedef void* id;
extern id objc_getClass(const char* name);
extern id sel_registerName(const char* name);
extern void objc_msgSend(void);
extern int strcmp(const char* a, const char* b);
extern int SecItemAdd(id attributes, id* result);
extern int SecItemCopyMatching(id query, id* result);
extern id kSecClass, kSecClassGenericPassword, kSecAttrAccount, kSecValueData, kSecReturnData;

#define SEL(name) sel_registerName(name)
#define SEND(type, to, ...) ((type)objc_msgSend)(to, __VA_ARGS__)
#define CALL(to, name) SEND(id (*)(id, id), to, SEL(name))

static id text(const char* utf8) {
    return SEND(id (*)(id, id, const char*), objc_getClass("NSString"), SEL("stringWithUTF8String:"), utf8);
}
static void put(id dictionary, id key, id value) {
    SEND(void (*)(id, id, id, id), dictionary, SEL("setObject:forKey:"), value, key);
}

int main(void) {
    id url = SEND(id (*)(id, id, id), objc_getClass("NSURL"), SEL("URLWithString:"), text("https://www.roblox.com/"));
    id jar = CALL(objc_getClass("NSHTTPCookieStorage"), "sharedHTTPCookieStorage");
    id held = SEND(id (*)(id, id, id), jar, SEL("cookiesForURL:"), url);
    long count = SEND(long (*)(id, id), held, SEL("count"));

    id query = CALL(objc_getClass("NSMutableDictionary"), "dictionary");
    put(query, kSecClass, kSecClassGenericPassword);
    put(query, kSecAttrAccount, text("tonic.test"));
    put(query, kSecReturnData, SEND(id (*)(id, id, signed char), objc_getClass("NSNumber"), SEL("numberWithBool:"), 1));
    id data = 0;
    int found = SecItemCopyMatching(query, &data);

    if (count == 0 && found != 0) {
        id cookie = CALL(objc_getClass("NSMutableDictionary"), "dictionary");
        const char* fields[][2] = {
            {"Name", "tonickeep"}, {"Value", "1"}, {"Domain", ".roblox.com"}, {"Path", "/"}, {"Max-Age", "600"}};
        for (int i = 0; i < 5; ++i) put(cookie, text(fields[i][0]), text(fields[i][1]));
        SEND(void (*)(id, id, id), jar, SEL("setCookie:"),
             SEND(id (*)(id, id, id), objc_getClass("NSHTTPCookie"), SEL("cookieWithProperties:"), cookie));
        id item = CALL(objc_getClass("NSMutableDictionary"), "dictionary");
        put(item, kSecClass, kSecClassGenericPassword);
        put(item, kSecAttrAccount, text("tonic.test"));
        put(item, kSecValueData,
            SEND(id (*)(id, id, const void*, long), objc_getClass("NSData"), SEL("dataWithBytes:length:"), "secret", 7));
        return SecItemAdd(item, 0) == 0 ? 101 : 1;
    }
    if (count != 1) return 2;
    if (found != 0 || !data) return 3;
    const char* bytes = SEND(const char* (*)(id, id), data, SEL("bytes"));
    return strcmp(bytes, "secret") == 0 ? 100 : 4;
}
