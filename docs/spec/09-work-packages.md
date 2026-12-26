# 09. Work packages

Size is relative: S, M, L, XL. Do not start a package before its dependencies pass.

| WP | Name | Size | Needs |
|---|---|---|---|
| 0 | Repo, build, CI | S | none |
| 1 | Feasibility F0 to F6 | M | 0 |
| 2 | VKIntox on Windows | L | 0 |
| 3 | ELF loader | M | 1 |
| 4 | Translator and call boundary | L | 1 |
| 5 | Memory, descriptors, paths | XL | 4 |
| 6 | Threads, sync, TLS, faults | L | 4 |
| 7 | libc: format, stdio, locale, time, math | L | 4 |
| 8 | Network | M | 5, 6 |
| 9 | Java layer and framework classes | L | 5, 6, 7 |
| 10 | Window, Vulkan thunks, surface | L | 4, 6 |
| 11 | Bring-up to the home screen | XL | 3, 8, 9, 10 |
| 12 | Input and text | M | 11 |
| 13 | Audio | M | 11 |
| 14 | Sign-in, profiles, launcher | M | 11 |
| 15 | Shaders in game | M | 2, 11 |
| 16 | Performance and packaging | L | 12 to 15 |
| 17 | Web view, gamepad, voice (after v1) | L | 16 |

## Acceptance criteria

**WP0.** Subtrees added (03 §6). CI on a Windows runner builds an empty `cordial-win` and runs unit tests. `port/` licence files present.

**WP1.** Every test in `04` has a recorded result and the route is chosen by the rule in `03 §3`.

**WP2.** `vkcube` shows an effect and correct depth; overlay opens with keyboard and mouse; resize and fullscreen survive; portable unit tests in `src/tests` pass on Windows; no registry or system-wide setting is written.

**WP3.** Loads every `.so` in the APK the engine needs; relocation counts equal `llvm-readelf`; no executable guest pages; fuzzed malformed headers error cleanly.

**WP4.** Upstream `cordial-guest` tests pass on Windows; 1,000 randomised cases of mixed int/float/variadic calls match native; 64 threads × 1,000,000 atomic increments give the exact total; `JNI_OnLoad` returns `0x10006` with every missing import named.

**WP5.** Model-based tests for mapping and descriptor operations; path escape tests; a test binary (compiled for Android arm64 with the NDK) covering `open`, `stat`, `readdir`, `rename`, `mmap`, `epoll`, `eventfd`, `timerfd` produces the same output translated on Windows as on Linux.

**WP6.** Same style of NDK test for every pthread and semaphore import, run 1,000 times without hang; TLS destructors and `longjmp` behave.

**WP7.** NDK tests for every formatting, scanning, wide-character, locale, time and math import match a real bionic run (Android emulator or device used only as a test oracle).

**WP8.** NDK test does DNS, TCP, TLS-sized transfers and UDP loss handling.

**WP9.** Every Java member the engine asked for during WP11 is answered or deliberately refused; the unanswered report is empty of crashes.

**WP10.** A translated test renders a triangle and textured cube through the thunks with validation layers clean; layout check shows 0 differences.

**WP11.** Reaches `APP_READY (Landing)` three runs in a row; clean exit 0.

**WP12.** Walk, jump, turn the camera, chat with IME, paste.

**WP13.** Game audio for 10 minutes, device unplug survives.

**WP14.** Quick Sign-in, restart, still signed in; second profile runs beside the first; bad APK refused.

**WP15.** `07 §5` passes in a live experience for 30 minutes.

**WP16.** `00` definition of done, from a clean Windows user account, using only the zip.

## Rules for each package

- Evidence in `results/WPn.md`: commit, machine, commands, output.
- A failing check is written down, not skipped.
- If a package shows a design assumption is wrong, change the spec first.
