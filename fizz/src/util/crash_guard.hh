#pragma once

// Windows: the shader compiler's crashes are caught where it is called, as the
// signal handlers do on Linux.

#include <functional>

namespace VKIntox
{
    // Runs `work`. False if it stopped on a processor fault (bad access,
    // divide by zero and the like). C++ exceptions pass through.
    bool runGuarded(const std::function<void()>& work);
} // namespace VKIntox
