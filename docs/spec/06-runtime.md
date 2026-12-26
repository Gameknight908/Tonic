# 06. Runtime

## 1. ELF loader

Write `cordial-win/elf` in Rust rather than porting the bionic linker (which assumes POSIX throughout). Use upstream's `patches/0005`, `0006` and `elf.rs` as the reference.

- Accept `ET_DYN`, `EM_AARCH64`, 64-bit little-endian. Reject everything else by name.
- Map `PT_LOAD` segments read/write as needed, **never executable**. Honour `PT_GNU_RELRO`.
- Relocations: `RELATIVE`, `ABS64`, `GLOB_DAT`, `JUMP_SLOT`, `NONE`, packed `RELR`, Android packed `APS2` (`DT_ANDROID_RELA`). Anything else is a hard error.
- Symbol versions and GNU hash lookup. `DT_NEEDED` resolves to virtual libraries first.
- Guest `dlopen/dlsym/dlclose/dlerror/dladdr/dl_iterate_phdr` answered by this loader. `dl_iterate_phdr` must report real headers: guest C++ unwinding depends on it.
- Constructors (`DT_INIT`, `DT_INIT_ARRAY`) run through the translator, in order.
- **Check:** relocation counts equal `llvm-readelf -r`; 0 unresolved strong imports.

Route A: also x86-64 relocation types, execute permission, and IRELATIVE.

## 2. Calls across the boundary

Guest to host: keep upstream's design (`svc #id` stub, typed descriptor, `abi.rs` builds a System V image, `host_call_x86_64.S` calls it).

- Declare our handlers `extern "sysv64"` so that bridge is reused unchanged.
- Windows DLL functions (Vulkan) use Win64: add `cg_host_call_win64` (shadow space, position-based registers, `rsi`/`rdi`/`xmm6-15` preserved).
- Port the `.S` files to COFF: drop ELF directives, add SEH unwind data.
- Build all C++ and Rust with the red zone off (`-mno-red-zone`, `-C no-redzone=yes`).

Host to guest: `entry.rs` pattern. Callback users: `qsort`, `bsearch`, `pthread_create`, `pthread_once`, key destructors, atexit, `ALooper_addFd`, signals, AAudio/OpenSL callbacks, JNI natives, Vulkan allocation and debug callbacks.

Special cases, all hand-written: variadics, the AAPCS64 `va_list`, `setjmp`/`longjmp` on the guest register file, `long double`, by-value structs (the generator must detect and refuse ones it cannot place).

Generate signatures from bionic headers, `vk.xml` and `jni.h` with libclang. A layout check comparing `aarch64-linux-android` against our Windows definitions (`sizeof`, `offsetof`) runs in CI.

Route A: no translator; every import is a `sysv64` function, every host-to-guest call is a `sysv64` function pointer, including the whole JNI function table.

## 3. Memory

- One large reservation (the arena). `mmap` commits pages inside it, `munmap` decommits them, and our own map records what is mapped (`cordial-win/src/mem.rs`). The guest never gets its own `VirtualAlloc`s, so partial `munmap` and 4 KiB granularity need no placeholders. `MAP_FIXED` outside the arena fails.
- `mprotect` across regions and `MADV_DONTNEED` (decommit and recommit, pages read as zero) are done. Still to do: lazy commit for `MAP_NORESERVE` (commit on fault) and file mappings.
- Guest `PROT_EXEC` is recorded, not granted. Keep `code.rs`'s invalidation logic for engine-generated code; replace `membarrier` with `FlushProcessWriteBuffers`.
- Page size 4096. The engine brings its own allocator (mimalloc): never hand it a pointer from the Windows heap that it will free.

## 4. Descriptors and event waiting

One table maps guest `fd` to an object: file, directory, socket, pipe, eventfd, timerfd, epoll, APK asset. Lowest free number, `dup` shares state.

- Linux values for `O_*`, `fcntl`, `ioctl`, `errno`. Convert Win32 and WSA errors with one table; unknown errors become `EIO` and are logged.
- `errno` lives per guest thread and is returned by `__errno`.
- arm64 `struct stat`, `dirent`, `statvfs`.
- `poll`/`select`/`epoll`: level- and edge-triggered, over one wait core (IOCP; wepoll, BSD-licensed, is acceptable for sockets).
- `eventfd`, `timerfd`, `pipe`: in-process objects with the same readiness rules.
- `ALooper` (`looper.rs`) sits on this core.
- Open files with full sharing (including delete) and use POSIX-semantics delete and rename, so unlinking or renaming an open file behaves like Linux.

## 5. Paths

The guest only ever sees Linux paths. One function maps them:

| Guest | Host |
|---|---|
| app data, files, cache, external dirs (set through `NativeSettingsInterface`) | `%LOCALAPPDATA%\CordialWin\profiles\<name>\...` |
| `/system/...` | a directory we ship (fonts and certificates) |
| `/proc/cpuinfo`, `/proc/self/auxv` | generated, describing the emulated CPU truthfully |
| `/proc/self/maps` | generated from the loader's and memory layer's real records |
| everything else | `ENOENT` |

- Refuse `..` escapes, drive letters, alternate data streams and reserved names (`CON`, `NUL`, ...).
- Names are case-sensitive for the guest: detect collisions.
- `/proc/self/maps`: the engine reads it, and UPSTREAM saw the server disconnect (reason 304) when it could not. List **every** real mapping. Never hide, add or alter entries to get past a check. If Roblox rejects an honest answer, stop.

## 6. Threads and synchronisation

- `pthread_create` = `CreateThread` plus a separate guest stack (default 1 MiB minus 32 KiB, main 8 MiB, 64 KiB guard).
- Per thread: bionic arm64 TLS block, `TPIDR_EL0` points at it. Slot 5 = stack guard, equal to `__stack_chk_guard`.
- Mutex (normal, recursive, errorcheck, static initialisers), rwlock, cond (with monotonic clock), once, sem, keys with destructors, `pthread_exit`, detach/join, names, priorities (best effort).
- Store state inside the bionic-sized object or behind a handle in it (as `bionic/pthread.rs` does). `sem_t` is 16 bytes on bionic.
- `pthread_exit` must not unwind through translated frames: run destructors, halt the Jit, return from the thread's top.
- Raise timer resolution while the game runs.
- LL/SC atomics: start with upstream's `MonitorMode::Ignore`; its global monitor measured far slower (design doc section 9).
- Report `AT_HWCAP` as exactly what dynarmic implements. Never advertise `ATOMICS` (LSE).

## 7. Network

The engine carries its own HTTP, TLS and real-time transport. Do not proxy, inspect or rewrite traffic.

- Translate: `AF_INET6` (10 vs 23), `SOL_SOCKET` and `SO_*`, `MSG_*`, `O_NONBLOCK`, `pollfd`, `msghdr`/`cmsg`, `sockaddr` families.
- `recvmmsg`/`sendmmsg`: loop or `WSARecvMsg`. UDP: disable `SIO_UDP_CONNRESET`.
- `getaddrinfo`: bionic field order and flag values (see `native/netdb_compat.cpp`).
- `if_nametoindex`, `if_indextoname`: `GetAdaptersAddresses`.

## 8. System calls and process identity

- `svc #0` and `syscall()`: extend `guest_sys.rs`'s arm64 table to call our handlers, never Windows' numbers. Unknown: `-ENOSYS`, logged once by number. Upstream observed `openat`, `fstatfs`, `read`, `lseek`, `close`.
- `fork`, `execve`, `execv`, `ptrace`, `clone`: fail with `ENOSYS`/`EPERM`. The crash reporter's helper therefore does not start; do not fake it.
- `uname`, `getpid`, `sysconf`, `sysinfo`, `__system_property_get`: answer as upstream does.

## 9. Faults and signals

- Guest `sigaction`/`signal` are recorded, not installed.
- dynarmic handles faults in translated code on Windows through unwind data registered for its code cache (`backend/x64/exception_handler_windows.cpp`), not a process-wide handler. Test that it works with our callbacks; our crash logger uses `SetUnhandledExceptionFilter` so it runs last.
- A real crash writes a log and minidump **locally**. Nothing is uploaded. Strip cookies and tokens from logs.

## 10. Java layer and framework

- Build `libjnivm` with `clang-cl`. Keep `patches/0009` so unanswered Java members are logged.
- Keep `guest_jni.rs`: guest `JavaVM` (5) and `JNIEnv` (229) stubs over the host table. Its host side must use the Windows convention.
- Port `native/*.cpp` class answers. Replace POSIX calls with the layers above.
- The 526 or so `Java_*` natives (count from the Quest build) are called through typed guest trampolines.
- Device identity: default `roblox-app` (claims no form factor). Do not use identity switches to get past an emulator or client check.

## 11. Data model checklist (apply to every handler)

`long`, `size_t`, `off_t`, `time_t` are 64-bit. `wchar_t` is 32-bit. `char` is **unsigned** on arm64. `va_list` is 32 bytes. `struct tm` has `tm_gmtoff` and `tm_zone`.
