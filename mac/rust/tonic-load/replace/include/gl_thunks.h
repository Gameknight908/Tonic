// SPDX-License-Identifier: GPL-3.0-or-later
// Mac code calls OpenGL the System V way; Windows drivers take the Windows one.
// Each function Mac code may call gets a converter of its own type, which calls
// whatever driver function its slot holds.
#pragma once
#define GL_GLEXT_PROTOTYPES
#include <windows.h>
#include <GL/gl.h>
#include <GL/glext.h>

#include <cstddef>

namespace nightcap::darwin {

template <class Function, void*** Slots, std::size_t Index>
struct GlThunk;

template <class Result, class... Args, void*** Slots, std::size_t Index>
struct GlThunk<Result (*)(Args...), Slots, Index> {
    static __attribute__((sysv_abi)) Result call(Args... args) {
        return reinterpret_cast<Result (*)(Args...)>((*Slots)[Index])(args...);
    }
};

}  // namespace nightcap::darwin
