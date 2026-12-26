# Depth shaders on Windows (optional add-on)

The add-on is called **Fizz** wherever a person sees it. It is VKIntox
underneath, and files, folders and settings keep VKIntox's names so that its
updates still merge. There is no frame generation, and no tab for it.

VKIntox built as `vkintox.dll`, a Vulkan layer that runs ReShade effects with
depth over Tonic's game window. Tonic works without it.

## Build

Needs Visual Studio's clang-cl, CMake and Ninja, and the three submodules:

    git submodule update --init fizz/src/vendor/imgui fizz/src/vendor/reshade fizz/assets/builtInShaders
    powershell -ExecutionPolicy Bypass -File fizz\src\windows\build.ps1

That installs to `%LOCALAPPDATA%\Tonic\fizz`. Then turn on **Depth shaders**
in Tonic (Graphics page on the Android or Mac tab; the row only shows once the add-on is there).

An installed add-on updates itself when Tonic opens, from the `TonicShaders.zip`
that `.github/workflows/fizz.yml` publishes (only while the repository is
public). Only the layer, the built-in effects and the fonts are replaced.

## In game

Insert opens the menu. Scroll Lock turns the effects off and on. The log is in
`%LOCALAPPDATA%\Tonic\fizz\config\VKIntox\vkintox.log`.

## Depth is reversed

**Keep this in mind for anything that reads depth.** Roblox draws near as 1 and
far as 0, the opposite of what many effects and presets assume (Bloxshade's say
`RESHADE_DEPTH_INPUT_IS_REVERSED=0`). `effect_reshade.cc` therefore defines it
as 1 before anything else, and that wins over the preset's line.

Told the wrong way round, effects do not fail; they just look bad. A second copy
of the character floats above it (reflections), the character turns black
(ambient occlusion), or white outlines and vertical streaks appear. Raw depth
also looks all black, since nearly every value is close to 0. Check this first,
and check new depth code (built-in shaders, depth resolve) against it.

## Effect packs

Shaders > Get effects lists packs to download. `get_effects.cc` draws the page
and runs the game's own program with `--effects list | get <names> | remove <names>`; the lists and
the downloading are in `cordial-win-load/src/packs.rs`. Each pack is a folder in
`config\VKIntox\reshade\catalogue`, with `Shaders` and `Textures` inside.
Bloxshade also has `Presets`: they are copied to `configs\shaders`, where the
panel saves changes to them.

## The panel's look

- `widgets.patch` changes how ImGui's widgets are sized and drawn. ImGui is a
  submodule, so the build patches copies of its two files; after moving the
  submodule, make the patch again. The row sizes in `overlay/` assume the patch,
  and the Linux build does not apply it, so its rows would be too tight.
- `theme.colors` holds the colours. The first install copies it over the
  panel's own theme (kept as `theme.colors.old`) and puts the tabs on top. A
  marker, `look-1`, stops later installs from doing that again.
- Text is Inter and icons are Lucide, from `assets/font`.

## What differs from Linux

- No frame generation.
- Loaded only into Tonic's game process, through that process's environment.
  Never register it in the registry or set `VK_INSTANCE_LAYERS` system-wide:
  that would load it into every Vulkan program, the official Roblox included.
- `spv/` holds the layer's own shaders, compiled ahead so that no Vulkan SDK is
  needed.
