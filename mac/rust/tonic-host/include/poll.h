// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <time.h>
#define POLLIN 0x001
#define POLLOUT 0x004
#define POLLERR 0x008
#define POLLHUP 0x010
#define POLLNVAL 0x020
typedef unsigned long long nfds_t;
struct pollfd {
    int fd;
    short events, revents;
};
extern "C" {
int poll(struct pollfd* fds, nfds_t count, int timeout_ms);
int ppoll(struct pollfd* fds, nfds_t count, const struct timespec* timeout, const void* mask);
}
