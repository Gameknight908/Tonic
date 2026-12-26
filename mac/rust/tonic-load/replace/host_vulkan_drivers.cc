// SPDX-License-Identifier: GPL-3.0-or-later
// Upstream's src/graphics/host_vulkan_drivers.cc preloads what a Linux driver
// needs when the program runs from an AppImage. Windows' loader needs no help.
#include "nightcap/graphics/host_vulkan_drivers.h"

namespace nightcap::graphics {
void PrepareHostVulkanDrivers() {}
}  // namespace nightcap::graphics
