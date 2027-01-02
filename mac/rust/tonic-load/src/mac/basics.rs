// SPDX-License-Identifier: GPL-3.0-or-later
//! Memory, strings, errno, time, process and machine facts.

use std::ffi::{CStr, c_char, c_int, c_void};
use tonic_host::report::{Caller, log, report_stop};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO};

use super::table;

thread_local!(static ERRNO: std::cell::UnsafeCell<c_int> = const { std::cell::UnsafeCell::new(0) });

pub(crate) fn set_errno(value: c_int) {
    ERRNO.with(|e| unsafe { *e.get() = value });
}

extern "sysv64" fn error_location() -> *mut c_int {
    ERRNO.with(|e| e.get())
}

// The C runtime's own functions, reached through sysv64 wrappers.
unsafe extern "C" {
    fn malloc(n: usize) -> *mut c_void;
    fn memcpy(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void;
    fn memmove(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void;
    fn memset(to: *mut c_void, byte: c_int, n: usize) -> *mut c_void;
    fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> c_int;
    fn memchr(p: *const c_void, byte: c_int, n: usize) -> *mut c_void;
    fn strlen(s: *const c_char) -> usize;
    fn strnlen(s: *const c_char, n: usize) -> usize;
    fn strcmp(a: *const c_char, b: *const c_char) -> c_int;
    fn strncmp(a: *const c_char, b: *const c_char, n: usize) -> c_int;
    fn _stricmp(a: *const c_char, b: *const c_char) -> c_int;
    fn _strnicmp(a: *const c_char, b: *const c_char, n: usize) -> c_int;
    fn strcpy(to: *mut c_char, from: *const c_char) -> *mut c_char;
    fn strncpy(to: *mut c_char, from: *const c_char, n: usize) -> *mut c_char;
    fn strcat(to: *mut c_char, from: *const c_char) -> *mut c_char;
    fn strncat(to: *mut c_char, from: *const c_char, n: usize) -> *mut c_char;
    fn strchr(s: *const c_char, c: c_int) -> *mut c_char;
    fn strrchr(s: *const c_char, c: c_int) -> *mut c_char;
    fn strstr(s: *const c_char, what: *const c_char) -> *mut c_char;
    fn strpbrk(s: *const c_char, set: *const c_char) -> *mut c_char;
    fn strspn(s: *const c_char, set: *const c_char) -> usize;
    fn strcspn(s: *const c_char, set: *const c_char) -> usize;
    fn _strdup(s: *const c_char) -> *mut c_char;
    fn strtol(s: *const c_char, end: *mut *mut c_char, base: c_int) -> i32;
    fn _strtoi64(s: *const c_char, end: *mut *mut c_char, base: c_int) -> i64;
    fn _strtoui64(s: *const c_char, end: *mut *mut c_char, base: c_int) -> u64;
    fn strtod(s: *const c_char, end: *mut *mut c_char) -> f64;
    fn atoi(s: *const c_char) -> c_int;
    fn getenv(name: *const c_char) -> *mut c_char;
    fn _getpid() -> c_int;
}

macro_rules! forward {
    ($($wrapper:ident = $real:ident($($a:ident: $t:ty),*) $(-> $r:ty)?;)*) => {
        $(extern "sysv64" fn $wrapper($($a: $t),*) $(-> $r)? { unsafe { $real($($a),*) } })*
    };
}
forward! {
    m_memcpy = memcpy(t: *mut c_void, f: *const c_void, n: usize) -> *mut c_void;
    m_memmove = memmove(t: *mut c_void, f: *const c_void, n: usize) -> *mut c_void;
    m_memset = memset(t: *mut c_void, b: c_int, n: usize) -> *mut c_void;
    m_memcmp = memcmp(a: *const c_void, b: *const c_void, n: usize) -> c_int;
    m_memchr = memchr(p: *const c_void, b: c_int, n: usize) -> *mut c_void;
    m_strlen = strlen(s: *const c_char) -> usize;
    m_strnlen = strnlen(s: *const c_char, n: usize) -> usize;
    m_strcmp = strcmp(a: *const c_char, b: *const c_char) -> c_int;
    m_strncmp = strncmp(a: *const c_char, b: *const c_char, n: usize) -> c_int;
    m_strcasecmp = _stricmp(a: *const c_char, b: *const c_char) -> c_int;
    m_strncasecmp = _strnicmp(a: *const c_char, b: *const c_char, n: usize) -> c_int;
    m_strcpy = strcpy(t: *mut c_char, f: *const c_char) -> *mut c_char;
    m_strncpy = strncpy(t: *mut c_char, f: *const c_char, n: usize) -> *mut c_char;
    m_strcat = strcat(t: *mut c_char, f: *const c_char) -> *mut c_char;
    m_strncat = strncat(t: *mut c_char, f: *const c_char, n: usize) -> *mut c_char;
    m_strchr = strchr(s: *const c_char, c: c_int) -> *mut c_char;
    m_strrchr = strrchr(s: *const c_char, c: c_int) -> *mut c_char;
    m_strstr = strstr(s: *const c_char, w: *const c_char) -> *mut c_char;
    m_strpbrk = strpbrk(s: *const c_char, w: *const c_char) -> *mut c_char;
    m_strspn = strspn(s: *const c_char, w: *const c_char) -> usize;
    m_strcspn = strcspn(s: *const c_char, w: *const c_char) -> usize;
    m_strdup = _strdup(s: *const c_char) -> *mut c_char;
    m_strtoll = _strtoi64(s: *const c_char, e: *mut *mut c_char, b: c_int) -> i64;
    m_strtoull = _strtoui64(s: *const c_char, e: *mut *mut c_char, b: c_int) -> u64;
    m_strtod = strtod(s: *const c_char, e: *mut *mut c_char) -> f64;
    m_atoi = atoi(s: *const c_char) -> c_int;
    m_getenv = getenv(n: *const c_char) -> *mut c_char;
    m_getpid = _getpid() -> c_int;
}

// Darwin's `long` is 64 bits; the runtime's strtol stops at 32.
extern "sysv64" fn m_strtol(s: *const c_char, e: *mut *mut c_char, b: c_int) -> i64 {
    let _ = strtol;
    unsafe { _strtoi64(s, e, b) }
}
extern "sysv64" fn m_bzero(p: *mut c_void, n: usize) {
    unsafe { memset(p, 0, n) };
}

/// Aligned blocks come from the same heap as `malloc` so `free` takes them.
/// The Windows heap aligns to 16 bytes, which covers what starting up asks for.
extern "sysv64" fn m_posix_memalign(out: *mut *mut c_void, align: usize, size: usize) -> c_int {
    if align > 16 {
        return 12; // ENOMEM: larger alignments wait for Nightcap's malloc zone.
    }
    unsafe { *out = malloc(size) };
    0
}

fn system() -> SYSTEM_INFO {
    let mut info: SYSTEM_INFO = unsafe { std::mem::zeroed() };
    unsafe { GetSystemInfo(&mut info) };
    info
}

extern "sysv64" fn m_getpagesize() -> c_int {
    4096
}

extern "sysv64" fn m_sysconf(name: c_int) -> i64 {
    // Darwin's numbers: page size, processors configured and online.
    match name {
        29 => 4096,
        57 | 58 => system().dwNumberOfProcessors.into(),
        _ => {
            set_errno(22);
            -1
        }
    }
}

extern "sysv64" fn m_sysctlbyname(
    name: *const c_char,
    old: *mut c_void,
    old_len: *mut usize,
    _new: *mut c_void,
    _new_len: usize,
) -> c_int {
    sysctl_by_name(unsafe { CStr::from_ptr(name) }, old, old_len)
}

pub(crate) fn sysctl_by_name(name: &CStr, old: *mut c_void, old_len: *mut usize) -> c_int {
    let name = name.to_bytes();
    let processors = u64::from(system().dwNumberOfProcessors);
    let (value, size): (u64, usize) = match name {
        b"hw.ncpu" | b"hw.logicalcpu" | b"hw.logicalcpu_max" | b"hw.activecpu" => (processors, 4),
        b"hw.physicalcpu" | b"hw.physicalcpu_max" => ((processors / 2).max(1), 4),
        b"hw.pagesize" => (4096, 8),
        b"hw.cachelinesize" => (64, 8),
        b"hw.memsize" => {
            let mut memory: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
            memory.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            unsafe { GlobalMemoryStatusEx(&mut memory) };
            (memory.ullTotalPhys, 8)
        }
        b"hw.cputype" => (7, 4),     // CPU_TYPE_X86
        b"hw.cpusubtype" => (3, 4),  // CPU_SUBTYPE_X86_64_ALL
        b"hw.cpu64bit_capable" | b"hw.optional.x86_64" | b"hw.optional.mmx" | b"hw.optional.sse"
        | b"hw.optional.sse2" => (1, 4),
        b"hw.optional.sse3" => (u64::from(std::arch::is_x86_feature_detected!("sse3")), 4),
        b"hw.optional.supplementalsse3" => (u64::from(std::arch::is_x86_feature_detected!("ssse3")), 4),
        b"hw.optional.sse4_1" => (u64::from(std::arch::is_x86_feature_detected!("sse4.1")), 4),
        b"hw.optional.sse4_2" => (u64::from(std::arch::is_x86_feature_detected!("sse4.2")), 4),
        b"hw.optional.avx1_0" => (u64::from(std::arch::is_x86_feature_detected!("avx")), 4),
        b"hw.optional.avx2_0" => (u64::from(std::arch::is_x86_feature_detected!("avx2")), 4),
        b"hw.optional.avx512f" => (u64::from(std::arch::is_x86_feature_detected!("avx512f")), 4),
        _ => {
            eprintln!("[tonic] sysctlbyname unknown: {}", String::from_utf8_lossy(name));
            set_errno(2); // ENOENT
            return -1;
        }
    };
    unsafe {
        if !old.is_null() && !old_len.is_null() {
            let size = size.min(*old_len);
            std::ptr::copy_nonoverlapping(value.to_le_bytes().as_ptr(), old.cast::<u8>(), size);
        }
        if !old_len.is_null() {
            *old_len = size;
        }
    }
    0
}

/// Darwin's mapping calls, over tonic-host's. Protections match; flags do not.
extern "sysv64" fn m_mmap(at: *mut c_void, n: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> *mut c_void {
    let anonymous = flags & 0x1000 != 0;
    let mut host = 0x02;
    if anonymous {
        host |= 0x20;
    }
    if flags & 0x10 != 0 {
        host |= 0x10;
    }
    // MAP_NORESERVE is not passed on: it makes tonic-host give memory on first
    // use, which only the renderer's own buffers ask for.

    // A hint address without MAP_FIXED is only advice, so it is dropped.
    let at = if flags & 0x10 != 0 { at } else { std::ptr::null_mut() };
    if anonymous {
        let result = unsafe { tonic_host::memory::mmap(at, n, prot, host, -1, off) };
        if result as usize == usize::MAX {
            set_errno(12);
        }
        return result;
    }
    // A mapped file is a copy read through the Mac descriptor: the host's
    // mapping knows nothing of those.
    let result = unsafe { tonic_host::memory::mmap(at, n, 3, host | 0x20, -1, 0) };
    if result as usize == usize::MAX {
        set_errno(12);
        return result;
    }
    let mut done = 0;
    while done < n {
        let into = unsafe { result.cast::<u8>().add(done) };
        match super::posix::m_pread(fd, into, n - done, off + done as i64) {
            // Past the end of the file a mapping reads as zeros, as it is.
            0 => break,
            got @ 1.. => done += got as usize,
            _ => {
                unsafe { tonic_host::memory::munmap(result, n) };
                set_errno(9);
                return usize::MAX as *mut c_void;
            }
        }
    }
    const SHARED: c_int = 1;
    const WRITE: c_int = 2;
    if flags & SHARED != 0 && prot & WRITE != 0 {
        log("mmap", format_args!("descriptor {fd}: writes to this shared mapping are not saved to the file"));
    }
    unsafe { tonic_host::memory::mprotect(result, n, prot) };
    result
}
extern "sysv64" fn m_munmap(at: *mut c_void, n: usize) -> c_int {
    unsafe { tonic_host::memory::munmap(at, n) }
}
extern "sysv64" fn m_mprotect(at: *mut c_void, n: usize, prot: c_int) -> c_int {
    unsafe { tonic_host::memory::mprotect(at, n, prot) }
}
extern "sysv64" fn m_nothing_to_do() -> c_int {
    0
}

pub(crate) fn ticks() -> u64 {
    let (mut count, mut frequency) = (0i64, 0i64);
    unsafe {
        QueryPerformanceCounter(&mut count);
        QueryPerformanceFrequency(&mut frequency);
    }
    (u128::from(count as u64) * 1_000_000_000 / u128::from(frequency.max(1) as u64)) as u64
}
extern "sysv64" fn m_mach_absolute_time() -> u64 {
    ticks()
}
extern "sysv64" fn m_timebase(info: *mut [u32; 2]) -> c_int {
    unsafe { *info = [1, 1] };
    0
}
extern "sysv64" fn m_clock_gettime_nsec_np(_clock: c_int) -> u64 {
    ticks()
}

extern "sysv64" fn m_arc4random_buf(buffer: *mut u8, n: usize) {
    unsafe {
        windows_sys::Win32::Security::Cryptography::BCryptGenRandom(std::ptr::null_mut(), buffer, n as u32, 2);
    }
}

extern "sysv64" fn m_atexit() -> c_int {
    // Nothing runs at exit yet: the process ends with its memory.
    0
}
// `exit` and `abort` hand on who called them, to be traced back from there.
#[unsafe(naked)]
extern "sysv64" fn m_exit(_code: c_int) -> ! {
    std::arch::naked_asm!("mov rsi, [rsp]", "mov rdx, rbp", "jmp {}", sym exit_from)
}
extern "sysv64" fn exit_from(code: c_int, returns_to: u64, frame: u64) -> ! {
    if code != 0 {
        report_stop(&format!("the program called exit({code})"), Some(Caller { returns_to, frame }));
    }
    std::process::exit(code)
}

#[unsafe(naked)]
extern "sysv64" fn m_abort() -> ! {
    std::arch::naked_asm!("mov rdi, [rsp]", "mov rsi, rbp", "jmp {}", sym abort_from)
}
extern "sysv64" fn abort_from(returns_to: u64, frame: u64) -> ! {
    report_stop("the program called abort()", Some(Caller { returns_to, frame }));
    std::process::exit(3)
}

extern "sysv64" fn m_stack_chk_fail() -> ! {
    eprintln!("[tonic] stack check failed");
    std::process::abort()
}

static STACK_GUARD: AtomicUsize = AtomicUsize::new(0);
static PAGE_SIZE: usize = 4096;
static PAGE_MASK: usize = 4095;
static EMPTY_ENVIRON: LazyLock<usize> = LazyLock::new(|| Box::leak(Box::new([0usize; 1])).as_ptr() as usize);

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    STACK_GUARD.store((ticks() as usize).rotate_left(17) | 1 << 40, Ordering::Relaxed);
    let _ = *EMPTY_ENVIRON;
    table! {
        c"___error" => error_location, c"_posix_memalign" => m_posix_memalign, c"_memcpy" => m_memcpy,
        c"_memmove" => m_memmove, c"_memset" => m_memset, c"_memcmp" => m_memcmp, c"_memchr" => m_memchr,
        c"_bzero" => m_bzero, c"___bzero" => m_bzero, c"_strlen" => m_strlen, c"_strnlen" => m_strnlen,
        c"_strcmp" => m_strcmp, c"_strncmp" => m_strncmp, c"_strcasecmp" => m_strcasecmp,
        c"_strncasecmp" => m_strncasecmp, c"_strcpy" => m_strcpy, c"_strncpy" => m_strncpy,
        c"_strcat" => m_strcat, c"_strncat" => m_strncat, c"_strchr" => m_strchr, c"_strrchr" => m_strrchr,
        c"_strstr" => m_strstr, c"_strpbrk" => m_strpbrk, c"_strspn" => m_strspn, c"_strcspn" => m_strcspn,
        c"_strdup" => m_strdup, c"_strtol" => m_strtol, c"_strtoll" => m_strtoll, c"_strtoul" => m_strtoull,
        c"_strtoull" => m_strtoull, c"_strtod" => m_strtod, c"_atoi" => m_atoi, c"_getenv" => m_getenv,
        c"_abort" => m_abort, c"_getpid" => m_getpid, c"_getpagesize" => m_getpagesize, c"_sysconf" => m_sysconf,
        c"_sysctlbyname" => m_sysctlbyname, c"_mmap" => m_mmap, c"_munmap" => m_munmap,
        c"_mprotect" => m_mprotect, c"_madvise" => m_nothing_to_do, c"_mlock" => m_nothing_to_do,
        c"_mach_absolute_time" => m_mach_absolute_time, c"_mach_timebase_info" => m_timebase,
        c"_clock_gettime_nsec_np" => m_clock_gettime_nsec_np, c"_arc4random_buf" => m_arc4random_buf,
        c"___cxa_atexit" => m_atexit, c"_atexit" => m_atexit, c"__tlv_atexit" => m_atexit,
        c"_exit" => m_exit, c"__exit" => m_exit, c"___stack_chk_fail" => m_stack_chk_fail,
        c"___stack_chk_guard" => STACK_GUARD.as_ptr(), c"_vm_page_size" => &raw const PAGE_SIZE,
        c"_vm_page_mask" => &raw const PAGE_MASK,
    }
}
