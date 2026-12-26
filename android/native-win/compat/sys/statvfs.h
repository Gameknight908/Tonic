// Free disk space, which is all native/ asks of statvfs.
#pragma once
#include "../windows_lean.h"

struct statvfs {
    unsigned long f_frsize;
    unsigned long long f_bavail;
};

static inline int statvfs(const char* path, struct statvfs* out) {
    ULARGE_INTEGER available;
    if (!GetDiskFreeSpaceExA(path, &available, nullptr, nullptr)) return -1;
    out->f_frsize = 1;
    out->f_bavail = available.QuadPart;
    return 0;
}
