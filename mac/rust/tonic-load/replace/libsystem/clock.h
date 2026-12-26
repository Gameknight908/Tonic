// SPDX-License-Identifier: GPL-3.0-or-later
// Stands in for upstream's libsystem/clock.h, which reads Linux's tables.
#pragma once
#include <time.h>

namespace nightcap::darwin {

inline constexpr clockid_t kUptimeClock = CLOCK_MONOTONIC;

}  // namespace nightcap::darwin
