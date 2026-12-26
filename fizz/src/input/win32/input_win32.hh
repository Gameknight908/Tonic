#pragma once

// Input on Windows: the game's window procedure is wrapped, so that what lands
// on the overlay stays there and everything else goes on to the game.

#include <cstdint>
#include <string>

#include "input/common/keyboard_input.hh"
#include "input/common/mouse_input.hh"

namespace VKIntox
{
    // Wraps the window's procedure. Safe to call again with the same window.
    void attachWin32Window(void* window);

    uint32_t      convertToKeySymWin32(std::string name);
    bool          isKeyHeldWin32(uint32_t ks);
    // Held, or tapped since this was last asked about the key.
    bool          wasKeyPressedWin32(uint32_t ks);
    KeyboardState getKeyboardStateWin32();
    MouseState    getMouseStateWin32();

    // Tells the program that owns the window that the menu wants the pointer,
    // by a window property it can look for before holding the mouse.
    void setWin32MenuOpen(bool open);

    // Whether the program that owns the window wants effects left off and not
    // yet built, as Tonic does outside a game. A window property again.
    bool shadersHeldWin32();
} // namespace VKIntox
