// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <stddef.h>
extern "C" long long getrandom(void* to, size_t n, unsigned flags);
