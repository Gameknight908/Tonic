// Mac test program for Metal, as Roblox's Metal renderer uses it: two shaders
// from a metallib, a triangle drawn into a texture and read back, a completion
// block, then frames shown in a window through a CAMetalLayer. Returns 100.
#include "metal_shaders.h"

typedef void* id;
typedef unsigned long NSUInteger;
typedef struct { double x, y, width, height; } Rect;
typedef struct { double width, height; } Size;
typedef struct { NSUInteger x, y, z; } Origin;
typedef struct { NSUInteger width, height, depth; } Extent;
typedef struct { double red, green, blue, alpha; } Color;
extern id objc_getClass(const char* name);
extern id sel_registerName(const char* name);
extern void objc_msgSend(void);
extern int printf(const char* format, ...);
extern id MTLCreateSystemDefaultDevice(void);
extern id dispatch_data_create(const void* buffer, NSUInteger size, id queue, id destructor);

#define SEL(name) sel_registerName(name)
#define SEND(type, to, ...) ((type)objc_msgSend)(to, __VA_ARGS__)
#define GET(to, name) SEND(id (*)(id, id), to, SEL(name))
#define CLASS(name) objc_getClass(name)
#define SET_WHOLE(to, name, value) SEND(void (*)(id, id, NSUInteger), to, SEL(name), value)
#define SET_OBJECT(to, name, value) SEND(void (*)(id, id, id), to, SEL(name), value)
#define DO(to, name) SEND(void (*)(id, id), to, SEL(name))
#define AT(to, index) SEND(id (*)(id, id, NSUInteger), to, SEL("objectAtIndexedSubscript:"), index)

static id function(id device, const unsigned char* bytes, NSUInteger size) {
    id error = 0;
    id data = dispatch_data_create(bytes, size, 0, 0);
    id library = SEND(id (*)(id, id, id, id*), device, SEL("newLibraryWithData:error:"), data, &error);
    if (!library) return 0;
    id name = SEND(id (*)(id, id, const char*), CLASS("NSString"), SEL("stringWithUTF8String:"), "main0");
    return SEND(id (*)(id, id, id), library, SEL("newFunctionWithName:"), name);
}

// A render pass that clears `texture` to `color` and draws the triangle.
static void draw(id commands, id texture, Color color, id pipeline, id vertices, id offset, id tint) {
    id pass = GET(CLASS("MTLRenderPassDescriptor"), "renderPassDescriptor");
    id first = AT(GET(pass, "colorAttachments"), 0);
    SET_OBJECT(first, "setTexture:", texture);
    SET_WHOLE(first, "setLoadAction:", 2);
    SET_WHOLE(first, "setStoreAction:", 1);
    SEND(void (*)(id, id, Color), first, SEL("setClearColor:"), color);
    id encoder = SEND(id (*)(id, id, id), commands, SEL("renderCommandEncoderWithDescriptor:"), pass);
    SET_OBJECT(encoder, "setRenderPipelineState:", pipeline);
    SEND(void (*)(id, id, id, NSUInteger, NSUInteger), encoder, SEL("setVertexBuffer:offset:atIndex:"), vertices, 0, 0);
    SEND(void (*)(id, id, id, NSUInteger, NSUInteger), encoder, SEL("setVertexBuffer:offset:atIndex:"), offset, 0, 1);
    SEND(void (*)(id, id, id, NSUInteger, NSUInteger), encoder, SEL("setFragmentBuffer:offset:atIndex:"), tint, 0, 0);
    SEND(void (*)(id, id, NSUInteger, NSUInteger, NSUInteger), encoder, SEL("drawPrimitives:vertexStart:vertexCount:"),
         3, 0, 3);
    DO(encoder, "endEncoding");
}

static id buffer(id device, const void* bytes, NSUInteger size) {
    return SEND(id (*)(id, id, const void*, NSUInteger, NSUInteger), device, SEL("newBufferWithBytes:length:options:"),
                bytes, size, 0);
}

int main(void) {
    GET(CLASS("NSApplication"), "sharedApplication");
    id device = MTLCreateSystemDefaultDevice();
    if (!device) return 1;
    printf("Metal device %s\n", SEND(const char* (*)(id, id), GET(device, "name"), SEL("UTF8String")));
    id queue = GET(device, "newCommandQueue");
    if (!queue) return 2;

    id vertex = function(device, kVertexLibrary, sizeof kVertexLibrary);
    id fragment = function(device, kFragmentLibrary, sizeof kFragmentLibrary);
    if (!vertex || !fragment) return 3;

    id layout = GET(CLASS("MTLVertexDescriptor"), "vertexDescriptor");
    for (int i = 0; i < 2; ++i) {
        id attribute = AT(GET(layout, "attributes"), i);
        SET_WHOLE(attribute, "setFormat:", 31 /* float4 */);
        SET_WHOLE(attribute, "setOffset:", i * 16);
        SET_WHOLE(attribute, "setBufferIndex:", 0);
    }
    SET_WHOLE(AT(GET(layout, "layouts"), 0), "setStride:", 32);
    id described = GET(GET(CLASS("MTLRenderPipelineDescriptor"), "alloc"), "init");
    SET_OBJECT(described, "setVertexFunction:", vertex);
    SET_OBJECT(described, "setFragmentFunction:", fragment);
    SET_OBJECT(described, "setVertexDescriptor:", layout);
    SET_WHOLE(AT(GET(described, "colorAttachments"), 0), "setPixelFormat:", 80 /* BGRA8 */);
    id error = 0;
    id pipeline = SEND(id (*)(id, id, id, id*), device, SEL("newRenderPipelineStateWithDescriptor:error:"), described,
                       &error);
    if (!pipeline) return 4;

    // One triangle over the whole target, orange.
    static const float points[] = {-1, 1, 0.5f, 1, 1, 0.6f, 0.2f, 1,  3, 1, 0.5f, 1, 1, 0.6f, 0.2f, 1,
                                   -1, -3, 0.5f, 1, 1, 0.6f, 0.2f, 1};
    static const float none[] = {0, 0, 0, 0}, white[] = {1, 1, 1, 1};
    id vertices = buffer(device, points, sizeof points);
    id offset = buffer(device, none, sizeof none);
    id tint = buffer(device, white, sizeof white);
    static const unsigned char blank[64 * 64 * 4];
    id pixels = buffer(device, blank, sizeof blank);
    if (!vertices || !offset || !tint || !pixels) return 5;

    id shape = SEND(id (*)(id, id, NSUInteger, NSUInteger, NSUInteger, signed char), CLASS("MTLTextureDescriptor"),
                    SEL("texture2DDescriptorWithPixelFormat:width:height:mipmapped:"), 80, 64, 64, 0);
    SET_WHOLE(shape, "setUsage:", 4 /* render target */);
    SET_WHOLE(shape, "setStorageMode:", 2 /* private */);
    id target = SEND(id (*)(id, id, id), device, SEL("newTextureWithDescriptor:"), shape);
    if (!target) return 6;

    id commands = GET(queue, "commandBuffer");
    Color black = {0, 0, 0, 1};
    draw(commands, target, black, pipeline, vertices, offset, tint);
    id blit = GET(commands, "blitCommandEncoder");
    Origin corner = {0, 0, 0};
    Extent whole = {64, 64, 1};
    SEND(void (*)(id, id, id, NSUInteger, NSUInteger, Origin, Extent, id, NSUInteger, NSUInteger, NSUInteger), blit,
         SEL("copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:"
             "destinationBytesPerRow:destinationBytesPerImage:"),
         target, 0, 0, corner, whole, pixels, 0, 64 * 4, 64 * 64 * 4);
    DO(blit, "endEncoding");
    __block int finished = 0;
    SET_OBJECT(commands, "addCompletedHandler:", (id)^(id done) {
        finished = done != 0;
    });
    DO(commands, "commit");
    DO(commands, "waitUntilCompleted");
    const unsigned char* bgra = SEND(const unsigned char* (*)(id, id), pixels, SEL("contents"));
    const unsigned char* middle = bgra + (32 * 64 + 32) * 4;
    printf("pixel %d %d %d %d, handler %d\n", middle[2], middle[1], middle[0], middle[3], finished);
    if (middle[2] != 255 || middle[1] != 153 || middle[0] != 51) return 7;
    if (!finished) return 8;

    Rect frame = {100, 100, 640, 360};
    id window = SEND(id (*)(id, id, Rect, unsigned long, unsigned long, signed char), GET(CLASS("NSWindow"), "alloc"),
                     SEL("initWithContentRect:styleMask:backing:defer:"), frame, 15, 2, 0);
    id view = SEND(id (*)(id, id, Rect), GET(CLASS("NSView"), "alloc"), SEL("initWithFrame:"), frame);
    id layer = GET(CLASS("CAMetalLayer"), "layer");
    if (!window || !view || !layer) return 9;
    SET_OBJECT(layer, "setDevice:", device);
    SET_WHOLE(layer, "setPixelFormat:", 80);
    Size size = {640, 360};
    SEND(void (*)(id, id, Size), layer, SEL("setDrawableSize:"), size);
    SEND(void (*)(id, id, signed char), view, SEL("setWantsLayer:"), 1);
    SET_OBJECT(view, "setLayer:", layer);
    SET_OBJECT(window, "setContentView:", view);
    SET_OBJECT(window, "makeKeyAndOrderFront:", 0);
    int shown = 0;
    for (int i = 0; i < 600; ++i) {
        id drawable = GET(layer, "nextDrawable");
        if (!drawable) continue;
        id each = GET(queue, "commandBuffer");
        Color blue = {0.2, 0.6, 0.8, 1};
        draw(each, GET(drawable, "texture"), blue, pipeline, vertices, offset, tint);
        SET_OBJECT(each, "presentDrawable:", drawable);
        DO(each, "commit");
        ++shown;
    }
    printf("presented %d of 600 frames\n", shown);
    if (shown < 500) return 10;
    return 100;
}
