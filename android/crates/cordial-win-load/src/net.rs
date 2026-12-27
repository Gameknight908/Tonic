//! Sockets, `poll`, `epoll`, `eventfd`, `timerfd` and name lookup.
//!
//! Host sockets are always non-blocking; a guest call that should block waits
//! here, which keeps one behaviour on Windows and elsewhere. Waiting is a
//! check every millisecond.

use std::mem::MaybeUninit;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cordial_guest::{Call, Handler};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};

use crate::fd::{self, Node, Watch, EAGAIN, EINVAL};
use crate::guest::{handler, put, read, set_errno, text, write};

pub const POLLIN: u32 = 1;
pub const POLLOUT: u32 = 4;
const POLLERR: u32 = 8;
const POLLHUP: u32 = 0x10;
const POLLNVAL: u32 = 0x20;
const EPOLLONESHOT: u32 = 1 << 30;
const EPOLLET: u32 = 1 << 31;

const ENOTSOCK: i32 = 88;
const EAFNOSUPPORT: i32 = 97;
const EINPROGRESS: i32 = 115;
const ETIMEDOUT: i32 = 110;
const MSG_PEEK: u64 = 2;
const MSG_DONTWAIT: u64 = 0x40;
const AF_INET: u16 = 2;
const AF_INET6: u16 = 10;
const FAIL: u64 = u64::MAX;

fn error(e: &std::io::Error) -> i32 {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::WouldBlock => EAGAIN,
        K::ConnectionRefused => 111,
        K::ConnectionReset => 104,
        K::ConnectionAborted => 103,
        K::NotConnected => 107,
        K::AddrInUse => 98,
        K::AddrNotAvailable => 99,
        K::BrokenPipe => 32,
        K::TimedOut => ETIMEDOUT,
        _ => fd::host_error(e),
    }
}

/// What of `events` the host says is ready on `s`, errors included.
fn socket_ready(s: &Socket, events: u32) -> u32 {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let mut p = libc::pollfd { fd: s.as_raw_fd(), events: events as i16, revents: 0 };
        // SAFETY: one structure of our own, and no waiting.
        if unsafe { libc::poll(&mut p, 1, 0) } <= 0 {
            return 0;
        }
        p.revents as u32 & (POLLIN | POLLOUT | POLLERR | POLLHUP)
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{WSAPoll, POLLERR as E, POLLHUP as H, POLLRDNORM, POLLWRNORM, WSAPOLLFD};
        let mut want = 0;
        if events & POLLIN != 0 {
            want |= POLLRDNORM;
        }
        if events & POLLOUT != 0 {
            want |= POLLWRNORM;
        }
        let mut p = WSAPOLLFD { fd: s.as_raw_socket() as usize, events: want, revents: 0 };
        // SAFETY: one structure of our own, and no waiting.
        if unsafe { WSAPoll(&mut p, 1, 0) } <= 0 {
            return 0;
        }
        let mut got = 0;
        for (host, guest) in [(POLLRDNORM, POLLIN), (POLLWRNORM, POLLOUT), (E, POLLERR), (H, POLLHUP)] {
            if p.revents & host != 0 {
                got |= guest;
            }
        }
        got
    }
}

/// What of `events` is ready on the guest descriptor `n`.
fn ready(n: i32, events: u32, depth: u32) -> u32 {
    let Ok(d) = fd::get(n) else { return POLLNVAL };
    let node = d.node.lock().unwrap();
    match &*node {
        Node::Socket(s) => {
            let s = s.clone();
            drop(node);
            socket_ready(&s, events)
        }
        Node::Event { count, .. } => events & (POLLOUT | if *count > 0 { POLLIN } else { 0 }),
        Node::Timer { next, .. } => events & if next.is_some_and(|t| t <= Instant::now()) { POLLIN } else { 0 },
        Node::Epoll(watches) => {
            let watches: Vec<Watch> = watches.clone();
            drop(node);
            let any = depth < 4 && watches.iter().any(|w| w.armed && ready(w.fd, w.events & 0xffff, depth + 1) != 0);
            events & if any { POLLIN } else { 0 }
        }
        _ => events & (POLLIN | POLLOUT),
    }
}

/// The `POLL*` bits of `events`, errors included, that `n` has now.
pub fn ready_now(n: i32, events: u32) -> u32 {
    ready(n, events | POLLERR | POLLHUP, 0)
}

/// `select` over `count` descriptors and three `fd_set`s, with a `timeval`.
fn select(count: u64, sets: [u64; 3], timeout: u64) -> Result<u64, i32> {
    let count = count.min(1024);
    let millis = if timeout == 0 {
        -1
    } else {
        // SAFETY: the guest's struct timeval.
        let [seconds, micros]: [u64; 2] = unsafe { read(timeout) };
        seconds.saturating_mul(1000).saturating_add(micros / 1000).min(i64::MAX as u64) as i64
    };
    let has = |set: u64, n: u64| set != 0 && unsafe { read::<u64>(set + n / 64 * 8) } & 1 << (n % 64) != 0;
    let mut wanted = Vec::new();
    for n in 0..count {
        for (set, events) in sets.into_iter().zip([POLLIN, POLLOUT, POLLERR]) {
            if has(set, n) {
                fd::get(n as i32)?;
                wanted.push((n, set, events));
            }
        }
    }
    let found = wait(millis, || {
        let found: Vec<(u64, u64)> = wanted
            .iter()
            .filter(|&&(n, _, events)| ready_now(n as i32, events) & (events | if events == POLLIN { POLLHUP } else { 0 }) != 0)
            .map(|&(n, set, _)| (n, set))
            .collect();
        (!found.is_empty()).then_some(found)
    })
    .unwrap_or_default();
    for set in sets {
        if set != 0 {
            // SAFETY: the guest's fd_set, as far as `count` reaches.
            unsafe { std::ptr::write_bytes(set as *mut u8, 0, count.div_ceil(64) as usize * 8) };
        }
    }
    for &(n, set) in &found {
        // SAFETY: as above.
        unsafe {
            let at = set + n / 64 * 8;
            write(at, read::<u64>(at) | 1 << (n % 64));
        }
    }
    Ok(found.len() as u64)
}

/// Calls `check` until it finds something or `timeout` milliseconds pass.
/// Negative waits for ever.
fn wait<T>(timeout: i64, mut check: impl FnMut() -> Option<T>) -> Option<T> {
    let end = (timeout >= 0).then(|| Instant::now() + Duration::from_millis(timeout as u64));
    loop {
        if let Some(v) = check() {
            return Some(v);
        }
        if end.is_some_and(|e| Instant::now() >= e) {
            return None;
        }
        cordial_guest::timing::count(&cordial_guest::timing::NETWORK_CHECKS);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn socket_of(n: i32) -> Result<(Arc<Socket>, bool), i32> {
    let d = fd::get(n)?;
    let node = d.node.lock().unwrap();
    match &*node {
        Node::Socket(s) => Ok((s.clone(), d.nonblocking())),
        _ => Err(ENOTSOCK),
    }
}

/// Reads an arm64 `struct sockaddr`.
fn address(p: u64) -> Result<SocketAddr, i32> {
    // SAFETY: the guest's sockaddr, whose family says its size.
    unsafe {
        let family: u16 = read(p);
        let port = u16::from_be(read(p + 2));
        match family {
            AF_INET => Ok(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(read::<[u8; 4]>(p + 4))), port)),
            AF_INET6 => Ok(SocketAddr::V6(std::net::SocketAddrV6::new(
                Ipv6Addr::from(read::<[u8; 16]>(p + 8)),
                port,
                read(p + 4),
                read(p + 24),
            ))),
            _ => Err(EAFNOSUPPORT),
        }
    }
}

/// Writes `a` at `p`, returning its length. `p` must hold 28 bytes.
fn put_address(p: u64, a: &SocketAddr) -> u32 {
    // SAFETY: the caller's buffer.
    unsafe {
        match a {
            SocketAddr::V4(a) => {
                std::ptr::write_bytes(p as *mut u8, 0, 16);
                write(p, AF_INET);
                write(p + 2, a.port().to_be());
                write(p + 4, a.ip().octets());
                16
            }
            SocketAddr::V6(a) => {
                std::ptr::write_bytes(p as *mut u8, 0, 28);
                write(p, AF_INET6);
                write(p + 2, a.port().to_be());
                write(p + 4, a.flowinfo());
                write(p + 8, a.ip().octets());
                write(p + 24, a.scope_id());
                28
            }
        }
    }
}

/// `addr` and `socklen_t*`, as `recvfrom` and `getsockname` fill them.
fn give_address(p: u64, len: u64, a: &SocketAddr) {
    if p == 0 || len == 0 {
        return;
    }
    let mut whole = [0u8; 28];
    let n = put_address(whole.as_mut_ptr() as u64, a);
    // SAFETY: the guest's buffer of `*len` bytes and its length.
    unsafe {
        let room: u32 = read(len);
        put(p, &whole[..(n.min(room)) as usize]);
        write(len, n);
    }
}

pub fn receive(s: &Socket, buffer: &mut [u8], flags: u64, nonblocking: bool) -> Result<(usize, Option<SocketAddr>), i32> {
    // SAFETY: the same bytes, which the call only writes.
    let raw = unsafe { std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<MaybeUninit<u8>>(), buffer.len()) };
    loop {
        let r = if flags & MSG_PEEK != 0 { s.peek_from(raw) } else { s.recv_from(raw) };
        match r {
            Ok((n, from)) => return Ok((n, from.as_socket())),
            // Winsock calls reading a datagram socket that has no port yet
            // invalid (WSAEINVAL); to Linux there is just nothing to read.
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || (cfg!(windows) && e.raw_os_error() == Some(10022) && s.local_addr().is_err()) =>
            {
                if nonblocking || flags & MSG_DONTWAIT != 0 {
                    return Err(EAGAIN);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) => return Err(error(&e)),
        }
    }
}

pub fn send(s: &Socket, buffer: &[u8], to: Option<SocketAddr>, flags: u64, nonblocking: bool) -> Result<usize, i32> {
    loop {
        let r = match to {
            Some(a) => s.send_to(buffer, &SockAddr::from(a)),
            None => s.send(buffer),
        };
        match r {
            Ok(n) => return Ok(n),
            // Winsock calls reading a datagram socket that has no port yet
            // invalid (WSAEINVAL); to Linux there is just nothing to read.
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || (cfg!(windows) && e.raw_os_error() == Some(10022) && s.local_addr().is_err()) =>
            {
                if nonblocking || flags & MSG_DONTWAIT != 0 {
                    return Err(EAGAIN);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) => return Err(error(&e)),
        }
    }
}

fn open_socket(domain: u64, kind: u64, protocol: u64) -> Result<i32, i32> {
    let domain = match domain as u16 {
        AF_INET => Domain::IPV4,
        AF_INET6 => Domain::IPV6,
        _ => return Err(EAFNOSUPPORT),
    };
    let ty = match kind & 0xf {
        1 => Type::STREAM,
        2 => Type::DGRAM,
        _ => return Err(EINVAL),
    };
    let protocol = match protocol {
        0 => None,
        6 => Some(Protocol::TCP),
        17 => Some(Protocol::UDP),
        _ => return Err(EINVAL),
    };
    let s = Socket::new(domain, ty, protocol).map_err(|e| error(&e))?;
    s.set_nonblocking(true).map_err(|e| error(&e))?;
    Ok(fd::add(Node::Socket(Arc::new(s)), kind & fd::O_NONBLOCK))
}

fn connect(n: i32, to: u64) -> Result<(), i32> {
    let (s, nonblocking) = socket_of(n)?;
    let a = address(to)?;
    match s.connect(&SockAddr::from(a)) {
        Ok(()) => Ok(()),
        // `EINPROGRESS` on Linux, `WSAEWOULDBLOCK` on Windows.
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.raw_os_error() == Some(EINPROGRESS) => {
            if nonblocking {
                return Err(EINPROGRESS);
            }
            wait(30_000, || (socket_ready(&s, POLLOUT) != 0).then_some(())).ok_or(ETIMEDOUT)?;
            match s.take_error() {
                Ok(None) => Ok(()),
                Ok(Some(e)) | Err(e) => Err(error(&e)),
            }
        }
        Err(e) => Err(error(&e)),
    }
}

/// Options that change behaviour; the rest are accepted and ignored.
fn set_option(n: i32, level: u64, name: u64, value: u64, len: u64) -> Result<(), i32> {
    let (s, _) = socket_of(n)?;
    let number = || {
        // SAFETY: the guest's option value of at least four bytes.
        if len >= 4 {
            unsafe { read::<i32>(value) }
        } else {
            0
        }
    };
    let r = match (level, name) {
        (1, 2) => s.set_reuse_address(number() != 0),
        (1, 6) => s.set_broadcast(number() != 0),
        (1, 7) => s.set_send_buffer_size(number().max(0) as usize),
        (1, 8) => s.set_recv_buffer_size(number().max(0) as usize),
        (1, 9) => s.set_keepalive(number() != 0),
        (6, 1) => s.set_nodelay(number() != 0),
        _ => Ok(()),
    };
    // A refused option is not worth failing a connection over.
    let _ = r;
    Ok(())
}

fn get_option(n: i32, level: u64, name: u64, value: u64, len: u64) -> Result<(), i32> {
    let (s, _) = socket_of(n)?;
    let v: i32 = match (level, name) {
        // SO_ERROR.
        (1, 4) => s.take_error().map_err(|e| error(&e))?.map_or(0, |e| error(&e)),
        // SO_TYPE.
        (1, 3) => {
            if s.r#type().map_err(|e| error(&e))? == Type::STREAM {
                1
            } else {
                2
            }
        }
        (1, 7) => s.send_buffer_size().map_or(0, |v| v as i32),
        (1, 8) => s.recv_buffer_size().map_or(0, |v| v as i32),
        _ => 0,
    };
    // SAFETY: the guest's buffer of `*len` bytes and its length.
    unsafe {
        let room: u32 = read(len);
        put(value, &v.to_le_bytes()[..room.min(4) as usize]);
        write(len, room.min(4));
    }
    Ok(())
}

/// The first buffer list of an arm64 `struct msghdr`.
fn buffers(msg: u64) -> Vec<(u64, u64)> {
    // SAFETY: the guest's msghdr: name, namelen, iov at 16, iovlen at 24.
    unsafe {
        let (iov, count): (u64, u64) = (read(msg + 16), read(msg + 24));
        (0..count).map(|i| (read::<u64>(iov + 16 * i), read::<u64>(iov + 16 * i + 8))).collect()
    }
}

fn send_message(n: i32, msg: u64, flags: u64) -> Result<usize, i32> {
    let (s, nonblocking) = socket_of(n)?;
    let mut data = Vec::new();
    for (base, len) in buffers(msg) {
        // SAFETY: a buffer the guest's iovec names.
        data.extend_from_slice(unsafe { std::slice::from_raw_parts(base as *const u8, len as usize) });
    }
    // SAFETY: the guest's msg_name.
    let name: u64 = unsafe { read(msg) };
    let to = if name == 0 { None } else { Some(address(name)?) };
    send(&s, &data, to, flags, nonblocking)
}

fn receive_message(n: i32, msg: u64, flags: u64) -> Result<usize, i32> {
    let (s, nonblocking) = socket_of(n)?;
    let parts = buffers(msg);
    let mut data = vec![0u8; parts.iter().map(|p| p.1 as usize).sum::<usize>().min(1 << 20)];
    let (got, from) = receive(&s, &mut data, flags, nonblocking)?;
    let mut at = 0;
    for (base, len) in parts {
        let take = (len as usize).min(got - at);
        // SAFETY: a buffer the guest's iovec names.
        unsafe { put(base, &data[at..at + take]) };
        at += take;
    }
    // SAFETY: the guest's msghdr: msg_name, msg_namelen, msg_controllen at
    // 40, msg_flags at 48.
    unsafe {
        let name: u64 = read(msg);
        if let (true, Some(a)) = (name != 0, from) {
            give_address(name, msg + 8, &a);
        }
        write(msg + 40, 0u64);
        write(msg + 48, 0u32);
    }
    Ok(got)
}

/// One `addrinfo` (48 bytes) with its address (28) after it.
fn address_info(a: &SocketAddr, socktype: u32, next: u64) -> u64 {
    let p = crate::libc::allocate(48 + 28, 16);
    if p != 0 {
        let len = put_address(p + 48, a);
        // SAFETY: the new, zeroed block. bionic's order: flags, family,
        // socktype, protocol, addrlen, canonname, addr, next.
        unsafe {
            write(p + 4, u32::from(if a.is_ipv4() { AF_INET } else { AF_INET6 }));
            write(p + 8, socktype);
            write(p + 12, if socktype == 2 { 17u32 } else { 6 });
            write(p + 16, len);
            write(p + 32, p + 48);
            write(p + 40, next);
        }
    }
    p
}

fn lookup(node: u64, service: u64, hints: u64, out: u64) -> u64 {
    const EAI_NONAME: u64 = 8;
    let host = if node == 0 { "127.0.0.1".into() } else { text(node) };
    let port: u16 = if service == 0 { 0 } else { text(service).parse().unwrap_or(443) };
    // SAFETY: the guest's addrinfo hints, or none.
    let (family, socktype): (u32, u32) = if hints == 0 { (0, 0) } else { unsafe { (read(hints + 4), read(hints + 8)) } };
    let found: Vec<SocketAddr> = match (host.as_str(), port).to_socket_addrs() {
        Ok(a) => a
            .filter(|a| match family as u16 {
                AF_INET => a.is_ipv4(),
                AF_INET6 => a.is_ipv6(),
                _ => true,
            })
            .collect(),
        Err(e) => {
            println!("getaddrinfo({host}) failed: {e}");
            return EAI_NONAME;
        }
    };
    let mut head = 0;
    for a in found.iter().rev() {
        head = address_info(a, if socktype == 0 { 1 } else { socktype }, head);
    }
    if head == 0 {
        return EAI_NONAME;
    }
    // SAFETY: the guest's `struct addrinfo**`.
    unsafe { write(out, head) };
    0
}

fn poll(list: u64, count: u64, timeout: i64) -> u64 {
    let entry = |i: u64| list + 8 * i;
    wait(timeout, || {
        let mut any = 0;
        for i in 0..count {
            // SAFETY: the guest's array of `struct pollfd`.
            let (n, events): (i32, u16) = unsafe { (read(entry(i)), read(entry(i) + 4)) };
            let got = if n < 0 { 0 } else { ready(n, u32::from(events) | POLLERR | POLLHUP, 0) };
            // SAFETY: as above.
            unsafe { write(entry(i) + 6, got as u16) };
            any += u64::from(got != 0);
        }
        (any > 0).then_some(any)
    })
    .unwrap_or(0)
}

fn epoll_control(epoll: i32, op: u64, n: i32, event: u64) -> Result<(), i32> {
    fd::get(n)?;
    let d = fd::get(epoll)?;
    let mut node = d.node.lock().unwrap();
    let Node::Epoll(watches) = &mut *node else { return Err(EINVAL) };
    let found = watches.iter().position(|w| w.fd == n);
    let watch = || {
        // SAFETY: the guest's epoll_event, 16 bytes on arm64.
        let (events, data) = unsafe { (read(event), read(event + 8)) };
        Watch { fd: n, events, data, armed: true, reported: 0 }
    };
    match (op, found) {
        (1, None) => watches.push(watch()),
        (1, Some(_)) => return Err(fd::EEXIST),
        (2, Some(i)) => {
            watches.remove(i);
        }
        (3, Some(i)) => watches[i] = watch(),
        _ => return Err(fd::ENOENT),
    }
    Ok(())
}

fn epoll_wait(epoll: i32, out: u64, max: u64, timeout: i64) -> Result<u64, i32> {
    let d = fd::get(epoll)?;
    if !matches!(*d.node.lock().unwrap(), Node::Epoll(_)) {
        return Err(EINVAL);
    }
    let found = wait(timeout, || {
        // Readiness is checked without the set's lock, which `ready` may want.
        let watches: Vec<Watch> = match &*d.node.lock().unwrap() {
            Node::Epoll(w) => w.clone(),
            _ => Vec::new(),
        };
        let got: Vec<(i32, u32)> =
            watches.iter().filter(|w| w.armed).map(|w| (w.fd, ready(w.fd, (w.events & 0xffff) | POLLERR | POLLHUP, 0))).collect();
        let mut n = 0;
        if let Node::Epoll(watches) = &mut *d.node.lock().unwrap() {
            for (f, events) in got {
                let Some(w) = watches.iter_mut().find(|w| w.fd == f && w.armed) else { continue };
                let events = events & !POLLNVAL;
                let news = if w.events & EPOLLET != 0 {
                    let news = events & !w.reported;
                    w.reported = events;
                    news
                } else {
                    events
                };
                if news == 0 || n >= max {
                    continue;
                }
                // SAFETY: the guest's array of `max` 16-byte events.
                unsafe {
                    write(out + 16 * n, news);
                    write(out + 16 * n + 8, w.data);
                }
                n += 1;
                if w.events & EPOLLONESHOT != 0 {
                    w.armed = false;
                }
            }
        }
        (n > 0).then_some(n)
    });
    Ok(found.unwrap_or(0))
}

/// `timerfd_settime`: `new` is `{interval, value}` as two timespecs.
fn set_timer(n: i32, flags: u64, new: u64) -> Result<(), i32> {
    let d = fd::get(n)?;
    {
        let mut node = d.node.lock().unwrap();
        let Node::Timer { next, interval } = &mut *node else { return Err(EINVAL) };
        // SAFETY: the guest's struct itimerspec.
        let v: [u64; 4] = unsafe { read(new) };
        *interval = Duration::new(v[0], v[1].min(999_999_999) as u32);
        let mut value = Duration::new(v[2], v[3].min(999_999_999) as u32);
        let armed = !value.is_zero();
        // TFD_TIMER_ABSTIME, against the monotonic clock the guest reads.
        if flags & 1 != 0 {
            let [s, ns] = cordial_guest::monotonic();
            value = value.saturating_sub(Duration::new(s as u64, ns as u32));
        }
        *next = armed.then(|| Instant::now() + value);
    }
    fd::rearm(n, POLLIN);
    Ok(())
}

fn call(f: impl Fn(&Call) -> Result<u64, i32> + Send + Sync + 'static) -> Option<Handler> {
    Some(handler(move |c| {
        let v = f(c).unwrap_or_else(|e| {
            set_errno(e);
            FAIL
        });
        c.set_x(0, v);
        Ok(())
    }))
}

fn numeric(name: &str) -> Option<Handler> {
    match name {
        "inet_pton" => call(|c| {
            let s = text(c.x(1));
            let ok = match c.x(0) as u16 {
                AF_INET => s.parse::<Ipv4Addr>().map(|a| a.octets().to_vec()).ok(),
                AF_INET6 => s.parse::<Ipv6Addr>().map(|a| a.octets().to_vec()).ok(),
                _ => return Err(EAFNOSUPPORT),
            };
            // SAFETY: the guest's in_addr or in6_addr.
            Ok(ok.map_or(0, |b| {
                unsafe { put(c.x(2), &b) };
                1
            }))
        }),
        "inet_ntop" => Some(handler(|c| {
            // SAFETY: the guest's in_addr or in6_addr.
            let s = unsafe {
                match c.x(0) as u16 {
                    AF_INET => Some(Ipv4Addr::from(read::<[u8; 4]>(c.x(1))).to_string()),
                    AF_INET6 => Some(Ipv6Addr::from(read::<[u8; 16]>(c.x(1))).to_string()),
                    _ => None,
                }
            };
            let out = match s {
                Some(s) if (s.len() as u64) < c.x(3) => {
                    // SAFETY: the guest's buffer of x3 bytes.
                    unsafe {
                        put(c.x(2), s.as_bytes());
                        write(c.x(2) + s.len() as u64, 0u8);
                    }
                    c.x(2)
                }
                _ => {
                    set_errno(28);
                    0
                }
            };
            c.set_x(0, out);
            Ok(())
        })),
        "getaddrinfo" => call(|c| Ok(lookup(c.x(0), c.x(1), c.x(2), c.x(3)))),
        "freeaddrinfo" => call(|c| {
            let mut p = c.x(0);
            while p != 0 {
                // SAFETY: a node `address_info` made.
                let next = unsafe { read::<u64>(p + 40) };
                crate::libc::release(p);
                p = next;
            }
            Ok(0)
        }),
        // Numbers only: no reverse lookup is made.
        "getnameinfo" => call(|c| {
            let a = address(c.x(0))?;
            for (buffer, room, s) in [(c.x(2), c.x(3), a.ip().to_string()), (c.x(4), c.x(5), a.port().to_string())] {
                if buffer != 0 && (s.len() as u64) < room {
                    // SAFETY: the guest's buffer of `room` bytes.
                    unsafe {
                        put(buffer, s.as_bytes());
                        write(buffer + s.len() as u64, 0u8);
                    }
                }
            }
            Ok(0)
        }),
        "gethostname" => call(|c| {
            if c.x(1) >= 10 {
                // SAFETY: the guest's buffer.
                unsafe { put(c.x(0), b"localhost\0") };
            }
            Ok(0)
        }),
        _ => None,
    }
}

pub fn find(name: &str) -> Option<Handler> {
    match name {
        "select" => call(|c| select(c.x(0), [c.x(1), c.x(2), c.x(3)], c.x(4))),
        "socket" => call(|c| Ok(open_socket(c.x(0), c.x(1), c.x(2))? as u64)),
        "connect" => call(|c| connect(c.x(0) as i32, c.x(1)).map(|()| 0)),
        "bind" => call(|c| {
            let (s, _) = socket_of(c.x(0) as i32)?;
            s.bind(&SockAddr::from(address(c.x(1))?)).map_err(|e| error(&e))?;
            Ok(0)
        }),
        "listen" => call(|c| {
            let (s, _) = socket_of(c.x(0) as i32)?;
            s.listen(c.x(1) as i32).map_err(|e| error(&e))?;
            Ok(0)
        }),
        "accept" | "accept4" => {
            let four = name == "accept4";
            call(move |c| {
                let (s, nonblocking) = socket_of(c.x(0) as i32)?;
                let (new, from) = loop {
                    match s.accept() {
                        Ok(v) => break v,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && !nonblocking => {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        Err(e) => return Err(error(&e)),
                    }
                };
                new.set_nonblocking(true).map_err(|e| error(&e))?;
                if let Some(a) = from.as_socket() {
                    give_address(c.x(1), c.x(2), &a);
                }
                let flags = if four { c.x(3) & fd::O_NONBLOCK } else { 0 };
                Ok(fd::add(Node::Socket(Arc::new(new)), flags) as u64)
            })
        }
        "shutdown" => call(|c| {
            let (s, _) = socket_of(c.x(0) as i32)?;
            let how = match c.x(1) {
                0 => std::net::Shutdown::Read,
                1 => std::net::Shutdown::Write,
                _ => std::net::Shutdown::Both,
            };
            s.shutdown(how).map_err(|e| error(&e))?;
            Ok(0)
        }),
        "send" | "sendto" => {
            let to = name == "sendto";
            call(move |c| {
                let n = c.x(0) as i32;
                let (s, nonblocking) = socket_of(n)?;
                // SAFETY: the guest's buffer.
                let b = unsafe { std::slice::from_raw_parts(c.x(1) as *const u8, c.x(2) as usize) };
                let dest = if to && c.x(4) != 0 { Some(address(c.x(4))?) } else { None };
                let r = send(&s, b, dest, c.x(3), nonblocking);
                if r == Err(EAGAIN) {
                    fd::rearm(n, POLLOUT);
                }
                Ok(r? as u64)
            })
        }
        "recv" | "recvfrom" => {
            let from = name == "recvfrom";
            call(move |c| {
                let n = c.x(0) as i32;
                let (s, nonblocking) = socket_of(n)?;
                // SAFETY: the guest's buffer.
                let b = unsafe { std::slice::from_raw_parts_mut(c.x(1) as *mut u8, c.x(2) as usize) };
                let r = receive(&s, b, c.x(3), nonblocking);
                if r.as_ref().err() == Some(&EAGAIN) {
                    fd::rearm(n, POLLIN);
                }
                let (got, peer) = r?;
                if let (true, Some(a)) = (from, peer) {
                    give_address(c.x(4), c.x(5), &a);
                }
                Ok(got as u64)
            })
        }
        "sendmsg" => call(|c| Ok(send_message(c.x(0) as i32, c.x(1), c.x(2))? as u64)),
        "recvmsg" => call(|c| {
            let n = c.x(0) as i32;
            let r = receive_message(n, c.x(1), c.x(2));
            if r == Err(EAGAIN) {
                fd::rearm(n, POLLIN);
            }
            Ok(r? as u64)
        }),
        // `struct mmsghdr` is a msghdr (56 bytes) and the length, 64 in all.
        "sendmmsg" => call(|c| {
            let mut done = 0;
            for i in 0..c.x(2) {
                let m = c.x(1) + 64 * i;
                match send_message(c.x(0) as i32, m, c.x(3)) {
                    // SAFETY: the guest's msg_len.
                    Ok(n) => unsafe { write(m + 56, n as u32) },
                    Err(e) if done == 0 => return Err(e),
                    Err(_) => break,
                }
                done += 1;
            }
            Ok(done)
        }),
        "recvmmsg" => call(|c| {
            let n = c.x(0) as i32;
            let mut done = 0;
            for i in 0..c.x(2) {
                let m = c.x(1) + 64 * i;
                // Only the first may wait.
                let flags = c.x(3) | if done > 0 { MSG_DONTWAIT } else { 0 };
                match receive_message(n, m, flags) {
                    // SAFETY: the guest's msg_len.
                    Ok(got) => unsafe { write(m + 56, got as u32) },
                    Err(e) if done == 0 => {
                        if e == EAGAIN {
                            fd::rearm(n, POLLIN);
                        }
                        return Err(e);
                    }
                    Err(_) => break,
                }
                done += 1;
            }
            Ok(done)
        }),
        "setsockopt" => call(|c| set_option(c.x(0) as i32, c.x(1), c.x(2), c.x(3), c.x(4)).map(|()| 0)),
        "getsockopt" => call(|c| get_option(c.x(0) as i32, c.x(1), c.x(2), c.x(3), c.x(4)).map(|()| 0)),
        "getsockname" | "getpeername" => {
            let peer = name == "getpeername";
            call(move |c| {
                let (s, _) = socket_of(c.x(0) as i32)?;
                let a = if peer { s.peer_addr() } else { s.local_addr() }.map_err(|e| error(&e))?;
                give_address(c.x(1), c.x(2), &a.as_socket().ok_or(EAFNOSUPPORT)?);
                Ok(0)
            })
        }
        "ioctl" => call(|c| {
            let n = c.x(0) as i32;
            let d = fd::get(n)?;
            match c.x(1) {
                // FIONBIO.
                0x5421 => {
                    // SAFETY: the guest's int.
                    let on = unsafe { read::<i32>(c.x(2)) } != 0;
                    let mut f = u64::from(d.flags.load(std::sync::atomic::Ordering::Relaxed));
                    f = if on { f | fd::O_NONBLOCK } else { f & !fd::O_NONBLOCK };
                    d.flags.store(f as u32, std::sync::atomic::Ordering::Relaxed);
                    Ok(0)
                }
                // FIONREAD.
                0x541b => {
                    let (s, _) = socket_of(n)?;
                    let mut space = [MaybeUninit::<u8>::uninit(); 65536];
                    let have = s.peek(&mut space).unwrap_or(0);
                    // SAFETY: the guest's int.
                    unsafe { write(c.x(2), have as i32) };
                    Ok(0)
                }
                other => {
                    crate::logs::detail(format_args!("ioctl({other:#x}) refused"));
                    Err(25)
                }
            }
        }),
        "poll" => call(|c| Ok(poll(c.x(0), c.x(1), i64::from(c.x(2) as i32)))),
        "epoll_create" | "epoll_create1" => call(|_| Ok(fd::add(Node::Epoll(Vec::new()), 0) as u64)),
        "epoll_ctl" => call(|c| epoll_control(c.x(0) as i32, c.x(1), c.x(2) as i32, c.x(3)).map(|()| 0)),
        "epoll_wait" | "epoll_pwait" => {
            call(|c| epoll_wait(c.x(0) as i32, c.x(1), u64::from(c.x(2) as u32), i64::from(c.x(3) as i32)))
        }
        // EFD_SEMAPHORE is 1; EFD_NONBLOCK is O_NONBLOCK.
        "eventfd" => call(|c| {
            let node = Node::Event { count: u64::from(c.x(0) as u32), semaphore: c.x(1) & 1 != 0 };
            Ok(fd::add(node, c.x(1) & fd::O_NONBLOCK) as u64)
        }),
        "timerfd_create" => call(|c| {
            Ok(fd::add(Node::Timer { next: None, interval: Duration::ZERO }, c.x(1) & fd::O_NONBLOCK) as u64)
        }),
        "timerfd_settime" => call(|c| {
            if c.x(3) != 0 {
                // SAFETY: the guest's old value, not kept.
                unsafe { std::ptr::write_bytes(c.x(3) as *mut u8, 0, 32) };
            }
            set_timer(c.x(0) as i32, c.x(1), c.x(2)).map(|()| 0)
        }),
        "pipe" | "pipe2" => call(|_| Err(24)),
        _ => numeric(name),
    }
}

