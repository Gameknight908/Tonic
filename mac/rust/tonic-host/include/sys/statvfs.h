// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
struct statvfs {
    unsigned long long f_bsize, f_frsize, f_blocks, f_bfree, f_bavail, f_files, f_ffree, f_favail, f_fsid, f_flag,
        f_namemax;
};
extern "C" int statvfs(const char* path, struct statvfs* out);
