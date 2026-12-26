# 10. Testing

## Levels

1. **Unit:** Rust and C++ on Windows CI.
2. **Guest conformance:** small C programs built with the Android NDK for arm64, run under our translator on Windows; expected output recorded from real bionic. This is the main safety net for `06`.
3. **Graphics:** triangle, textured cube, depth scene, validation layers on.
4. **Engine smoke (owner's machine only):** load, `JNI_OnLoad`, home screen. Never in CI: it needs the Roblox APK.
5. **Play (manual, throwaway account):** the checklist below.

## Play checklist

Start; sign in; restart; join a simple place; move and camera; chat; sound; resize; fullscreen; alt-tab; minimise for 5 minutes; leave; join another; shaders on; overlay; shaders off; quit. 30 minutes total.

## Measurements

Frame time p50/p95/p99, stalls over 50 ms, CPU per thread, memory, join time. Same place, same settings, at least 3 runs. Compare with Cordial on Linux on the same PC.

## Logs

One log per run under `%LOCALAPPDATA%\CordialWin\logs`, ten kept, secrets removed. Include the Roblox build number and Cordial commit. Every unimplemented import logs its name once.

## When Roblox updates

Diff the import list and Java member report against the last good build before anything else. A new import fails by name.
