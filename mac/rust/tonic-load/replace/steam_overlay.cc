// SPDX-License-Identifier: GPL-3.0-or-later
// Nightcap's Steam bridge replays input to X11, which Windows does not have:
// Steam hooks a Windows game by itself.
#include "window/steam_overlay.h"

namespace nightcap::window {

struct SteamOverlayBridge::Link {};
SteamInputBatch ToSteamInput(const SDL_Event&, float, SteamPointer&) { return {}; }
std::unique_ptr<SteamOverlayBridge> SteamOverlayBridge::Open() { return nullptr; }
SteamOverlayBridge::~SteamOverlayBridge() = default;
void SteamOverlayBridge::Focus(bool) {}
bool SteamOverlayBridge::Take(const SDL_Event&, float) { return false; }

}
