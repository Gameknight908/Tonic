//! The guest's descriptors: one table over files, directories, made-up files,
//! sockets and the Linux objects Windows lacks (`eventfd`, `timerfd`, `epoll`).
//!
//! Numbers and structures are arm64 bionic's. Errors are Linux `errno`s.

use std::collections::HashMap;
use std::fs;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const ENOENT: i32 = 2;
pub const EIO: i32 = 5;
pub const EBADF: i32 = 9;
pub const EAGAIN: i32 = 11;
pub const EACCES: i32 = 13;
pub const EEXIST: i32 = 17;
pub const ENOTDIR: i32 = 20;
pub const EISDIR: i32 = 21;
pub const EINVAL: i32 = 22;
pub const ENOTEMPTY: i32 = 39;

pub const O_ACCMODE: u64 = 3;
pub const O_CREAT: u64 = 0o100;
pub const O_EXCL: u64 = 0o200;
pub const O_TRUNC: u64 = 0o1000;
pub const O_APPEND: u64 = 0o2000;
pub const O_NONBLOCK: u64 = 0o4000;

pub enum Node {
    /// A file made up in memory (`/proc/...`), and the kind of filesystem
    /// Linux would have it on.
    Memory { data: Vec<u8>, at: usize, filesystem: u64 },
    /// `/dev/urandom`.
    Random,
    /// `/dev/null`.
    Null,
    /// The process's own standard output or error.
    Console(bool),
    File(fs::File),
    Directory { path: std::path::PathBuf, names: Vec<(String, bool)>, at: usize },
    Socket(Arc<socket2::Socket>),
    Event { count: u64, semaphore: bool },
    Timer { next: Option<Instant>, interval: Duration },
    Epoll(Vec<Watch>),
}

#[derive(Clone, Copy)]
pub struct Watch {
    pub fd: i32,
    pub events: u32,
    pub data: u64,
    pub armed: bool,
    /// For an edge-triggered watch, the events already reported and not yet
    /// used up.
    pub reported: u32,
}

/// Lets an edge-triggered watch on `fd` report `events` again: after a call
/// that found nothing to do, or one that made something new to see.
pub fn rearm(fd: i32, events: u32) {
    let all: Vec<Arc<Descriptor>> = table(|t| t.values().cloned().collect());
    for d in all {
        if let Ok(mut n) = d.node.try_lock() {
            if let Node::Epoll(watches) = &mut *n {
                for w in watches.iter_mut().filter(|w| w.fd == fd) {
                    w.reported &= !events;
                }
            }
        }
    }
}

pub struct Descriptor {
    pub node: Mutex<Node>,
    /// The `O_*` flags, for `F_GETFL` and non-blocking reads.
    pub flags: AtomicU32,
}

impl Descriptor {
    pub fn nonblocking(&self) -> bool {
        u64::from(self.flags.load(Ordering::Relaxed)) & O_NONBLOCK != 0
    }
}

static TABLE: Mutex<Option<HashMap<i32, Arc<Descriptor>>>> = Mutex::new(None);
static NEXT: AtomicI32 = AtomicI32::new(3);

fn table<R>(f: impl FnOnce(&mut HashMap<i32, Arc<Descriptor>>) -> R) -> R {
    let mut t = TABLE.lock().unwrap();
    f(t.get_or_insert_with(|| {
        [(0, Node::Null), (1, Node::Console(false)), (2, Node::Console(true))]
            .into_iter()
            .map(|(fd, node)| (fd, Arc::new(Descriptor { node: Mutex::new(node), flags: AtomicU32::new(0) })))
            .collect()
    }))
}

pub fn add(node: Node, flags: u64) -> i32 {
    let fd = NEXT.fetch_add(1, Ordering::Relaxed);
    let d = Arc::new(Descriptor { node: Mutex::new(node), flags: AtomicU32::new(flags as u32) });
    table(|t| t.insert(fd, d));
    fd
}

pub fn get(fd: i32) -> Result<Arc<Descriptor>, i32> {
    table(|t| t.get(&fd).cloned()).ok_or(EBADF)
}

/// `dup`: a second number for the same object.
pub fn duplicate(fd: i32) -> Result<i32, i32> {
    let d = get(fd)?;
    let new = NEXT.fetch_add(1, Ordering::Relaxed);
    table(|t| t.insert(new, d));
    Ok(new)
}

pub fn close(fd: i32) -> Result<(), i32> {
    let found = table(|t| {
        let found = t.remove(&fd);
        // A closed descriptor leaves every epoll set, as on Linux.
        for d in t.values() {
            if let Ok(mut n) = d.node.try_lock() {
                if let Node::Epoll(w) = &mut *n {
                    w.retain(|w| w.fd != fd);
                }
            }
        }
        found
    });
    found.map(drop).ok_or(EBADF)
}

pub fn host_error(e: &std::io::Error) -> i32 {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::NotFound => ENOENT,
        K::PermissionDenied => EACCES,
        K::AlreadyExists => EEXIST,
        K::WouldBlock => EAGAIN,
        K::InvalidInput => EINVAL,
        K::DirectoryNotEmpty => ENOTEMPTY,
        K::NotADirectory => ENOTDIR,
        K::IsADirectory => EISDIR,
        _ => EIO,
    }
}

/// Reads at most `buffer.len()` bytes. Zero is end of file.
pub fn read(fd: i32, buffer: &mut [u8]) -> Result<usize, i32> {
    let d = get(fd)?;
    loop {
        let socket = {
            let mut node = d.node.lock().unwrap();
            match &mut *node {
                Node::Memory { data, at, .. } => {
                    let n = buffer.len().min(data.len().saturating_sub(*at));
                    buffer[..n].copy_from_slice(&data[*at..*at + n]);
                    *at += n;
                    return Ok(n);
                }
                Node::Random => {
                    // As Linux, no more than this at once.
                    let n = buffer.len().min(1 << 25);
                    getrandom::getrandom(&mut buffer[..n]).map_err(|_| EIO)?;
                    return Ok(n);
                }
                Node::Null => return Ok(0),
                Node::Console(_) => return Err(EBADF),
                Node::File(f) => return std::io::Read::read(f, buffer).map_err(|e| host_error(&e)),
                Node::Directory { .. } => return Err(EISDIR),
                Node::Socket(s) => Some(s.clone()),
                Node::Event { count, semaphore } => {
                    if buffer.len() < 8 {
                        return Err(EINVAL);
                    }
                    if *count > 0 {
                        let v = if *semaphore { 1 } else { *count };
                        *count -= v;
                        buffer[..8].copy_from_slice(&v.to_le_bytes());
                        return Ok(8);
                    }
                    None
                }
                Node::Timer { next, interval } => {
                    if buffer.len() < 8 {
                        return Err(EINVAL);
                    }
                    let now = Instant::now();
                    match *next {
                        Some(at) if at <= now => {
                            let mut fired = 1u64;
                            *next = if interval.is_zero() {
                                None
                            } else {
                                fired += ((now - at).as_nanos() / interval.as_nanos()) as u64;
                                Some(at + *interval * u32::try_from(fired).unwrap_or(u32::MAX))
                            };
                            buffer[..8].copy_from_slice(&fired.to_le_bytes());
                            return Ok(8);
                        }
                        _ => None,
                    }
                }
                Node::Epoll(_) => return Err(EINVAL),
            }
        };
        if let Some(s) = socket {
            let got = crate::net::receive(&s, buffer, 0, d.nonblocking()).map(|(n, _)| n);
            if got == Err(EAGAIN) {
                rearm(fd, crate::net::POLLIN);
            }
            return got;
        }
        if d.nonblocking() {
            return Err(EAGAIN);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

pub fn write(fd: i32, buffer: &[u8]) -> Result<usize, i32> {
    let d = get(fd)?;
    let socket = {
        let mut node = d.node.lock().unwrap();
        match &mut *node {
            Node::Console(error) => {
                if *error {
                    eprint!("{}", String::from_utf8_lossy(buffer));
                } else {
                    print!("{}", String::from_utf8_lossy(buffer));
                }
                return Ok(buffer.len());
            }
            Node::Null => return Ok(buffer.len()),
            Node::File(f) => {
                if u64::from(d.flags.load(Ordering::Relaxed)) & O_APPEND != 0 {
                    std::io::Seek::seek(f, std::io::SeekFrom::End(0)).map_err(|e| host_error(&e))?;
                }
                return std::io::Write::write(f, buffer).map_err(|e| host_error(&e));
            }
            Node::Event { count, .. } => {
                let v = <[u8; 8]>::try_from(buffer.get(..8).ok_or(EINVAL)?).map_err(|_| EINVAL)?;
                *count = count.saturating_add(u64::from_le_bytes(v));
                drop(node);
                rearm(fd, crate::net::POLLIN);
                return Ok(8);
            }
            Node::Socket(s) => s.clone(),
            _ => return Err(EBADF),
        }
    };
    let sent = crate::net::send(&socket, buffer, None, 0, d.nonblocking());
    if sent == Err(EAGAIN) {
        rearm(fd, crate::net::POLLOUT);
    }
    sent
}

pub fn seek(fd: i32, offset: i64, whence: i32) -> Result<u64, i32> {
    use std::io::{Seek, SeekFrom};
    let d = get(fd)?;
    let mut node = d.node.lock().unwrap();
    match &mut *node {
        Node::File(f) => {
            let to = match whence {
                0 => SeekFrom::Start(u64::try_from(offset).map_err(|_| EINVAL)?),
                1 => SeekFrom::Current(offset),
                2 => SeekFrom::End(offset),
                _ => return Err(EINVAL),
            };
            f.seek(to).map_err(|e| host_error(&e))
        }
        Node::Memory { data, at, .. } => {
            let base = match whence {
                0 => 0,
                1 => *at as i64,
                2 => data.len() as i64,
                _ => return Err(EINVAL),
            };
            let p = base.checked_add(offset).filter(|&p| p >= 0).ok_or(EINVAL)?;
            *at = (p as usize).min(data.len());
            Ok(*at as u64)
        }
        _ => Err(EINVAL),
    }
}

#[cfg(test)]
mod offset_tests {
    use super::*;

    /// SQLite reads and writes one descriptor from several threads by offset.
    #[test]
    fn threads_at_offsets_do_not_move_each_other() {
        let path = std::env::temp_dir().join(format!("tonic-offsets-{}", std::process::id()));
        let file = fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        let fd = add(Node::File(file), 2);
        std::thread::scope(|s| {
            for t in 0..8u64 {
                s.spawn(move || {
                    for i in 0..500u64 {
                        let (block, mark) = (t * 500 + i, [t as u8 + 1; 512]);
                        write_at(fd, block * 512, &mark).unwrap();
                        let mut back = [0u8; 512];
                        read_at(fd, block * 512, &mut back).unwrap();
                        assert_eq!(back, mark, "block {block}");
                    }
                });
            }
        });
        close(fd).unwrap();
        fs::remove_file(path).unwrap();
    }
}

/// `pread`: at an offset, leaving the position where it was.
pub fn read_at(fd: i32, offset: u64, out: &mut [u8]) -> Result<usize, i32> {
    let d = get(fd)?;
    let mut node = d.node.lock().unwrap();
    match &mut *node {
        Node::File(f) => at_offset(f, offset, |f| {
            let mut got = 0;
            while got < out.len() {
                match std::io::Read::read(f, &mut out[got..])? {
                    0 => break,
                    n => got += n,
                }
            }
            Ok(got)
        }),
        Node::Memory { data, .. } => {
            let from = data.len().min(offset as usize);
            let n = out.len().min(data.len() - from);
            out[..n].copy_from_slice(&data[from..from + n]);
            Ok(n)
        }
        _ => Err(EINVAL),
    }
}

/// `pwrite`: as `read_at`. Linux appends an `O_APPEND` file whatever the offset.
pub fn write_at(fd: i32, offset: u64, buffer: &[u8]) -> Result<usize, i32> {
    let d = get(fd)?;
    let append = u64::from(d.flags.load(Ordering::Relaxed)) & O_APPEND != 0;
    let mut node = d.node.lock().unwrap();
    let Node::File(f) = &mut *node else { return Err(EINVAL) };
    at_offset(f, offset, |f| {
        if append {
            std::io::Seek::seek(f, std::io::SeekFrom::End(0))?;
        }
        std::io::Write::write(f, buffer)
    })
}

/// The position is the descriptor's and other threads use it too, so the caller
/// holds the node's lock from here until it is back.
fn at_offset<R>(f: &mut fs::File, offset: u64, op: impl FnOnce(&mut fs::File) -> std::io::Result<R>) -> Result<R, i32> {
    use std::io::{Seek, SeekFrom};
    let before = f.stream_position().map_err(|e| host_error(&e))?;
    f.seek(SeekFrom::Start(offset)).map_err(|e| host_error(&e))?;
    let done = op(f);
    f.seek(SeekFrom::Start(before)).map_err(|e| host_error(&e))?;
    done.map_err(|e| host_error(&e))
}
