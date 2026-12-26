//! The guest-code fast path of `pthread_mutex_lock` and `unlock` (`locks.rs`),
//! entered through the translator: it takes and releases a free ordinary
//! mutex itself, and hands everything else to the host's stub.
#![cfg(all(feature = "dynarmic", target_arch = "x86_64"))]

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use cordial_guest::{guest_call, MonitorMode, Options, Runtime};

#[test]
fn a_free_mutex_never_leaves_the_translator() {
    for monitor in [MonitorMode::Ignore, MonitorMode::Global] {
        let rt = Runtime::new(Options { monitor, ..Options::default() });
        let asked = Arc::new(AtomicU64::new(0));
        let host = |name: &str, answer: u64| {
            let asked = asked.clone();
            rt.register(
                name,
                Box::new(move |c| {
                    asked.fetch_add(1, Ordering::Relaxed);
                    c.set_x(0, answer);
                    Ok(())
                }),
            )
        };
        let lock = rt.lock_function("pthread_mutex_lock", host("lock", 100)).unwrap();
        let unlock = rt.lock_function("pthread_mutex_unlock", host("unlock", 200)).unwrap();
        assert_eq!(rt.lock_function("pthread_cond_wait", lock), None);
        let call = |f: u64, m: &[AtomicU32; 10]| guest_call(&rt, f, &[m.as_ptr() as u64], &[]).unwrap().x0;
        let mutex = |kind: u32, state: u32| {
            let m: [AtomicU32; 10] = Default::default();
            m[0].store(kind, Ordering::Relaxed);
            m[1].store(state, Ordering::Relaxed);
            m
        };

        let m = mutex(0, 0);
        assert_eq!((call(lock, &m), m[1].load(Ordering::Relaxed)), (0, 1));
        assert_eq!((call(unlock, &m), m[1].load(Ordering::Relaxed)), (0, 0));
        assert_eq!(asked.load(Ordering::Relaxed), 0, "{monitor:?}");

        // Held, slept on, or of another kind: the host's, the words untouched.
        for (kind, state) in [(0, 1), (0, 2), (1 << 14, 0), (2 << 14, 0)] {
            let m = mutex(kind, state);
            assert_eq!(call(lock, &m), 100, "{monitor:?} lock {kind:#x} {state}");
            assert_eq!(m[1].load(Ordering::Relaxed), state);
        }
        for (kind, state) in [(0, 0), (0, 2), (1 << 14, 1)] {
            let m = mutex(kind, state);
            assert_eq!(call(unlock, &m), 200, "{monitor:?} unlock {kind:#x} {state}");
            assert_eq!(m[1].load(Ordering::Relaxed), state);
        }
    }
}
