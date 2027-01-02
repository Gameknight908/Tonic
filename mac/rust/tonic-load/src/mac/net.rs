// SPDX-License-Identifier: GPL-3.0-or-later
//! Darwin's sockets over Winsock. Both come from BSD, so most numbers agree:
//! what differs is the address header, IPv6's family number, a few options,
//! `poll`'s bits and `fd_set`'s shape.

use std::ffi::{CStr, c_char, c_int, c_void};
use tonic_host::report::{debugging, log};
use std::sync::Once;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use windows_sys::Win32::Networking::WinSock::{
    self as ws, ADDRINFOA, FIONBIO, SOCKADDR, SOCKET, SOCKET_ERROR, WSAPOLLFD,
};

use super::basics::set_errno;
use super::files::{Handle, is_open, keep_handle, note_nonblocking, socket_of};
use super::kqueue;
use super::table;

const EBADF: c_int = 9;
const EINVAL: c_int = 22;
const EAGAIN: c_int = 35;
const EINPROGRESS: c_int = 36;
const AF_INET6_DARWIN: c_int = 30;

pub(crate) fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| unsafe {
        let mut data = std::mem::zeroed();
        ws::WSAStartup(0x202, &mut data);
    });
}

/// Winsock's errors are BSD's numbers plus 10000.
fn error_number(wsa: i32) -> c_int {
    if (10000..10100).contains(&wsa) { wsa - 10000 } else { 5 }
}
fn fail() -> c_int {
    set_errno(error_number(unsafe { ws::WSAGetLastError() }));
    -1
}
fn check(result: i32) -> c_int {
    if result == SOCKET_ERROR { fail() } else { 0 }
}

pub(crate) fn close(socket: usize) {
    unsafe { ws::closesocket(socket) };
}
pub(crate) fn receive(socket: usize, to: *mut u8, n: usize) -> isize {
    let got = unsafe { ws::recv(socket, to, n.min(i32::MAX as usize) as i32, 0) };
    if got == SOCKET_ERROR { fail() as isize } else { got as isize }
}
pub(crate) fn send(socket: usize, from: *const u8, n: usize) -> isize {
    let put = unsafe { ws::send(socket, from, n.min(i32::MAX as usize) as i32, 0) };
    if put == SOCKET_ERROR { fail() as isize } else { put as isize }
}

/// A send that could not take everything is one a kqueue should watch again.
pub(crate) fn sent(fd: c_int, put: isize, wanted: usize) {
    if put < 0 || (put as usize) < wanted {
        kqueue::rearm(fd, kqueue::WRITE);
    }
}

fn socket(fd: c_int) -> Option<(SOCKET, bool)> {
    let found = socket_of(fd);
    if found.is_none() {
        set_errno(if is_open(fd) { 38 } else { EBADF });
    }
    found
}

fn family_to_host(family: c_int) -> c_int {
    if family == AF_INET6_DARWIN { c_int::from(ws::AF_INET6) } else { family }
}
fn family_to_mac(family: c_int) -> c_int {
    if family == c_int::from(ws::AF_INET6) { AF_INET6_DARWIN } else { family }
}

/// Darwin's address starts with its length and a one-byte family.
struct Address {
    bytes: [u64; 16],
    length: i32,
}
impl Address {
    fn empty() -> Self {
        Self { bytes: [0; 16], length: 128 }
    }
    fn from_mac(address: *const u8, length: u32) -> Option<Self> {
        if address.is_null() || !(2..=128).contains(&length) {
            return None;
        }
        let mut out = Self::empty();
        out.length = length as i32;
        unsafe {
            let to = out.bytes.as_mut_ptr().cast::<u8>();
            std::ptr::copy_nonoverlapping(address, to, length as usize);
            to.cast::<u16>().write(family_to_host(c_int::from(*address.add(1))) as u16);
        }
        Some(out)
    }
    fn as_host(&self) -> *const SOCKADDR {
        self.bytes.as_ptr().cast()
    }
    fn as_host_mut(&mut self) -> *mut SOCKADDR {
        self.bytes.as_mut_ptr().cast()
    }
    /// Writes Darwin's form, cut to the caller's room, and the length it needs.
    fn to_mac(&self, to: *mut u8, room: *mut u32) {
        if to.is_null() || room.is_null() {
            return;
        }
        let mut bytes = [0u8; 128];
        unsafe { std::ptr::copy_nonoverlapping(self.bytes.as_ptr().cast::<u8>(), bytes.as_mut_ptr(), 128) };
        let family = u16::from_le_bytes([bytes[0], bytes[1]]);
        bytes[0] = self.length as u8;
        bytes[1] = family_to_mac(family.into()) as u8;
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, (*room as usize).min(self.length as usize));
            *room = self.length as u32;
        }
    }
}

/// The write end of the newest pair, for `fork`'s stand-in.
static LAST_WRITE_END: AtomicI32 = AtomicI32::new(-1);

/// Sends bytes into the newest pair's write end, once.
pub(crate) fn write_to_last_pair(bytes: &[u8]) {
    if let Some((s, _)) = socket_of(LAST_WRITE_END.swap(-1, Ordering::Relaxed)) {
        send(s, bytes.as_ptr(), bytes.len());
    }
}

fn adopt(socket: SOCKET) -> c_int {
    keep_handle(Handle::Socket { socket, nonblocking: false })
}

extern "sysv64" fn m_socket(family: c_int, kind: c_int, protocol: c_int) -> c_int {
    start();
    let made = unsafe { ws::socket(family_to_host(family), kind, protocol) };
    if made == ws::INVALID_SOCKET {
        return fail();
    }
    // Windows would fail a UDP socket's next receive after an unreachable
    // peer; BSD does not.
    if kind == 2 {
        const SIO_UDP_CONNRESET: u32 = 0x9800_000C;
        let off = 0u32;
        let mut returned = 0;
        unsafe {
            ws::WSAIoctl(
                made,
                SIO_UDP_CONNRESET,
                (&raw const off).cast(),
                4,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
                None,
            )
        };
    }
    adopt(made)
}

/// Two sockets joined over the loopback interface.
fn pair(kind: c_int) -> Option<(SOCKET, SOCKET)> {
    start();
    let loopback = Address::from_mac([16u8, 2, 0, 0, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0].as_ptr(), 16)?;
    let inet = c_int::from(ws::AF_INET);
    let bound = || unsafe {
        let s = ws::socket(inet, kind, 0);
        let mut at = Address::empty();
        let ok = s != ws::INVALID_SOCKET
            && ws::bind(s, loopback.as_host(), loopback.length) == 0
            && ws::getsockname(s, at.as_host_mut(), &mut at.length) == 0;
        ok.then_some((s, at))
    };
    unsafe {
        if kind == 2 {
            let ((a, a_at), (b, b_at)) = (bound()?, bound()?);
            let joined = ws::connect(a, b_at.as_host(), b_at.length) == 0 && ws::connect(b, a_at.as_host(), a_at.length) == 0;
            return joined.then_some((a, b));
        }
        let (listener, at) = bound()?;
        let near = ws::socket(inet, kind, 0);
        let joined = ws::listen(listener, 1) == 0 && ws::connect(near, at.as_host(), at.length) == 0;
        let far = if joined { ws::accept(listener, std::ptr::null_mut(), std::ptr::null_mut()) } else { ws::INVALID_SOCKET };
        ws::closesocket(listener);
        (far != ws::INVALID_SOCKET).then_some((near, far))
    }
}
extern "sysv64" fn m_socketpair(_family: c_int, kind: c_int, _protocol: c_int, out: *mut [c_int; 2]) -> c_int {
    let Some((a, b)) = pair(kind) else { return fail() };
    let ends = [adopt(a), adopt(b)];
    LAST_WRITE_END.store(ends[1], Ordering::Relaxed);
    unsafe { *out = ends };
    0
}
/// A pipe is a socket pair, so that `poll` can wait on it.
extern "sysv64" fn m_pipe(out: *mut [c_int; 2]) -> c_int {
    m_socketpair(1, 1, 0, out)
}

extern "sysv64" fn m_connect(fd: c_int, address: *const u8, length: u32) -> c_int {
    let Some((s, _)) = socket(fd) else { return -1 };
    let given = address;
    let Some(address) = Address::from_mac(address, length) else {
        set_errno(EINVAL);
        return -1;
    };
    let result = unsafe { ws::connect(s, address.as_host(), address.length) };
    let error = if result == 0 { 0 } else { error_number(unsafe { ws::WSAGetLastError() }) };
    if debugging() {
        log("connect", format_args!("descriptor {fd} to {} (error {error})", describe_address(given, length)));
    }
    if result == 0 {
        return 0;
    }
    // A connection still being made is "in progress" to BSD code.
    set_errno(if error == EAGAIN { EINPROGRESS } else { error });
    -1
}
/// A Darwin `sockaddr` as text, for the debug log.
fn describe_address(address: *const u8, length: u32) -> String {
    let bytes = unsafe { std::slice::from_raw_parts(address, length.min(28) as usize) };
    let port = |b: &[u8]| u16::from_be_bytes([b[2], b[3]]);
    match bytes {
        [_, 2, _, _, a, b, c, d, ..] => format!("{a}.{b}.{c}.{d}:{}", port(bytes)),
        [_, 30, ..] if bytes.len() >= 24 => {
            let host: [u8; 16] = bytes[8..24].try_into().unwrap_or_default();
            format!("[{}]:{}", std::net::Ipv6Addr::from(host), port(bytes))
        }
        _ => format!("family {}", bytes.get(1).copied().unwrap_or(0)),
    }
}

/// `sa_endpoints_t`: the interface, then the source and destination addresses.
#[repr(C)]
struct Endpoints {
    interface: u32,
    source: *const u8,
    source_length: u32,
    destination: *const u8,
    destination_length: u32,
}
extern "sysv64" fn m_connectx(fd: c_int, endpoints: *const Endpoints) -> c_int {
    let e = unsafe { &*endpoints };
    m_connect(fd, e.destination, e.destination_length)
}
extern "sysv64" fn m_bind(fd: c_int, address: *const u8, length: u32) -> c_int {
    let Some((s, _)) = socket(fd) else { return -1 };
    let Some(address) = Address::from_mac(address, length) else {
        set_errno(EINVAL);
        return -1;
    };
    check(unsafe { ws::bind(s, address.as_host(), address.length) })
}
extern "sysv64" fn m_listen(fd: c_int, backlog: c_int) -> c_int {
    let Some((s, _)) = socket(fd) else { return -1 };
    check(unsafe { ws::listen(s, backlog) })
}
extern "sysv64" fn m_accept(fd: c_int, address: *mut u8, length: *mut u32) -> c_int {
    let Some((s, nonblocking)) = socket(fd) else { return -1 };
    let mut from = Address::empty();
    let made = unsafe { ws::accept(s, from.as_host_mut(), &mut from.length) };
    kqueue::rearm(fd, kqueue::READ);
    if made == ws::INVALID_SOCKET {
        return fail();
    }
    from.to_mac(address, length);
    let new = adopt(made);
    note_nonblocking(new, nonblocking);
    new
}
extern "sysv64" fn m_shutdown(fd: c_int, how: c_int) -> c_int {
    let Some((s, _)) = socket(fd) else { return -1 };
    check(unsafe { ws::shutdown(s, how) })
}
extern "sysv64" fn m_getsockname(fd: c_int, address: *mut u8, length: *mut u32) -> c_int {
    let Some((s, _)) = socket(fd) else { return -1 };
    let mut at = Address::empty();
    let result = check(unsafe { ws::getsockname(s, at.as_host_mut(), &mut at.length) });
    if result == 0 {
        at.to_mac(address, length);
    }
    result
}
extern "sysv64" fn m_getpeername(fd: c_int, address: *mut u8, length: *mut u32) -> c_int {
    let Some((s, _)) = socket(fd) else { return -1 };
    let mut at = Address::empty();
    let result = check(unsafe { ws::getpeername(s, at.as_host_mut(), &mut at.length) });
    if result == 0 {
        at.to_mac(address, length);
    }
    result
}

/// Darwin's message flags as Winsock's, and whether the call must not wait.
fn flags(mac: c_int) -> (i32, bool) {
    let mut host = mac & 0x7;
    if mac & 0x40 != 0 {
        host |= ws::MSG_WAITALL;
    }
    (host, mac & 0x80 != 0)
}
/// For a call that must not wait on a blocking socket: true if it would.
fn would_wait(s: SOCKET, events: i16) -> bool {
    let mut one = WSAPOLLFD { fd: s, events, revents: 0 };
    unsafe { ws::WSAPoll(&mut one, 1, 0) == 0 }
}
extern "sysv64" fn m_recvfrom(fd: c_int, to: *mut u8, n: usize, mac: c_int, address: *mut u8, length: *mut u32) -> isize {
    let Some((s, nonblocking)) = socket(fd) else { return -1 };
    let (host, dont_wait) = flags(mac);
    if dont_wait && !nonblocking && would_wait(s, ws::POLLRDNORM) {
        set_errno(EAGAIN);
        return -1;
    }
    tonic_host::memory::touch(to, n);
    let mut from = Address::empty();
    let n = n.min(i32::MAX as usize) as i32;
    let got = if address.is_null() {
        unsafe { ws::recv(s, to, n, host) }
    } else {
        unsafe { ws::recvfrom(s, to, n, host, from.as_host_mut(), &mut from.length) }
    };
    kqueue::rearm(fd, kqueue::READ);
    if got == SOCKET_ERROR {
        return fail() as isize;
    }
    from.to_mac(address, length);
    got as isize
}
extern "sysv64" fn m_recv(fd: c_int, to: *mut u8, n: usize, mac: c_int) -> isize {
    m_recvfrom(fd, to, n, mac, std::ptr::null_mut(), std::ptr::null_mut())
}
extern "sysv64" fn m_sendto(fd: c_int, from: *const u8, n: usize, mac: c_int, address: *const u8, length: u32) -> isize {
    let Some((s, nonblocking)) = socket(fd) else { return -1 };
    let (host, dont_wait) = flags(mac);
    if dont_wait && !nonblocking && would_wait(s, ws::POLLWRNORM) {
        kqueue::rearm(fd, kqueue::WRITE);
        set_errno(EAGAIN);
        return -1;
    }
    tonic_host::memory::touch(from, n);
    let n = n.min(i32::MAX as usize) as i32;
    let put = match Address::from_mac(address, length) {
        Some(to) => unsafe { ws::sendto(s, from, n, host, to.as_host(), to.length) },
        None => unsafe { ws::send(s, from, n, host) },
    };
    let put = if put == SOCKET_ERROR { fail() as isize } else { put as isize };
    sent(fd, put, n as usize);
    put
}
extern "sysv64" fn m_send(fd: c_int, from: *const u8, n: usize, mac: c_int) -> isize {
    m_sendto(fd, from, n, mac, std::ptr::null(), 0)
}

#[repr(C)]
struct IoVec {
    base: *mut u8,
    length: usize,
}
#[repr(C)]
struct Message {
    name: *mut u8,
    name_length: u32,
    parts: *const IoVec,
    part_count: c_int,
    control: *mut u8,
    control_length: u32,
    flags: c_int,
}
unsafe fn parts<'a>(parts: *const IoVec, count: c_int) -> &'a [IoVec] {
    if count <= 0 { &[] } else { unsafe { std::slice::from_raw_parts(parts, count as usize) } }
}
unsafe fn gather(list: &[IoVec]) -> Vec<u8> {
    list.iter().flat_map(|p| unsafe { std::slice::from_raw_parts(p.base, p.length) }.iter().copied()).collect()
}
unsafe fn scatter(mut from: &[u8], list: &[IoVec]) {
    for part in list {
        let n = part.length.min(from.len());
        unsafe { std::ptr::copy_nonoverlapping(from.as_ptr(), part.base, n) };
        from = &from[n..];
    }
}
extern "sysv64" fn m_sendmsg(fd: c_int, message: *const Message, mac: c_int) -> isize {
    let m = unsafe { &*message };
    let all = unsafe { gather(parts(m.parts, m.part_count)) };
    m_sendto(fd, all.as_ptr(), all.len(), mac, m.name, m.name_length)
}
extern "sysv64" fn m_recvmsg(fd: c_int, message: *mut Message, mac: c_int) -> isize {
    let m = unsafe { &mut *message };
    let list = unsafe { parts(m.parts, m.part_count) };
    let mut all = vec![0u8; list.iter().map(|p| p.length).sum()];
    let got = m_recvfrom(fd, all.as_mut_ptr(), all.len(), mac, m.name, &mut m.name_length);
    if got > 0 {
        unsafe { scatter(&all[..got as usize], list) };
    }
    (m.control_length, m.flags) = (0, 0);
    got
}
extern "sysv64" fn m_writev(fd: c_int, list: *const IoVec, count: c_int) -> isize {
    let mut total = 0;
    for part in unsafe { parts(list, count) } {
        let put = super::stdio::write_descriptor(fd, part.base, part.length);
        if put < 0 {
            return if total == 0 { -1 } else { total };
        }
        total += put;
        if (put as usize) < part.length {
            break;
        }
    }
    total
}
extern "sysv64" fn m_readv(fd: c_int, list: *const IoVec, count: c_int) -> isize {
    let mut total = 0;
    for part in unsafe { parts(list, count) } {
        let got = super::files::read_descriptor(fd, part.base, part.length);
        if got < 0 {
            return if total == 0 { -1 } else { total };
        }
        total += got;
        if (got as usize) < part.length {
            break;
        }
    }
    total
}

/// `struct timeval`: 64-bit seconds, 32-bit microseconds.
#[repr(C)]
struct Timeval {
    seconds: i64,
    microseconds: i32,
}
impl Timeval {
    fn milliseconds(&self) -> u32 {
        let ms = self.seconds.max(0).saturating_mul(1000) + i64::from(self.microseconds.max(0)) / 1000;
        ms.min(i64::from(u32::MAX)) as u32
    }
}

extern "sysv64" fn m_setsockopt(fd: c_int, level: c_int, option: c_int, value: *const u8, length: u32) -> c_int {
    let Some((s, _)) = socket(fd) else { return -1 };
    let set = |level: c_int, option: c_int, value: *const u8, length: u32| {
        check(unsafe { ws::setsockopt(s, level, option, value, length as i32) })
    };
    match (level, option) {
        // SO_NOSIGPIPE and SO_REUSEPORT have nothing to do here.
        (0xffff, 0x1022 | 0x200) => 0,
        // Timeouts are milliseconds here.
        (0xffff, 0x1005 | 0x1006) => {
            let ms = unsafe { (*value.cast::<Timeval>()).milliseconds() };
            set(level, option, (&raw const ms).cast(), 4)
        }
        (0xffff, 0x80) => {
            let [on, seconds] = unsafe { value.cast::<[c_int; 2]>().read_unaligned() };
            let linger = [on as u16, seconds as u16];
            set(level, option, linger.as_ptr().cast(), 4)
        }
        // TCP_KEEPALIVE is TCP_KEEPIDLE.
        (6, 0x10) => set(level, 3, value, length),
        // IP and IPv6 number their options differently: TOS, TTL and the
        // multicast ones agree, and "don't fragment" is 14 here. The rest ask
        // for details about packets, which are not passed on.
        (0, 3 | 4 | 9..=13) | (41, 4 | 9..=13 | 27) => set(level, option, value, length),
        (0, 28) | (41, 62) => set(level, 14, value, length),
        (0 | 41, _) => 0,
        // A socket option Windows does not know is a hint it can do without.
        _ => {
            let result = set(level, option, value, length);
            if result != 0 && level == 0xffff && unsafe { ws::WSAGetLastError() } == ws::WSAENOPROTOOPT {
                return 0;
            }
            result
        }
    }
}
extern "sysv64" fn m_getsockopt(fd: c_int, level: c_int, option: c_int, value: *mut u8, length: *mut u32) -> c_int {
    let Some((s, _)) = socket(fd) else { return -1 };
    let mut size = unsafe { *length } as i32;
    let result = check(unsafe { ws::getsockopt(s, level, option, value, &mut size) });
    if result == 0 {
        unsafe {
            *length = size as u32;
            // SO_ERROR holds a Winsock number.
            if (level, option) == (0xffff, 0x1007) && size >= 4 {
                let error = value.cast::<i32>().read_unaligned();
                if error != 0 {
                    value.cast::<i32>().write_unaligned(error_number(error));
                }
            }
        }
    }
    result
}

/// F_GETFL, F_SETFL and F_FULLFSYNC matter; the rest succeed.
extern "sysv64" fn m_fcntl(fd: c_int, command: c_int, argument: usize) -> c_int {
    if !is_open(fd) {
        set_errno(EBADF);
        return -1;
    }
    let found = socket_of(fd);
    match (command, found) {
        // F_DUPFD and F_DUPFD_CLOEXEC.
        (0 | 67, _) => super::files::duplicate(fd),
        (3, Some((_, nonblocking))) => 2 | if nonblocking { 4 } else { 0 },
        (3, None) => 2,
        (4, Some((s, _))) => {
            let mut on = u32::from(argument & 4 != 0);
            let result = check(unsafe { ws::ioctlsocket(s, FIONBIO, &mut on) });
            if result == 0 {
                note_nonblocking(fd, on != 0);
            }
            result
        }
        (51, None) => super::files::sync_descriptor(fd),
        // F_GETLK: no other program holds a lock, so say so in the `struct
        // flock`. Left as asked, SQLite thinks the file is busy for ever.
        (7, _) => {
            const UNLOCKED: i16 = 2;
            unsafe { ((argument + 20) as *mut i16).write_unaligned(UNLOCKED) };
            0
        }
        _ => 0,
    }
}

/// Darwin's `struct pollfd`.
#[repr(C)]
#[derive(Clone, Copy)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}
/// Fills `revents`; files are always ready. Returns how many have any.
fn wait(list: &mut [PollFd], milliseconds: c_int) -> c_int {
    start();
    let mut sockets = Vec::new();
    let mut at = Vec::new();
    let mut ready = 0;
    for (i, p) in list.iter_mut().enumerate() {
        p.revents = 0;
        if p.fd < 0 {
            continue;
        }
        if let Some((s, _)) = socket_of(p.fd) {
            let mut events = 0;
            if p.events & 0x41 != 0 {
                events |= ws::POLLRDNORM;
            }
            if p.events & 4 != 0 {
                events |= ws::POLLWRNORM;
            }
            sockets.push(WSAPOLLFD { fd: s, events, revents: 0 });
            at.push(i);
        } else {
            p.revents = if is_open(p.fd) { p.events & 0x45 } else { 0x20 };
            ready += c_int::from(p.revents != 0);
        }
    }
    let wait = if ready != 0 { 0 } else { milliseconds };
    if sockets.is_empty() {
        if wait != 0 {
            std::thread::sleep(u64::try_from(wait).map_or(Duration::from_secs(3600), Duration::from_millis));
        }
        return ready;
    }
    if unsafe { ws::WSAPoll(sockets.as_mut_ptr(), sockets.len() as u32, wait) } == SOCKET_ERROR {
        return fail();
    }
    for (socket, i) in sockets.iter().zip(at) {
        let p = &mut list[i];
        let host = socket.revents;
        let mut mac = 0;
        if host & ws::POLLRDNORM != 0 {
            mac |= p.events & 0x41;
        }
        if host & ws::POLLWRNORM != 0 {
            mac |= 4;
        }
        if host & ws::POLLERR != 0 {
            mac |= 8;
        }
        if host & ws::POLLHUP != 0 {
            mac |= 0x10;
        }
        p.revents = mac;
        ready += c_int::from(mac != 0);
    }
    ready
}
extern "sysv64" fn m_poll(list: *mut PollFd, count: u32, milliseconds: c_int) -> c_int {
    let list = if count == 0 { &mut [][..] } else { unsafe { std::slice::from_raw_parts_mut(list, count as usize) } };
    wait(list, milliseconds)
}
/// Darwin's `fd_set` is a bit for each descriptor.
extern "sysv64" fn m_select(
    count: c_int,
    read: *mut u32,
    write: *mut u32,
    except: *mut u32,
    limit: *const Timeval,
) -> c_int {
    let sets = [(read, 1i16), (write, 4), (except, 0)];
    let bit = |set: *mut u32, fd: c_int| !set.is_null() && unsafe { *set.add(fd as usize / 32) } >> (fd % 32) & 1 != 0;
    let mut list = Vec::new();
    for fd in 0..count.clamp(0, 1024) {
        let events = sets.iter().filter(|(set, _)| bit(*set, fd)).fold(0, |all, (_, e)| all | e);
        if sets.iter().any(|(set, _)| bit(*set, fd)) {
            list.push(PollFd { fd, events, revents: 0 });
        }
    }
    let milliseconds = if limit.is_null() { -1 } else { unsafe { (*limit).milliseconds() }.min(i32::MAX as u32) as c_int };
    if wait(&mut list, milliseconds) < 0 {
        return -1;
    }
    let mut total = 0;
    for (set, events) in sets {
        if set.is_null() {
            continue;
        }
        for p in &list {
            if !bit(set, p.fd) {
                continue;
            }
            // Errors and hang-ups make a descriptor readable and writable.
            let wanted = if events == 0 { 8 } else { events | 0x18 };
            if p.revents & wanted != 0 {
                total += 1;
            } else {
                unsafe { *set.add(p.fd as usize / 32) &= !(1 << (p.fd % 32)) };
            }
        }
    }
    total
}

/// Darwin's `struct addrinfo`; the list owns its name and address.
#[repr(C)]
struct AddrInfo {
    flags: c_int,
    family: c_int,
    kind: c_int,
    protocol: c_int,
    length: u32,
    name: *mut c_char,
    address: *mut u8,
    next: *mut AddrInfo,
}
extern "sysv64" fn m_getaddrinfo(
    node: *const c_char,
    service: *const c_char,
    hints: *const AddrInfo,
    out: *mut *mut AddrInfo,
) -> c_int {
    start();
    let mut host: ADDRINFOA = unsafe { std::mem::zeroed() };
    if let Some(mac) = unsafe { hints.as_ref() } {
        // AI_NUMERICSERV has its own number; the other flags agree.
        host.ai_flags = mac.flags & 0x407 | if mac.flags & 0x1000 != 0 { 8 } else { 0 };
        (host.ai_family, host.ai_socktype, host.ai_protocol) = (family_to_host(mac.family), mac.kind, mac.protocol);
    }
    let mut list = std::ptr::null_mut();
    let error = unsafe { ws::getaddrinfo(node.cast(), service.cast(), &host, &mut list) };
    if debugging() && !node.is_null() {
        let name = unsafe { CStr::from_ptr(node) }.to_string_lossy();
        log("lookup", format_args!("{name} (error {error})"));
    }
    if error != 0 {
        // EAI_AGAIN, EAI_FAIL and EAI_NONAME.
        return match error {
            11002 => 2,
            11001 => 8,
            _ => 4,
        };
    }
    let mut first = std::ptr::null_mut();
    let mut last: *mut *mut AddrInfo = &mut first;
    let mut at = list;
    while let Some(found) = unsafe { at.as_ref() } {
        let length = found.ai_addrlen.min(128);
        let mut address = Address::empty();
        address.length = length as i32;
        unsafe {
            std::ptr::copy_nonoverlapping(found.ai_addr.cast::<u8>(), address.bytes.as_mut_ptr().cast(), length);
        }
        let mut bytes = vec![0u8; 128].into_boxed_slice();
        let mut room = 128;
        address.to_mac(bytes.as_mut_ptr(), &mut room);
        let name = unsafe { found.ai_canonname.cast::<c_char>().as_ref() }
            .map_or(std::ptr::null_mut(), |n| unsafe { CStr::from_ptr(n) }.to_owned().into_raw());
        let made = Box::into_raw(Box::new(AddrInfo {
            flags: found.ai_flags & 0x407,
            family: family_to_mac(found.ai_family),
            kind: found.ai_socktype,
            protocol: found.ai_protocol,
            length: length as u32,
            name,
            address: Box::into_raw(bytes).cast(),
            next: std::ptr::null_mut(),
        }));
        unsafe {
            *last = made;
            last = &mut (*made).next;
        }
        at = found.ai_next;
    }
    unsafe {
        ws::freeaddrinfo(list);
        *out = first;
    }
    0
}
extern "sysv64" fn m_freeaddrinfo(mut at: *mut AddrInfo) {
    while !at.is_null() {
        let entry = unsafe { Box::from_raw(at) };
        if !entry.name.is_null() {
            drop(unsafe { std::ffi::CString::from_raw(entry.name) });
        }
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(entry.address, 128)) });
        at = entry.next;
    }
}
extern "sysv64" fn m_gai_strerror(error: c_int) -> *const c_char {
    match error {
        2 => c"Temporary failure in name resolution".as_ptr(),
        8 => c"nodename nor servname provided, or not known".as_ptr(),
        _ => c"Non-recoverable failure in name resolution".as_ptr(),
    }
}
extern "sysv64" fn m_getnameinfo(
    address: *const u8,
    length: u32,
    host: *mut u8,
    host_room: u32,
    service: *mut u8,
    service_room: u32,
    mac_flags: c_int,
) -> c_int {
    start();
    let Some(address) = Address::from_mac(address, length) else { return 4 };
    let result = unsafe {
        ws::getnameinfo(address.as_host(), address.length, host, host_room, service, service_room, mac_flags)
    };
    if result == 0 { 0 } else { 8 }
}
extern "sysv64" fn m_gethostname(name: *mut u8, room: usize) -> c_int {
    start();
    // SAFETY: the caller's room.
    unsafe { tonic_host::posix::gethostname(name.cast(), room) }
}

/// Darwin's `struct hostent`, holding the addresses `gethostbyname` found.
#[repr(C)]
struct HostEntry {
    name: *const c_char,
    aliases: *const *const c_char,
    family: c_int,
    length: c_int,
    addresses: *const *const u8,
}
extern "sysv64" fn m_gethostbyname(name: *const c_char) -> *const HostEntry {
    let hints = AddrInfo {
        flags: 0,
        family: 2,
        kind: 1,
        protocol: 0,
        length: 0,
        name: std::ptr::null_mut(),
        address: std::ptr::null_mut(),
        next: std::ptr::null_mut(),
    };
    let mut list = std::ptr::null_mut();
    if m_getaddrinfo(name, std::ptr::null(), &hints, &mut list) != 0 {
        return std::ptr::null();
    }
    let mut addresses: Vec<*const u8> = Vec::new();
    let mut at = list;
    while let Some(found) = unsafe { at.as_ref() } {
        let four = unsafe { found.address.add(4).cast::<[u8; 4]>().read_unaligned() };
        addresses.push(Box::into_raw(Box::new(four)).cast());
        at = found.next;
    }
    m_freeaddrinfo(list);
    addresses.push(std::ptr::null());
    // As on Darwin, the answer is not the caller's to free; unlike it, each
    // one is kept, which a handful of look-ups can afford.
    Box::into_raw(Box::new(HostEntry {
        name: unsafe { CStr::from_ptr(name) }.to_owned().into_raw(),
        aliases: Box::leak(Box::new([std::ptr::null()])).as_ptr(),
        family: 2,
        length: 4,
        addresses: Box::leak(addresses.into_boxed_slice()).as_ptr(),
    }))
}
extern "sysv64" fn m_inet_pton(family: c_int, text: *const c_char, out: *mut c_void) -> c_int {
    start();
    unsafe { ws::inet_pton(family_to_host(family), text.cast(), out) }
}
extern "sysv64" fn m_inet_ntop(family: c_int, address: *const c_void, to: *mut u8, room: u32) -> *const u8 {
    start();
    unsafe { ws::inet_ntop(family_to_host(family), address, to, room as usize) }
}
/// Interfaces are not listed yet: an empty list, and no names.
extern "sysv64" fn m_getifaddrs(out: *mut *mut c_void) -> c_int {
    unsafe { *out = std::ptr::null_mut() };
    0
}
extern "sysv64" fn m_nothing() -> usize {
    0
}

static ANY: [u8; 16] = [0; 16];
static LOOPBACK: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"_socket" => m_socket, c"_socketpair" => m_socketpair, c"_pipe" => m_pipe, c"_connect" => m_connect,
        c"_connectx" => m_connectx, c"_bind" => m_bind, c"_listen" => m_listen, c"_accept" => m_accept,
        c"_shutdown" => m_shutdown, c"_getsockname" => m_getsockname, c"_getpeername" => m_getpeername,
        c"_recv" => m_recv, c"_recvfrom" => m_recvfrom, c"_recvmsg" => m_recvmsg, c"_send" => m_send,
        c"_sendto" => m_sendto, c"_sendmsg" => m_sendmsg, c"_writev" => m_writev, c"_readv" => m_readv,
        c"_setsockopt" => m_setsockopt, c"_getsockopt" => m_getsockopt, c"_fcntl" => m_fcntl,
        c"_poll" => m_poll, c"_select$DARWIN_EXTSN" => m_select, c"_select$1050" => m_select,
        c"_getaddrinfo" => m_getaddrinfo, c"_freeaddrinfo" => m_freeaddrinfo, c"_gai_strerror" => m_gai_strerror,
        c"_getnameinfo" => m_getnameinfo, c"_gethostname" => m_gethostname, c"_gethostbyname" => m_gethostbyname,
        c"_inet_pton" => m_inet_pton, c"_inet_ntop" => m_inet_ntop, c"_getifaddrs" => m_getifaddrs,
        c"_freeifaddrs" => m_nothing, c"_if_nametoindex" => m_nothing, c"_if_indextoname" => m_nothing,
        c"_in6addr_any" => &raw const ANY, c"_in6addr_loopback" => &raw const LOOPBACK,
    }
}
