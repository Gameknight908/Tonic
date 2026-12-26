// SPDX-License-Identifier: GPL-3.0-or-later
// Mac test program for CoreFoundation and Foundation: plain calls, calls back
// into Mac code, and format strings. Returns 100, or the first failing check.

typedef const void* CF;
typedef long CFIndex;
typedef struct {
    CFIndex location, length;
} CFRange;
typedef struct {
    CFIndex version;
    void* info;
    void* retain;
    void* release;
    void* description;
    void* equal;
    void* hash;
    void* schedule;
    void* cancel;
    void (*perform)(void*);
} SourceContext;

#define CFSTR(text) ((CF)__builtin___CFStringMakeConstantString(text))
#define UTF8 0x08000100u

extern CF CFStringCreateWithCString(CF allocator, const char* text, unsigned encoding);
extern CFIndex CFStringGetLength(CF string);
extern unsigned char CFStringGetCString(CF string, char* to, CFIndex size, unsigned encoding);
extern CF CFDictionaryCreateMutable(CF allocator, CFIndex capacity, const void* keys, const void* values);
extern void CFDictionarySetValue(CF dictionary, CF key, CF value);
extern CF CFDictionaryGetValue(CF dictionary, CF key);
extern CF CFNumberCreate(CF allocator, CFIndex type, const void* value);
extern unsigned char CFNumberGetValue(CF number, CFIndex type, void* to);
extern CF CFArrayCreate(CF allocator, const void** values, CFIndex count, const void* callbacks);
extern void CFArrayApplyFunction(CF array, CFRange range, void (*function)(const void*, void*), void* context);
extern CF CFBundleGetMainBundle(void);
extern CF CFBundleCopyExecutableURL(CF bundle);
extern unsigned char CFURLGetFileSystemRepresentation(CF url, unsigned char resolve, char* to, CFIndex size);
extern CF CFRunLoopGetCurrent(void);
extern CF CFRunLoopSourceCreate(CF allocator, CFIndex order, SourceContext* context);
extern void CFRunLoopAddSource(CF loop, CF source, CF mode);
extern void CFRunLoopSourceSignal(CF source);
extern int CFRunLoopRunInMode(CF mode, double seconds, unsigned char once);
extern const char kCFTypeArrayCallBacks, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks;
extern CF kCFRunLoopDefaultMode;

extern void* objc_getClass(const char* name);
extern void* sel_registerName(const char* name);
extern void objc_msgSend(void);
extern void NSLog(CF format, ...);
extern int strcmp(const char* a, const char* b);
extern unsigned long strlen(const char* text);

extern void* dispatch_queue_create(const char* label, void* attributes);
extern void* dispatch_get_global_queue(long priority, unsigned long flags);
extern struct dispatch_queue_s _dispatch_main_q;
extern void dispatch_sync_f(void* queue, void* context, void (*function)(void*));
extern void dispatch_async_f(void* queue, void* context, void (*function)(void*));
extern void dispatch_async(void* queue, void (^block)(void));
extern void* dispatch_semaphore_create(long value);
extern long dispatch_semaphore_signal(void* semaphore);
extern long dispatch_semaphore_wait(void* semaphore, unsigned long long timeout);
extern unsigned long long dispatch_time(unsigned long long when, long long delta);
extern void dispatch_once_f(long* predicate, void* context, void (*function)(void*));

typedef void* (*SendFormat)(void*, void*, CF, ...);
typedef const char* (*SendText)(void*, void*);
typedef unsigned long (*SendCount)(void*, void*);

static void add_up(const void* number, void* total) {
    long value = 0;
    CFNumberGetValue(number, 4 /* SInt64 */, &value);
    *(long*)total += value;
}

static void performed(void* info) { *(int*)info += 1; }

typedef struct {
    void* done;
    int value;
} Job;

static void work(void* context) {
    Job* job = context;
    job->value += 1;
    dispatch_semaphore_signal(job->done);
}

int main(void) {
    char text[1024];
    CF hello = CFStringCreateWithCString(0, "hello", UTF8);
    if (CFStringGetLength(hello) != 5) return 1;
    if (!CFStringGetCString(hello, text, sizeof text, UTF8) || strcmp(text, "hello") != 0) return 2;

    CF dictionary = CFDictionaryCreateMutable(0, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFDictionarySetValue(dictionary, CFSTR("key"), hello);
    if (CFDictionaryGetValue(dictionary, CFSTR("key")) != hello) return 3;

    long one = 30, two = 12, total = 0;
    const void* numbers[2] = {CFNumberCreate(0, 4, &one), CFNumberCreate(0, 4, &two)};
    CF array = CFArrayCreate(0, numbers, 2, &kCFTypeArrayCallBacks);
    CFArrayApplyFunction(array, (CFRange){0, 2}, add_up, &total);
    if (total != 42) return 4;

    CF bundle = CFBundleGetMainBundle();
    if (bundle == 0) return 5;
    CF url = CFBundleCopyExecutableURL(bundle);
    if (url == 0 || !CFURLGetFileSystemRepresentation(url, 1, text, sizeof text) || strlen(text) == 0) return 6;

    int runs = 0;
    SourceContext context = {0};
    context.info = &runs;
    context.perform = performed;
    CF source = CFRunLoopSourceCreate(0, 0, &context);
    CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopDefaultMode);
    CFRunLoopSourceSignal(source);
    CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.05, 0);
    if (runs != 1) return 7;

    void* string = objc_getClass("NSString");
    void* formatted = ((SendFormat)objc_msgSend)(string, sel_registerName("stringWithFormat:"),
                                                 CFSTR("%ld %d %.1f %s %@"), 5000000000L, 7, 2.5, "c",
                                                 (CF)hello);
    const char* result = ((SendText)objc_msgSend)(formatted, sel_registerName("UTF8String"));
    if (strcmp(result, "5000000000 7 2.5 c hello") != 0) return 8;

    void* list = ((SendFormat)objc_msgSend)(objc_getClass("NSArray"), sel_registerName("arrayWithObjects:"), hello,
                                            hello, hello, (void*)0);
    if (((SendCount)objc_msgSend)(list, sel_registerName("count")) != 3) return 9;

    // Enough arguments that some travel on the stack.
    void* many = ((SendFormat)objc_msgSend)(string, sel_registerName("stringWithFormat:"),
                                            CFSTR("%d%d%d%d%d%d%d%d"), 1, 2, 3, 4, 5, 6, 7, 8);
    if (strcmp(((SendText)objc_msgSend)(many, sel_registerName("UTF8String")), "12345678") != 0) return 10;

    // Grand Central Dispatch: other threads run Mac code too.
    Job job = {dispatch_semaphore_create(0), 0};
    void* queue = dispatch_queue_create("tonic.test", 0);
    dispatch_sync_f(queue, &job, work);
    dispatch_async_f(dispatch_get_global_queue(0, 0), &job, work);
    dispatch_async(queue, ^{
      dispatch_semaphore_signal(job.done);
    });
    for (int i = 0; i < 3; ++i)
        if (dispatch_semaphore_wait(job.done, dispatch_time(0, 5000000000LL)) != 0) return 11;
    if (job.value != 2) return 12;
    long once = 0;
    int times = 0;
    dispatch_once_f(&once, &times, performed);
    dispatch_once_f(&once, &times, performed);
    if (times != 1) return 13;
    dispatch_async_f(&_dispatch_main_q, &times, performed);
    CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.05, 0);
    if (times != 2) return 14;

    NSLog(CFSTR("frameworks: %@ %lu"), hello, (unsigned long)3);
    // A folder named with a trailing slash still exists (Roblox asks this way).
    void* files = ((void* (*)(void*, void*))objc_msgSend)(objc_getClass("NSFileManager"), sel_registerName("defaultManager"));
    void* temp = ((SendFormat)objc_msgSend)(string, sel_registerName("stringWithUTF8String:"), "./");
    if (!((signed char (*)(void*, void*, void*, signed char*))objc_msgSend)(
            files, sel_registerName("fileExistsAtPath:isDirectory:"), temp, 0))
        return 11;
    // A class of a framework that is not ported answers nil (the old WebView).
    extern char web __asm("_OBJC_CLASS_$_WebView");
    if (((void* (*)(void*, void*))objc_msgSend)(&web, sel_registerName("standardPreferences")) != 0) return 12;
    return 100;
}
