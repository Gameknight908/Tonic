// SPDX-License-Identifier: GPL-3.0-or-later
// Upstream's src/graphics/pacing.cc reports frame times from Linux's per-thread
// counters. Here the frame rate is counted where frames are shown (src/fps.rs),
// the same way for OpenGL and Metal, so these do nothing.
#include "nightcap/graphics/pacing.h"

namespace nightcap::graphics::pacing {
void EndFrame() {}
void RestartWindow() {}
void GpuDone(std::uint64_t, std::uint64_t, std::uint64_t) {}
void Presented(std::uint64_t, std::uint64_t, std::uint64_t) {}
void DisplayTick(std::int64_t) {}
void Sample(Stat, std::int64_t) {}
void MainItem(const char*, std::uint64_t, std::uint64_t) {}
void LateTimer(std::uint64_t, std::uint64_t) {}
}  // namespace nightcap::graphics::pacing
