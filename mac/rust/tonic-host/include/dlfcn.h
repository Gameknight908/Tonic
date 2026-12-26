// SPDX-License-Identifier: GPL-3.0-or-later
// The part of <dlfcn.h> Nightcap's graphics code uses, over Windows' loader
// (rust/tonic-load/src/dl.rs). A bare name is looked for beside the program.
#pragma once

#define RTLD_LAZY 0x1
#define RTLD_NOW 0x2
#define RTLD_NOLOAD 0x4
#define RTLD_DEEPBIND 0x8
#define RTLD_GLOBAL 0x100
#define RTLD_LOCAL 0
#define RTLD_NODELETE 0x1000

#ifdef __cplusplus
extern "C" {
#endif
void* tonic_dlopen(const char* name, int flags);
void* tonic_dlsym(void* library, const char* name);
const char* tonic_dlerror(void);
#define dlopen tonic_dlopen
#define dlsym tonic_dlsym
#define dlerror tonic_dlerror
#ifdef __cplusplus
}
#endif
