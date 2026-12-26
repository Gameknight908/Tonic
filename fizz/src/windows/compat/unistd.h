#pragma once

// The few POSIX calls VKIntox makes, for Windows' C library. Only what is used.

#include <direct.h>
#include <fcntl.h>
#include <io.h>
#include <process.h>
#include <sys/stat.h>

#include <windows.h>

#include <cstddef>
#include <cstdlib>
#include <cstring>

#ifndef _SSIZE_T_DEFINED
#define _SSIZE_T_DEFINED
typedef std::ptrdiff_t ssize_t;
#endif
#ifndef PATH_MAX
#define PATH_MAX 4096
#endif
#ifndef O_NOFOLLOW
#define O_NOFOLLOW 0
#endif

inline int fsync(int fd)
{
    return _commit(fd);
}

inline int mkdir(const char* path, int)
{
    return _mkdir(path);
}

// The one link VKIntox reads is `/proc/self/exe`.
inline ssize_t readlink(const char*, char* buffer, std::size_t size)
{
    const DWORD length = GetModuleFileNameA(nullptr, buffer, static_cast<DWORD>(size));
    if (length == 0 || length >= size)
        return -1;
    for (DWORD i = 0; i < length; i++)
        if (buffer[i] == '\\')
            buffer[i] = '/';
    return static_cast<ssize_t>(length);
}

// Opens a new file named from a template ending in XXXXXX.
inline int mkstemp(char* name)
{
    if (_mktemp_s(name, std::strlen(name) + 1) != 0)
        return -1;
    return _open(name, _O_CREAT | _O_EXCL | _O_RDWR | _O_BINARY, _S_IREAD | _S_IWRITE);
}
