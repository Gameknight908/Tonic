# Instructions for the builder

The repository is laid out in `README.md`. `docs/spec/` is what the Android port was built from; where the code has moved on, the code is right.

## Building

`build.ps1` at the top builds everything into `dist/`. Keep intermediates in `build/` and anything a person runs in `dist/`. What the program saves goes under `%LOCALAPPDATA%\Tonic`, in `android`, `mac`, `fizz` or `launcher`, and what belongs to one account in `accounts\<n>`.

Android tests run on Linux: `cargo test -p cordial-win-load --features dynarmic` in `android/`. Mac tests: `mac/ci/check.sh`.

## Rules

- Never do anything listed under "Hard limits" in `docs/spec/11`. If a task seems to need one, stop and report it.
- Never commit a Roblox APK, library, asset, cookie, token or decompiled listing.
- A missing function **fails loudly and honestly**. Never return success for something not done.
- Label claims: `MEASURED` (you ran it), `READ` (you read the source), `UNVERIFIED` (neither).
- `upstream/` is read-only reference.
- Keep licence headers. New files are `GPL-3.0-or-later`.
- Upstream Cordial is merged into `android` again and again (`scripts/merge-upstream.sh`), so keep changes to its files small:
  - Put new Windows code in the `cordial-win*` crates or in new files, with as little as possible added to upstream's.
  - Never reword, reorder or reformat upstream's lines, comments included.
  - Notes about the port go in `android/docs/tonic-notes.md`, not in upstream's pages.
- Upstream VKIntox is merged into `fizz` and upstream Nightcap Mac into `mac` the same way (`scripts/merge-upstream.sh VKIntox`, `nightcap`), so the same holds there. The menu's look stays in `src/windows/widgets.patch` and `theme.colors`, never in ImGui's own files.
- Open pull requests only if the owner asks.
