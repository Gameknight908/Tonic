# 08. Platform layer

## Targets

- 64-bit x86 Windows 10 and 11. Not 32-bit, not Windows 7 or 8, and Windows on ARM is untested.
- The owner's test machine: Windows 11 IoT Enterprise LTSC 24H2 (build 26100), Ryzen 9 7945HX, RTX 4060 8 GB, 32 GB DDR5.
- Use no API newer than Windows 10 without a fallback.

## Install (owner's requirement)

The product is called CordialWin. One easy setup `.exe`, no admin rights, and everything under `%LOCALAPPDATA%\CordialWin`:

```text
CordialWin\
  app\       program files and the uninstaller
  roblox\    downloaded builds, one folder per version
  profiles\  sign-in and engine storage, one folder per profile
  cache\     extracted assets and shader caches, safe to delete
  logs\
```

## 1. Window

- One Win32 window, per-monitor DPI aware v2, resizable, borderless fullscreen on F11, title and icon of our own (not Roblox's).
- Window thread pumps messages and posts events to the thread that owns the guest looper. Never call guest code from the window procedure.
- Feed `ANativeWindow_getWidth/Height`, `AConfiguration_*`, display refresh rates (`nativePassSupportedRefreshRates`, `nativePassCurrentDisplayRefreshRate`).
- Map lifecycle: focus, minimise and close to the calls `activity.rs` and `shutdown.rs` make, in the same order. Closing must run the full shutdown so storage is flushed.

## 2. Keyboard, mouse, text

- Use upstream's `android/input/*` mapping; replace only the source.
- Keys by scan code, so non-US layouts work. Release all held keys on focus loss.
- Camera: Raw Input relative motion with `ClipCursor` while the engine asks for lock (`nativeGetMainWindowIsMouseLockedCenter`).
- Events go to `NativeInputInterface.nativePassMouseButton/Move/Wheel`, `nativePassInput`, `nativePassKeyEvent`.
- Text: when a text box focuses, place a transparent native edit control (or handle IME with IMM32) and sync with `nativePassText`, `syncTextboxTextAndCursorPosition2`, `nativeReturnPressedFromOnScreenKeyboard`. IME preedit must work.
- Clipboard: `CF_UNICODETEXT`.

## 3. Gamepad (after v1 core)

XInput polled on the window thread, mapped to `nativeGamepad*`. Follow `docs/controllers.md`.

## 4. Audio

- Keep `opensles.cpp` and `aaudio.cpp` (they use a backend interface with no PipeWire types). Add `wasapi_backend.cpp` beside `pipewire_backend.cpp`.
- Shared mode, event driven, default device with hot-switch. Underrun plays silence.
- Guest callbacks run on a normal thread that owns its own Jit, not on anything that cannot block.
- Microphone and voice chat are after v1: report input as unavailable.

## 5. Sign-in and web views

- v1 uses **Quick Sign-in** (a code approved on an already signed-in device), which upstream reports works. It is expected to need no web view (UNVERIFIED).
- If the engine asks for a web view, log it and answer as unavailable.
- Later: WebView2, with mocktail's rules (`third_party/mocktail-webview/README.md`): check the origin of every bridge message, open only allowed Roblox origins, keep the web content in a separate process.

## 6. Storage

- Profiles under `%LOCALAPPDATA%\CordialWin\profiles\`; one instance per profile via `LockFileEx`.
- Cookies and identity encrypted with DPAPI (current user). No plaintext fallback. Never log them.
- Flags: keep `flags.rs` layering and Bloxstrap import.

## 7. Launcher

v1 is command line:

```
cordial-launch --apk <path> [--profile NAME] [--shaders] [--join <roblox link or place id>]
cordial-launch --doctor
```

- The user supplies the APK. Verify Roblox's signature with `cordial-update/apk_signature.rs` and refuse otherwise. Extract `lib/arm64-v8a`.
- `--doctor` checks Windows version, GPU, Vulkan driver, APK, free disk and audio device.
- A GUI, `roblox-player:` handling and an updater come later. Do not take over the official client's protocol handlers.

## 8. Updates

- App: replace the portable zip by hand. No self-updater in v1.
- Roblox: the user supplies a new APK. Keep builds keyed by version (upstream `ADR-033`, `cordial-update/store.rs`) so the last good one can be restored.
- Upstream: merge Cordial and VKIntox with `git subtree pull`, then rerun the conformance tests.

## 9. Packaging

- Portable zip: exes, `VKIntox.dll`, `layers\`, fonts, licences, source offer.
- No administrator rights, driver, service or auto-start.
- No Roblox files. Unsigned builds will trigger SmartScreen; say so rather than working around it.
