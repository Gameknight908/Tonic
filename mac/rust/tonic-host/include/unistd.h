// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include_next <unistd.h>

#define _SC_PAGESIZE 30
#define _SC_PAGE_SIZE 30
#define _SC_NPROCESSORS_ONLN 84
#define _SC_PHYS_PAGES 85

#ifdef __cplusplus
extern "C" {
#endif
long sysconf(int name);
// The main thread answers with getpid(), as on Linux.
int gettid(void);
int fsync(int fd);
#ifdef __cplusplus
}
#endif
