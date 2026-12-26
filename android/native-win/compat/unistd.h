// The little of <unistd.h> that native/ uses, over the Microsoft CRT.
#pragma once
#include <direct.h>
#include <io.h>
#include <process.h>
#include <stddef.h>
#include "windows_lean.h"

typedef ptrdiff_t ssize_t;

#ifndef STDERR_FILENO
#define STDERR_FILENO 2
#endif

static inline int gettid() { return static_cast<int>(GetCurrentThreadId()); }

// Windows has no permission bits to give a new directory.
static inline int mkdir(const char* path, int) { return _mkdir(path); }
