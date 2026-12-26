// SPDX-License-Identifier: GPL-3.0-or-later
//! `kqueue` and `kevent` over `WSAPoll`. Roblox's connection to a game server
//! waits on its sockets this way. Sockets, timers and user events fire; signal,
//! process, file and Mach port filters are accepted and never do.

use std::collections::BTreeMap;
use std::ffi::{CStr, c_int, c_void};
use std::net::UdpSocket;
use std::os::windows::io::AsRawSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};
use tonic_host::report::{debugging, log};

use windows_sys::Win32::Networking::WinSock::{self as ws, SOCKET, WSAPOLLFD};

use super::basics::set_errno;
use super::files::{Handle, handle_queue, is_open, keep_handle, socket_of};
use super::table;

const ENOENT: c_int = 2;
const EBADF: c_int = 9;
const EINVAL: c_int = 22;

pub(crate) const READ: i16 = -1;
pub(crate) const WRITE: i16 = -2;
const TIMER: i16 = -7;
const USER: i16 = -10;

const EV_ADD: u16 = 0x1;
const EV_DELETE: u16 = 0x2;
const EV_ENABLE: u16 = 0x4;
const EV_DISABLE: u16 = 0x8;
const EV_ONESHOT: u16 = 0x10;
const EV_CLEAR: u16 = 0x20;
const EV_RECEIPT: u16 = 0x40;
const EV_DISPATCH: u16 = 0x80;
const EV_ERROR: u16 = 0x4000;
const EV_EOF: u16 = 0x8000;
const KEPT: u16 = EV_ONESHOT | EV_CLEAR | EV_DISPATCH;

const NOTE_TRIGGER: u32 = 0x0100_0000;
const NOTE_VALUE: u32 = 0x00ff_ffff;

/// Darwin's `struct kevent`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Event {
    ident: u64,
    filter: i16,
    flags: u16,
    fflags: u32,
    data: i64,
    udata: u64,
}

struct Knote {
    flags: u16,
    udata: u64,
    enabled: bool,
    /// Cleared once reported with `EV_CLEAR`, until the program reads or finds
    /// it cannot write: Winsock has no edges, so this makes them.
    armed: bool,
    triggered: bool,
    value: u32,
    data: i64,
    due: Option<Instant>,
    period: Option<Duration>,
}

pub(crate) struct Queue {
    knotes: Mutex<BTreeMap<(u64, i16), Knote>>,
    /// Sends to itself, to end a wait when the knotes change.
    wake: UdpSocket,
    closed: AtomicBool,
}

static QUEUES: Mutex<Vec<Weak<Queue>>> = Mutex::new(Vec::new());

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn queues() -> Vec<Arc<Queue>> {
    let mut all = lock(&QUEUES);
    all.retain(|q| q.strong_count() > 0);
    all.iter().filter_map(Weak::upgrade).collect()
}

impl Queue {
    fn new() -> std::io::Result<Self> {
        let wake = UdpSocket::bind("127.0.0.1:0")?;
        wake.connect(wake.local_addr()?)?;
        wake.set_nonblocking(true)?;
        Ok(Self { knotes: Mutex::default(), wake, closed: AtomicBool::new(false) })
    }

    fn wake(&self) {
        let _ = self.wake.send(&[0]);
    }

    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.wake();
    }
}

/// The program read, or could not write: report `fd` again when it is ready.
pub(crate) fn rearm(fd: c_int, filter: i16) {
    for queue in queues() {
        if let Some(knote) = lock(&queue.knotes).get_mut(&(fd as u64, filter))
            && !knote.armed
        {
            knote.armed = true;
            queue.wake();
        }
    }
}

/// Darwin drops a descriptor's knotes when it is closed.
pub(crate) fn forget(fd: c_int) {
    for queue in queues() {
        let mut knotes = lock(&queue.knotes);
        let had = [READ, WRITE].iter().filter(|f| knotes.remove(&(fd as u64, **f)).is_some()).count();
        drop(knotes);
        if had != 0 {
            queue.wake();
        }
    }
}

fn apply(knotes: &mut BTreeMap<(u64, i16), Knote>, change: &Event) -> c_int {
    let key = (change.ident, change.filter);
    if change.flags & EV_DELETE != 0 {
        return if knotes.remove(&key).is_some() { 0 } else { ENOENT };
    }
    let watches_fd = matches!(change.filter, READ | WRITE);
    if watches_fd && !c_int::try_from(change.ident).is_ok_and(is_open) {
        return EBADF;
    }
    if change.flags & EV_ADD == 0 && !knotes.contains_key(&key) {
        return ENOENT;
    }
    let knote = knotes.entry(key).or_insert(Knote {
        flags: 0,
        udata: 0,
        enabled: true,
        armed: true,
        triggered: false,
        value: 0,
        data: 0,
        due: None,
        period: None,
    });
    if change.flags & EV_ADD != 0 {
        (knote.flags, knote.udata) = (change.flags & KEPT, change.udata);
        (knote.enabled, knote.armed) = (true, true);
    }
    if change.flags & EV_ENABLE != 0 {
        (knote.enabled, knote.armed) = (true, true);
    }
    if change.flags & EV_DISABLE != 0 {
        knote.enabled = false;
    }
    match change.filter {
        USER => {
            let value = change.fflags & NOTE_VALUE;
            match change.fflags >> 30 {
                1 => knote.value &= value,
                2 => knote.value |= value,
                3 => knote.value = value,
                _ => {}
            }
            knote.data = change.data;
            knote.triggered |= change.fflags & NOTE_TRIGGER != 0;
        }
        TIMER if change.flags & EV_ADD != 0 => {
            let amount = u64::try_from(change.data).unwrap_or(0);
            let length = match change.fflags {
                f if f & 1 != 0 => Duration::from_secs(amount),
                f if f & 2 != 0 => Duration::from_micros(amount),
                // Mach time counts nanoseconds here.
                f if f & (4 | 0x100) != 0 => Duration::from_nanos(amount),
                _ => Duration::from_millis(amount),
            };
            // NOTE_ABSOLUTE names a moment: on mach's clock, or since 1970.
            let absolute = change.fflags & 8 != 0;
            let length = if absolute {
                let now = if change.fflags & 0x100 != 0 {
                    Duration::from_nanos(super::basics::ticks())
                } else {
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default()
                };
                length.saturating_sub(now)
            } else {
                length
            };
            knote.due = Instant::now().checked_add(length);
            let once = absolute || change.flags & EV_ONESHOT != 0;
            knote.period = (!once).then(|| length.max(Duration::from_millis(1)));
        }
        _ => {}
    }
    0
}

/// Marks a knote as reported, dropping it if it was asked for once.
fn reported(knotes: &mut BTreeMap<(u64, i16), Knote>, key: (u64, i16)) {
    let Some(knote) = knotes.get_mut(&key) else { return };
    if knote.flags & EV_ONESHOT != 0 || (key.1 == TIMER && knote.period.is_none()) {
        knotes.remove(&key);
        return;
    }
    if knote.flags & EV_DISPATCH != 0 {
        knote.enabled = false;
    }
    if knote.flags & EV_CLEAR != 0 {
        if key.1 == USER {
            knote.triggered = false;
            knote.value = 0;
        } else {
            knote.armed = false;
        }
    }
}

fn event_of(key: (u64, i16), knote: &Knote) -> Event {
    Event { ident: key.0, filter: key.1, flags: knote.flags, fflags: 0, data: 0, udata: knote.udata }
}

/// The user events, timers and files that are ready now.
fn ready_without_sockets(knotes: &mut BTreeMap<(u64, i16), Knote>, out: &mut [Event]) -> usize {
    let now = Instant::now();
    let mut found = Vec::new();
    for (&key, knote) in knotes.iter() {
        if !knote.enabled || found.len() == out.len() {
            continue;
        }
        let mut event = event_of(key, knote);
        match key.1 {
            USER if knote.triggered => (event.fflags, event.data) = (knote.value, knote.data),
            TIMER if knote.due.is_some_and(|due| due <= now) => event.data = 1,
            // What is not a socket is always ready.
            READ | WRITE if knote.armed && socket_of(key.0 as c_int).is_none() => {}
            _ => continue,
        }
        found.push((key, event));
    }
    for (i, (key, event)) in found.iter().enumerate() {
        out[i] = *event;
        if key.1 == TIMER
            && let Some(knote) = knotes.get_mut(key)
        {
            knote.due = knote.period.and_then(|p| now.checked_add(p));
        }
        reported(knotes, *key);
    }
    found.len()
}

fn wait(queue: &Queue, out: &mut [Event], deadline: Option<Instant>) -> c_int {
    let mut count = 0;
    loop {
        if queue.closed.load(Ordering::Acquire) {
            set_errno(EBADF);
            return -1;
        }
        let mut knotes = lock(&queue.knotes);
        count += ready_without_sockets(&mut knotes, &mut out[count..]);
        let mut polled = vec![WSAPOLLFD { fd: queue.wake.as_raw_socket() as SOCKET, events: ws::POLLRDNORM, revents: 0 }];
        let mut idents = vec![0u64];
        let mut timer: Option<Instant> = None;
        for (&key, knote) in knotes.iter() {
            if !knote.enabled || !knote.armed {
                continue;
            }
            if key.1 == TIMER {
                timer = [timer, knote.due].into_iter().flatten().min();
            }
            if !matches!(key.1, READ | WRITE) {
                continue;
            }
            let Some((socket, _)) = socket_of(key.0 as c_int) else { continue };
            let events = if key.1 == READ { ws::POLLRDNORM } else { ws::POLLWRNORM };
            match idents.iter().position(|i| *i == key.0 && idents.len() > 1) {
                Some(at) if at > 0 => polled[at].events |= events,
                _ => {
                    polled.push(WSAPOLLFD { fd: socket, events, revents: 0 });
                    idents.push(key.0);
                }
            }
        }
        drop(knotes);
        let until = [deadline, timer].into_iter().flatten().min();
        let milliseconds = match until {
            _ if count > 0 => 0,
            None => -1,
            // Rounded up, so that a timer is due when the wait ends.
            Some(until) => until.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000).min(1 << 30) as i32,
        };
        if unsafe { ws::WSAPoll(polled.as_mut_ptr(), polled.len() as u32, milliseconds) } < 0 {
            // A socket closed under the wait: build the list again.
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut byte = [0; 8];
        while queue.wake.recv(&mut byte).is_ok() {}
        let mut knotes = lock(&queue.knotes);
        for (socket, &ident) in polled.iter().zip(&idents).skip(1) {
            let ended = socket.revents & (ws::POLLHUP | ws::POLLERR) != 0;
            for (filter, wanted) in [(READ, ws::POLLRDNORM), (WRITE, ws::POLLWRNORM)] {
                let key = (ident, filter);
                if count == out.len() || (socket.revents & wanted == 0 && !ended) {
                    continue;
                }
                let Some(knote) = knotes.get(&key).filter(|k| k.enabled && k.armed) else { continue };
                let mut event = event_of(key, knote);
                if ended {
                    event.flags |= EV_EOF;
                }
                event.data = if filter == WRITE {
                    65536
                } else {
                    let mut available = 0;
                    unsafe { ws::ioctlsocket(socket.fd, ws::FIONREAD, &mut available) };
                    // A listening socket holds no bytes: one connection waits.
                    i64::from(available.max(u32::from(!ended)))
                };
                out[count] = event;
                count += 1;
                reported(&mut knotes, key);
            }
        }
        count += ready_without_sockets(&mut knotes, &mut out[count..]);
        drop(knotes);
        if count > 0 || deadline.is_some_and(|d| d <= Instant::now()) {
            return count as c_int;
        }
    }
}

extern "sysv64" fn m_kqueue() -> c_int {
    super::net::start();
    match Queue::new() {
        Ok(queue) => {
            let queue = Arc::new(queue);
            lock(&QUEUES).push(Arc::downgrade(&queue));
            let fd = keep_handle(Handle::Queue(queue));
            if debugging() {
                log("kqueue", format_args!("descriptor {fd}"));
            }
            fd
        }
        Err(e) => super::files::failed(&e),
    }
}

/// Darwin's `struct timespec`.
#[repr(C)]
struct Timespec {
    seconds: i64,
    nanoseconds: i64,
}

extern "sysv64" fn m_kevent(
    kq: c_int,
    changes: *const Event,
    change_count: c_int,
    events: *mut Event,
    room: c_int,
    timeout: *const Timespec,
) -> c_int {
    let Some(queue) = handle_queue(kq) else {
        set_errno(EBADF);
        return -1;
    };
    let (Ok(change_count), Ok(room)) = (usize::try_from(change_count), usize::try_from(room)) else {
        set_errno(EINVAL);
        return -1;
    };
    // The two lists may be one buffer: each change is copied out first, and
    // errors only fill places already read.
    let mut failures = 0;
    if change_count > 0 {
        let mut knotes = lock(&queue.knotes);
        for i in 0..change_count {
            let change = unsafe { changes.add(i).read_unaligned() };
            let error = apply(&mut knotes, &change);
            if debugging() {
                let Event { ident, filter, flags, fflags, .. } = change;
                log("kevent", format_args!("{kq}: {ident} filter {filter} flags {flags:#x} {fflags:#x} (error {error})"));
            }
            if error == 0 && change.flags & EV_RECEIPT == 0 {
                continue;
            }
            if failures < room {
                let answer = Event { flags: change.flags | EV_ERROR, data: error.into(), ..change };
                unsafe { events.add(failures).write_unaligned(answer) };
                failures += 1;
            } else if error != 0 {
                set_errno(error);
                return -1;
            }
        }
        drop(knotes);
        queue.wake();
    }
    if failures > 0 || room == 0 {
        return failures as c_int;
    }
    let deadline = unsafe { timeout.as_ref() }.and_then(|t| {
        let length = Duration::new(t.seconds.max(0) as u64, t.nanoseconds.clamp(0, 999_999_999) as u32);
        Instant::now().checked_add(length)
    });
    let out = unsafe { std::slice::from_raw_parts_mut(events, room) };
    wait(&queue, out, deadline)
}

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"_kqueue" => m_kqueue, c"_kevent" => m_kevent,
    }
}
