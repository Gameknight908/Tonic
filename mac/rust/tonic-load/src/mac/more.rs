// SPDX-License-Identifier: GPL-3.0-or-later
//! Run-time lookup, machine facts, signals, locks with time limits, jumps and
//! the string and number helpers around the basics.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::System::Threading::*;

use super::basics::set_errno;
use super::table;

/// Set by glue.cc: looks a symbol up among everything loaded.
static LOOKUP: AtomicUsize = AtomicUsize::new(0);

#[unsafe(no_mangle)]
pub extern "C" fn tonic_set_lookup(lookup: extern "C" fn(*const c_char) -> usize) {
    LOOKUP.store(lookup as usize, Ordering::Release);
}

extern "sysv64" fn m_dlopen(_path: *const c_char, _mode: c_int) -> usize {
    1
}
extern "sysv64" fn m_dlsym(_handle: usize, name: *const c_char) -> usize {
    let lookup = LOOKUP.load(Ordering::Acquire);
    if lookup == 0 {
        return 0;
    }
    let lookup: extern "C" fn(*const c_char) -> usize = unsafe { std::mem::transmute(lookup) };
    let found = lookup(name);
    if found == 0 {
        eprintln!("[tonic] dlsym found nothing for {}", unsafe { CStr::from_ptr(name) }.to_string_lossy());
    }
    found
}
extern "sysv64" fn m_zero() -> usize {
    0
}

/// Copies a value into a sysctl result.
unsafe fn answer(value: &[u8], old: *mut u8, old_len: *mut usize) -> c_int {
    unsafe {
        if !old_len.is_null() {
            if !old.is_null() {
                std::ptr::copy_nonoverlapping(value.as_ptr(), old, value.len().min(*old_len));
            }
            *old_len = value.len();
        }
    }
    0
}

extern "sysv64" fn m_sysctl(name: *const c_int, count: u32, old: *mut u8, old_len: *mut usize) -> c_int {
    let mib = unsafe { std::slice::from_raw_parts(name, count as usize) };
    let by_name = |name: &CStr| super::basics::sysctl_by_name(name, old.cast(), old_len);
    match mib {
        [1, 1, ..] => unsafe { answer(b"Darwin\0", old, old_len) },
        [1, 2, ..] => unsafe { answer(b"23.0.0\0", old, old_len) },
        [1, 65, ..] => unsafe { answer(b"23A344\0", old, old_len) },
        // KERN_PROC_PID: all zero says no debugger is attached, which is so.
        [1, 14, ..] => {
            unsafe {
                if !old.is_null() && !old_len.is_null() {
                    std::ptr::write_bytes(old, 0, *old_len);
                }
            }
            0
        }
        [6, 3, ..] | [6, 25, ..] => by_name(c"hw.ncpu"),
        [6, 7, ..] => by_name(c"hw.pagesize"),
        [6, 24, ..] => by_name(c"hw.memsize"),
        _ => {
            eprintln!("[tonic] sysctl unknown: {mib:?}");
            set_errno(2);
            -1
        }
    }
}

extern "sysv64" fn m_uname(out: *mut [[u8; 256]; 5]) -> c_int {
    let fields = ["Darwin", "Mac", "23.0.0", "Darwin Kernel Version 23.0.0", "x86_64"];
    unsafe {
        *out = [[0; 256]; 5];
        for (to, from) in (*out).iter_mut().zip(fields) {
            to[..from.len()].copy_from_slice(from.as_bytes());
        }
    }
    0
}

extern "sysv64" fn m_getuid() -> u32 {
    501
}

// setjmp and longjmp: the registers System V preserves, in the caller's buffer.
std::arch::global_asm!(
    ".globl tonic_setjmp",
    "tonic_setjmp:",
    "mov [rdi], rbx",
    "mov [rdi + 8], rbp",
    "mov [rdi + 16], r12",
    "mov [rdi + 24], r13",
    "mov [rdi + 32], r14",
    "mov [rdi + 40], r15",
    "lea rax, [rsp + 8]",
    "mov [rdi + 48], rax",
    "mov rax, [rsp]",
    "mov [rdi + 56], rax",
    "xor eax, eax",
    "ret",
    ".globl tonic_longjmp",
    "tonic_longjmp:",
    "mov eax, esi",
    "test eax, eax",
    "jnz 2f",
    "inc eax",
    "2:",
    "mov rbx, [rdi]",
    "mov rbp, [rdi + 8]",
    "mov r12, [rdi + 16]",
    "mov r13, [rdi + 24]",
    "mov r14, [rdi + 32]",
    "mov r15, [rdi + 40]",
    "mov rsp, [rdi + 48]",
    "jmp qword ptr [rdi + 56]",
);
unsafe extern "C" {
    fn tonic_setjmp();
    fn tonic_longjmp();
}

// Darwin's pthread_rwlock_t: a signature, then our lock and who writes.
#[repr(C)]
struct RwLock {
    signature: u64,
    lock: SRWLOCK,
    writer: u32,
}
extern "sysv64" fn m_rw_init(l: *mut [u8; 200], _attr: usize) -> c_int {
    unsafe { *l = [0; 200] };
    0
}
extern "sysv64" fn m_rw_read(l: *mut RwLock) -> c_int {
    unsafe { AcquireSRWLockShared(&mut (*l).lock) };
    0
}
extern "sysv64" fn m_rw_write(l: *mut RwLock) -> c_int {
    unsafe {
        AcquireSRWLockExclusive(&mut (*l).lock);
        (*l).writer = GetCurrentThreadId();
    }
    0
}
extern "sysv64" fn m_rw_try_read(l: *mut RwLock) -> c_int {
    if unsafe { TryAcquireSRWLockShared(&mut (*l).lock) } { 0 } else { 16 }
}
extern "sysv64" fn m_rw_try_write(l: *mut RwLock) -> c_int {
    if unsafe { !TryAcquireSRWLockExclusive(&mut (*l).lock) } {
        return 16;
    }
    unsafe { (*l).writer = GetCurrentThreadId() };
    0
}
extern "sysv64" fn m_rw_unlock(l: *mut RwLock) -> c_int {
    unsafe {
        if (*l).writer == GetCurrentThreadId() {
            (*l).writer = 0;
            ReleaseSRWLockExclusive(&mut (*l).lock);
        } else {
            ReleaseSRWLockShared(&mut (*l).lock);
        }
    }
    0
}

extern "sysv64" fn m_nothing() -> c_int {
    0
}
extern "sysv64" fn m_attr_init(attr: *mut [u8; 64]) -> c_int {
    unsafe { *attr = [0; 64] };
    0
}
extern "sysv64" fn m_stack_address(_thread: usize) -> usize {
    let (mut low, mut high) = (0usize, 0usize);
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    high
}
extern "sysv64" fn m_stack_size(_thread: usize) -> usize {
    let (mut low, mut high) = (0usize, 0usize);
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    high - low
}

unsafe fn length(s: *const u8) -> usize {
    unsafe { CStr::from_ptr(s.cast()) }.count_bytes()
}
extern "sysv64" fn m_strlcpy(to: *mut u8, from: *const u8, size: usize) -> usize {
    let n = unsafe { length(from) };
    if size > 0 {
        let copy = n.min(size - 1);
        unsafe {
            std::ptr::copy(from, to, copy);
            *to.add(copy) = 0;
        }
    }
    n
}
extern "sysv64" fn m_strlcat(to: *mut u8, from: *const u8, size: usize) -> usize {
    let used = unsafe { std::slice::from_raw_parts(to, size) }.iter().position(|&b| b == 0).unwrap_or(size);
    if used == size {
        return size + unsafe { length(from) };
    }
    used + m_strlcpy(unsafe { to.add(used) }, from, size - used)
}
extern "sysv64" fn m_strlcpy_chk(to: *mut u8, from: *const u8, size: usize, _room: usize) -> usize {
    m_strlcpy(to, from, size)
}
extern "sysv64" fn m_strlcat_chk(to: *mut u8, from: *const u8, size: usize, _room: usize) -> usize {
    m_strlcat(to, from, size)
}
extern "sysv64" fn m_memcpy_chk(to: *mut u8, from: *const u8, n: usize, _room: usize) -> *mut u8 {
    unsafe { std::ptr::copy(from, to, n) };
    to
}
extern "sysv64" fn m_memset_chk(to: *mut u8, byte: c_int, n: usize, _room: usize) -> *mut u8 {
    unsafe { std::ptr::write_bytes(to, byte as u8, n) };
    to
}
extern "sysv64" fn m_memset_s(to: *mut u8, room: usize, byte: c_int, n: usize) -> c_int {
    unsafe { std::ptr::write_bytes(to, byte as u8, n.min(room)) };
    0
}
extern "sysv64" fn m_memset_pattern16(to: *mut u8, pattern: *const u8, n: usize) {
    for i in 0..n {
        unsafe { *to.add(i) = *pattern.add(i % 16) };
    }
}

unsafe extern "C" {
    fn wcslen(s: *const u16) -> usize;
    fn strtok(s: *mut c_char, set: *const c_char) -> *mut c_char;
    fn strtof(s: *const c_char, end: *mut *mut c_char) -> f32;
    fn ldexp(x: f64, e: c_int) -> f64;
    fn frexp(x: f64, e: *mut c_int) -> f64;
    fn modf(x: f64, i: *mut f64) -> f64;
    fn nextafter(x: f64, y: f64) -> f64;
    fn nextafterf(x: f32, y: f32) -> f32;
}
/// Darwin's `wchar_t` is 32 bits, unlike Windows'.
extern "sysv64" fn m_wcslen(s: *const u32) -> usize {
    let _ = wcslen;
    let mut n = 0;
    while unsafe { *s.add(n) } != 0 {
        n += 1;
    }
    n
}
extern "sysv64" fn m_wmemchr(s: *const u32, c: u32, n: usize) -> *const u32 {
    (0..n).map(|i| unsafe { s.add(i) }).find(|&p| unsafe { *p } == c).unwrap_or(std::ptr::null())
}
extern "sysv64" fn m_wmemcmp(a: *const u32, b: *const u32, n: usize) -> c_int {
    for i in 0..n {
        let (x, y) = unsafe { (*a.add(i) as i32, *b.add(i) as i32) };
        if x != y {
            return if x < y { -1 } else { 1 };
        }
    }
    0
}
// The only locale is "C": one byte is one character.
extern "sysv64" fn m_mbtowc(to: *mut u32, from: *const u8, n: usize) -> c_int {
    if from.is_null() {
        return 0;
    }
    if n == 0 {
        return -1;
    }
    let byte = unsafe { *from };
    if !to.is_null() {
        unsafe { *to = byte.into() };
    }
    c_int::from(byte != 0)
}
extern "sysv64" fn m_mbtowc_l(to: *mut u32, from: *const u8, n: usize, _locale: usize) -> c_int {
    m_mbtowc(to, from, n)
}
extern "sysv64" fn m_strtok(s: *mut c_char, set: *const c_char) -> *mut c_char {
    unsafe { strtok(s, set) }
}
extern "sysv64" fn m_strtof(s: *const c_char, end: *mut *mut c_char) -> f32 {
    unsafe { strtof(s, end) }
}
extern "sysv64" fn m_ldexp(x: f64, e: c_int) -> f64 {
    unsafe { ldexp(x, e) }
}
extern "sysv64" fn m_ldexpf(x: f32, e: c_int) -> f32 {
    unsafe { ldexp(x.into(), e) as f32 }
}
extern "sysv64" fn m_frexp(x: f64, e: *mut c_int) -> f64 {
    unsafe { frexp(x, e) }
}
extern "sysv64" fn m_frexpf(x: f32, e: *mut c_int) -> f32 {
    unsafe { frexp(x.into(), e) as f32 }
}
extern "sysv64" fn m_modf(x: f64, i: *mut f64) -> f64 {
    unsafe { modf(x, i) }
}
extern "sysv64" fn m_modff(x: f32, i: *mut f32) -> f32 {
    let mut whole = 0.0;
    let part = unsafe { modf(x.into(), &mut whole) };
    unsafe { *i = whole as f32 };
    part as f32
}
extern "sysv64" fn m_nextafter(x: f64, y: f64) -> f64 {
    unsafe { nextafter(x, y) }
}
extern "sysv64" fn m_nextafterf(x: f32, y: f32) -> f32 {
    unsafe { nextafterf(x, y) }
}
extern "sysv64" fn m_expm1(x: f64) -> f64 {
    x.exp_m1()
}
extern "sysv64" fn m_asinhf(x: f32) -> f32 {
    x.asinh()
}

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"_dlopen" => m_dlopen, c"_dlsym" => m_dlsym, c"_dlclose" => m_nothing, c"_dlerror" => m_zero,
        c"_dladdr" => m_zero, c"_sysctl" => m_sysctl, c"_uname" => m_uname, c"_getuid" => m_getuid,
        c"_geteuid" => m_getuid, c"_getgid" => m_getuid, c"_getegid" => m_getuid,
        c"__setjmp" => tonic_setjmp, c"_setjmp" => tonic_setjmp, c"__longjmp" => tonic_longjmp,
        c"_longjmp" => tonic_longjmp, c"_sigaction" => m_nothing, c"_signal" => m_zero,
        c"_sigprocmask" => m_nothing, c"_pthread_sigmask" => m_nothing, c"_pthread_atfork" => m_nothing,
        c"_fork" => super::kernel::m_fork, c"_pthread_rwlock_init" => m_rw_init, c"_pthread_rwlock_rdlock" => m_rw_read,
        c"_pthread_rwlock_wrlock" => m_rw_write, c"_pthread_rwlock_tryrdlock" => m_rw_try_read,
        c"_pthread_rwlock_trywrlock" => m_rw_try_write, c"_pthread_rwlock_unlock" => m_rw_unlock,
        c"_pthread_rwlock_destroy" => m_nothing, c"_pthread_attr_init" => m_attr_init,
        c"_pthread_attr_destroy" => m_nothing, c"_pthread_attr_setdetachstate" => m_nothing,
        c"_pthread_attr_setstacksize" => m_nothing, c"_pthread_attr_setschedparam" => m_nothing,
        c"_pthread_attr_setschedpolicy" => m_nothing, c"_pthread_getschedparam" => m_nothing,
        c"_pthread_setschedparam" => m_nothing, c"_pthread_set_qos_class_self_np" => m_nothing,
        c"_pthread_get_stackaddr_np" => m_stack_address, c"_pthread_get_stacksize_np" => m_stack_size,
        c"_pthread_condattr_init" => m_nothing, c"_pthread_condattr_destroy" => m_nothing,
        c"_pthread_mutexattr_setpolicy_np" => m_nothing, c"_strlcpy" => m_strlcpy, c"_strlcat" => m_strlcat,
        c"___strlcpy_chk" => m_strlcpy_chk, c"___strlcat_chk" => m_strlcat_chk,
        c"___memcpy_chk" => m_memcpy_chk, c"___memmove_chk" => m_memcpy_chk, c"___memset_chk" => m_memset_chk,
        c"_memset_s" => m_memset_s, c"_memset_pattern16" => m_memset_pattern16, c"_wcslen" => m_wcslen,
        c"_wmemchr" => m_wmemchr, c"_wmemcmp" => m_wmemcmp, c"_mbtowc" => m_mbtowc, c"_mbtowc_l" => m_mbtowc_l,
        c"_strtok" => m_strtok, c"_strtof" => m_strtof, c"_ldexp" => m_ldexp, c"_ldexpf" => m_ldexpf,
        c"_frexp" => m_frexp, c"_frexpf" => m_frexpf, c"_modf" => m_modf, c"_modff" => m_modff,
        c"_nextafter" => m_nextafter, c"_nextafterf" => m_nextafterf, c"_expm1" => m_expm1,
        c"_asinhf" => m_asinhf,
    }
}
