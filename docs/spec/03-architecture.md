# 03. Windows architecture

## 1. The core problem

The engine is built for Android's CPU conventions and kernel. Windows differs in ways a normal wrapper cannot hide:

| Problem | Why it matters for running x86-64 guest code directly |
|---|---|
| Thread pointer | Android x86-64 code reads `%fs:0x28` (stack canary) in protected functions. On Linux that lands in glibc's block, so Cordial gets it free. 64-bit Windows leaves the `FS` base at 0, so it faults. |
| Raw system calls | Upstream MEASURED that the arm64 engine issues `svc #0` itself. If the x86-64 build does the same with `syscall`, Windows runs it as an NT call with a meaningless number. User code cannot trap it, and patching the engine is forbidden. |
| Red zone | Android x86-64 keeps data below the stack pointer. Windows writes there when it delivers an exception to user code. |
| Calling convention | Guest uses System V, Windows uses Win64. Solvable with `sysv64` functions. |
| Data model | Guest `long` 64-bit, `wchar_t` 32-bit. Windows: 32 and 16. |

## 2. Two routes

**Route A: run the x86-64 engine directly.** Fast. Needs all of: a working `FS` base on every thread, no raw `syscall` in the engine, and no red-zone corruption.

**Route B: translate the arm64 engine** with dynarmic, extending `cordial-guest`. The translator owns every register, the thread pointer and every system call, so the first three problems disappear. dynarmic supports Windows x86-64 (its README). Costs speed, and Roblox may treat translation as emulation.

## 3. Decision rule

Run WP1. Then:

- Choose **A** only if tests F1, F2 **and** F3 all pass.
- Otherwise choose **B**.
- If B fails F4 (cannot load the phone arm64 engine, or too slow), stop and report. Do not patch the engine to force either route.

**Decided: B.** F1 failed: Windows resets the `FS` base on every context switch (MEASURED, `results/feasibility.md`).

The rest of the spec describes B, with "Route A:" notes where it differs.

## 4. Process layout (Route B)

```
cordial-launch.exe
  └─ cordial-run.exe                     one window, one engine
       ├─ elf loader        maps arm64 libroblox.so (data only, never executable)
       ├─ translator        dynarmic, one Jit per guest thread and depth
       ├─ stub table        guest import -> typed host handler
       ├─ guest libc        files, sockets, threads, memory, format, locale
       ├─ JNI bridge        guest JNIEnv <-> libjnivm <-> Java-class answers
       ├─ framework         assets, looper, window, input, audio
       └─ Vulkan thunks ──> Windows Vulkan loader ──> VKIntox.dll ──> GPU driver
```

One process, no drivers, no services, no administrator rights.

## 5. Principles

1. Pointers are shared: guest address equals host address (as `cordial-guest` does).
2. Every guest-visible structure uses the **arm64 bionic** layout, converted at the boundary. Introduce a `GuestAbi` type; never infer layout from the host.
3. Every import has a declared type list. An unknown signature stops with the symbol's name.
4. Host handlers are our own Rust/C++. A guest format string, `long` or `wchar_t` never reaches the Windows C runtime.
5. Honest failure over fake success.
6. Nothing writes to the engine's code.

## 6. Repository layout for the port

```
port/cordial/   git subtree of upstream/cordial at the pinned commit, then modified
port/VKIntox/   git subtree of upstream/VKIntox at the pinned commit, then modified
results/        evidence per work package
```

Use `git subtree add` so upstream fixes can be merged and every change shows as a diff. Gate new code with `cfg(windows)` and keep Linux building where that is cheap. New Windows code goes in `port/cordial/crates/cordial-win/`.
