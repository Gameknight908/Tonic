<p align="center">
  <img src="docs/logo/tonic-banner.png" alt="Tonic" width="100%">
</p>

<p align="center">
  <b>Roblox, refreshed.</b><br>
  Roblox on Windows without the Windows client, from one launcher.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue" alt="License: GPL-3.0-or-later"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011%20(x64)-lightgrey" alt="Windows 10 and 11, 64-bit">
  <img src="https://img.shields.io/badge/status-early%20test%20build-orange" alt="Early test build">
  <a href="https://dsc.gg/tonicroblox"><img src="https://img.shields.io/badge/discord-join-5865F2?logo=discord&logoColor=white" alt="Join the Discord"></a>
</p>

<p align="center">
  <a href="#features">Features</a> ·
  <a href="#getting-started">Getting started</a> ·
  <a href="#files-and-accounts">Files and accounts</a> ·
  <a href="#repository">Repository</a> ·
  <a href="#credits">Credits</a> ·
  <a href="#support-tonic">Support</a>
</p>

> [!WARNING]
> Tonic is an early test build. Roblox does not support third-party clients and can act on accounts, so use one you can afford to lose. Tonic is not made or endorsed by Roblox, never touches Hyperion or the Windows Roblox client, and this repository holds nothing of Roblox's.

## Features

**Two clients, one launcher**

- **Android:** Roblox's Android app, run by a Windows port of [Cordial](https://github.com/luohoa97/cordial). The more tested of the two.
- **Mac:** Roblox's macOS app, run by a Windows port of [Nightcap Mac](https://github.com/CoderDayton/nightcap-mac).
- Roblox is downloaded and kept up to date by Tonic itself.

**Made to be comfortable**

- Matching settings pages for both clients: graphics, input, performance, audio and files.
- Up to 8 accounts, several running at once with Multi instance.
- One mods folder for both, plus your own font, cursors and character sounds.
- Fast flag editor with presets and import.
- Discord Rich Presence with the game's picture, name and maker.
- English, Spanish, Portuguese (Brazil), French, German, Russian, Japanese, Korean and Chinese (Simplified), in the launcher and Fizz's menu.

**Fizz (optional)**

- ReShade effects with depth over either client, a Windows port of [VKIntox](https://github.com/VKIntox/VKIntox).
- Built shaders are cached, so they are not rebuilt every start.

## Getting started

### Requirements

To run: 64-bit Windows 10 or 11, a graphics card with Vulkan and [Microsoft Edge WebView2](https://developer.microsoft.com/microsoft-edge/webview2/). The Mac client's Metal renderer needs Vulkan 1.3.

To build: Git, Rust (the `msvc` and `gnu` Windows targets), Visual Studio 2022 with C++ and Clang, CMake and, for the Mac client, MinGW-w64 GCC 13 or newer.

### Build

```powershell
git clone https://github.com/Gameknight908/Tonic
cd Tonic
powershell -ExecutionPolicy Bypass -File build.ps1
```

`build.ps1 -Android`, `-Mac`, `-Fizz` or `-Setup` builds one part. Fizz also needs `git.buwryy.net`, where some of its sources are kept.

```
dist\
  TonicSetup.exe  the installer: everything in one file
  Tonic.exe       the launcher
  android\        the Android client
  mac\            the Mac client and its DLLs
build\            everything made on the way; safe to delete
```

Then run `dist\TonicSetup.exe` to install, or `dist\Tonic.exe` to run it where it is.

The installer puts Tonic in `%LOCALAPPDATA%\Tonic\app`, laid out the same way, without needing an administrator, installs Microsoft's WebView2 if the PC has none, offers Start menu and desktop shortcuts, the Mac client and Fizz, and adds Tonic to Windows' list of installed apps.

## Files and accounts

Everything Tonic saves is under `%LOCALAPPDATA%\Tonic`:

| Folder | What is in it |
|---|---|
| `app` | The program itself, when the installer put it there |
| `accounts\1`, `accounts\2`, ... | What each account keeps: `android` and `mac` sign-ins and Roblox's saved files |
| `android` | The Android client, for every account: Roblox, settings, logs |
| `mac` | The Mac client, for every account: Roblox, settings, logs |
| `mods` | Your own pictures, sounds and fonts, for both clients |
| `fizz` | The shader add-on, its effects and its settings |
| `launcher` | The launcher's settings and those shared by both clients |

- **Mods** go in `mods\content`, laid out as Roblox's `content` folder is. Both clients read them in place of their own files, which stay as they are. The launcher lists any that one client has no use for.
- **Accounts** are picked from the bar at the bottom of the launcher, or under Settings > Accounts, where each can have shaders on or off and, on Mac, Metal or OpenGL.
- **Signing out**, or "Reset this account", clears what that client saved for the account. Settings and mods stay.

See also [how Roblox links accounts](docs/account-linking.md).

## Repository

| Path | What it is |
|---|---|
| [`android/`](android) | The Android client (Cordial, with the Windows port). The launcher's code is here too, as a program of its own |
| [`mac/`](mac) | The Mac client (Nightcap Mac, with the Windows port) |
| [`fizz/`](fizz) | The shader add-on (VKIntox, with the Windows port) |
| [`shared/`](shared) | Code both clients use |
| [`docs/`](docs) | The port's original spec, logos and Discord pictures |
| [`scripts/`](scripts) | `merge-upstream.sh` |
| `upstream/` | The Cordial and VKIntox commits ours are up to |

### Staying current

Three workflows bring in upstream's new commits each day: [Cordial](.github/workflows/upstream-cordial.yml), [Nightcap Mac](.github/workflows/upstream-mac.yml) and [VKIntox](.github/workflows/upstream-fizz.yml). Each builds the result and keeps it only if that passes. A clash or a failure opens an issue and changes nothing. By hand: `scripts/merge-upstream.sh cordial`, `nightcap` or `VKIntox`.

## Support Tonic

Tonic is free. If you want to help it along:

**[Donate $1.25](https://aquadratic.com/pay/cmy53xbe4000n50xbi100pbhw)** by card, PayPal, Apple Pay, Google Pay, Cash App or crypto.

Or send crypto straight to the project:

| Coin | Address |
|---|---|
| Bitcoin | `bc1q9a3sawregs0fzsnq082f47ukt4kercjyty6m6c` |
| Ethereum | `0xCEf81F7297165d25d7aC9c0dFdDaC761D38389f4` |
| USDT (Ethereum, ERC-20) | `0xCEf81F7297165d25d7aC9c0dFdDaC761D38389f4` |
| Litecoin | `LcvXbyKB431pQ8gWgByqUQNjCVQZ3sDmbb` |

Send only the coin and network listed beside an address, or it can be lost.

## Credits

Tonic is put together and maintained by [@Gameknight908](https://github.com/Gameknight908), with [Claude](https://claude.com/claude-code) as a contributor. It stands on other people's work:

| Project | By | Used for |
|---|---|---|
| [Cordial](https://github.com/luohoa97/cordial) | luohoa97 and the Cordial contributors | The Android client |
| [Nightcap Mac](https://github.com/CoderDayton/nightcap-mac) | CoderDayton and the Nightcap contributors | The Mac client |
| [VKIntox](https://github.com/VKIntox/VKIntox) | The VKIntox authors, building on [vkBasalt](https://github.com/DadSchoorse/vkBasalt) | Fizz, the shader add-on |

Also: [ReShade](https://github.com/crosire/reshade), [Dear ImGui](https://github.com/ocornut/imgui), [dynarmic](https://github.com/azahar-emu/dynarmic), [mcpelauncher-linker](https://github.com/minecraft-linux/mcpelauncher-linker), [libjnivm](https://github.com/ChristopherHX/libjnivm), [MAKO](https://github.com/eugeniosegala/MAKO) and [SDL](https://github.com/libsdl-org/SDL). Full notices are in each part's folder.

## License

[GPL-3.0-or-later](LICENSE). Each part keeps its authors' licenses and copyright notices.

Roblox is a trademark of Roblox Corporation.
