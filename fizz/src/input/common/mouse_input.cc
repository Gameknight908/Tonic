#include "input/common/mouse_input.hh"

#include <mutex>

#include "util/logger.hh"
#include "input/wayland/wayland_display.hh"

#ifdef _WIN32
#include "input/win32/input_win32.hh"
#else
#include "input/wayland/mouse_input_wayland.hh"
#include "input/x11/mouse_input_x11.hh"
#endif

namespace VKIntox
{
    namespace
    {
        std::mutex mouseMutex;
        MouseState currentMouse;
        MouseState previousMouse;
        bool frameSampled = false;
        bool havePrevious = false;

#ifdef _WIN32
        MouseState readBackendMouse()
        {
            return getMouseStateWin32();
        }
#else
        void warnUnsupportedMouseOnce(const char* message)
        {
            static bool warned = false;
            if (!warned && !isWayland() && !isX11())
            {
                Logger::warn(message);
                warned = true;
            }
        }

        MouseState readBackendMouse()
        {
            if (isWayland())
                return getMouseStateWayland();
            if (isX11())
                return getMouseStateX11();

            warnUnsupportedMouseOnce("unsupported Vulkan surface: mouse polling disabled; returning default state");
            return MouseState();
        }
#endif

        void sampleLocked()
        {
            MouseState state = readBackendMouse();
            if (havePrevious)
            {
                state.deltaX = state.x - previousMouse.x;
                state.deltaY = state.y - previousMouse.y;
            }
            previousMouse = state;
            havePrevious = true;
            currentMouse = state;
            frameSampled = true;
        }
    }

    void beginMouseInputFrame()
    {
        std::lock_guard<std::mutex> lock(mouseMutex);
        sampleLocked();
    }

    MouseState getMouseState()
    {
        std::lock_guard<std::mutex> lock(mouseMutex);
        if (!frameSampled)
            sampleLocked();
        return currentMouse;
    }
} // namespace VKIntox
