// SPDX-License-Identifier: GPL-3.0-or-later
// Only what Foundation uses; sockets themselves are not ported yet.
#pragma once
#include <stddef.h>
extern "C" int gethostname(char* name, size_t length);
