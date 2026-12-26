// SPDX-License-Identifier: GPL-3.0-or-later
//! Program facts, clocks, one-time setup, unfair locks, logging and C locales.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::System::Threading::{GetCurrentThreadId, SwitchToThread};

use super::table;

struct Words(Vec<usize>);

/// `environ`: a null-terminated array of `NAME=value` strings, and its address.
fn environ() -> *mut *const usize {
    static ARRAY: OnceLock<Words> = OnceLock::new();
    static SLOT: OnceLock<usize> = OnceLock::new();
    let array = ARRAY.get_or_init(|| {
        let secrets = tonic_host::private::secrets();
        let mut list: Vec<usize> = std::env::vars()
            .filter(|(k, v)| !secrets.hides(k, v))
            .filter_map(|(k, v)| std::ffi::CString::new(format!("{k}={v}")).ok())
            .map(|s| s.into_raw() as usize)
            .collect();
        list.push(0);
        Words(list)
    });
    *SLOT.get_or_init(|| Box::into_raw(Box::new(array.0.as_ptr() as usize)) as usize) as *mut *const usize
}

extern "sysv64" fn m_get_environ() -> *mut *const usize {
    environ()
}

extern "sysv64" fn m_get_executable_path(to: *mut u8, size: *mut u32) -> c_int {
    unsafe extern "C" {
        fn tonic_guest_program() -> *const c_char;
    }
    let path = unsafe { CStr::from_ptr(tonic_guest_program()) }.to_bytes_with_nul();
    unsafe {
        if (*size as usize) < path.len() {
            *size = path.len() as u32;
            return -1;
        }
        std::ptr::copy_nonoverlapping(path.as_ptr(), to, path.len());
    }
    0
}

extern "sysv64" fn m_mach_thread_np(_thread: usize) -> u32 {
    unsafe { GetCurrentThreadId() }
}
extern "sysv64" fn m_threadid_np(_thread: usize, id: *mut u64) -> c_int {
    unsafe { *id = u64::from(GetCurrentThreadId()) };
    0
}
extern "sysv64" fn m_setname(_name: *const c_char) -> c_int {
    0
}

fn since_epoch() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}
extern "sysv64" fn m_time(out: *mut i64) -> i64 {
    let now = since_epoch().as_secs() as i64;
    if !out.is_null() {
        unsafe { *out = now };
    }
    now
}
extern "sysv64" fn m_gettimeofday(out: *mut [i64; 2], _zone: *mut c_void) -> c_int {
    let now = since_epoch();
    if !out.is_null() {
        unsafe { *out = [now.as_secs() as i64, i64::from(now.subsec_micros())] };
    }
    0
}
extern "sysv64" fn m_clock_gettime(clock: c_int, out: *mut [i64; 2]) -> c_int {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    // Darwin's CLOCK_REALTIME is 0; the others count from start.
    let now = if clock == 0 { since_epoch() } else { START.get_or_init(std::time::Instant::now).elapsed() };
    unsafe { *out = [now.as_secs() as i64, i64::from(now.subsec_nanos())] };
    0
}
extern "sysv64" fn m_usleep(microseconds: u32) -> c_int {
    std::thread::sleep(Duration::from_micros(microseconds.into()));
    0
}
extern "sysv64" fn m_nanosleep(wanted: *const [i64; 2], left: *mut [i64; 2]) -> c_int {
    let [seconds, nanos] = unsafe { *wanted };
    std::thread::sleep(Duration::new(seconds.max(0) as u64, nanos.clamp(0, 999_999_999) as u32));
    if !left.is_null() {
        unsafe { *left = [0, 0] };
    }
    0
}
extern "sysv64" fn m_getrusage(_who: c_int, usage: *mut [u8; 144]) -> c_int {
    unsafe { *usage = [0; 144] };
    0
}

/// A block as clang lays it out: the function follows isa and flags.
#[repr(C)]
struct Block {
    isa: usize,
    flags: i32,
    reserved: i32,
    invoke: extern "sysv64" fn(*const Block),
}

/// `dispatch_once_t`: 0 before, -1 after, as inlined fast paths expect.
fn once(predicate: &AtomicIsize, run: impl FnOnce()) {
    match predicate.compare_exchange(0, 1, Ordering::Acquire, Ordering::Acquire) {
        Ok(_) => {
            run();
            predicate.store(-1, Ordering::Release);
        }
        Err(_) => {
            while predicate.load(Ordering::Acquire) != -1 {
                unsafe { SwitchToThread() };
            }
        }
    }
}
extern "sysv64" fn m_dispatch_once(predicate: &AtomicIsize, block: *const Block) {
    once(predicate, || unsafe { ((*block).invoke)(block) });
}
extern "sysv64" fn m_dispatch_once_f(predicate: &AtomicIsize, context: usize, function: extern "sysv64" fn(usize)) {
    once(predicate, || function(context));
}

extern "sysv64" fn m_unfair_lock(lock: &AtomicU32) {
    let me = unsafe { GetCurrentThreadId() };
    while lock.compare_exchange_weak(0, me, Ordering::Acquire, Ordering::Relaxed).is_err() {
        unsafe { SwitchToThread() };
    }
}
extern "sysv64" fn m_unfair_trylock(lock: &AtomicU32) -> bool {
    let me = unsafe { GetCurrentThreadId() };
    lock.compare_exchange(0, me, Ordering::Acquire, Ordering::Relaxed).is_ok()
}
extern "sysv64" fn m_unfair_unlock(lock: &AtomicU32) {
    lock.store(0, Ordering::Release);
}

// Logging to Apple's log goes nowhere.
static OS_LOG: [u8; 64] = [0; 64];
extern "sysv64" fn m_log_create() -> *const u8 {
    OS_LOG.as_ptr()
}
extern "sysv64" fn m_log_off() -> c_int {
    0
}

// The "C" locale is the only one.
extern "sysv64" fn m_newlocale() -> *const u8 {
    OS_LOG.as_ptr()
}
extern "sysv64" fn m_setlocale(_category: c_int, _name: *const c_char) -> *const c_char {
    c"C".as_ptr()
}
extern "sysv64" fn m_mb_cur_max() -> c_int {
    1
}

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"__NSGetEnviron" => m_get_environ, c"__NSGetExecutablePath" => m_get_executable_path,
        c"_environ" => environ(), c"_pthread_mach_thread_np" => m_mach_thread_np,
        c"_mach_thread_self" => m_mach_thread_np, c"_pthread_threadid_np" => m_threadid_np,
        c"_pthread_setname_np" => m_setname, c"_time" => m_time, c"_gettimeofday" => m_gettimeofday,
        c"_clock_gettime" => m_clock_gettime, c"_usleep" => m_usleep, c"_nanosleep" => m_nanosleep,
        c"_getrusage" => m_getrusage, c"_dispatch_once" => m_dispatch_once,
        c"_dispatch_once_f" => m_dispatch_once_f, c"_os_unfair_lock_lock" => m_unfair_lock,
        c"_os_unfair_lock_trylock" => m_unfair_trylock, c"_os_unfair_lock_unlock" => m_unfair_unlock,
        c"_os_log_create" => m_log_create, c"_os_log_type_enabled" => m_log_off,
        c"__os_log_impl" => m_log_off, c"__os_log_default" => &raw const OS_LOG,
        c"_newlocale" => m_newlocale, c"_uselocale" => m_newlocale, c"_freelocale" => m_log_off,
        c"_setlocale" => m_setlocale, c"___mb_cur_max" => m_mb_cur_max,
    }
}
