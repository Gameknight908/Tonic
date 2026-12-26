// SPDX-License-Identifier: GPL-3.0-or-later
// The "C" locale's strings, under glibc's numbers.
#pragma once
typedef int nl_item;
enum {
    CODESET = 14, D_T_FMT = 0x20028, D_FMT, T_FMT, T_FMT_AMPM, AM_STR = 0x20026, PM_STR,
    DAY_1 = 0x20007, ABDAY_1 = 0x20000, MON_1 = 0x2001a, ABMON_1 = 0x2000e
};
extern "C" char* nl_langinfo(nl_item item);
