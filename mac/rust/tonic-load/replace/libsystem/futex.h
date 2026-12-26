// SPDX-License-Identifier: GPL-3.0-or-later
// Stands in for upstream's libsystem/futex.h: the same calls over Windows'
// WaitOnAddress (rust/tonic-host).
#pragma once
#include <atomic>
#include <cerrno>
#include <climits>
#include <cstdint>
#include <ctime>

#include "nightcap/graphics/pacing.h"
#include "tonic_host.h"

namespace nightcap::darwin {

// Returns 0 when woken (or spuriously) and the host errno otherwise:
// EAGAIN when *word != expected, ETIMEDOUT.
inline int tonic_wait(std::atomic<std::uint32_t>* word, std::uint32_t expected, long long nanoseconds) {
    int error = 0;
    if (word->load() != expected)
        error = EAGAIN;
    else if (!tonic_futex_wait(word, expected, nanoseconds))
        error = ETIMEDOUT;
    errno = error;
    return error;
}

inline int futex_wait(std::atomic<std::uint32_t>* word, std::uint32_t expected, const timespec* relative = nullptr,
                      graphics::pacing::Wait = graphics::pacing::Wait::kOther) {
    return tonic_wait(word, expected,
                      relative == nullptr ? -1 : relative->tv_sec * 1'000'000'000LL + relative->tv_nsec);
}

inline int futex_wait_until_realtime(std::atomic<std::uint32_t>* word, std::uint32_t expected, const timespec* deadline,
                                     graphics::pacing::Wait = graphics::pacing::Wait::kOther) {
    if (deadline == nullptr) return tonic_wait(word, expected, -1);
    timespec now{};
    clock_gettime(CLOCK_REALTIME, &now);
    const long long left = (deadline->tv_sec - now.tv_sec) * 1'000'000'000LL + deadline->tv_nsec - now.tv_nsec;
    return tonic_wait(word, expected, left > 0 ? left : 0);
}

inline void futex_wake(std::atomic<std::uint32_t>* word, int count) { tonic_futex_wake(word, count); }

inline void futex_wake_all(std::atomic<std::uint32_t>* word) { futex_wake(word, INT_MAX); }

}  // namespace nightcap::darwin
