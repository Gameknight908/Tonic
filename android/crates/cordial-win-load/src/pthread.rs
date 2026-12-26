//! bionic's pthread calls.
//!
//! A mutex, condition variable, read-write lock or semaphore keeps its state in
//! the guest's own object, where all zeros, as a static initialiser leaves it,
//! is free. Only a thread that has to wait asks anything of anyone else: it
//! sleeps on that object's address ([`crate::futex`]), so that threads using
//! different locks never wait for each other.
//!
//! An ordinary mutex nobody else holds is taken and released by guest code
//! ([`cordial_guest::Runtime::lock_function`]), with the same words.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cordial_guest::{guest_call, thread_guest_stack, timing, Call, Fault, Handler};

use crate::futex;
use crate::guest::{handler, read, write};

const EBUSY: u64 = 16;
const EAGAIN: u64 = 11;
const ESRCH: u64 = 3;
const EINVAL: u64 = 22;
const EDEADLK: u64 = 35;
const EPERM: u64 = 1;
const ETIMEDOUT: u64 = 110;

/// Bits 14 and 15 of `pthread_mutex_t`'s first half-word.
const RECURSIVE: u16 = 1 << 14;
/// Any other kind is the error-checking one.
#[cfg(test)]
const ERRORCHECK: u16 = 2 << 14;

thread_local! {
    /// What `pthread_exit` was given.
    static EXIT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

// Where in the guest's objects the state is, in bytes. `cordial-guest`'s
// `locks.rs` knows the mutex's first two.
const MUTEX_STATE: u64 = 4; // 0 free, 1 held, 2 held and someone sleeps
const MUTEX_OWNER: u64 = 8; // for the recursive and error-checking kinds
const MUTEX_DEPTH: u64 = 12;
const COND_SEQUENCE: u64 = 4; // signals so far
const COND_MONOTONIC: u64 = 8; // whether deadlines are on that clock
const RW_STATE: u64 = 4; // readers, or WRITER
const RW_OWNER: u64 = 8;
const WRITER: u32 = 1 << 31;
const EVERY_ONE: u32 = u32::MAX;

/// How long to watch a held lock before sleeping on it: most are held for less
/// than it takes to sleep and be woken.
const SPINS: u32 = 100;

fn word(at: u64) -> &'static AtomicU32 {
    // SAFETY: a 4-byte word of a live guest object, which every side that
    // shares it treats atomically.
    unsafe { &*(at as *const AtomicU32) }
}

/// A small number naming this thread, never zero.
fn tag() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    thread_local! {
        static TAG: u32 = NEXT.fetch_add(1, Ordering::Relaxed);
    }
    TAG.with(|t| *t)
}

fn me() -> u64 {
    cordial_guest::pthread_self()
}

fn kind(mutex: u64) -> u16 {
    // SAFETY: the guest's pthread_mutex_t.
    unsafe { read::<u16>(mutex) & (3 << 14) }
}

fn take(state: &AtomicU32) -> bool {
    state.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok()
}

/// Takes the lock word at `at`, sleeping while another thread has it.
fn acquire(at: u64) {
    let state = word(at);
    if take(state) {
        return;
    }
    let since = timing::on().then(Instant::now);
    let mut held = true;
    for _ in 0..SPINS {
        if state.load(Ordering::Relaxed) == 0 && take(state) {
            held = false;
            break;
        }
        std::hint::spin_loop();
    }
    // Two says someone sleeps, so whoever releases it wakes one.
    while held && state.swap(2, Ordering::Acquire) != 0 {
        futex::sleep_on(at, 2, None, EVERY_ONE);
    }
    if let Some(since) = since {
        timing::GUEST_LOCK.add(since.elapsed());
    }
}

fn release(at: u64) {
    if word(at).swap(0, Ordering::Release) == 2 {
        futex::wake_on(at, 1, EVERY_ONE);
    }
}

fn lock(mutex: u64, wait: bool) -> u64 {
    let kind = kind(mutex);
    if kind != 0 && word(mutex + MUTEX_OWNER).load(Ordering::Relaxed) == tag() {
        if kind == RECURSIVE {
            word(mutex + MUTEX_DEPTH).fetch_add(1, Ordering::Relaxed);
            return 0;
        }
        return if wait { EDEADLK } else { EBUSY };
    }
    if wait {
        acquire(mutex + MUTEX_STATE);
    } else if !take(word(mutex + MUTEX_STATE)) {
        return EBUSY;
    }
    if kind != 0 {
        word(mutex + MUTEX_OWNER).store(tag(), Ordering::Relaxed);
        word(mutex + MUTEX_DEPTH).store(1, Ordering::Relaxed);
    }
    0
}

fn unlock(mutex: u64) -> u64 {
    if kind(mutex) != 0 {
        if word(mutex + MUTEX_OWNER).load(Ordering::Relaxed) != tag() {
            return EPERM;
        }
        if word(mutex + MUTEX_DEPTH).fetch_sub(1, Ordering::Relaxed) > 1 {
            return 0;
        }
        word(mutex + MUTEX_OWNER).store(0, Ordering::Relaxed);
    } else if word(mutex + MUTEX_STATE).load(Ordering::Relaxed) == 0 {
        return EPERM;
    }
    release(mutex + MUTEX_STATE);
    0
}

/// A `pthread_cond_timedwait` deadline, on this side's clock.
fn deadline(cond: u64, at: u64) -> Option<Instant> {
    // SAFETY: the guest's struct timespec.
    let [s, n]: [u64; 2] = unsafe { read(at) };
    let at = Duration::new(s, n.min(999_999_999) as u32);
    let now = if word(cond + COND_MONOTONIC).load(Ordering::Relaxed) != 0 {
        let [s, n] = cordial_guest::monotonic();
        Duration::new(s as u64, n as u32)
    } else {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
    };
    // Too far off to represent is no deadline.
    Instant::now().checked_add(at.saturating_sub(now))
}

/// `pthread_cond_wait`, to `deadline` if there is one.
fn wait(cond: u64, mutex: u64, deadline: Option<Instant>) -> u64 {
    let seen = word(cond + COND_SEQUENCE).load(Ordering::SeqCst);
    if unlock(mutex) != 0 {
        return EPERM;
    }
    // A signal since `seen` was read ends the sleep before it starts.
    let slept = futex::sleep_on(cond + COND_SEQUENCE, seen, deadline, EVERY_ONE);
    lock(mutex, true);
    if slept == -(ETIMEDOUT as i64) {
        ETIMEDOUT
    } else {
        0
    }
}

fn signal(cond: u64, count: u32) -> u64 {
    word(cond + COND_SEQUENCE).fetch_add(1, Ordering::SeqCst);
    futex::wake_on(cond + COND_SEQUENCE, count, EVERY_ONE);
    0
}

fn rwlock(lock: u64, write: bool, wait: bool) -> u64 {
    let state = word(lock + RW_STATE);
    let owner = word(lock + RW_OWNER);
    if owner.load(Ordering::Relaxed) == tag() {
        return EDEADLK;
    }
    let mut since = None;
    loop {
        let held = state.load(Ordering::Acquire);
        let free = if write { held == 0 } else { held & WRITER == 0 };
        if free {
            let new = if write { WRITER } else { held + 1 };
            if state.compare_exchange(held, new, Ordering::Acquire, Ordering::Relaxed).is_err() {
                continue;
            }
            if write {
                owner.store(tag(), Ordering::Relaxed);
            }
            if let Some(since) = since {
                timing::GUEST_LOCK.add(std::time::Instant::elapsed(&since));
            }
            return 0;
        }
        if !wait {
            return EBUSY;
        }
        if since.is_none() && timing::on() {
            since = Some(Instant::now());
        }
        futex::sleep_on(lock + RW_STATE, held, None, EVERY_ONE);
    }
}

fn rwunlock(lock: u64) -> u64 {
    let state = word(lock + RW_STATE);
    let held = state.load(Ordering::Relaxed);
    if held == 0 {
        return EPERM;
    }
    let last = if held & WRITER != 0 {
        if word(lock + RW_OWNER).load(Ordering::Relaxed) != tag() {
            return EPERM;
        }
        word(lock + RW_OWNER).store(0, Ordering::Relaxed);
        state.store(0, Ordering::Release);
        true
    } else {
        state.fetch_sub(1, Ordering::Release) == 1
    };
    if last {
        futex::wake_on(lock + RW_STATE, EVERY_ONE, EVERY_ONE);
    }
    0
}

fn sem_post(semaphore: u64) -> u64 {
    word(semaphore).fetch_add(1, Ordering::Release);
    futex::wake_on(semaphore, 1, EVERY_ONE);
    0
}

fn sem_wait(semaphore: u64) -> u64 {
    let value = word(semaphore);
    loop {
        let now = value.load(Ordering::Acquire);
        if now == 0 {
            futex::sleep_on(semaphore, 0, None, EVERY_ONE);
        } else if value.compare_exchange(now, now - 1, Ordering::Acquire, Ordering::Relaxed).is_ok() {
            return 0;
        }
    }
}

/// Threads made by the guest that can still be joined.
static THREADS: Mutex<Option<HashMap<u64, std::thread::JoinHandle<u64>>>> = Mutex::new(None);

/// `pthread_create(thread, attr, start, arg)` with `start` a guest function.
/// Of the attributes only the detach state is read: stacks are the
/// translator's to size.
fn create() -> Handler {
    handler(|c| {
        let (out, attr, start, arg) = (c.x(0), c.x(1), c.x(2), c.x(3));
        // bionic keeps PTHREAD_ATTR_FLAG_DETACHED in bit 0 of the flags.
        // SAFETY: the guest's pthread_attr_t.
        let detached = attr != 0 && unsafe { read::<u32>(attr) } & 1 != 0;
        let rt = c.runtime().clone();
        let (tell, told) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let spawned = std::thread::Builder::new().stack_size(8 << 20).spawn(move || {
            let _ = tell.send(me());
            // Not before the creator has written the `pthread_t`.
            let _ = wait.recv();
            match guest_call(&rt, start, &[arg], &[]) {
                Ok(r) => r.x0,
                Err(Fault::Exit { function, .. }) if function == "pthread_exit" => EXIT.get(),
                // A guest thread has nobody to return a fault to.
                Err(f) => {
                    eprintln!("guest thread at {start:#x} stopped: {f:?}");
                    std::process::abort();
                }
            }
        });
        let result = match spawned.ok().and_then(|h| told.recv().ok().map(|id| (h, id))) {
            Some((h, id)) => {
                if !detached {
                    THREADS.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, h);
                }
                // SAFETY: the guest's pthread_t, a long.
                unsafe { write(out, id) };
                let _ = go.send(());
                0
            }
            None => EAGAIN,
        };
        c.set_x(0, result);
        Ok(())
    })
}

fn join(thread: u64, out: u64) -> u64 {
    let handle = THREADS.lock().unwrap().as_mut().and_then(|t| t.remove(&thread));
    match handle.map(std::thread::JoinHandle::join) {
        Some(Ok(value)) => {
            if out != 0 {
                // SAFETY: the guest's void**.
                unsafe { write(out, value) };
            }
            0
        }
        Some(Err(_)) => EINVAL,
        None => ESRCH,
    }
}

fn simple(f: impl Fn(&Call) -> u64 + Send + Sync + 'static) -> Option<Handler> {
    Some(handler(move |c| {
        let v = f(c);
        c.set_x(0, v);
        Ok(())
    }))
}

fn once() -> Handler {
    // Who is running which initialiser; a second thread waits for it.
    static RUNNING: Mutex<Option<HashMap<u64, Arc<Mutex<()>>>>> = Mutex::new(None);
    handler(|c| {
        let (control, init) = (c.x(0), c.x(1));
        // SAFETY: the guest's pthread_once_t, an int.
        if unsafe { read::<i32>(control) } != 2 {
            let gate = RUNNING.lock().unwrap().get_or_insert_with(HashMap::new).entry(control).or_default().clone();
            // Re-entry from the initialiser itself deadlocks on Android too.
            let _held = gate.lock().unwrap_or_else(|e| e.into_inner());
            // SAFETY: as above.
            if unsafe { read::<i32>(control) } != 2 {
                guest_call(c.runtime(), init, &[], &[])?;
                // SAFETY: as above.
                unsafe { write(control, 2i32) };
            }
        }
        c.set_x(0, 0);
        Ok(())
    })
}

pub fn find(name: &str) -> Option<Handler> {
    // SAFETY (the writes): the guest's own pthread objects and out-pointers,
    // at bionic's LP64 sizes.
    match name {
        "pthread_self" => simple(|_| me()),
        "pthread_equal" => simple(|c| u64::from(c.x(0) == c.x(1))),
        "pthread_once" => Some(once()),
        "pthread_mutex_init" => simple(|c| {
            let (m, attr) = (c.x(0), c.x(1));
            let kind = if attr == 0 { 0 } else { (unsafe { read::<i64>(attr) } as u16) & 3 };
            unsafe {
                std::ptr::write_bytes(m as *mut u8, 0, 40);
                write(m, kind << 14);
            }
            0
        }),
        "pthread_mutex_lock" => simple(|c| lock(c.x(0), true)),
        "pthread_mutex_trylock" => simple(|c| lock(c.x(0), false)),
        "pthread_mutex_unlock" => simple(|c| unlock(c.x(0))),
        "pthread_mutex_destroy" => simple(|c| {
            if word(c.x(0) + MUTEX_STATE).load(Ordering::Relaxed) != 0 {
                EBUSY
            } else {
                0
            }
        }),
        "pthread_mutexattr_init" | "pthread_mutexattr_destroy" => simple(|c| {
            unsafe { write(c.x(0), 0i64) };
            0
        }),
        "pthread_mutexattr_settype" => simple(|c| {
            if c.x(1) as u32 > 2 {
                return EINVAL;
            }
            unsafe { write(c.x(0), i64::from(c.x(1) as u32)) };
            0
        }),
        "pthread_cond_init" => simple(|c| {
            let (cond, attr) = (c.x(0), c.x(1));
            unsafe { std::ptr::write_bytes(cond as *mut u8, 0, 48) };
            // `pthread_condattr_t` holds the clock; 1 is `CLOCK_MONOTONIC`.
            let monotonic = attr != 0 && unsafe { read::<i64>(attr) } == 1;
            word(cond + COND_MONOTONIC).store(u32::from(monotonic), Ordering::Relaxed);
            0
        }),
        "pthread_condattr_init" | "pthread_condattr_destroy" => simple(|c| {
            unsafe { write(c.x(0), 0i64) };
            0
        }),
        "pthread_condattr_setclock" => simple(|c| {
            if !matches!(c.x(1) as u32, 0 | 1) {
                return EINVAL;
            }
            unsafe { write(c.x(0), i64::from(c.x(1) as u32)) };
            0
        }),
        "pthread_exit" => Some(handler(|c| {
            EXIT.set(c.x(0));
            Err(Fault::Exit { function: "pthread_exit".into(), status: 0 })
        })),
        "sem_init" => simple(|c| {
            word(c.x(0)).store(c.x(2) as u32, Ordering::Release);
            0
        }),
        "sem_destroy" => simple(|_| 0),
        "sem_post" => simple(|c| sem_post(c.x(0))),
        "sem_wait" => simple(|c| sem_wait(c.x(0))),
        // One scheduling policy and priority for every thread.
        "pthread_getschedparam" => simple(|c| {
            unsafe {
                write(c.x(1), 0i32);
                write(c.x(2), 0i32);
            }
            0
        }),
        "sched_getparam" => simple(|c| {
            unsafe { write(c.x(1), 0i32) };
            0
        }),
        "pthread_attr_setschedparam" => simple(|_| 0),
        "pthread_cond_destroy" => simple(|_| 0),
        "pthread_cond_wait" => simple(|c| wait(c.x(0), c.x(1), None)),
        // The deadline is CLOCK_REALTIME, bionic's default, unless the
        // condition variable was made for the monotonic clock.
        "pthread_cond_timedwait" => simple(|c| wait(c.x(0), c.x(1), deadline(c.x(0), c.x(2)))),
        "pthread_cond_signal" => simple(|c| signal(c.x(0), 1)),
        "pthread_cond_broadcast" => simple(|c| signal(c.x(0), EVERY_ONE)),
        "pthread_key_create" => simple(|c| match c.runtime().key_create(c.x(1)) {
            Ok(k) => {
                unsafe { write(c.x(0), k) };
                0
            }
            Err(e) => e as u64,
        }),
        "pthread_key_delete" => simple(|c| c.runtime().key_delete(c.x(0) as u32) as u64),
        "pthread_setname_np" => simple(|c| {
            if timing::on() {
                timing::name_thread(c.x(0), crate::guest::text(c.x(1)));
            }
            0
        }),
        "pthread_create" => Some(create()),
        "pthread_join" => simple(|c| join(c.x(0), c.x(1))),
        "pthread_detach" => simple(|c| {
            THREADS.lock().unwrap().as_mut().and_then(|t| t.remove(&c.x(0)));
            0
        }),
        "pthread_attr_setstacksize" => simple(|c| {
            unsafe { write(c.x(0) + 16, c.x(1)) };
            0
        }),
        "pthread_attr_setdetachstate" => simple(|c| {
            unsafe {
                let flags: u32 = read(c.x(0));
                write(c.x(0), if c.x(1) != 0 { flags | 1 } else { flags & !1 });
            }
            0
        }),
        "pthread_rwlock_init" => simple(|c| {
            unsafe { std::ptr::write_bytes(c.x(0) as *mut u8, 0, 56) };
            0
        }),
        "pthread_rwlock_destroy" => simple(|_| 0),
        "pthread_rwlock_rdlock" => simple(|c| rwlock(c.x(0), false, true)),
        "pthread_rwlock_wrlock" => simple(|c| rwlock(c.x(0), true, true)),
        "pthread_rwlock_tryrdlock" => simple(|c| rwlock(c.x(0), false, false)),
        "pthread_rwlock_trywrlock" => simple(|c| rwlock(c.x(0), true, false)),
        "pthread_rwlock_unlock" => simple(|c| rwunlock(c.x(0))),
        // bionic's pthread_attr_t: flags, stack base (8), stack size (16),
        // guard size (24), policy, priority, reserved. 56 bytes.
        "pthread_attr_init" => simple(|c| {
            unsafe {
                std::ptr::write_bytes(c.x(0) as *mut u8, 0, 56);
                write(c.x(0) + 16, 1u64 << 20);
                write(c.x(0) + 24, 4096u64);
            }
            0
        }),
        "pthread_attr_destroy" => simple(|_| 0),
        "pthread_getattr_np" => simple(|c| {
            let Some((low, high)) = (c.x(0) == me()).then(thread_guest_stack).flatten() else {
                return EINVAL;
            };
            let attr = c.x(1);
            unsafe {
                std::ptr::write_bytes(attr as *mut u8, 0, 56);
                write(attr + 8, low);
                write(attr + 16, high - low);
            }
            0
        }),
        "pthread_attr_getstack" => simple(|c| {
            unsafe {
                write(c.x(1), read::<u64>(c.x(0) + 8));
                write(c.x(2), read::<u64>(c.x(0) + 16));
            }
            0
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A guest object: zeros, as a static initialiser leaves it.
    fn object() -> u64 {
        Box::leak(Box::new([0u64; 7])).as_mut_ptr() as u64
    }

    #[test]
    fn a_mutex_keeps_threads_apart() {
        let mutex = object();
        let count = Box::leak(Box::new(std::cell::UnsafeCell::new(0u64))).get() as u64;
        let threads: Vec<_> = (0..8)
            .map(|_| {
                std::thread::spawn(move || {
                    for _ in 0..20_000 {
                        assert_eq!(lock(mutex, true), 0);
                        // SAFETY: only ever touched with the mutex held.
                        unsafe { *(count as *mut u64) += 1 };
                        assert_eq!(unlock(mutex), 0);
                    }
                })
            })
            .collect();
        threads.into_iter().for_each(|t| t.join().unwrap());
        // SAFETY: every writer is gone.
        assert_eq!(unsafe { *(count as *const u64) }, 160_000);
        assert_eq!(unlock(mutex), EPERM);
    }

    #[test]
    fn a_mutex_of_each_kind_answers_its_owner_and_others() {
        let recursive = object();
        // SAFETY: the object's first half-word.
        unsafe { write(recursive, RECURSIVE) };
        assert_eq!((lock(recursive, true), lock(recursive, false)), (0, 0));
        let other = std::thread::spawn(move || (lock(recursive, false), unlock(recursive)));
        assert_eq!(other.join().unwrap(), (EBUSY, EPERM));
        assert_eq!((unlock(recursive), unlock(recursive), unlock(recursive)), (0, 0, EPERM));

        let checked = object();
        // SAFETY: as above.
        unsafe { write(checked, ERRORCHECK) };
        assert_eq!((lock(checked, true), lock(checked, true), lock(checked, false)), (0, EDEADLK, EBUSY));
        assert_eq!(unlock(checked), 0);
    }

    #[test]
    fn a_condition_wakes_its_waiters_and_times_out() {
        let (mutex, cond) = (object(), object());
        let ready = Arc::new(AtomicU32::new(0));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let ready = ready.clone();
                std::thread::spawn(move || {
                    lock(mutex, true);
                    while ready.load(Ordering::Relaxed) == 0 {
                        assert_eq!(wait(cond, mutex, None), 0);
                    }
                    unlock(mutex);
                })
            })
            .collect();
        std::thread::sleep(Duration::from_millis(20));
        lock(mutex, true);
        ready.store(1, Ordering::Relaxed);
        signal(cond, EVERY_ONE);
        unlock(mutex);
        threads.into_iter().for_each(|t| t.join().unwrap());

        lock(mutex, true);
        let soon = Instant::now() + Duration::from_millis(5);
        assert_eq!(wait(cond, mutex, Some(soon)), ETIMEDOUT);
        assert_eq!(unlock(mutex), 0, "held again after the wait");
    }

    #[test]
    fn read_write_locks_and_semaphores() {
        let lock = object();
        assert_eq!((rwlock(lock, false, true), rwlock(lock, false, true)), (0, 0));
        assert_eq!(rwlock(lock, true, false), EBUSY);
        let writer = std::thread::spawn(move || (rwlock(lock, true, true), rwunlock(lock)));
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!((rwunlock(lock), rwunlock(lock)), (0, 0));
        assert_eq!(writer.join().unwrap(), (0, 0));
        assert_eq!(rwunlock(lock), EPERM);

        let semaphore = object();
        let takers: Vec<_> = (0..3).map(|_| std::thread::spawn(move || sem_wait(semaphore))).collect();
        (0..3).for_each(|_| {
            sem_post(semaphore);
        });
        takers.into_iter().for_each(|t| assert_eq!(t.join().unwrap(), 0));
    }
}
