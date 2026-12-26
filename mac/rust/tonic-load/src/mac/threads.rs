// SPDX-License-Identifier: GPL-3.0-or-later
//! pthreads with Darwin's object layouts, over Windows locks.

use std::ffi::{CStr, c_int, c_void};
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::System::Threading::*;

use super::table;

/// What `pthread_t` points at. Its address is also the thread id that
/// `%gs:0` gives Mac code.
#[repr(C)]
struct Thread {
    result: usize,
    handle: usize,
}

thread_local!(static CURRENT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

fn current() -> usize {
    CURRENT.with(|c| {
        if c.get() == 0 {
            c.set(Box::into_raw(Box::new(Thread { result: 0, handle: 0 })) as usize);
            tonic_host::slots::tonic_set_thread_id(c.get());
        }
        c.get()
    })
}

/// Gives the calling thread its Darwin identity before it runs Mac code.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_enter_thread() {
    tonic_host::slots::set_main_thread();
    current();
}

extern "sysv64" fn m_self() -> usize {
    current()
}
extern "sysv64" fn m_equal(a: usize, b: usize) -> c_int {
    c_int::from(a == b)
}

type Start = extern "sysv64" fn(usize) -> usize;

struct Launch {
    start: Start,
    argument: usize,
    thread: usize,
}

unsafe extern "system" fn run(launch: *mut c_void) -> u32 {
    let launch = unsafe { Box::from_raw(launch.cast::<Launch>()) };
    CURRENT.with(|c| c.set(launch.thread));
    tonic_host::slots::tonic_set_thread_id(launch.thread);
    let result = (launch.start)(launch.argument);
    unsafe { (*(launch.thread as *mut Thread)).result = result };
    0
}

/// Stacks are committed whole: Mac code does not probe them page by page.
const STACK: usize = 4 << 20;

extern "sysv64" fn m_create(out: *mut usize, _attr: *const c_void, start: Start, argument: usize) -> c_int {
    let thread = Box::into_raw(Box::new(Thread { result: 0, handle: 0 }));
    let launch = Box::into_raw(Box::new(Launch { start, argument, thread: thread as usize }));
    let handle = unsafe {
        CreateThread(std::ptr::null(), STACK, Some(run), launch.cast(), CREATE_SUSPENDED, std::ptr::null_mut())
    };
    if handle.is_null() {
        return 35; // EAGAIN
    }
    unsafe {
        (*thread).handle = handle as usize;
        *out = thread as usize;
        ResumeThread(handle);
    }
    0
}

extern "sysv64" fn m_join(thread: usize, out: *mut usize) -> c_int {
    let thread = thread as *mut Thread;
    unsafe {
        WaitForSingleObject((*thread).handle as _, INFINITE);
        if !out.is_null() {
            *out = (*thread).result;
        }
    }
    0
}

extern "sysv64" fn m_detach(_thread: usize) -> c_int {
    0
}

// A Darwin pthread_mutex_t: an 8-byte signature, then room for our state.
const RECURSIVE_SIGNATURE: u64 = 0x32AA_ABA2;
const RECURSIVE: u32 = 2;

#[repr(C)]
struct Mutex {
    signature: u64,
    lock: SRWLOCK,
    kind: AtomicU32,
    owner: AtomicU32,
    depth: u32,
}

fn recursive(mutex: &Mutex) -> bool {
    mutex.kind.load(Ordering::Relaxed) == RECURSIVE || mutex.signature == RECURSIVE_SIGNATURE
}

extern "sysv64" fn m_mutexattr_init(attr: *mut [u64; 2]) -> c_int {
    unsafe { *attr = [0, 0] };
    0
}
extern "sysv64" fn m_mutexattr_settype(attr: *mut [u64; 2], kind: c_int) -> c_int {
    unsafe { (*attr)[1] = kind as u64 };
    0
}
extern "sysv64" fn m_mutex_init(mutex: *mut [u8; 64], attr: *const [u64; 2]) -> c_int {
    unsafe {
        *mutex = [0; 64];
        if !attr.is_null() {
            (*mutex.cast::<Mutex>()).kind.store((*attr)[1] as u32, Ordering::Relaxed);
        }
    }
    0
}
extern "sysv64" fn m_mutex_lock(mutex: *mut Mutex) -> c_int {
    let m = unsafe { &mut *mutex };
    let me = unsafe { GetCurrentThreadId() };
    if recursive(m) && m.owner.load(Ordering::Relaxed) == me {
        m.depth += 1;
        return 0;
    }
    unsafe { AcquireSRWLockExclusive(&mut m.lock) };
    m.owner.store(me, Ordering::Relaxed);
    m.depth = 1;
    0
}
extern "sysv64" fn m_mutex_trylock(mutex: *mut Mutex) -> c_int {
    let m = unsafe { &mut *mutex };
    let me = unsafe { GetCurrentThreadId() };
    if recursive(m) && m.owner.load(Ordering::Relaxed) == me {
        m.depth += 1;
        return 0;
    }
    if !unsafe { TryAcquireSRWLockExclusive(&mut m.lock) } {
        return 16; // EBUSY
    }
    m.owner.store(me, Ordering::Relaxed);
    m.depth = 1;
    0
}
extern "sysv64" fn m_mutex_unlock(mutex: *mut Mutex) -> c_int {
    let m = unsafe { &mut *mutex };
    if recursive(m) && m.depth > 1 {
        m.depth -= 1;
        return 0;
    }
    m.owner.store(0, Ordering::Relaxed);
    unsafe { ReleaseSRWLockExclusive(&mut m.lock) };
    0
}
extern "sysv64" fn m_nothing_to_do(_: *mut c_void) -> c_int {
    0
}

// Condition variables: CONDITION_VARIABLE after the 8-byte signature.
unsafe fn variable(cond: *mut u64) -> *mut CONDITION_VARIABLE {
    unsafe { cond.add(1).cast() }
}
extern "sysv64" fn m_cond_init(cond: *mut [u8; 48], _attr: *const c_void) -> c_int {
    unsafe { *cond = [0; 48] };
    0
}
extern "sysv64" fn m_cond_wait(cond: *mut u64, mutex: *mut Mutex) -> c_int {
    let m = unsafe { &mut *mutex };
    m.owner.store(0, Ordering::Relaxed);
    unsafe { SleepConditionVariableSRW(variable(cond), &mut m.lock, INFINITE, 0) };
    m.owner.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
    0
}
/// Waits at most `wait`; 60 is Darwin's ETIMEDOUT.
fn cond_wait_for(cond: *mut u64, mutex: *mut Mutex, wait: std::time::Duration) -> c_int {
    let m = unsafe { &mut *mutex };
    let milliseconds = wait.as_nanos().div_ceil(1_000_000).min(u128::from(INFINITE - 1)) as u32;
    m.owner.store(0, Ordering::Relaxed);
    let woken = unsafe { SleepConditionVariableSRW(variable(cond), &mut m.lock, milliseconds, 0) };
    m.owner.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
    if woken == 0 { 60 } else { 0 }
}
/// The deadline is a time of day, as `[seconds, nanoseconds]`.
extern "sysv64" fn m_cond_timedwait(cond: *mut u64, mutex: *mut Mutex, deadline: *const [i64; 2]) -> c_int {
    let [seconds, nanoseconds] = unsafe { *deadline };
    let deadline = std::time::Duration::new(seconds.max(0) as u64, nanoseconds.clamp(0, 999_999_999) as u32);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    cond_wait_for(cond, mutex, deadline.saturating_sub(now))
}
extern "sysv64" fn m_cond_timedwait_relative(cond: *mut u64, mutex: *mut Mutex, wait: *const [i64; 2]) -> c_int {
    let [seconds, nanoseconds] = unsafe { *wait };
    let wait = std::time::Duration::new(seconds.max(0) as u64, nanoseconds.clamp(0, 999_999_999) as u32);
    cond_wait_for(cond, mutex, wait)
}
extern "sysv64" fn m_cond_signal(cond: *mut u64) -> c_int {
    unsafe { WakeConditionVariable(variable(cond)) };
    0
}
extern "sysv64" fn m_cond_broadcast(cond: *mut u64) -> c_int {
    unsafe { WakeAllConditionVariable(variable(cond)) };
    0
}

// pthread_once_t: signature, then our state. 0 idle, 1 running, 2 done.
extern "sysv64" fn m_once(control: *mut u64, function: extern "sysv64" fn()) -> c_int {
    let state = unsafe { &*control.add(1).cast::<AtomicU32>() };
    match state.compare_exchange(0, 1, Ordering::Acquire, Ordering::Acquire) {
        Ok(_) => {
            function();
            state.store(2, Ordering::Release);
        }
        Err(_) => {
            while state.load(Ordering::Acquire) != 2 {
                unsafe { SwitchToThread() };
            }
        }
    }
    0
}

// Thread-specific keys. Destructors are not run yet.
extern "sysv64" fn m_key_create(key: *mut u64, _destructor: *const c_void) -> c_int {
    let index = unsafe { TlsAlloc() };
    if index == u32::MAX {
        return 35;
    }
    unsafe { *key = u64::from(index) };
    0
}
extern "sysv64" fn m_key_delete(key: u64) -> c_int {
    unsafe { TlsFree(key as u32) };
    0
}
extern "sysv64" fn m_getspecific(key: u64) -> *mut c_void {
    unsafe { TlsGetValue(key as u32) }
}
extern "sysv64" fn m_setspecific(key: u64, value: *const c_void) -> c_int {
    unsafe { TlsSetValue(key as u32, value) };
    0
}
extern "sysv64" fn m_sched_yield() -> c_int {
    unsafe { SwitchToThread() };
    0
}

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"_pthread_self" => m_self, c"_pthread_equal" => m_equal, c"_pthread_create" => m_create,
        c"_pthread_join" => m_join, c"_pthread_detach" => m_detach,
        c"_pthread_mutexattr_init" => m_mutexattr_init, c"_pthread_mutexattr_settype" => m_mutexattr_settype,
        c"_pthread_mutexattr_destroy" => m_nothing_to_do, c"_pthread_mutex_init" => m_mutex_init,
        c"_pthread_mutex_lock" => m_mutex_lock, c"_pthread_mutex_trylock" => m_mutex_trylock,
        c"_pthread_mutex_unlock" => m_mutex_unlock, c"_pthread_mutex_destroy" => m_nothing_to_do,
        c"_pthread_cond_init" => m_cond_init, c"_pthread_cond_wait" => m_cond_wait,
        c"_pthread_cond_timedwait" => m_cond_timedwait,
        c"_pthread_cond_timedwait_relative_np" => m_cond_timedwait_relative,
        c"_pthread_cond_signal" => m_cond_signal, c"_pthread_cond_broadcast" => m_cond_broadcast,
        c"_pthread_cond_destroy" => m_nothing_to_do, c"_pthread_once" => m_once,
        c"_pthread_key_create" => m_key_create, c"_pthread_key_delete" => m_key_delete,
        c"_pthread_getspecific" => m_getspecific, c"_pthread_setspecific" => m_setspecific,
        c"_sched_yield" => m_sched_yield,
    }
}
