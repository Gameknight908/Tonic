# 11. Limits, risks, licensing


## Risks, worst first

| Risk | Note | Test |
|---|---|---|
| Roblox blocks it | Emulator kicks since [August 2025](https://devforum.roblox.com/t/an-update-on-using-third-party-emulators/3867040); action on [modified clients](https://devforum.roblox.com/t/an-update-on-automated-action-against-modified-clients/3640609) since May 2025. The engine is unmodified, but a translator on Windows may count as an emulator. Cordial's README warns of account bans. | cannot be tested safely in advance |
| Direct route impossible | FS base, raw syscalls, red zone | F1 to F3 |
| Translated route too slow | Upstream's VR figures come from a top desktop CPU | F4c |
| Phone arm64 engine never run translated | Upstream translates only the Quest build | F4b |
| Surface is huge | About 590 imports plus Java and Vulkan | conformance tests |
| Each Roblox update can break it | New imports, new checks | 10 |
| Depth fails on this renderer | Transient or multisampled depth | F0, F5 |

## Licensing

| Part | Licence |
|---|---|
| Cordial | GPL-3.0-or-later (`cordial-protocol`: MIT or Apache-2.0) |
| VKIntox | GPL-3.0-or-later; inherited code zlib (`LICENSE-zlib`) |
| dynarmic (`azahar-emu` fork) | 0BSD; its bundled libraries carry their own |
| libjnivm, mcpelauncher-linker | MIT |
| AOSP bionic parts | Apache-2.0, BSD |
| mocktail web view | Apache-2.0 |
| wepoll (if used) | BSD-2-Clause |
| Noto fonts | SIL OFL 1.1 |
| VKIntox `reshade`, `imgui`, `builtInShaders`, `MAKO` submodules | **check each before shipping** (not verified) |
| `mako-fg-host` and model weights | do not redistribute; out of scope |

- The combined work is GPL-3.0-or-later (this repo's `LICENSE`). If you give anyone a build, give them the source.
- Keep every notice; keep `NOTICE` and `THIRD-PARTY-NOTICES.md` from Cordial and add ours.
- Mark changed zlib-licensed files as changed.
- Effect shaders have individual licences. Ship only those that allow it.
- "Roblox" is their trademark. Do not use their logo or imply approval.
- Roblox's Terms of Use govern the client; running it this way may breach them.
