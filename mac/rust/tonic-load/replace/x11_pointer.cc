// SPDX-License-Identifier: GPL-3.0-or-later
// Holding the pointer through X11: SDL does it by itself on Windows.
#include "window/x11_pointer.h"

namespace nightcap::window {

bool X11Pointer::Hold(WindowPoint) { return false; }
void X11Pointer::Release() {}

}
