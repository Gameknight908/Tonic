//! Counters for finding what makes the game slow. Off unless [`turn_on`] is
//! called; then each costs a clock read or two. Only times and counts are
//! kept, nothing the game handles.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static ON: AtomicBool = AtomicBool::new(false);

pub fn turn_on() {
    ON.store(true, Relaxed);
}

pub fn on() -> bool {
    ON.load(Relaxed)
}

/// How often something happened and how long it took.
pub struct Cost {
    n: AtomicU64,
    ns: AtomicU64,
    worst: AtomicU64,
}

impl Cost {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Cost {
        Cost { n: AtomicU64::new(0), ns: AtomicU64::new(0), worst: AtomicU64::new(0) }
    }

    pub fn add(&self, took: Duration) {
        let ns = took.as_nanos() as u64;
        self.n.fetch_add(1, Relaxed);
        self.ns.fetch_add(ns, Relaxed);
        self.worst.fetch_max(ns, Relaxed);
    }

    /// Times and total nanoseconds since the start.
    pub fn total(&self) -> (u64, u64) {
        (self.n.load(Relaxed), self.ns.load(Relaxed))
    }

    /// The longest one since this was last asked.
    pub fn worst(&self) -> Duration {
        Duration::from_nanos(self.worst.swap(0, Relaxed))
    }
}

/// Waits for a guest mutex or read-write lock another thread holds.
pub static GUEST_LOCK: Cost = Cost::new();
/// Millisecond sleeps spent looking for network events.
pub static NETWORK_CHECKS: AtomicU64 = AtomicU64::new(0);
/// Dropping translated code.
pub static CACHE_FLUSH: Cost = Cost::new();
/// Handing a frame to the screen.
pub static PRESENT: Cost = Cost::new();
/// Waiting for the next image to draw on.
pub static ACQUIRE: Cost = Cost::new();
/// Waiting for the graphics card to finish.
pub static FENCES: Cost = Cost::new();
/// Holding a frame back for the frame cap.
pub static CAP_HOLD: Cost = Cost::new();

/// `f`, timed against `cost` when timing is on.
pub fn time<T>(cost: &Cost, f: impl FnOnce() -> T) -> T {
    if !on() {
        return f();
    }
    let start = Instant::now();
    let out = f();
    cost.add(start.elapsed());
    out
}

pub fn count(counter: &AtomicU64) {
    if on() {
        counter.fetch_add(1, Relaxed);
    }
}

/// What else was happening during one slow frame.
pub struct Slow {
    pub ms: f32,
    pub translated: u64,
    pub lock_ms: f32,
    pub gpu_ms: f32,
    pub flushes: u64,
}

/// The frames since the last [`take_frames`].
#[derive(Default)]
pub struct Frames {
    pub ms: Vec<f32>,
    pub slow: Vec<Slow>,
}

#[derive(Default)]
struct Watch {
    last: Option<Instant>,
    before: [u64; 4],
    frames: Frames,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

/// A frame longer than this is described on its own.
pub const SLOW_MS: f32 = 33.0;

fn totals() -> [u64; 4] {
    #[cfg(all(feature = "dynarmic", target_arch = "x86_64"))]
    let translated = crate::translated_instructions();
    #[cfg(not(all(feature = "dynarmic", target_arch = "x86_64")))]
    let translated = 0;
    let locks = GUEST_LOCK.total().1;
    let gpu = PRESENT.total().1 + ACQUIRE.total().1 + FENCES.total().1;
    [translated, locks, gpu, CACHE_FLUSH.total().0]
}

/// A frame was handed to the screen.
pub fn frame() {
    if !on() {
        return;
    }
    let (now, totals) = (Instant::now(), totals());
    let mut watch = WATCH.lock().unwrap();
    let w = watch.get_or_insert_with(Watch::default);
    if let Some(last) = w.last {
        let ms = now.duration_since(last).as_secs_f32() * 1000.0;
        w.frames.ms.push(ms);
        if ms > SLOW_MS && w.frames.slow.len() < 20 {
            let since = |i: usize| totals[i].saturating_sub(w.before[i]);
            w.frames.slow.push(Slow {
                ms,
                translated: since(0),
                lock_ms: since(1) as f32 / 1e6,
                gpu_ms: since(2) as f32 / 1e6,
                flushes: since(3),
            });
        }
    }
    w.last = Some(now);
    w.before = totals;
}

pub fn take_frames() -> Frames {
    WATCH.lock().unwrap().as_mut().map(|w| std::mem::take(&mut w.frames)).unwrap_or_default()
}

static NAMES: Mutex<Option<HashMap<u64, String>>> = Mutex::new(None);

/// The name the game gave a thread, by its `pthread_t`.
pub fn name_thread(thread: u64, name: String) {
    if on() {
        NAMES.lock().unwrap().get_or_insert_with(HashMap::new).insert(thread, name);
    }
}

pub fn thread_name(thread: u64) -> Option<String> {
    NAMES.lock().unwrap().as_ref().and_then(|n| n.get(&thread).cloned())
}
