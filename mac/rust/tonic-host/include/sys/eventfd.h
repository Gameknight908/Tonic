// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <stdint.h>
#define EFD_CLOEXEC 02000000
#define EFD_NONBLOCK 04000
typedef uint64_t eventfd_t;
extern "C" {
int eventfd(unsigned initial, int flags);
int eventfd_write(int fd, eventfd_t value);
int eventfd_read(int fd, eventfd_t* value);
int eventfd_close(int fd);
}
