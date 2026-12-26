# 02. VKIntox as it is

Paths are relative to `upstream/VKIntox`.

## What it is

A Vulkan layer (`VK_LAYER_VKINTOX_post_processing`) that runs ReShade `.fx` shaders on the game's final image, finds and resolves the game's depth buffer, and draws an ImGui menu over it. It came from vkBasalt (through forks). Enabled by `ENABLE_VKINTOX=1`. Built with Meson, C++2a. Linux first (X11 and Wayland).

## Parts

| Area | Files | Portable? |
|---|---|---|
| Layer entry points and dispatch | `src/layer/vkintox.cc` (about 7,500 lines) | Mostly; a few POSIX calls |
| Depth detection, resolve, MSAA | `src/depth/`, `src/shaders/glsl/depth_resolve*` | Yes |
| Effects and ReShade compile | `src/effects/`, vendored `reshade` fork | Yes, except the crash guard |
| Swapchain, render passes, memory | `src/render/` | Yes |
| Overlay menu | `src/overlay/`, vendored `imgui` | Yes, except dialogs and input |
| Keyboard, mouse, input blocking | `src/input/{x11,wayland,sdl,common}` | **No**, rewrite for Win32 |
| Frame generation | `src/framegen/` | **No**, out of scope (ships a Linux binary) |

## How depth works (READ, `depth.cc`, `depth_state.hh`)

1. Watches image, view, render pass and dynamic-rendering creation and use.
2. Picks a depth attachment whose size matches the swapchain (within 128 px), never a colour or swapchain image.
3. Forces `storeOp = STORE` so depth survives the pass.
4. Records sample count and "transient" images, then copies or shader-resolves to a single-sample texture, handling active area, inverted depth and MSAA.
5. Effects sample that texture through ReShade's depth semantic.

All of this is plain Vulkan on the driver side. Nothing reads the game's process memory. It does run inside the runtime's process, as any Vulkan layer does.

## Linux-only code found

- Input backends and `wayland_interpose.cc` (wraps `wl_proxy_add_listener`, reopens itself `RTLD_GLOBAL`).
- `vkintox.cc`: `/proc/self/exe` process filter, `dlsym(RTLD_NEXT, "vkQueueSubmit")`, `sigaction` crash handling, external memory and semaphore **file descriptor** extensions (frame generation only).
- `reshade_parser.cc`: `sigsetjmp`/`siglongjmp` around the shader compiler.
- `util/util.cc`: `fork` + `execvp` to open links. `util/portal_dialog.cc`: GLib/D-Bus file dialog.
- `config/*.cc`, `util/logger.cc`: `HOME`, `XDG_*`, `/proc/self/exe`.

## Defaults that matter

- Keys: `End` toggles effects, `Home` opens the overlay (`config/default_config.hh`). `Home` is also a Roblox chat key.
- Config: `~/.config/VKIntox/`.
- Roblox note from its README: set graphics to Manual, because Automatic keeps changing resolution and effects blink.

## Licence detail

README: original code GPL-3.0-or-later, inherited vkBasalt/overlay/vkDaedalus code zlib. `packaging/debian/copyright` and the Arch `PKGBUILD` still say only Zlib. Treat the whole as GPL-3.0-or-later and keep both licence texts.
