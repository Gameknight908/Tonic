# 05. Linux dependencies and replacements

| Linux dependency | Used by | Windows replacement | Detail |
|---|---|---|---|
| ELF loading, bionic linker port | `cordial-linker-sys` | Own small ELF loader in Rust | 06 §1 |
| System V calls | everything | `extern "sysv64"` handlers; a Win64 bridge for Windows DLLs | 06 §2 |
| glibc (about 500 forwarded symbols) | `symtab.rs` | Own guest libc | appendix |
| `%fs` TLS from glibc | engine (x86-64) | Route B: `TPIDR_EL0` block. Route A: F1 | 06 §6 |
| Raw syscalls | engine, `guest_sys.rs` | Trap `svc #0`, translate to our handlers | 06 §8 |
| `mmap`, `mprotect`, `madvise` | engine, loader, `code.rs` | One `VirtualAlloc` arena | 06 §3 |
| `membarrier` | `cordial-guest/jit.rs` | `FlushProcessWriteBuffers` | 06 §3 |
| File descriptors, `O_*`, `stat` | engine | Own descriptor table | 06 §4 |
| `/proc`, `/system`, Android paths | engine, `system_paths.cpp` | Path layer | 06 §5 |
| pthreads, semaphores, futex-style waits | engine, shims | SRWLOCK, CONDITION_VARIABLE, `WaitOnAddress` | 06 §6 |
| POSIX signals | shims, crash handler | Vectored exception handler; guest handlers recorded, not installed | 06 §9 |
| epoll, eventfd, timerfd, pipe | looper, engine | Own waitables, IOCP or wepoll | 06 §4 |
| BSD sockets, resolver | engine's cURL and RTC | Winsock translation | 06 §7 |
| `libjnivm` (`dlfcn`, `pthread`) | Java layer | Build with `clang-cl`; it already has a `_WIN32` branch | 06 §10 |
| Wayland, X11, GTK window | `android/window.rs`, `wayland/`, `cordial-window` | Win32 window (`windows` crate) | 08 §1 |
| XInput2, Wayland input, IME | `android/input` | Raw Input, `WM_*`, TSF/IMM | 08 §2 |
| evdev gamepads | `gamepad.rs` | XInput, later GameInput | 08 §3 |
| Vulkan Wayland/Xlib surface | `vulkan.rs` | `VK_KHR_win32_surface` | 07 |
| Host EGL/GLES (Mesa) | `gl.rs` | Honest failing stubs in v1; ANGLE later | 07 |
| PipeWire, PulseAudio, ALSA, OSS | `native/*backend*` | WASAPI | 08 §4 |
| WebKitGTK | `webview.rs`, `cordial-window` | None in v1; WebView2 later | 08 §5 |
| Secret Service over D-Bus | `secrets.rs` | DPAPI (`CryptProtectData`) | 08 §6 |
| `flock` profile locks | `profile.rs` | `LockFileEx` | 08 §6 |
| Unix sockets (control, protocol) | `devctl.rs`, `cordial-protocol` | Named pipes, or drop in v1 | 08 §7 |
| XDG directories | everywhere | `%APPDATA%`, `%LOCALAPPDATA%` | 08 §6 |
| Deno + bubblewrap plugins | `cordial-plugin*` | Out of v1. No sandbox equivalent yet, so do not run plugins unsandboxed | 00 |
| GameMode, AT-SPI, NetworkManager, notifications | various | Out of v1 | |
| Flatpak, AppImage, deb/rpm | packaging | Portable zip | 08 §8 |
| Fonts from the host | `/system/fonts` | Ship Noto fonts (OFL) | 06 §5 |
| CMake/Clang build for Linux | `native/CMakeLists.txt`, `build.rs` | `clang-cl` + Ninja; new CMake branches | 09 WP0 |
