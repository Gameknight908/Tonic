#pragma once

// `dlopen` over `LoadLibrary`, for the one optional library the menu reads.

#include <windows.h>

#define RTLD_LAZY 0
#define RTLD_NOW 0
#define RTLD_LOCAL 0

inline void* dlopen(const char* name, int)
{
    return name ? reinterpret_cast<void*>(LoadLibraryExA(name, nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32)) : nullptr;
}

inline void* dlsym(void* library, const char* symbol)
{
    return reinterpret_cast<void*>(GetProcAddress(static_cast<HMODULE>(library), symbol));
}

inline int dlclose(void* library)
{
    return FreeLibrary(static_cast<HMODULE>(library)) ? 0 : -1;
}

inline const char* dlerror()
{
    return "the library was not found";
}
