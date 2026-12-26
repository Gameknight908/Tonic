# 04. Feasibility tests (WP1)

Run these first. Each is small and can kill or redirect the project. Record command, output, machine (CPU, GPU, Windows build) and verdict in `results/feasibility.md`.

| # | Question | Where |
|---|---|---|
| F0 | Do Cordial and VKIntox depth work together at all? | Linux |
| F1 | Can a Windows thread keep an `FS` base? | Windows |
| F2 | Does the x86-64 engine make raw system calls? | Linux |
| F3 | Does exception delivery destroy the red zone, and how often would it happen? | Windows |
| F4 | Does the translator work on Windows, and can it take the phone arm64 engine? | Both |
| F5 | Does VKIntox depth work on Windows without Roblox? | Windows |
| F6 | Can Linux memory mapping behaviour be reproduced? | Windows |

## F0. Linux baseline

1. Install Linux (live USB with persistence is enough) with a real GPU driver.
2. Build or install Cordial at the pinned commit and VKIntox.
3. Start with `ENABLE_VKINTOX=1`, graphics Manual, load `DisplayDepth.fx` (`upstream/VKIntox/src/tests/fixtures/`), join an experience.

**Pass:** depth view matches the scene. **Fail:** fix or understand this on Linux first; the Windows port cannot be better than this.

## F1. FS base

Write a small program: check `IsProcessorFeaturePresent(PF_RDWRFSGSBASE_AVAILABLE)`; on 16 threads set a unique value with `_writefsbase_u64`; for 10 minutes each thread sleeps, yields, takes locks, does file I/O, and reads it back; run while the CPU is loaded and across a sleep/resume.

**Pass:** never changes. **Fail:** any reset or the feature is absent. A repair-on-fault handler does **not** turn a fail into a pass unless F3 also passes.

## F2. Raw system calls in the x86-64 engine

1. Static: disassemble the executable segment of your APK's x86-64 `libroblox.so` and count `syscall` instructions.
2. Dynamic: run Cordial on Linux and trace `raw_syscalls:sys_enter` from the kernel (for example with `bpftrace`), keeping only calls whose instruction address is inside `libroblox.so`. Do not attach a debugger and do not read the process's memory. Play 15 minutes including join and leave.

**Pass:** zero calls from inside the engine, and static hits explained as unreachable. **Fail:** any call.

## F3. Red zone

On Windows, run a `sysv_abi` function that fills the 128 bytes below the stack pointer with a pattern, then triggers (a) a guard-page stack growth, (b) a handled access violation, (c) a user APC, and checks the pattern. 

**Pass:** pattern survives every event that Route A would cause in practice (including the F1 repair path if used). Expected: (b) fails.

## F4. Translator

- **F4a:** build `cordial-guest` with the `dynarmic` feature on Windows and pass upstream's tests (`tests/m0.rs`, `m1.rs`, `m7.rs`, `code.rs`), porting only what is needed. **Pass:** all green.
- **F4b:** on Linux, point `cordial-run --guest-arm64 --jni-onload` (feature `vr`) at the **phone** APK's `arm64-v8a` libraries. **Pass:** constructors finish and `JNI_OnLoad` returns `0x10006`, or every stop is a named missing import that can be written. **Fail:** an instruction dynarmic cannot run, or a refusal tied to translation.
- **F4c:** time F4b and a fixed arm64 compute loop, translated vs native. Record the ratio on the owner's CPU.

## F5. VKIntox on Windows, no Roblox

Build just enough of WP2 to load the layer into `vkcube.exe` (which has a depth buffer). **Pass:** an effect applies and `DisplayDepth.fx` shows the cube's depth.

## F6. Memory mapping

Inside one reserved arena (`06` section 3): map, split, unmap the middle of a region, map again at a fixed address, `MADV_DONTNEED` equivalent; run 1 million random operations against a model. **Pass:** behaviour matches Linux `mmap` semantics with 4 KiB granularity.

## Also record

Whether a signed-in Linux session running translated code is kicked as an emulator. There is no safe way to probe Roblox's detection ahead of time. Use a throwaway account.
