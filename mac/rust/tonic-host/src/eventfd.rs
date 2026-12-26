// SPDX-License-Identifier: GPL-3.0-or-later
//! Linux's eventfd and the poll calls on it, which Nightcap's run loop uses to
//! sleep until woken. The "descriptors" here are ours, not the CRT's.

use std::collections::HashMap;
use std::ffi::{c_int, c_short, c_void};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const BASE: c_int = 0x4000_0000;
const POLLIN: c_short = 0x001;
const POLLNVAL: c_short = 0x020;

struct Table {
    next: c_int,
    counts: Option<HashMap<c_int, u64>>,
}
static TABLE: Mutex<Table> = Mutex::new(Table { next: BASE, counts: None });
static WOKEN: Condvar = Condvar::new();

fn table() -> MutexGuard<'static, Table> {
    TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[unsafe(no_mangle)]
pub extern "C" fn eventfd(initial: u32, _flags: c_int) -> c_int {
    let mut t = table();
    let fd = t.next;
    t.next += 1;
    t.counts.get_or_insert_default().insert(fd, initial.into());
    fd
}

#[unsafe(no_mangle)]
pub extern "C" fn eventfd_write(fd: c_int, value: u64) -> c_int {
    let mut t = table();
    let Some(count) = t.counts.get_or_insert_default().get_mut(&fd) else {
        return -1;
    };
    *count = count.saturating_add(value);
    WOKEN.notify_all();
    0
}

/// Takes the whole count; fails, rather than waits, when it is zero.
///
/// # Safety
/// `value` must be valid for writing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eventfd_read(fd: c_int, value: *mut u64) -> c_int {
    let mut t = table();
    match t.counts.get_or_insert_default().get_mut(&fd) {
        Some(count) if *count != 0 => {
            unsafe { *value = std::mem::take(count) };
            0
        }
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn eventfd_close(fd: c_int) -> c_int {
    let removed = table().counts.get_or_insert_default().remove(&fd);
    WOKEN.notify_all();
    if removed.is_some() { 0 } else { -1 }
}

#[repr(C)]
pub struct PollFd {
    fd: c_int,
    events: c_short,
    revents: c_short,
}

/// Fills in `revents` and returns how many are ready, waiting until one is or
/// `limit` passes (never, when there is none).
fn wait(fds: &mut [PollFd], limit: Option<Duration>) -> c_int {
    let deadline = limit.and_then(|l| Instant::now().checked_add(l));
    let mut t = table();
    loop {
        let counts = t.counts.get_or_insert_default();
        let mut ready = 0;
        for f in fds.iter_mut() {
            f.revents = match counts.get(&f.fd) {
                Some(&n) if n != 0 => f.events & POLLIN,
                Some(_) => 0,
                None => POLLNVAL,
            };
            ready += c_int::from(f.revents != 0);
        }
        let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
        if ready != 0 || left == Some(Duration::ZERO) {
            return ready;
        }
        t = match left {
            Some(left) => WOKEN.wait_timeout(t, left).unwrap_or_else(|p| p.into_inner()).0,
            None => WOKEN.wait(t).unwrap_or_else(|p| p.into_inner()),
        };
    }
}

/// # Safety
/// `fds` must point to `count` entries.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn poll(fds: *mut PollFd, count: u64, timeout_ms: c_int) -> c_int {
    let fds = unsafe { std::slice::from_raw_parts_mut(fds, count as usize) };
    wait(fds, u64::try_from(timeout_ms).ok().map(Duration::from_millis))
}

/// The C `timespec` as mingw lays it out: 64-bit seconds, 32-bit nanoseconds.
#[repr(C)]
pub struct Timespec {
    seconds: i64,
    nanoseconds: i32,
}

/// # Safety
/// `fds` must point to `count` entries; `timeout` may be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ppoll(fds: *mut PollFd, count: u64, timeout: *const Timespec, _mask: *const c_void) -> c_int {
    let fds = unsafe { std::slice::from_raw_parts_mut(fds, count as usize) };
    let limit = unsafe { timeout.as_ref() }.map(|t| Duration::new(t.seconds.max(0) as u64, t.nanoseconds.max(0) as u32));
    wait(fds, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_wakes_a_waiting_poll_and_read_clears_it() {
        let fd = eventfd(0, 0);
        let mut set = [PollFd { fd, events: POLLIN, revents: 0 }];
        assert_eq!(wait(&mut set, Some(Duration::ZERO)), 0);
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            eventfd_write(fd, 3);
        });
        assert_eq!(wait(&mut set, None), 1);
        writer.join().unwrap();
        let mut value = 0;
        assert_eq!(unsafe { eventfd_read(fd, &mut value) }, 0);
        assert_eq!(value, 3);
        assert_eq!(unsafe { eventfd_read(fd, &mut value) }, -1);
        assert_eq!(eventfd_close(fd), 0);
        assert_eq!(wait(&mut set, Some(Duration::ZERO)), 1);
        assert_eq!(set[0].revents, POLLNVAL);
    }
}
