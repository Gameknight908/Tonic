#include "input/win32/input_win32.hh"

#include <windows.h>

#include <mutex>
#include <unordered_map>
#include <unordered_set>

#include "input/common/input_blocker.hh"

// Keys are named and numbered as X11 does (`keysymdef.h`), which is what the
// overlay, the config file and ReShade's uniforms already speak.

namespace VKIntox
{
    namespace
    {
        struct NamedKey
        {
            const char* name;
            uint32_t    keysym;
            int         vk;
        };

        const NamedKey namedKeys[] = {
            {"BackSpace", 0xff08, VK_BACK},     {"Tab", 0xff09, VK_TAB},          {"Return", 0xff0d, VK_RETURN},
            {"Pause", 0xff13, VK_PAUSE},        {"Scroll_Lock", 0xff14, VK_SCROLL}, {"Escape", 0xff1b, VK_ESCAPE},
            {"Home", 0xff50, VK_HOME},          {"Left", 0xff51, VK_LEFT},        {"Up", 0xff52, VK_UP},
            {"Right", 0xff53, VK_RIGHT},        {"Down", 0xff54, VK_DOWN},        {"Page_Up", 0xff55, VK_PRIOR},
            {"Page_Down", 0xff56, VK_NEXT},     {"End", 0xff57, VK_END},          {"Print", 0xff61, VK_SNAPSHOT},
            {"Insert", 0xff63, VK_INSERT},      {"Menu", 0xff67, VK_APPS},        {"Num_Lock", 0xff7f, VK_NUMLOCK},
            {"Caps_Lock", 0xffe5, VK_CAPITAL},  {"Delete", 0xffff, VK_DELETE},    {"space", 0x20, VK_SPACE},
            {"Shift_L", 0xffe1, VK_LSHIFT},     {"Shift_R", 0xffe2, VK_RSHIFT},   {"Control_L", 0xffe3, VK_LCONTROL},
            {"Control_R", 0xffe4, VK_RCONTROL}, {"Alt_L", 0xffe9, VK_LMENU},      {"Alt_R", 0xffea, VK_RMENU},
            {"Super_L", 0xffeb, VK_LWIN},       {"Super_R", 0xffec, VK_RWIN},     {"minus", 0x2d, VK_OEM_MINUS},
            {"equal", 0x3d, VK_OEM_PLUS},       {"bracketleft", 0x5b, VK_OEM_4},  {"bracketright", 0x5d, VK_OEM_6},
            {"semicolon", 0x3b, VK_OEM_1},      {"apostrophe", 0x27, VK_OEM_7},   {"grave", 0x60, VK_OEM_3},
            {"backslash", 0x5c, VK_OEM_5},      {"comma", 0x2c, VK_OEM_COMMA},    {"period", 0x2e, VK_OEM_PERIOD},
            {"slash", 0x2f, VK_OEM_2},
        };

        // Which side a shift, control or alt press was, which the message's
        // own key code leaves out.
        int sidedKey(WPARAM key, LPARAM flags)
        {
            const bool extended = flags & (1 << 24);
            if (key == VK_SHIFT)
                return (int) MapVirtualKeyW((flags >> 16) & 0xff, MAPVK_VSC_TO_VK_EX);
            if (key == VK_CONTROL)
                return extended ? VK_RCONTROL : VK_LCONTROL;
            if (key == VK_MENU)
                return extended ? VK_RMENU : VK_LMENU;
            return (int) key;
        }

        uint32_t keySymOf(int vk)
        {
            if (vk >= 'A' && vk <= 'Z')
                return (uint32_t) (vk - 'A' + 'a');
            if (vk >= '0' && vk <= '9')
                return (uint32_t) vk;
            if (vk >= VK_F1 && vk <= VK_F24)
                return 0xffbe + (uint32_t) (vk - VK_F1);
            if (vk >= VK_NUMPAD0 && vk <= VK_NUMPAD9)
                return 0xffb0 + (uint32_t) (vk - VK_NUMPAD0);
            for (const NamedKey& k : namedKeys)
                if (k.vk == vk)
                    return k.keysym;
            return 0;
        }

        std::string nameOf(uint32_t ks)
        {
            if ((ks >= 'a' && ks <= 'z') || (ks >= '0' && ks <= '9'))
                return std::string(1, (char) ks);
            if (ks >= 0xffbe && ks <= 0xffd5)
                return "F" + std::to_string(ks - 0xffbe + 1);
            if (ks >= 0xffb0 && ks <= 0xffb9)
                return "KP_" + std::to_string(ks - 0xffb0);
            for (const NamedKey& k : namedKeys)
                if (k.keysym == ks)
                    return k.name;
            return "";
        }

        std::mutex lock;
        HWND       window   = nullptr;
        WNDPROC    original = nullptr;

        std::unordered_set<uint32_t> held;     // every key down
        std::unordered_set<uint32_t> gameHeld; // the ones the game was told of
        KeyboardState                typed;
        MouseState                   mouse;
        int                          gameButtons    = 0; // buttons the game was told of
        int                          overlayButtons = 0; // buttons the overlay took

        // Keys and buttons are looked at once per frame, and a screen that is
        // still draws rarely: these keep a tap until it has been seen.
        std::unordered_set<uint32_t> tapped;
        int                          clicked = 0;

        void note(uint32_t ks, bool pressed)
        {
            if (!pressed)
                return;
            // Modifiers are not captured as a shortcut's name.
            if (!(ks >= 0xffe1 && ks <= 0xffee))
                typed.lastKeyName = nameOf(ks);
            typed.backspace |= ks == 0xff08;
            typed.del |= ks == 0xffff;
            typed.enter |= ks == 0xff0d;
            typed.left |= ks == 0xff51;
            typed.right |= ks == 0xff53;
            typed.home |= ks == 0xff50;
            typed.end |= ks == 0xff57;
        }

        // True if the game is not to see the message.
        bool onKey(WPARAM key, LPARAM flags, bool down)
        {
            const uint32_t ks = keySymOf(sidedKey(key, flags));
            if (!ks)
                return false;
            const bool repeat = down && (flags & (1 << 30));
            {
                std::lock_guard<std::mutex> guard(lock);
                if (down && !repeat)
                    tapped.insert(ks);
                if (down)
                    held.insert(ks);
                else
                    held.erase(ks);
                note(ks, down);
            }
            queueKeyboardEvent(ks, down, repeat);
            const bool ours = isOverlayHoldingKeyboard();
            std::lock_guard<std::mutex> guard(lock);
            if (down)
            {
                if (ours)
                    return true;
                gameHeld.insert(ks);
                return false;
            }
            // A release goes to the game exactly when its press did.
            return !gameHeld.erase(ks) && ours;
        }

        bool onButton(HWND hwnd, int bit, bool down, LPARAM at)
        {
            const float x = (float) (short) LOWORD(at), y = (float) (short) HIWORD(at);
            const bool  over = isInputBlockedAt(x, y);
            std::lock_guard<std::mutex> guard(lock);
            bool& state = bit == 1 ? mouse.leftButton : bit == 2 ? mouse.rightButton : mouse.middleButton;
            state       = down;
            mouse.x     = (int) x;
            mouse.y     = (int) y;
            if (down)
            {
                clicked |= bit;
                if (over)
                {
                    overlayButtons |= bit;
                    SetCapture(hwnd);
                    return true;
                }
                gameButtons |= bit;
                return false;
            }
            const bool ours = overlayButtons & bit;
            overlayButtons &= ~bit;
            gameButtons &= ~bit;
            if (ours && !gameButtons && !overlayButtons)
                ReleaseCapture();
            return ours;
        }

        LRESULT CALLBACK procedure(HWND hwnd, UINT message, WPARAM w, LPARAM l)
        {
            bool taken = false;
            switch (message)
            {
                case WM_KEYDOWN: case WM_SYSKEYDOWN: taken = onKey(w, l, true); break;
                case WM_KEYUP: case WM_SYSKEYUP: taken = onKey(w, l, false); break;
                case WM_CHAR:
                {
                    if (w >= 0x20 && w <= 0x7e)
                    {
                        std::lock_guard<std::mutex> guard(lock);
                        typed.typedChars += (char) w;
                    }
                    taken = isOverlayHoldingKeyboard();
                    break;
                }
                case WM_MOUSEMOVE:
                {
                    const float x = (float) (short) LOWORD(l), y = (float) (short) HIWORD(l);
                    updatePointerPosition(x, y);
                    const bool over = isInputBlockedAt(x, y);
                    std::lock_guard<std::mutex> guard(lock);
                    mouse.x = (int) x;
                    mouse.y = (int) y;
                    taken   = overlayButtons || (over && !gameButtons);
                    break;
                }
                case WM_LBUTTONDOWN: case WM_LBUTTONDBLCLK: taken = onButton(hwnd, 1, true, l); break;
                case WM_LBUTTONUP: taken = onButton(hwnd, 1, false, l); break;
                case WM_RBUTTONDOWN: case WM_RBUTTONDBLCLK: taken = onButton(hwnd, 2, true, l); break;
                case WM_RBUTTONUP: taken = onButton(hwnd, 2, false, l); break;
                case WM_MBUTTONDOWN: case WM_MBUTTONDBLCLK: taken = onButton(hwnd, 4, true, l); break;
                case WM_MBUTTONUP: taken = onButton(hwnd, 4, false, l); break;
                case WM_MOUSEWHEEL:
                {
                    std::lock_guard<std::mutex> guard(lock);
                    mouse.scrollDelta += (float) GET_WHEEL_DELTA_WPARAM(w) / (float) WHEEL_DELTA;
                    taken = isInputBlockedAt((float) mouse.x, (float) mouse.y);
                    break;
                }
                case WM_SETCURSOR:
                {
                    std::unique_lock<std::mutex> guard(lock);
                    const bool over = isInputBlockedAt((float) mouse.x, (float) mouse.y);
                    guard.unlock();
                    if (over)
                    {
                        SetCursor(LoadCursorW(nullptr, (LPCWSTR) IDC_ARROW));
                        return TRUE;
                    }
                    break;
                }
                case WM_KILLFOCUS:
                {
                    std::lock_guard<std::mutex> guard(lock);
                    held.clear();
                    gameHeld.clear();
                    tapped.clear();
                    gameButtons = overlayButtons = clicked = 0;
                    mouse.leftButton = mouse.rightButton = mouse.middleButton = false;
                    break;
                }
            }
            if (taken)
                return 0;
            return CallWindowProcW(original, hwnd, message, w, l);
        }
    } // namespace

    void attachWin32Window(void* handle)
    {
        HWND hwnd = (HWND) handle;
        std::lock_guard<std::mutex> guard(lock);
        if (!hwnd || hwnd == window)
            return;
        window = hwnd;
        // The window calls into this DLL for as long as it lives, which is
        // longer than the Vulkan loader keeps the layer: never let it unload.
        HMODULE pinned = nullptr;
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                           (LPCWSTR) &procedure, &pinned);
        original =(WNDPROC) GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, (LONG_PTR) &procedure);
    }

    void setWin32MenuOpen(bool open)
    {
        std::lock_guard<std::mutex> guard(lock);
        if (!window)
            return;
        if (open)
            SetPropW(window, L"VKIntoxMenuOpen", (HANDLE) 1);
        else
            RemovePropW(window, L"VKIntoxMenuOpen");
    }

    bool shadersHeldWin32()
    {
        std::lock_guard<std::mutex> guard(lock);
        return window && GetPropW(window, L"TonicShadersHeld");
    }

    uint32_t convertToKeySymWin32(std::string name)
    {
        if (name.size() == 1)
        {
            const char c = name[0];
            if (c >= 'A' && c <= 'Z')
                return (uint32_t) (c - 'A' + 'a');
            if ((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9'))
                return (uint32_t) c;
        }
        for (uint32_t n = 1; n <= 24; n++)
            if (name == "F" + std::to_string(n))
                return 0xffbe + n - 1;
        for (uint32_t n = 0; n <= 9; n++)
            if (name == "KP_" + std::to_string(n))
                return 0xffb0 + n;
        // X11's other names for two of them.
        if (name == "Prior")
            return 0xff55;
        if (name == "Next")
            return 0xff56;
        for (const NamedKey& k : namedKeys)
            if (name == k.name)
                return k.keysym;
        return 0;
    }

    bool isKeyHeldWin32(uint32_t ks)
    {
        std::lock_guard<std::mutex> guard(lock);
        return held.count(ks) != 0;
    }

    bool wasKeyPressedWin32(uint32_t ks)
    {
        std::lock_guard<std::mutex> guard(lock);
        const bool tap = tapped.erase(ks) != 0;
        return tap || held.count(ks) != 0;
    }

    KeyboardState getKeyboardStateWin32()
    {
        std::lock_guard<std::mutex> guard(lock);
        KeyboardState state = std::move(typed);
        typed               = KeyboardState{};
        return state;
    }

    MouseState getMouseStateWin32()
    {
        std::lock_guard<std::mutex> guard(lock);
        MouseState state  = mouse;
        state.leftButton |= (clicked & 1) != 0;
        state.rightButton |= (clicked & 2) != 0;
        state.middleButton |= (clicked & 4) != 0;
        clicked           = 0;
        mouse.scrollDelta = 0.0f;
        return state;
    }
} // namespace VKIntox
