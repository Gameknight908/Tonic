//! `futex`, which the engine calls directly for some of its own locks.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::Thread;
use std::time::{Duration, Instant};

const EAGAIN: i64 = -11;
const EINVAL: i64 = -22;
const ENOSYS: i64 = -38;
const ETIMEDOUT: i64 = -110;

const WAIT: u64 = 0;
const WAKE: u64 = 1;
const REQUEUE: u64 = 3;
const CMP_REQUEUE: u64 = 4;
const WAIT_BITSET: u64 = 9;
const WAKE_BITSET: u64 = 10;
const CLOCK_REALTIME_FLAG: u64 = 256;

struct Waiter {
    bits: u32,
    woken: AtomicU32,
    /// The word it is queued on now; a requeue changes it.
    address: AtomicU64,
    thread: Thread,
}

type Queues = HashMap<u64, Vec<Arc<Waiter>>>;

/// The queues, split by address so that threads waiting on different things
/// do not wait for each other to get at them.
const SHARDS: usize = 64;
static QUEUES: [Mutex<Option<Queues>>; SHARDS] = [const { Mutex::new(None) }; SHARDS];

fn shard(address: u64) -> usize {
    ((address >> 2).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 58) as usize % SHARDS
}

fn queues(address: u64) -> MutexGuard<'static, Option<Queues>> {
    QUEUES[shard(address)].lock().unwrap_or_else(|e| e.into_inner())
}

/// # Safety
/// `address` must be a readable, aligned word of guest memory.
unsafe fn word(address: u64) -> u32 {
    // SAFETY: the caller's.
    unsafe { &*(address as *const AtomicU32) }.load(Ordering::SeqCst)
}

/// How long from now a timespec ends: relative for `FUTEX_WAIT`, a time on a
/// clock for `FUTEX_WAIT_BITSET`.
fn remaining(timeout: u64, op: u64) -> Option<Duration> {
    // SAFETY: the guest's struct timespec.
    let [s, n]: [u64; 2] = unsafe { crate::guest::read(timeout) };
    let given = Duration::new(s, n.min(999_999_999) as u32);
    if op & 0x7f == WAIT {
        return Some(given);
    }
    let now = if op & CLOCK_REALTIME_FLAG != 0 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default()
    } else {
        let [s, n] = cordial_guest::monotonic();
        Duration::new(s as u64, n as u32)
    };
    Some(given.saturating_sub(now))
}

fn wait(address: u64, op: u64, value: u32, timeout: u64, bits: u32) -> i64 {
    let deadline = if timeout == 0 {
        None
    } else {
        // A wait too long to represent is a wait without end.
        remaining(timeout, op).and_then(|left| Instant::now().checked_add(left))
    };
    sleep_on(address, value, deadline, bits)
}

/// Sleeps until woken, if the word at `address` still holds `value`: zero, or
/// `-EAGAIN` because it did not, or `-ETIMEDOUT`.
pub fn sleep_on(address: u64, value: u32, deadline: Option<Instant>, bits: u32) -> i64 {
    let waiter = {
        let mut queues = queues(address);
        // SAFETY: the guest's futex word, its alignment checked. Read under the
        // lock a waker takes, so a wake cannot fall between this and the queue.
        if unsafe { word(address) } != value {
            return EAGAIN;
        }
        let waiter = Arc::new(Waiter {
            bits,
            woken: AtomicU32::new(0),
            address: AtomicU64::new(address),
            thread: std::thread::current(),
        });
        queues.get_or_insert_with(Queues::default).entry(address).or_default().push(waiter.clone());
        waiter
    };
    while waiter.woken.load(Ordering::SeqCst) == 0 {
        match deadline {
            None => std::thread::park(),
            Some(end) => {
                let left = end.saturating_duration_since(Instant::now());
                if !left.is_zero() {
                    std::thread::park_timeout(left);
                } else if leave(&waiter) {
                    return ETIMEDOUT;
                }
            }
        }
    }
    0
}

/// Takes a waiter whose time is up off its queue. False if it was woken
/// first.
fn leave(waiter: &Arc<Waiter>) -> bool {
    loop {
        let address = waiter.address.load(Ordering::SeqCst);
        let mut queues = queues(address);
        // A requeue may have moved it in between.
        if waiter.address.load(Ordering::SeqCst) != address {
            continue;
        }
        if waiter.woken.load(Ordering::SeqCst) != 0 {
            return false;
        }
        if let Some(queue) = queues.get_or_insert_with(Queues::default).get_mut(&address) {
            queue.retain(|w| !Arc::ptr_eq(w, waiter));
        }
        return true;
    }
}

fn wake(queues: &mut Queues, address: u64, count: u32, bits: u32) -> i64 {
    let Some(queue) = queues.get_mut(&address) else { return 0 };
    let mut woken = 0;
    queue.retain(|w| {
        if woken >= count || w.bits & bits == 0 {
            return true;
        }
        woken += 1;
        w.woken.store(1, Ordering::SeqCst);
        w.thread.unpark();
        false
    });
    if queue.is_empty() {
        queues.remove(&address);
    }
    i64::from(woken)
}

/// Wakes up to `count` of the threads asleep on `address`, oldest first.
pub fn wake_on(address: u64, count: u32, bits: u32) -> i64 {
    wake(queues(address).get_or_insert_with(Queues::default), address, count, bits)
}

/// Wakes `count` on `address` and moves up to `most` of the rest to `to`.
fn requeue(address: u64, count: u32, most: u32, to: u64, expected: Option<u32>) -> i64 {
    // Both shards, lowest first, so two requeues cannot deadlock.
    let (a, b) = (shard(address), shard(to));
    let mut first = QUEUES[a.min(b)].lock().unwrap_or_else(|e| e.into_inner());
    let mut second = (a != b).then(|| QUEUES[a.max(b)].lock().unwrap_or_else(|e| e.into_inner()));
    // SAFETY: the guest's futex word, its alignment checked.
    if expected.is_some_and(|v| unsafe { word(address) } != v) {
        return EAGAIN;
    }
    let (from, onto) = match &mut second {
        None => (&mut first, None),
        Some(second) if a < b => (&mut first, Some(second)),
        Some(second) => (second, Some(&mut first)),
    };
    let from = from.get_or_insert_with(Queues::default);
    let woken = wake(from, address, count, u32::MAX);
    let mut queue = from.remove(&address).unwrap_or_default();
    let stay = queue.split_off(queue.len().min(most as usize));
    let moved = queue.len();
    if !stay.is_empty() {
        from.insert(address, stay);
    }
    for w in &queue {
        w.address.store(to, Ordering::SeqCst);
    }
    let onto = match onto {
        Some(other) => other.get_or_insert_with(Queues::default),
        None => from,
    };
    onto.entry(to).or_default().extend(queue);
    woken + moved as i64
}

/// The system call's six arguments; a negative answer is `-errno`.
pub fn futex([address, op, value, timeout, address2, value3]: [u64; 6]) -> i64 {
    if address == 0 || address % 4 != 0 {
        return EINVAL;
    }
    let value = value as u32;
    match op & 0x7f {
        WAIT => wait(address, op, value, timeout, u32::MAX),
        WAIT_BITSET => wait(address, op, value, timeout, value3 as u32),
        WAKE => wake_on(address, value, u32::MAX),
        WAKE_BITSET => wake_on(address, value, value3 as u32),
        // Here the fourth argument is how many to move, not a time.
        REQUEUE => requeue(address, value, timeout as u32, address2, None),
        CMP_REQUEUE => requeue(address, value, timeout as u32, address2, Some(value3 as u32)),
        _ => ENOSYS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiter_is_woken_times_out_or_is_refused() {
        static WORD: AtomicU32 = AtomicU32::new(1);
        let at = std::ptr::addr_of!(WORD) as u64;
        assert_eq!(futex([at, WAIT, 2, 0, 0, 0]), EAGAIN);
        let short: [u64; 2] = [0, 1_000_000];
        assert_eq!(futex([at, WAIT, 1, short.as_ptr() as u64, 0, 0]), ETIMEDOUT);
        let waiter = std::thread::spawn(move || futex([at, WAIT | 128, 1, 0, 0, 0]));
        while futex([at, WAKE | 128, 1, 0, 0, 0]) == 0 {
            std::thread::yield_now();
        }
        assert_eq!(waiter.join().unwrap(), 0);
    }

    #[test]
    fn a_waiter_moved_to_another_word_is_woken_there() {
        static FROM: AtomicU32 = AtomicU32::new(5);
        static TO: AtomicU32 = AtomicU32::new(0);
        let (from, to) = (std::ptr::addr_of!(FROM) as u64, std::ptr::addr_of!(TO) as u64);
        let waiter = std::thread::spawn(move || futex([from, WAIT, 5, 0, 0, 0]));
        // Wake none, move one (the fourth argument).
        while futex([from, REQUEUE, 0, 1, to, 0]) == 0 {
            std::thread::yield_now();
        }
        assert_eq!(wake_on(from, 1, u32::MAX), 0);
        assert_eq!(wake_on(to, 1, u32::MAX), 1);
        assert_eq!(waiter.join().unwrap(), 0);
    }
}
