// SPDX-License-Identifier: GPL-3.0-or-later
// Included ahead of the Darwin layer for the POSIX names Windows' CRT lacks.
#pragma once
#include <errno.h>
#include <locale.h>
#include <time.h>
#include <langinfo.h>
#include <sys/types.h>
#include <malloc.h>
#include <stdlib.h>
#include <string.h>
#include <io.h>
#include <sys/stat.h>

// Windows' C runtime says "folder/" does not exist, and rejects a check for the
// execute right. POSIX does neither, so these stand in for its stat and access.
inline const char* tonic_trimmed(const char* path, char (&room)[4096]) {
    size_t length = path != nullptr ? strlen(path) : 0;
    if (length < 2 || length >= sizeof room || (path[length - 1] != '/' && path[length - 1] != '\\')) return path;
    while (length > 1 && (path[length - 1] == '/' || path[length - 1] == '\\')) --length;
    memcpy(room, path, length);
    room[length] = '\0';
    return room;
}
// mingw's `stat` is a macro for `_stat64`, so that is the name to take over.
inline int tonic_stat(const char* path, struct _stat64* out) {
    char room[4096];
    return _stat64(tonic_trimmed(path, room), out);
}
inline int tonic_access(const char* path, int mode) {
    char room[4096];
    return access(tonic_trimmed(path, room), mode & 6);
}
#define _stat64(path, out) tonic_stat(path, out)
// No symbolic links to find: Nightcap checks its own state files for them.
inline int lstat(const char* path, struct _stat64* out) { return tonic_stat(path, out); }
#define S_ISLNK(mode) 0
#define access(path, mode) tonic_access(path, mode)

// glibc's names for what the Windows heap can tell.
inline size_t malloc_usable_size(void* pointer) { return _msize(pointer); }
inline int malloc_trim(size_t) { return 0; }
struct mallinfo2 {
    size_t uordblks, hblkhd;
};
inline struct mallinfo2 mallinfo2() { return {}; }
// free() must take the block, so only the heap's own alignment is offered.
inline int posix_memalign(void** out, size_t alignment, size_t size) {
    if (alignment > 16) return ENOMEM;
    *out = malloc(size);
    return *out != nullptr ? 0 : ENOMEM;
}

// Named in Nightcap's headers by declarations Foundation does not call.
struct sockaddr;
typedef int socklen_t;
struct cpu_set_t {
    unsigned long long bits[16];
};
inline time_t timegm(struct tm* when) { return _mkgmtime64(when); }
typedef struct tonic_siginfo siginfo_t;

#ifndef EDQUOT
#define EDQUOT 1122
#endif

inline struct tm* localtime_r(const time_t* when, struct tm* out) {
    return localtime_s(out, when) == 0 ? out : nullptr;
}
inline struct tm* gmtime_r(const time_t* when, struct tm* out) { return gmtime_s(out, when) == 0 ? out : nullptr; }

extern "C" {
// Seconds east of Greenwich at `when`, and the zone's name then.
long long tonic_gmtoff(long long when);
const char* tonic_zone(long long when);
// The Mac program being run, which stands for /proc/self/exe.
const char* tonic_guest_program();
}

// Only the "C" locale's names, whatever is asked for.
typedef void* tonic_locale_t;
#define locale_t tonic_locale_t
#define LC_TIME_MASK (1 << LC_TIME)
inline tonic_locale_t newlocale(int, const char*, tonic_locale_t) { return reinterpret_cast<tonic_locale_t>(1); }
inline void freelocale(tonic_locale_t) {}
inline char* nl_langinfo_l(nl_item item, tonic_locale_t) { return nl_langinfo(item); }
