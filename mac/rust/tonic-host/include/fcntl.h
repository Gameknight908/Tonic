// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include_next <fcntl.h>

#ifndef O_CLOEXEC
#define O_CLOEXEC O_NOINHERIT
#endif
