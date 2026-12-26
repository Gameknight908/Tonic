# 01. Cordial as it is

Paths are relative to `upstream/cordial`.

## Shape

- `cordial-shell`: GTK4/libadwaita launcher (profiles, settings, updates).
- `cordial-run` (`crates/cordial-runtime/src/bin/load/`): one process, one window, one engine.
- The shell starts it with `--lib-dir --apk --profile --host-libc --game-activity --run`.
- About 170,000 lines of Rust plus about 24,000 of C++/C in `native/`. `cordial-runtime` is the largest crate (about 76,000 lines).

## Startup order (`bin/load/main.rs`)

1. Parse arguments, lock the profile, export the device identity.
2. Start host services, build the symbol table, load `libroblox.so`.
3. Call `JNI_OnLoad`.
4. `activity::bring_up`: set data directories and flags, open the window, call `GameActivity.initializeNativeCode`, hand over the surface, start the app bridge, run the session.

`docs/analysis/startup-order.md` lists every step and what breaks if it moves. Follow it exactly.

## Loading the engine

- `crates/cordial-linker-sys` + `native/shim.cpp` wrap a port of Android's own (bionic) linker from `third_party/mcpelauncher-linker`.
- Cordial registers **virtual libraries** (`libc.so`, `libandroid.so`, `libEGL.so`, ...) that exist only as symbol tables (`symtab.rs`).
- Each import is answered one of three ways: Cordial's own code (about 99), the host glibc (about 502), or a stub that reports failure (about 49). Counts are UPSTREAM (`docs/architecture.md`).
- `patches/0005` (RELR) and `0006` (arm64 objects) change loader behaviour. `patches/apply.rs` builds from a patched copy.
- The engine also `dlopen`s `libvulkan.so.1`, `libandroid.so`, `libmediandk.so`, `libc.so`, `libcamera2ndk.so` (UPSTREAM, `patches/README.md`).

## bionic vs glibc (`src/bionic/`)

Different layouts are wrapped by hand: `sem_t`, `pthread_cond_t`, `sigset_t`, `struct sigaction`, `addrinfo` (`native/netdb_compat.cpp`), paths (`native/system_paths.cpp`), allocator-returning calls (`native/foreign_alloc.cpp`). Much of the rest works on Linux only because bionic and glibc agree. **On Windows none of that free agreement exists.**

## Java side

- `third_party/libjnivm` stands in for Android's Java runtime.
- `native/*.cpp` (`android_classes`, `game_activity`, `init_params`, `audio_classes`, `cookies`, ...) answer the Java calls.
- Rust calls the engine's `Java_com_roblox_*` natives directly (`bin/load/`).

## Framework (`src/android/`)

Assets (`asset.rs`, reads the APK zip, supports overlays), looper (`looper.rs`, epoll + eventfd), window (`window.rs` X11, `wayland/`), Vulkan (`vulkan.rs`), input, gamepad, clipboard, accessibility, text boxes.

## Graphics

- `vulkan.rs` exports only `vkGetInstanceProcAddr`. It turns `VK_KHR_android_surface` into the Wayland or Xlib surface, adjusts swapchain present mode and a few queries, and forwards everything else.
- The renderer is chosen by absence: without `libvulkan` the engine falls back to GLES (91 `gl*`/`egl*` imports).
- `vulkan_etc.rs` emulates ETC2 textures where the driver lacks them. Desktop NVIDIA and AMD lack ETC2 (UNVERIFIED per GPU), so **this is needed on Windows**.
- Shaders: the shell only sets `ENABLE_VKBASALT=1` for vkBasalt (`docs/adr/ADR-041`). VKIntox is a fork in the same family and loads the same way (`ENABLE_VKINTOX=1`).
- Screenshots are read from the swapchain before layers run, so they never show effects.

## The translated path (important)

`crates/cordial-guest` runs an **arm64** engine on x86-64 with the dynarmic translator. Upstream uses it for the Meta Quest VR build (`--guest-arm64 --app-bridge`, feature `vr`). Design and measurements: `docs/vr/dynarmic-design.md`.

- Guest imports are 16-byte `svc #id` stubs; a dispatcher builds a host call from a per-function type list (`abi.rs`, `native/host_call_x86_64.S`).
- Host-to-guest calls use generated entry points (`entry.rs`). Vulkan, OpenXR and JNI tables are generated (`tools/vr/`).
- Thread-local storage is a small block we provide through `TPIDR_EL0`. No host segment register is involved.
- Raw `svc #0` system calls are trapped and translated (`guest_sys.rs`).
- Limits at this commit: Quest build only, needs an OpenXR session, **no `GameActivity`, no GL**.
- UPSTREAM speed on an i9-13900KS, in VR (two eye views): about 61 to 68 frames/s at 72 Hz (design doc section 9.9).

## Policy worth keeping

`docs/adr/ADR-001`: no hooking, patching or memory access into the engine, absent from the code rather than switched off. This port keeps that rule.

## Known upstream gaps

Experimental. Loading screen can stall after sign-in (#92). NVIDIA untested upstream (`docs/nvidia.md`). See `docs/status.md`.
