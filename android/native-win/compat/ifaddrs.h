// The engine asks for the machine's LAN addresses. Not answered on Windows
// yet: this reports failure, and the caller says so and returns none.
#pragma once
#include "windows_lean.h"

struct ifaddrs {
    ifaddrs* ifa_next;
    unsigned int ifa_flags;
    sockaddr* ifa_addr;
};

#ifndef IFF_LOOPBACK
#define IFF_LOOPBACK 0x8
#endif

static inline int getifaddrs(ifaddrs**) { return -1; }
static inline void freeifaddrs(ifaddrs*) {}
