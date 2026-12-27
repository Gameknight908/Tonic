//! bionic's file, directory and stream calls over [`crate::fd`].

use std::collections::HashMap;
use std::fs;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use cordial_guest::{Call, Handler};

use crate::data::{standard_files, FILE_BYTES};
use crate::fd::{self, Node};
use crate::guest::{cstr, handler, leak, put, read, set_errno, text, write};
use crate::libc::{auxv, cpus, HWCAP};
use crate::paths;

const FAIL: u64 = u64::MAX;
/// Linux's numbers for kinds of filesystem, from `linux/magic.h`.
const PROC_SUPER_MAGIC: u64 = 0x9fa0;
const SYSFS_MAGIC: u64 = 0x6265_6572;
const NTFS_SB_MAGIC: u64 = 0x5346_544e;
const TMPFS_MAGIC: u64 = 0x0102_1994;

const S_IFCHR: u32 = 0o020_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFREG: u32 = 0o100_000;
const S_IFSOCK: u32 = 0o140_000;

/// A call that returns -1 and sets `errno` when it fails.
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

/// A call that returns a pointer: null and `errno` when it fails.
fn pointer(f: impl Fn(&Call) -> Result<u64, i32> + Send + Sync + 'static) -> Option<Handler> {
    Some(handler(move |c| {
        let v = f(c).unwrap_or_else(|e| {
            set_errno(e);
            0
        });
        c.set_x(0, v);
        Ok(())
    }))
}

/// What one of the made-up files holds.
fn virtual_file(path: &str) -> Option<Vec<u8>> {
    if path == "/proc/self/maps" || path == format!("/proc/{}/maps", std::process::id()) {
        return Some(crate::maps::text());
    }
    let range = format!("0-{}\n", cpus() - 1);
    Some(match path {
        "/proc/cpuinfo" => {
            const NAMES: [(u32, &str); 9] = [
                (0, "fp"),
                (1, "asimd"),
                (3, "aes"),
                (4, "pmull"),
                (5, "sha1"),
                (6, "sha2"),
                (7, "crc32"),
                (14, "fcma"),
                (20, "asimddp"),
            ];
            let features: Vec<&str> = NAMES.iter().filter(|(b, _)| HWCAP & (1 << b) != 0).map(|(_, n)| *n).collect();
            (0..cpus())
                .map(|i| {
                    format!(
                        "processor\t: {i}\nFeatures\t: {}\nCPU implementer\t: 0x00\nCPU architecture: 8\n\
                         CPU variant\t: 0x0\nCPU part\t: 0x000\nCPU revision\t: 0\n\n",
                        features.join(" ")
                    )
                })
                .collect::<String>()
                .into_bytes()
        }
        "/proc/self/auxv" => auxv()
            .into_iter()
            .chain([(0, 0)])
            .flat_map(|(t, v)| t.to_le_bytes().into_iter().chain(v.to_le_bytes()))
            .collect(),
        "/proc/meminfo" => b"MemTotal:        8388608 kB\nMemFree:         4194304 kB\n\
                             MemAvailable:    4194304 kB\n"
            .to_vec(),
        // Linux's default.
        "/proc/sys/vm/overcommit_memory" => b"0\n".to_vec(),
        "/proc/self/cmdline" => b"com.roblox.client\0".to_vec(),
        "/sys/devices/system/cpu/possible" | "/sys/devices/system/cpu/present" | "/sys/devices/system/cpu/online" => {
            range.into_bytes()
        }
        _ => return None,
    })
}

pub fn open(path: &str, flags: u64) -> Result<i32, i32> {
    let found = open_quietly(path, flags);
    if let Err(e) = found {
        crate::libc::say_once(format!("open {path} -> errno {e}"));
    }
    found
}

fn open_quietly(path: &str, flags: u64) -> Result<i32, i32> {
    match path {
        "/dev/urandom" | "/dev/random" => return Ok(fd::add(Node::Random, flags)),
        "/dev/null" => return Ok(fd::add(Node::Null, flags)),
        _ => {}
    }
    if let Some(data) = virtual_file(path) {
        let filesystem = if path.starts_with("/proc/") { PROC_SUPER_MAGIC } else { SYSFS_MAGIC };
        return Ok(fd::add(Node::Memory { data, at: 0, filesystem }, flags));
    }
    let host = paths::host(path).ok_or(fd::ENOENT)?;
    if host.is_dir() {
        if flags & fd::O_ACCMODE != 0 {
            return Err(fd::EISDIR);
        }
        return Ok(fd::add(listing(host)?, flags));
    }
    let access = flags & fd::O_ACCMODE;
    let mut o = fs::OpenOptions::new();
    o.read(access != 1).write(access != 0);
    if flags & fd::O_CREAT != 0 {
        // Creating needs write access here even where Linux allows none.
        o.write(true);
        if flags & fd::O_EXCL != 0 {
            o.create_new(true);
        } else {
            o.create(true);
        }
    }
    if flags & fd::O_TRUNC != 0 && access != 0 {
        o.truncate(true);
    }
    let file = o.open(&host).map_err(|e| fd::host_error(&e))?;
    Ok(fd::add(Node::File(file), flags))
}

fn listing(path: std::path::PathBuf) -> Result<Node, i32> {
    let mut names = vec![(".".to_owned(), true), ("..".to_owned(), true)];
    for e in fs::read_dir(&path).map_err(|e| fd::host_error(&e))? {
        let e = e.map_err(|e| fd::host_error(&e))?;
        let dir = e.file_type().is_ok_and(|t| t.is_dir());
        names.push((e.file_name().to_string_lossy().into_owned(), dir));
    }
    Ok(Node::Directory { path, names, at: 0 })
}

/// A file's bytes by guest path, for callers that are not the guest.
fn inode(path: &std::path::Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    h.finish() | 1
}

struct Status {
    mode: u32,
    size: u64,
    inode: u64,
    modified: u64,
}

fn status_of(meta: &fs::Metadata, inode: u64) -> Status {
    let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let mode = if meta.is_dir() { S_IFDIR | 0o700 } else { S_IFREG | 0o600 };
    Status { mode, size: meta.len(), inode, modified }
}

fn status_path(path: &str) -> Result<Status, i32> {
    if let Some(data) = virtual_file(path) {
        return Ok(Status { mode: S_IFREG | 0o444, size: data.len() as u64, inode: 1, modified: 0 });
    }
    if matches!(path, "/dev/urandom" | "/dev/random" | "/dev/null") {
        return Ok(Status { mode: S_IFCHR | 0o666, size: 0, inode: 2, modified: 0 });
    }
    let host = paths::host(path).ok_or(fd::ENOENT)?;
    let meta = fs::metadata(&host).map_err(|e| fd::host_error(&e))?;
    Ok(status_of(&meta, inode(&host)))
}

fn status_descriptor(n: i32) -> Result<Status, i32> {
    let d = fd::get(n)?;
    let node = d.node.lock().unwrap();
    let other = |mode, size| Status { mode, size, inode: 3 + n as u64, modified: 0 };
    Ok(match &*node {
        Node::File(f) => status_of(&f.metadata().map_err(|e| fd::host_error(&e))?, 3 + n as u64),
        Node::Directory { path, .. } => status_path_host(path)?,
        Node::Memory { data, .. } => other(S_IFREG | 0o444, data.len() as u64),
        Node::Socket(_) => other(S_IFSOCK | 0o600, 0),
        _ => other(S_IFCHR | 0o600, 0),
    })
}

fn status_path_host(path: &std::path::Path) -> Result<Status, i32> {
    let meta = fs::metadata(path).map_err(|e| fd::host_error(&e))?;
    Ok(status_of(&meta, inode(path)))
}

/// The kind of filesystem a path or an open file is on: `/proc` and `/sys` as
/// Linux has them, the data folder as the NTFS disk it is on.
fn filesystem_of_path(path: &str) -> Result<u64, i32> {
    let found = status_path(path)?;
    Ok(if path.starts_with("/proc/") {
        PROC_SUPER_MAGIC
    } else if path.starts_with("/sys/") {
        SYSFS_MAGIC
    } else if found.mode & S_IFCHR == S_IFCHR {
        TMPFS_MAGIC
    } else {
        NTFS_SB_MAGIC
    })
}

fn filesystem_of_descriptor(n: i32) -> Result<u64, i32> {
    let d = fd::get(n)?;
    let node = d.node.lock().unwrap();
    Ok(match &*node {
        Node::Memory { filesystem, .. } => *filesystem,
        Node::File(_) | Node::Directory { .. } => NTFS_SB_MAGIC,
        _ => TMPFS_MAGIC,
    })
}

/// Writes arm64 bionic's 120-byte `struct statfs`. The sizes are the ones
/// `statvfs` answers; a filesystem the kernel makes up has none.
fn put_filesystem(p: u64, kind: u64) {
    let made_up = kind == PROC_SUPER_MAGIC || kind == SYSFS_MAGIC;
    let [blocks, free, files, free_files]: [u64; 4] =
        if made_up { [0; 4] } else { [1 << 24, 1 << 23, 1 << 20, 1 << 19] };
    // SAFETY: the guest's struct statfs.
    unsafe {
        std::ptr::write_bytes(p as *mut u8, 0, 120);
        // type, block size, blocks, free, available, files, free files.
        for (i, v) in [kind, 4096, blocks, free, free, files, free_files].into_iter().enumerate() {
            write(p + 8 * i as u64, v);
        }
        // Name length and fragment size, after the 8 bytes of the id.
        write(p + 64, 255u64);
        write(p + 72, 4096u64);
    }
}

/// Writes arm64 bionic's 128-byte `struct stat`.
fn put_status(p: u64, s: &Status) {
    // SAFETY: the guest's struct stat.
    unsafe {
        std::ptr::write_bytes(p as *mut u8, 0, 128);
        write(p, 1u64);
        write(p + 8, s.inode);
        write(p + 16, s.mode);
        write(p + 20, 1u32);
        write(p + 24, 1000u32);
        write(p + 28, 1000u32);
        write(p + 48, s.size);
        write(p + 56, 4096u32);
        write(p + 64, s.size.div_ceil(512));
        for at in [72, 88, 104] {
            write(p + at, s.modified);
        }
    }
}

// ------------------------------------------------------------------ streams

#[derive(Clone, Copy)]
struct Stream {
    fd: i32,
    ended: bool,
    failed: bool,
}

/// Open streams by `FILE*`.
static STREAMS: Mutex<Option<HashMap<u64, Stream>>> = Mutex::new(None);

fn streams<R>(f: impl FnOnce(&mut HashMap<u64, Stream>) -> R) -> R {
    f(STREAMS.lock().unwrap().get_or_insert_with(HashMap::new))
}

/// The stream behind `p`, the three standard ones included.
fn stream(p: u64) -> Option<Stream> {
    if let Some(off) = p.checked_sub(standard_files()) {
        if off < 3 * FILE_BYTES as u64 {
            return Some(Stream { fd: (off / FILE_BYTES as u64) as i32, ended: false, failed: false });
        }
    }
    streams(|s| s.get(&p).copied())
}

fn make_stream(fd: i32) -> u64 {
    let p = leak(FILE_BYTES);
    streams(|s| s.insert(p, Stream { fd, ended: false, failed: false }));
    p
}

fn mark(p: u64, ended: bool, failed: bool) {
    streams(|s| {
        if let Some(s) = s.get_mut(&p) {
            s.ended |= ended;
            s.failed |= failed;
        }
    });
}

/// Reads until `out` is full or the file ends.
fn fill(fd: i32, out: &mut [u8]) -> Result<usize, i32> {
    let mut got = 0;
    while got < out.len() {
        match fd::read(fd, &mut out[got..])? {
            0 => break,
            n => got += n,
        }
    }
    Ok(got)
}

/// What `printf` and `fwrite` use.
/// The next byte of a stream, if it has one.
pub fn read_byte(p: u64) -> Option<u8> {
    line(p, 1).and_then(|l| l.first().copied())
}

/// Moves a stream `by` bytes back.
pub fn step_back(p: u64, by: i64) -> bool {
    stream(p).is_some_and(|s| fd::seek(s.fd, -by, 1).is_ok())
}

pub fn write_stream(p: u64, bytes: &[u8]) -> usize {
    let Some(s) = stream(p) else { return 0 };
    let mut done = 0;
    while done < bytes.len() {
        match fd::write(s.fd, &bytes[done..]) {
            Ok(0) | Err(_) => {
                mark(p, false, true);
                break;
            }
            Ok(n) => done += n,
        }
    }
    done
}

fn mode_flags(mode: &str) -> u64 {
    let plus = mode.contains('+');
    let mut flags = match mode.chars().next() {
        Some('w') => fd::O_CREAT | fd::O_TRUNC | 1,
        Some('a') => fd::O_CREAT | fd::O_APPEND | 1,
        _ => 0,
    };
    if plus {
        flags = (flags & !fd::O_ACCMODE) | 2;
    }
    if mode.contains('x') {
        flags |= fd::O_EXCL;
    }
    flags
}

/// A stream's next line, at most `max` bytes, the newline included.
fn line(p: u64, max: usize) -> Option<Vec<u8>> {
    let s = stream(p)?;
    let mut out = Vec::new();
    let mut byte = [0u8; 1];
    while out.len() < max {
        match fd::read(s.fd, &mut byte) {
            Ok(1) => {
                out.push(byte[0]);
                if byte[0] == b'\n' {
                    break;
                }
            }
            Ok(_) => {
                mark(p, true, false);
                break;
            }
            Err(_) => {
                mark(p, false, true);
                break;
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// What is left of a stream, for `fscanf`, which then seeks back over what it
/// did not use.
pub fn peek(p: u64) -> Option<(i32, Vec<u8>)> {
    let s = stream(p)?;
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    while data.len() < 1 << 20 {
        match fd::read(s.fd, &mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => data.extend_from_slice(&chunk[..n]),
        }
    }
    Some((s.fd, data))
}

fn streams_table(name: &str) -> Option<Handler> {
    match name {
        "fopen" => pointer(|c| Ok(make_stream(open(&text(c.x(0)), mode_flags(&text(c.x(1))))?))),
        "fdopen" => pointer(|c| {
            fd::get(c.x(0) as i32)?;
            Ok(make_stream(c.x(0) as i32))
        }),
        "fileno" => call(|c| stream(c.x(0)).map(|s| s.fd as u64).ok_or(fd::EBADF)),
        "fclose" => call(|c| {
            let s = streams(|s| s.remove(&c.x(0))).ok_or(fd::EBADF)?;
            fd::close(s.fd).map(|()| 0)
        }),
        "fread" => call(|c| {
            let (buf, size, count, f) = (c.x(0), c.x(1), c.x(2), c.x(3));
            let want = size.saturating_mul(count) as usize;
            let Some(s) = stream(f) else { return Ok(0) };
            if want == 0 {
                return Ok(0);
            }
            // SAFETY: the guest's buffer of size * count bytes.
            let out = unsafe { std::slice::from_raw_parts_mut(buf as *mut u8, want) };
            match fill(s.fd, out) {
                Ok(got) => {
                    mark(f, got < want, false);
                    Ok(got as u64 / size)
                }
                Err(_) => {
                    mark(f, false, true);
                    Ok(0)
                }
            }
        }),
        "fwrite" => call(|c| {
            let (buf, size, count, f) = (c.x(0), c.x(1), c.x(2), c.x(3));
            let n = size.saturating_mul(count) as usize;
            if n == 0 {
                return Ok(0);
            }
            // SAFETY: the guest's buffer.
            let b = unsafe { std::slice::from_raw_parts(buf as *const u8, n) };
            Ok(write_stream(f, b) as u64 / size)
        }),
        "fputs" => call(|c| {
            // SAFETY: a guest string.
            write_stream(c.x(1), unsafe { cstr(c.x(0)) });
            Ok(0)
        }),
        "fputc" => call(|c| {
            write_stream(c.x(1), &[c.x(0) as u8]);
            Ok(c.x(0) & 0xff)
        }),
        "fgetc" | "getc" => call(|c| Ok(line(c.x(0), 1).map_or(FAIL, |l| u64::from(l[0])))),
        "fgets" => pointer(|c| {
            let (buf, size, f) = (c.x(0), c.x(1) as i32, c.x(2));
            if size <= 0 {
                return Ok(0);
            }
            let Some(l) = line(f, size as usize - 1) else { return Ok(0) };
            // SAFETY: at most size - 1 bytes and a NUL into `size`.
            unsafe {
                put(buf, &l);
                write(buf + l.len() as u64, 0u8);
            }
            Ok(buf)
        }),
        "fflush" => call(|_| Ok(0)),
        "setvbuf" => call(|_| Ok(0)),
        "setbuf" => call(|_| Ok(0)),
        "feof" => call(|c| Ok(u64::from(stream(c.x(0)).is_some_and(|s| s.ended)))),
        "ferror" => call(|c| Ok(u64::from(stream(c.x(0)).is_some_and(|s| s.failed)))),
        "clearerr" => call(|c| {
            streams(|s| {
                if let Some(s) = s.get_mut(&c.x(0)) {
                    s.ended = false;
                    s.failed = false;
                }
            });
            Ok(0)
        }),
        "fseek" | "fseeko" => call(|c| {
            let s = stream(c.x(0)).ok_or(fd::EBADF)?;
            fd::seek(s.fd, c.x(1) as i64, c.x(2) as i32)?;
            streams(|t| {
                if let Some(s) = t.get_mut(&c.x(0)) {
                    s.ended = false;
                }
            });
            Ok(0)
        }),
        "ftell" | "ftello" => call(|c| fd::seek(stream(c.x(0)).ok_or(fd::EBADF)?.fd, 0, 1)),
        "rewind" => call(|c| {
            fd::seek(stream(c.x(0)).ok_or(fd::EBADF)?.fd, 0, 0)?;
            Ok(0)
        }),
        _ => None,
    }
}

/// The same calls made as arm64 system calls, without libc: answered as
/// through it, so that a file the engine can reach one way it can the other.
/// What it asks to open is printed, since a refusal here can matter.
pub fn raw(nr: u64, a: [u64; 6]) -> Option<Result<u64, i32>> {
    let buffer = |at: u64, len: u64| {
        // SAFETY: the guest's buffer of `len` bytes.
        unsafe { std::slice::from_raw_parts_mut(at as *mut u8, len as usize) }
    };
    Some(match nr {
        // openat
        56 => {
            let path = text(a[1]);
            println!("raw open {path}");
            open(&path, a[2]).map(|n| n as u64)
        }
        // statfs, fstatfs
        43 => filesystem_of_path(&text(a[0])).map(|kind| {
            put_filesystem(a[1], kind);
            0
        }),
        44 => filesystem_of_descriptor(a[0] as i32).map(|kind| {
            put_filesystem(a[1], kind);
            0
        }),
        57 => fd::close(a[0] as i32).map(|()| 0),
        62 => fd::seek(a[0] as i32, a[1] as i64, a[2] as i32),
        63 => fd::read(a[0] as i32, buffer(a[1], a[2])).map(|n| n as u64),
        64 => fd::write(a[0] as i32, buffer(a[1], a[2])).map(|n| n as u64),
        // newfstatat
        79 => status_path(&text(a[1])).map(|s| {
            put_status(a[2], &s);
            0
        }),
        80 => status_descriptor(a[0] as i32).map(|s| {
            put_status(a[1], &s);
            0
        }),
        _ => return None,
    })
}

// -------------------------------------------------------------- descriptors

fn descriptors(name: &str) -> Option<Handler> {
    match name {
        "open" | "__open_2" => call(|c| Ok(open(&text(c.x(0)), c.x(1))? as u64)),
        // Relative to a directory other than the current one is not asked.
        "openat" | "__openat_2" => call(|c| Ok(open(&text(c.x(1)), c.x(2))? as u64)),
        "close" => call(|c| fd::close(c.x(0) as i32).map(|()| 0)),
        "dup" => call(|c| Ok(fd::duplicate(c.x(0) as i32)? as u64)),
        "read" | "__read_chk" => call(|c| {
            // SAFETY: the guest's buffer of x2 bytes.
            let b = unsafe { std::slice::from_raw_parts_mut(c.x(1) as *mut u8, c.x(2) as usize) };
            Ok(fd::read(c.x(0) as i32, b)? as u64)
        }),
        "write" => call(|c| {
            // SAFETY: the guest's buffer of x2 bytes.
            let b = unsafe { std::slice::from_raw_parts(c.x(1) as *const u8, c.x(2) as usize) };
            Ok(fd::write(c.x(0) as i32, b)? as u64)
        }),
        "writev" => call(|c| {
            let mut total = 0;
            for i in 0..c.x(2) {
                // SAFETY: the guest's array of `struct iovec`.
                let [base, len]: [u64; 2] = unsafe { read(c.x(1) + 16 * i) };
                // SAFETY: the buffer it names.
                let b = unsafe { std::slice::from_raw_parts(base as *const u8, len as usize) };
                total += fd::write(c.x(0) as i32, b)? as u64;
            }
            Ok(total)
        }),
        "pread" | "pread64" => call(|c| {
            let n = c.x(0) as i32;
            // SAFETY: the guest's buffer of x2 bytes.
            let b = unsafe { std::slice::from_raw_parts_mut(c.x(1) as *mut u8, c.x(2) as usize) };
            Ok(fd::read_at(n, c.x(3), b)? as u64)
        }),
        "pwrite" | "pwrite64" => call(|c| {
            let n = c.x(0) as i32;
            // SAFETY: the guest's buffer of x2 bytes.
            let b = unsafe { std::slice::from_raw_parts(c.x(1) as *const u8, c.x(2) as usize) };
            Ok(fd::write_at(n, c.x(3), b)? as u64)
        }),
        "lseek" | "lseek64" => call(|c| fd::seek(c.x(0) as i32, c.x(1) as i64, c.x(2) as i32)),
        "fsync" | "fdatasync" => call(|c| {
            let d = fd::get(c.x(0) as i32)?;
            if let Node::File(f) = &*d.node.lock().unwrap() {
                // A file opened only to read cannot be flushed on Windows.
                let _ = f.sync_all();
            }
            Ok(0)
        }),
        "ftruncate" | "ftruncate64" => call(|c| {
            let d = fd::get(c.x(0) as i32)?;
            let node = d.node.lock().unwrap();
            let Node::File(f) = &*node else { return Err(fd::EINVAL) };
            f.set_len(c.x(1)).map_err(|e| fd::host_error(&e))?;
            Ok(0)
        }),
        // Returns the error rather than setting `errno`.
        "posix_fallocate" => call(|c| {
            let grow = || {
                let d = fd::get(c.x(0) as i32)?;
                let node = d.node.lock().unwrap();
                let Node::File(f) = &*node else { return Err(fd::EBADF) };
                let end = c.x(1).saturating_add(c.x(2));
                if f.metadata().map_err(|e| fd::host_error(&e))?.len() < end {
                    f.set_len(end).map_err(|e| fd::host_error(&e))?;
                }
                Ok(())
            };
            Ok(grow().err().unwrap_or(0) as u64)
        }),
        "fcntl" => call(|c| {
            let n = c.x(0) as i32;
            let d = fd::get(n)?;
            Ok(match c.x(1) as i32 {
                // F_DUPFD, F_DUPFD_CLOEXEC.
                0 | 1030 => fd::duplicate(n)? as u64,
                // F_GETFD, F_SETFD: nothing is inherited here.
                1 | 2 => 0,
                3 => u64::from(d.flags.load(Ordering::Relaxed)),
                4 => {
                    d.flags.store(c.x(2) as u32, Ordering::Relaxed);
                    if let Node::Socket(s) = &*d.node.lock().unwrap() {
                        let _ = s.set_nonblocking(true);
                    }
                    0
                }
                // Record locks: one process has the files to itself.
                5 => {
                    // F_GETLK: answer F_UNLCK.
                    // SAFETY: the guest's struct flock.
                    unsafe { write(c.x(2), 2u16) };
                    0
                }
                6 | 7 => 0,
                _ => return Err(fd::EINVAL),
            })
        }),
        "flock" => call(|_| Ok(0)),
        _ => None,
    }
}

// -------------------------------------------------------------------- names

fn names(name: &str) -> Option<Handler> {
    fn host(p: u64) -> Result<std::path::PathBuf, i32> {
        paths::host(&text(p)).ok_or(fd::ENOENT)
    }
    fn io(r: std::io::Result<()>) -> Result<u64, i32> {
        r.map(|()| 0).map_err(|e| fd::host_error(&e))
    }
    match name {
        "stat" | "stat64" | "lstat" | "lstat64" => call(|c| {
            put_status(c.x(1), &status_path(&text(c.x(0)))?);
            Ok(0)
        }),
        "fstat" | "fstat64" => call(|c| {
            put_status(c.x(1), &status_descriptor(c.x(0) as i32)?);
            Ok(0)
        }),
        "fstatat" | "fstatat64" => call(|c| {
            put_status(c.x(2), &status_path(&text(c.x(1)))?);
            Ok(0)
        }),
        "access" => call(|c| status_path(&text(c.x(0))).map(|_| 0)),
        "mkdir" => call(|c| io(fs::create_dir(host(c.x(0))?))),
        "rmdir" => call(|c| io(fs::remove_dir(host(c.x(0))?))),
        "unlink" => call(|c| io(fs::remove_file(host(c.x(0))?))),
        "remove" => call(|c| {
            let p = host(c.x(0))?;
            io(if p.is_dir() { fs::remove_dir(p) } else { fs::remove_file(p) })
        }),
        "rename" => call(|c| io(fs::rename(host(c.x(0))?, host(c.x(1))?))),
        "chmod" | "fchmod" => call(|_| Ok(0)),
        "readlink" => call(|_| Err(fd::EINVAL)),
        "realpath" => pointer(|c| {
            let path = text(c.x(0));
            status_path(&path)?;
            let out = if c.x(1) == 0 { crate::libc::allocate(4096, 16) } else { c.x(1) };
            // SAFETY: the guest's PATH_MAX buffer, or our own block.
            unsafe {
                put(out, path.as_bytes());
                write(out + path.len() as u64, 0u8);
            }
            Ok(out)
        }),
        "getcwd" => pointer(|c| {
            let (buf, size) = (c.x(0), c.x(1));
            if size < paths::ROOT.len() as u64 + 1 {
                return Err(34);
            }
            // SAFETY: the guest's buffer of `size` bytes.
            unsafe {
                put(buf, paths::ROOT.as_bytes());
                write(buf + paths::ROOT.len() as u64, 0u8);
            }
            Ok(buf)
        }),
        "statfs" | "statfs64" => call(|c| {
            put_filesystem(c.x(1), filesystem_of_path(&text(c.x(0)))?);
            Ok(0)
        }),
        "fstatfs" | "fstatfs64" => call(|c| {
            put_filesystem(c.x(1), filesystem_of_descriptor(c.x(0) as i32)?);
            Ok(0)
        }),
        "statvfs" | "statvfs64" | "fstatvfs" => call(|c| {
            let p = c.x(1);
            // SAFETY: the guest's struct statvfs, 112 bytes: eleven 64-bit
            // fields and six reserved ints.
            unsafe {
                std::ptr::write_bytes(p as *mut u8, 0, 112);
                // Sizes, then 64 GiB total and 32 GiB free: not measured.
                for (i, v) in [4096u64, 4096, 1 << 24, 1 << 23, 1 << 23, 1 << 20, 1 << 19, 1 << 19, 1, 0, 255]
                    .into_iter()
                    .enumerate()
                {
                    write(p + 8 * i as u64, v);
                }
            }
            Ok(0)
        }),
        "opendir" => pointer(|c| {
            let host = host(c.x(0))?;
            if !host.is_dir() {
                return Err(if host.exists() { fd::ENOTDIR } else { fd::ENOENT });
            }
            Ok(directory(fd::add(listing(host)?, 0)))
        }),
        "fdopendir" => pointer(|c| Ok(directory(c.x(0) as i32))),
        "dirfd" => call(|c| {
            // SAFETY: a `DIR` made by `directory`.
            Ok(u64::from(unsafe { read::<u32>(c.x(0)) }))
        }),
        "readdir" | "readdir64" => pointer(|c| {
            // SAFETY: a `DIR` made by `directory`.
            let n = unsafe { read::<u32>(c.x(0)) } as i32;
            let d = fd::get(n)?;
            let mut node = d.node.lock().unwrap();
            let Node::Directory { names, at, .. } = &mut *node else { return Err(fd::EBADF) };
            let Some((name, is_dir)) = names.get(*at) else { return Ok(0) };
            *at += 1;
            // `struct dirent` follows the descriptor in the `DIR`.
            let e = c.x(0) + 8;
            let bytes = &name.as_bytes()[..name.len().min(255)];
            // SAFETY: the 280-byte entry inside the `DIR`.
            unsafe {
                std::ptr::write_bytes(e as *mut u8, 0, 280);
                write(e, *at as u64);
                write(e + 8, *at as u64);
                write(e + 16, 280u16);
                write(e + 18, if *is_dir { 4u8 } else { 8u8 });
                put(e + 19, bytes);
            }
            Ok(e)
        }),
        "closedir" => call(|c| {
            // SAFETY: a `DIR` made by `directory`.
            fd::close(unsafe { read::<u32>(c.x(0)) } as i32).map(|()| 0)
        }),
        _ => None,
    }
}

/// A `DIR`: the descriptor, then room for the entry `readdir` returns.
fn directory(fd: i32) -> u64 {
    let p = leak(8 + 280);
    // SAFETY: a block of our own.
    unsafe { write(p, fd as u32) };
    p
}

pub fn find(name: &str) -> Option<Handler> {
    streams_table(name).or_else(|| descriptors(name)).or_else(|| names(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the engine does with the map of its memory: open, ask what it is
    /// on, read, close.
    #[test]
    fn the_memory_map_reads_as_a_proc_file() {
        let path = b"/proc/self/maps\0";
        let n = raw(56, [0, path.as_ptr() as u64, 0, 0, 0, 0]).unwrap().unwrap();
        let mut out = [0xffu8; 120];
        assert_eq!(raw(44, [n, out.as_mut_ptr() as u64, 0, 0, 0, 0]), Some(Ok(0)));
        assert_eq!(u64::from_le_bytes(out[..8].try_into().unwrap()), PROC_SUPER_MAGIC);
        assert_eq!(u64::from_le_bytes(out[64..72].try_into().unwrap()), 255);
        assert_eq!(out[112..], [0; 8]);
        assert_eq!(raw(57, [n, 0, 0, 0, 0, 0]), Some(Ok(0)));
        assert!(raw(44, [n, out.as_mut_ptr() as u64, 0, 0, 0, 0]).unwrap().is_err());
    }
}
