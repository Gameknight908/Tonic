// Mac test program for the window: an OpenGL context in an NSWindow, cleared to
// a colour and read back, as Roblox's OpenGL renderer draws. Returns 100.
typedef void* id;
typedef struct { double x, y, width, height; } Rect;
extern id objc_getClass(const char* name);
extern id sel_registerName(const char* name);
extern void objc_msgSend(void);
extern int printf(const char* format, ...);
extern void glClearColor(float r, float g, float b, float a);
extern void glClear(unsigned mask);
extern void glReadPixels(int x, int y, int w, int h, unsigned format, unsigned type, void* out);
extern const unsigned char* glGetString(unsigned name);
extern unsigned glGetError(void);

#define SEL(name) sel_registerName(name)
#define SEND(type, to, ...) ((type)objc_msgSend)(to, __VA_ARGS__)

int main(void) {
    id app = SEND(id (*)(id, id), objc_getClass("NSApplication"), SEL("sharedApplication"));
    if (!app) return 1;
    id window = SEND(id (*)(id, id), objc_getClass("NSWindow"), SEL("alloc"));
    Rect frame = {100, 100, 640, 360};
    window = SEND(id (*)(id, id, Rect, unsigned long, unsigned long, signed char), window,
                  SEL("initWithContentRect:styleMask:backing:defer:"), frame, 15, 2, 0);
    if (!window) return 2;
    id view = SEND(id (*)(id, id), objc_getClass("NSView"), SEL("alloc"));
    view = SEND(id (*)(id, id, Rect), view, SEL("initWithFrame:"), frame);
    SEND(void (*)(id, id, id), window, SEL("setContentView:"), view);
    SEND(void (*)(id, id, id), window, SEL("makeKeyAndOrderFront:"), 0);
    if (!view) return 3;
    unsigned attributes[] = {99 /* profile */, 0x3200 /* 3.2 core */, 0};
    id format = SEND(id (*)(id, id), objc_getClass("NSOpenGLPixelFormat"), SEL("alloc"));
    format = SEND(id (*)(id, id, unsigned*), format, SEL("initWithAttributes:"), attributes);
    id context = SEND(id (*)(id, id), objc_getClass("NSOpenGLContext"), SEL("alloc"));
    context = SEND(id (*)(id, id, id, id), context, SEL("initWithFormat:shareContext:"), format, 0);
    SEND(void (*)(id, id, id), context, SEL("setView:"), view);
    SEND(void (*)(id, id), context, SEL("makeCurrentContext"));
    const unsigned char* version = glGetString(0x1F02);
    if (!version) return 4;
    printf("OpenGL %s\n", version);
    glClearColor(0.2f, 0.6f, 0.8f, 1.0f);
    glClear(0x4000);
    unsigned char pixel[4] = {0};
    glReadPixels(10, 10, 1, 1, 0x1908, 0x1401, pixel);
    printf("pixel %d %d %d %d error %u\n", pixel[0], pixel[1], pixel[2], pixel[3], glGetError());
    if (pixel[0] != 51 || pixel[1] != 153 || pixel[2] != 204) return 5;
    SEND(void (*)(id, id), context, SEL("flushBuffer"));
    // Adding a view that could not be made (nil) must leave the window working.
    SEND(void (*)(id, id, id, long, id), view, SEL("addSubview:positioned:relativeTo:"), 0, 1, 0);
    SEND(void (*)(id, id, Rect), view, SEL("setFrame:"), frame);
    return 100;
}
