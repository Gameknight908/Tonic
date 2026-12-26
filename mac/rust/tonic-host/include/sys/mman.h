// SPDX-License-Identifier: GPL-3.0-or-later
// The part of <sys/mman.h> that tonic-host implements (src/memory.rs).
#pragma once

#include <stddef.h>

#define PROT_NONE 0
#define PROT_READ 1
#define PROT_WRITE 2
#define PROT_EXEC 4

#define MAP_PRIVATE 0x02
#define MAP_FIXED 0x10
#define MAP_ANONYMOUS 0x20
#define MAP_NORESERVE 0x4000
#define MAP_FAILED ((void*)-1)
// Windows has no huge pages to opt out of.
#define MADV_NOHUGEPAGE 15
static inline int madvise(void*, size_t, int) { return 0; }

#ifdef __cplusplus
extern "C" {
#endif
void* mmap(void* address, size_t length, int prot, int flags, int fd, long long offset);
int mprotect(void* address, size_t length, int prot);
int munmap(void* address, size_t length);
#ifdef __cplusplus
}
#endif
