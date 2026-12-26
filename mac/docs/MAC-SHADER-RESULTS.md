# Depth shaders on the Mac build

Tested on Windows 11 with an RTX 4060, Metal on Vulkan, starting from a0138f3.
Add-on: the one Tonic installs in `%LOCALAPPDATA%\Tonic\shaders`.

## Works

- Builds with `ci/build-windows.ps1`.
- The "Depth shaders" switch shows in the settings panel and saves.
- The run log says `[tonic] shaders: on`, and the layer loads.
- The add-on picks Roblox's main depth buffer (window size, format 126, 4x MSAA).
- Depth is the right way round: `DisplayDepth` shows near dark, far white, the
  floor as a floor, lined up with the character. No depth fix was needed.
- The menu opens and takes clicks. It uses the add-on's own menu key (Delete on
  this PC); Insert was not tried. Scroll Lock turns effects on and off.
- Presets load and change the picture.
- Closing the game did not crash, and sign-in was kept.

## Fixed

- **Get effects failed** with "Tonic's downloader did not run". The menu runs
  the game's own program with `--effects`, which TonicMac.exe did not
  understand. Tonic's downloader is now in `rust/tonic-load/src/packs.rs`.
  Listing and downloading a pack work from the command line; a download started
  from the menu was not retried after the fix.

## Frame rate

Roblox caps at 240 here, so "240" means the cap, not the most it can do.

| Preset "Bloxshade Low No-SSR No-DOF" (7 effects) | FPS |
|---|---|
| Mac build, 1600x900 | 239-240 |
| Mac build, maximized 1920x1009 | 212-240 |
| Tonic for Windows (Android client), 1600x900 | 240 |

Heavier chains on the Mac build, maximized:

| Effects | FPS |
|---|---|
| 10, with `NGLighting`, `qUINT_mxao`, `qUINT_ssr` | 60-70 |
| "Bloxshade Ultra" (11), depth capture on | about 54 |
| "Bloxshade Ultra" (11), `depthCapture = off` | about 236 |

With the switch off this build was not measured. Before the switch existed
(5c5f75f1), the same day, it ran at about 530 with the frame limit unlimited.

## Depth direction

The add-on already tells effects that Roblox's depth is reversed (Tonic's
181a7a6), and the Mac build gets the right picture with that, as Android does.

## Open

- **Heavy presets have not been compared with Tonic for Windows.** Only the
  7-effect preset was. So it is not known whether their cost is particular to
  the Mac build.
- The likely cost is depth effects working on real depth: with only
  `DisplayDepth`, capture on, it held 240.
- One run with the 7 effects ran at 76-91. Later runs of the same setup held
  212-240. The cause is not known.
