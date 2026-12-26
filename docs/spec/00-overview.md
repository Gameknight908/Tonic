# 00. Overview

## Goal

Run Roblox's unmodified Android client on Windows through a port of Cordial, with VKIntox post-processing that can read the game's depth buffer.

## Definition of done (v1)

On the owner's Windows PC, from one launcher command:

1. The client reaches the Roblox home screen from an APK it downloads itself (below) or one the user supplies.
2. The user signs in with Quick Sign-in (code flow) and stays signed in after restart.
3. The user joins an experience and plays 30 minutes with keyboard, mouse and sound, without a crash.
4. VKIntox is active, `DisplayDepth.fx` shows correct scene depth, and one depth effect (ambient occlusion) works.
5. Frame time is measured and written down. Target: median 60 fps or better at 1080p. If the route cannot reach it, that is reported, not hidden.

## Getting the APK

Added at the owner's request: upstream's downloader (`cordial-update`) runs on Windows. It fetches from APKPure, a third-party mirror, and refuses anything whose Roblox signature does not verify (upstream ADR-025). The monolithic archive carries the arm64 engine. `cargo run --release -p cordial-update --example fetch_arm64 -- <dir>`. The APK is never committed or shipped.

## Not in v1

Frame generation (MAKO), VR, the macOS "rosemary" runtime, plugins (Deno), Discord presence, in-experience web pages, voice chat, gamepad rumble, ARM64 Windows, a graphical settings app.

## Alternatives that are not this port

| Option | Effort | Catch |
|---|---|---|
| Dual-boot Linux, run Cordial or Sober with VKIntox | Low | Not Windows. VKIntox's README shows it on Sober; on Cordial it is UNVERIFIED. |
| Cordial inside WSL2 | Low to try | Vulkan goes through a translation driver over Direct3D 12. Depth and speed UNVERIFIED. |

## Words used

- **Engine**: `libroblox.so`, the native library inside the APK.
- **Guest / host**: code from the APK / our Windows code.
- **Route A / Route B**: run the x86-64 engine directly / translate the arm64 engine (see `03`).
- **READ / MEASURED / UPSTREAM / UNVERIFIED**: seen in source / run by you / reported by upstream's docs / not established.

## Sources and pins

| Project | Commit | Licence |
|---|---|---|
| [Cordial](https://github.com/luohoa97/cordial) (`upstream/cordial`, workspace 0.36.2, 139 commits after that tag) | `3b6a29d6a8ba04b8517d8bc3be1e4d3a78e58cd7` | GPL-3.0-or-later |
| [VKIntox](https://github.com/VKIntox/VKIntox) (`upstream/VKIntox`, 13 commits after v0.3.0-preview.3) | `772f9f1403940eb6887aa394d36ca79ee2d32f17` | GPL-3.0-or-later plus zlib parts |

Everything in `01` and `02` is READ from these commits unless marked otherwise. Nothing was built or run while writing this spec.

**Not read:** VKIntox's `imgui`, `reshade` compiler fork and `builtInShaders` submodules (their host was unreachable from where the spec was written). Inspect them first in WP2.
