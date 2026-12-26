// SPDX-License-Identifier: GPL-3.0-or-later
//
// The Get effects page. Tonic itself lists and downloads the packs: this runs
// it with --effects beside the game and reads what it prints (packs.rs).

#ifndef GET_EFFECTS_HH_INCLUDED
#define GET_EFFECTS_HH_INCLUDED

namespace VKIntox::GetEffects
{
    // Draws the page. True when the player goes back.
    bool draw();

    // True once after packs came or went.
    bool takeChanged();
}

#endif // GET_EFFECTS_HH_INCLUDED
