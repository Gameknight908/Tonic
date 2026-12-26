// SPDX-License-Identifier: GPL-3.0-or-later
// Mac test program for the Objective-C runtime, built with plain C calls: a
// class made at run time, messages to it and to NSObject, and a pool.

extern void* objc_getClass(const char* name);
extern void* sel_registerName(const char* name);
extern void objc_msgSend(void);
extern void* objc_allocateClassPair(void* superclass, const char* name, unsigned long extra);
extern signed char class_addMethod(void* cls, void* selector, void* function, const char* types);
extern void objc_registerClassPair(void* cls);
extern void* objc_autoreleasePoolPush(void);
extern void objc_autoreleasePoolPop(void* pool);

typedef void* (*Send)(void*, void*);
typedef long (*SendAdd)(void*, void*, long, long);
typedef signed char (*SendKind)(void*, void*, void*);

static long add(void* self, void* command, long a, long b) {
    (void)self;
    (void)command;
    return a + b;
}

int main(void) {
    void* pool = objc_autoreleasePoolPush();
    void* root = objc_getClass("NSObject");
    void* cls = objc_allocateClassPair(root, "TonicTest", 0);
    class_addMethod(cls, sel_registerName("add:to:"), (void*)add, "q32@0:8q16q24");
    objc_registerClassPair(cls);
    void* object = ((Send)objc_msgSend)(cls, sel_registerName("alloc"));
    object = ((Send)objc_msgSend)(object, sel_registerName("init"));
    long sum = ((SendAdd)objc_msgSend)(object, sel_registerName("add:to:"), 2, 3);
    signed char is_object = ((SendKind)objc_msgSend)(object, sel_registerName("isKindOfClass:"), root);
    ((Send)objc_msgSend)(object, sel_registerName("release"));
    objc_autoreleasePoolPop(pool);
    return sum == 5 && is_object ? 7 : 1;
}
