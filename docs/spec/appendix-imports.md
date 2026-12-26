# Appendix: engine imports and how Windows answers them

Source: `upstream/cordial/docs/analysis/undefined-symbols.tsv`, rows for `libroblox.so` (x86-64 build upstream analysed), 588 symbols.
The arm64 build has a different list. Regenerate from your own APK (`llvm-nm -D --undefined-only libroblox.so`) before relying on it; treat any new symbol as unclassified.
Treatments are written for Route B (translated). In Route A the same implementations are exposed as `sysv64` functions.

## GL/EGL (91)

Guest stub that fails honestly (v1 is Vulkan only). ANGLE is the later option.

`eglChooseConfig` `eglCreateContext` `eglCreatePbufferSurface` `eglCreateWindowSurface` `eglDestroyContext` `eglDestroySurface` `eglGetConfigAttrib` `eglGetCurrentContext` `eglGetDisplay` `eglGetError` `eglGetProcAddress` `eglInitialize` `eglMakeCurrent` `eglQuerySurface` `eglSwapBuffers` `eglSwapInterval` `eglTerminate` `glActiveTexture` `glAttachShader` `glBindAttribLocation` `glBindBuffer` `glBindFramebuffer` `glBindRenderbuffer` `glBindTexture` `glBlendFunc` `glBlendFuncSeparate` `glBufferData` `glBufferSubData` `glCheckFramebufferStatus` `glClear` `glClearColor` `glClearDepthf` `glClearStencil` `glColorMask` `glCompileShader` `glCompressedTexImage2D` `glCompressedTexSubImage2D` `glCopyTexSubImage2D` `glCreateProgram` `glCreateShader` `glCullFace` `glDeleteBuffers` `glDeleteFramebuffers` `glDeleteProgram` `glDeleteRenderbuffers` `glDeleteShader` `glDeleteTextures` `glDepthFunc` `glDepthMask` `glDisable` `glDisableVertexAttribArray` `glDrawArrays` `glDrawElements` `glEnable` `glEnableVertexAttribArray` `glFramebufferRenderbuffer` `glFramebufferTexture2D` `glGenBuffers` `glGenFramebuffers` `glGenRenderbuffers` `glGenTextures` `glGenerateMipmap` `glGetActiveUniform` `glGetError` `glGetIntegerv` `glGetProgramInfoLog` `glGetProgramiv` `glGetShaderInfoLog` `glGetShaderiv` `glGetString` `glGetUniformLocation` `glLinkProgram` `glPixelStorei` `glPolygonOffset` `glReadPixels` `glReleaseShaderCompiler` `glRenderbufferStorage` `glScissor` `glShaderSource` `glStencilFunc` `glStencilMask` `glStencilOp` `glTexImage2D` `glTexParameterf` `glTexParameterfv` `glTexParameteri` `glTexSubImage2D` `glUniform1i` `glUseProgram` `glVertexAttribPointer` `glViewport`

## Threads and sync (49)

Own implementation on SRWLOCK / CONDITION_VARIABLE / WaitOnAddress, bionic object layouts (spec 06 §6).

`pthread_attr_destroy` `pthread_attr_getstack` `pthread_attr_init` `pthread_attr_setdetachstate` `pthread_attr_setschedparam` `pthread_attr_setstacksize` `pthread_cond_broadcast` `pthread_cond_destroy` `pthread_cond_init` `pthread_cond_signal` `pthread_cond_timedwait` `pthread_cond_wait` `pthread_condattr_destroy` `pthread_condattr_init` `pthread_condattr_setclock` `pthread_create` `pthread_detach` `pthread_equal` `pthread_exit` `pthread_getattr_np` `pthread_getschedparam` `pthread_getspecific` `pthread_join` `pthread_key_create` `pthread_key_delete` `pthread_kill` `pthread_mutex_destroy` `pthread_mutex_init` `pthread_mutex_lock` `pthread_mutex_trylock` `pthread_mutex_unlock` `pthread_mutexattr_destroy` `pthread_mutexattr_init` `pthread_mutexattr_settype` `pthread_once` `pthread_rwlock_destroy` `pthread_rwlock_init` `pthread_rwlock_rdlock` `pthread_rwlock_unlock` `pthread_rwlock_wrlock` `pthread_self` `pthread_setname_np` `pthread_setschedparam` `pthread_setspecific` `pthread_sigmask` `sem_destroy` `sem_init` `sem_post` `sem_wait`

## NDK: assets, config, looper, window (27)

Port Cordial `android/{asset,config,looper,window}.rs`; looper moves to the descriptor layer (spec 06 §5).

`AAssetManager_fromJava` `AAssetManager_open` `AAsset_close` `AAsset_getBuffer` `AAsset_getLength` `AAsset_openFileDescriptor` `AConfiguration_delete` `AConfiguration_fromAssetManager` `AConfiguration_getCountry` `AConfiguration_getLanguage` `AConfiguration_getNavHidden` `AConfiguration_getScreenHeightDp` `AConfiguration_getScreenSize` `AConfiguration_getScreenWidthDp` `AConfiguration_new` `ALooper_acquire` `ALooper_addFd` `ALooper_forThread` `ALooper_pollOnce` `ALooper_prepare` `ALooper_release` `ALooper_removeFd` `ANativeWindow_acquire` `ANativeWindow_fromSurface` `ANativeWindow_getHeight` `ANativeWindow_getWidth` `ANativeWindow_release`

## NDK: media codec (33)

Same answer Cordial gives at the pinned commit (check `android/` overrides); never fake success.

`AMEDIAFORMAT_KEY_BIT_RATE` `AMEDIAFORMAT_KEY_CHANNEL_COUNT` `AMEDIAFORMAT_KEY_COLOR_FORMAT` `AMEDIAFORMAT_KEY_FRAME_RATE` `AMEDIAFORMAT_KEY_HEIGHT` `AMEDIAFORMAT_KEY_I_FRAME_INTERVAL` `AMEDIAFORMAT_KEY_MIME` `AMEDIAFORMAT_KEY_SAMPLE_RATE` `AMEDIAFORMAT_KEY_STRIDE` `AMEDIAFORMAT_KEY_WIDTH` `AMediaCodec_configure` `AMediaCodec_createDecoderByType` `AMediaCodec_createEncoderByType` `AMediaCodec_delete` `AMediaCodec_dequeueInputBuffer` `AMediaCodec_dequeueOutputBuffer` `AMediaCodec_flush` `AMediaCodec_getInputBuffer` `AMediaCodec_getOutputBuffer` `AMediaCodec_getOutputFormat` `AMediaCodec_queueInputBuffer` `AMediaCodec_releaseOutputBuffer` `AMediaCodec_start` `AMediaCodec_stop` `AMediaFormat_delete` `AMediaFormat_getBuffer` `AMediaFormat_getInt32` `AMediaFormat_new` `AMediaFormat_setBuffer` `AMediaFormat_setFloat` `AMediaFormat_setInt32` `AMediaFormat_setString` `AMediaFormat_toString`

## OpenSL ES (8)

Port `native/opensles.cpp` over a new WASAPI backend (spec 08 §4).

`SL_IID_ANDROIDCONFIGURATION` `SL_IID_ANDROIDSIMPLEBUFFERQUEUE` `SL_IID_BUFFERQUEUE` `SL_IID_ENGINE` `SL_IID_PLAY` `SL_IID_RECORD` `SL_IID_VOLUME` `slCreateEngine`

## Math (59)

Forward to a math library with C semantics (UCRT or openlibm). Check NaN/errno behaviour in tests.

`acos` `acosf` `asin` `asinf` `atan` `atan2` `atan2f` `atanf` `cbrt` `cbrtf` `cos` `cosf` `cosh` `coshf` `erfcf` `erff` `exp` `exp2` `exp2f` `expf` `expm1` `finitef` `fmod` `fmodf` `frexp` `frexpf` `hypotf` `ilogb` `ldexp` `ldexpf` `llround` `llroundf` `log` `log10` `log10f` `log2` `log2f` `logf` `lround` `lroundf` `modf` `modff` `nan` `nextafterf` `pow` `powf` `remainderf` `remquof` `round` `sin` `sincos` `sincosf` `sinf` `sinh` `sinhf` `tan` `tanf` `tanh` `tanhf`

## long double (3)

arm64 long double is 128-bit, MSVC is 64-bit. Convert through double and record the precision loss.

`fmal` `powl` `strtold_l`

## Plain memory/string/sort/random (41)

Forward to host or Rust equivalents. `bsearch`/`qsort` call back into guest code.

`__memcpy_chk` `__memmove_chk` `__memset_chk` `__strcat_chk` `__strchr_chk` `__strcpy_chk` `__strlen_chk` `__strncpy_chk` `__strncpy_chk2` `abort` `arc4random_buf` `atof` `atoi` `bsearch` `getentropy` `memchr` `memcmp` `memcpy` `memmove` `memrchr` `memset` `qsort` `rand` `random` `srand` `strcat` `strchr` `strcmp` `strcpy` `strcspn` `strlen` `strncat` `strncmp` `strncpy` `strnlen` `strpbrk` `strrchr` `strspn` `strstr` `strtod` `strtof`

## Integer parsing that returns long (9)

Own wrappers: guest `long` is 64-bit, Windows `long` is 32-bit. Never call `strtol`.

`atol` `atoll` `ldiv` `strtol` `strtoll` `strtoll_l` `strtoul` `strtoull` `strtoull_l`

## Locale, ctype, wide characters (37)

Own implementation: guest `wchar_t` is 32-bit, Windows is 16-bit. Never call the UCRT versions.

`__ctype_get_mb_cur_max` `btowc` `freelocale` `isspace` `iswalpha_l` `iswblank_l` `iswcntrl_l` `iswdigit_l` `iswlower_l` `iswprint_l` `iswpunct_l` `iswspace_l` `iswupper_l` `iswxdigit_l` `localeconv` `mbrlen` `mbrtowc` `mbsnrtowcs` `mbsrtowcs` `mbtowc` `newlocale` `strcasecmp` `strcoll_l` `strncasecmp` `strxfrm_l` `tolower` `towlower_l` `towupper_l` `uselocale` `wcrtomb` `wcscoll_l` `wcslen` `wcsnrtombs` `wcsxfrm_l` `wctob` `wmemchr` `wmemcmp`

## Formatting and logging (26)

Own LP64 formatter/scanner. Never call UCRT printf/scanf with guest formats.

`__android_log_assert` `__android_log_buf_write` `__android_log_print` `__android_log_write` `__gnu_strerror_r` `__vsnprintf_chk` `__vsprintf_chk` `android_set_abort_message` `closelog` `fprintf` `fscanf` `gai_strerror` `openlog` `printf` `snprintf` `sscanf` `strerror` `strerror_r` `strftime` `strftime_l` `syslog` `vasprintf` `vfprintf` `vprintf` `vsnprintf` `vsscanf`

## stdio streams (33)

Own FILE objects over the descriptor layer.

`__fread_chk` `__fwrite_chk` `__sF` `clearerr` `fclose` `fdopen` `feof` `ferror` `fflush` `fgets` `fileno` `fopen` `fputc` `fputs` `fputwc` `fread` `fseek` `fseeko` `ftell` `ftello` `fwrite` `getc` `getopt_long` `getwc` `optarg` `optind` `puts` `setvbuf` `stderr` `stdin` `stdout` `ungetc` `ungetwc`

## Files and descriptors (44)

Descriptor layer plus path layer (spec 06 §4, §5).

`__FD_CLR_chk` `__FD_ISSET_chk` `__FD_SET_chk` `__open_2` `__read_chk` `__readlink_chk` `__write_chk` `access` `close` `closedir` `fchmod` `fchown` `fcntl` `fstat` `fsync` `ftruncate` `getcwd` `ioctl` `lseek` `lstat` `mkdir` `open` `opendir` `pipe` `posix_fallocate` `pread` `pread64` `pwrite` `read` `readdir` `readlink` `realpath` `remove` `rename` `rmdir` `stat` `statvfs` `tcgetattr` `tcsetattr` `unlink` `utime` `utimes` `write` `writev`

## Event waiting (10)

Descriptor layer: one waitable per descriptor; IOCP or wepoll for sockets.

`__poll_chk` `epoll_create` `epoll_create1` `epoll_ctl` `epoll_wait` `eventfd` `poll` `select` `timerfd_create` `timerfd_settime`

## Networking (31)

Winsock behind the descriptor layer; translate constants, struct layouts and error codes (spec 06 §7).

`__cmsg_nxthdr` `__sendto_chk` `accept` `accept4` `bind` `connect` `freeaddrinfo` `getaddrinfo` `gethostbyname` `gethostname` `getnameinfo` `getpeername` `getsockname` `getsockopt` `if_indextoname` `if_nametoindex` `in6addr_any` `in6addr_loopback` `inet_ntop` `inet_pton` `listen` `recvfrom` `recvmmsg` `recvmsg` `sendmmsg` `sendmsg` `sendto` `setsockopt` `shutdown` `socket` `socketpair`

## Virtual memory (9)

Placeholder-based VirtualAlloc2 layer (spec 06 §3).

`getpagesize` `madvise` `mallinfo` `mlock` `mmap` `mprotect` `mremap` `msync` `munmap`

## Time (16)

Own wrappers with Linux struct layouts; QueryPerformanceCounter for monotonic.

`clock` `clock_gettime` `daylight` `difftime` `gettimeofday` `gmtime` `gmtime_r` `localtime` `localtime_r` `mktime` `nanosleep` `time` `timezone` `tzname` `tzset` `usleep`

## Process, signals, identity (46)

Answered truthfully for a single sandbox-like process; `fork`, `execv*`, `ptrace` fail with an errno (spec 06 §8).

`_Exit` `__assert` `__assert2` `__errno` `__stack_chk_fail` `__stack_chk_guard` `__system_property_get` `_exit` `environ` `execv` `execve` `exit` `fork` `getauxval` `getenv` `geteuid` `getgid` `getpid` `getppid` `getpriority` `getpwuid_r` `gettid` `getuid` `longjmp` `prctl` `ptrace` `raise` `sched_get_priority_max` `sched_get_priority_min` `sched_getcpu` `sched_getparam` `sched_getscheduler` `sched_setscheduler` `sched_yield` `setjmp` `setpriority` `sigaction` `sigaltstack` `sigemptyset` `sigfillset` `signal` `syscall` `sysconf` `sysinfo` `uname` `waitpid`

## C++ runtime and trace hooks (10)

atexit lists kept by us and run as guest code; weak trace hooks left null.

`ZSTD_trace_compress_begin` `ZSTD_trace_compress_end` `ZSTD_trace_decompress_begin` `ZSTD_trace_decompress_end` `__cxa_atexit` `__cxa_finalize` `__cxa_thread_atexit_impl` `__gcov_dump` `__gcov_flush` `__register_atfork`

## Dynamic linking (6)

Answered by our own loader (spec 06 §1).

`dl_iterate_phdr` `dladdr` `dlclose` `dlerror` `dlopen` `dlsym`
