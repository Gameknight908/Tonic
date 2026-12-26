// Which window the game draws into, on Windows: `wayland_display.cc`'s place.

#include "input/wayland/wayland_display.hh"
#include "input/win32/input_win32.hh"

#include <atomic>
#include <mutex>

namespace VKIntox
{
    namespace
    {
        std::mutex        surfaceMutex;
        uint64_t          capturedSurface = 0;
        std::atomic<bool> captured{false};
    } // namespace

    SurfaceKind getSurfaceKind()
    {
        return captured.load(std::memory_order_acquire) ? SurfaceKind::Win32 : SurfaceKind::Unknown;
    }

    bool isWayland()
    {
        return false;
    }

    bool isX11()
    {
        return false;
    }

    bool isWin32()
    {
        return captured.load(std::memory_order_acquire);
    }

    bool setWin32Window(uint64_t vkSurface, void* window)
    {
        if (!window)
            return false;
        std::lock_guard<std::mutex> guard(surfaceMutex);
        capturedSurface = vkSurface;
        captured.store(true, std::memory_order_release);
        attachWin32Window(window);
        return true;
    }

    bool clearWin32Window(uint64_t vkSurface)
    {
        std::lock_guard<std::mutex> guard(surfaceMutex);
        if (vkSurface != capturedSurface)
            return false;
        capturedSurface = 0;
        captured.store(false, std::memory_order_release);
        return true;
    }
} // namespace VKIntox
