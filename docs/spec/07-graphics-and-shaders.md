# 07. Graphics and shaders

## 1. Vulkan path

```
engine -> guest stubs (generated from vk.xml) -> cordial vulkan shim -> vulkan-1.dll -> VKIntox -> driver
```

- Generate arm64 thunks for all core and used extension commands (upstream has the generator for the VR path; `guest_vk*.rs`).
- Keep `android/vulkan.rs` behaviour, with these changes:
  - advertise `VK_KHR_android_surface` when `VK_KHR_win32_surface` exists, and rewrite it back;
  - `vkCreateAndroidSurfaceKHR` -> `vkCreateWin32SurfaceKHR(hinstance, hwnd)`;
  - surface extent comes from the client rectangle;
  - handle minimise (zero extent), resize, DPI change and `VK_ERROR_OUT_OF_DATE_KHR`;
  - present mode: MAILBOX, else FIFO.
- Keep `vulkan_etc.rs` (ETC2 emulation). Verify on the owner's GPU.
- Keep `frame_pacing.rs` behaviour for refresh rate.
- `VkAllocationCallbacks` and debug callbacks from the guest are wrapped or removed.
- Ship SPIR-V as the engine provides it; do not edit game shaders beyond what upstream already does.

GLES/EGL: v1 exports all 91 symbols as failing stubs so the engine loads and picks Vulkan. If it calls EGL anyway, record which calls, then consider ANGLE.

## 2. VKIntox port (WP2)

Build with Meson and `clang-cl`, `-Dfg_engine=false`, output `VKIntox.dll`.

| Linux piece | Windows work |
|---|---|
| `VK_LAYER_EXPORT` visibility | `__declspec(dllexport)` or a `.def` file for both `GetProcAddr` exports |
| `vkCreateWaylandSurfaceKHR`/Xlib/Xcb intercepts | intercept `vkCreateWin32SurfaceKHR`, keep the `HWND` |
| `input/x11`, `input/wayland`, XTest | new `input/win32`: subclass the window (`SetWindowSubclass`), consume `WM_*` and `WM_INPUT` over overlay rectangles, release mouse capture while the menu is open |
| `wayland_interpose.cc`, syncobj gate, pointer constraints | delete on Windows |
| `/proc/self/exe` | `GetModuleFileNameW` |
| `dlsym(RTLD_NEXT, ...)` | dispatch table only; never fall through to a global symbol |
| `sigsetjmp` compiler guard, crash `sigaction` | SEH `__try/__except` around the compiler; no process-wide crash hooks |
| `fork`/`execvp` open link | `ShellExecuteW`, `http(s)` only |
| portal (D-Bus) dialog | `IFileOpenDialog` on its own thread |
| `HOME`, `XDG_*` | `%APPDATA%\VKIntox` |
| atomic config write | `ReplaceFileW` |
| external memory/semaphore **fd** | compiled out with frame generation |
| `shm_open`, `mmap` in Wayland input | gone with Wayland |

Also check the `reshade` fork builds with `clang-cl` (ReShade itself is a Windows project, but this fork is UNVERIFIED), and `imgui`'s fork.

## 3. Loading the layer safely

- Ship `VKIntox.dll` and a manifest **without** `enable_environment` in the app folder.
- Needs a Vulkan loader new enough for `VK_ADD_LAYER_PATH` (1.3.234 or later); `--doctor` checks it.
- The launcher sets, **for the child process only**: `VK_ADD_LAYER_PATH=<app>\layers` and `VK_INSTANCE_LAYERS=VK_LAYER_VKINTOX_post_processing`.
- **Never** register it under the `ImplicitLayers` registry keys and never set these variables system-wide. That would load it into other games, including the official Roblox client with Hyperion.
- Off by default; a launcher flag `--shaders` turns it on.

## 4. Depth

- The Android renderer is a mobile path: expect transient and multisampled depth. VKIntox handles both (READ); verify on each GPU.
- Require Manual graphics quality when effects are on. Change the setting only with the user's consent, and restore it.
- Debug order: `VKINTOX_LOG_LEVEL`, pass log (`VKINTOX_PASS_LOG`), depth dump (`VKINTOX_DEBUG_DUMP_DEPTH_COPY`), then RenderDoc on `vkcube` or a recorded test scene only, not on the live game.
- Test reversed depth and far-plane settings with `DisplayDepth.fx` and record the correct preprocessor values in a shipped Roblox preset.
- Rebind the overlay key to `Insert` and the toggle to `Scroll Lock` in the shipped config (UNVERIFIED that neither clashes).
- Screenshots from the runtime will not show effects. Use Windows capture.

## 5. Acceptance

Depth view lines up with geometry at 1080p and 1440p, after resize, fullscreen toggle, leaving and joining; ambient occlusion visible; no validation errors caused by us; overlay opens, takes input, closes, and the camera still works.
