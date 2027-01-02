// SPDX-License-Identifier: GPL-3.0-or-later
//! Files, directories and calendar time. A Mac path from the root (`/tmp/x`)
//! is kept under `system` in the account's folder; Windows paths pass through.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::fs::{File, Metadata, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use tonic_host::report::{debugging, log};
use tonic_host::strftime;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, GetFileInformationByHandle,
};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::UNIX_EPOCH;

use super::basics::set_errno;
use super::kqueue::{self, Queue};
use super::table;
use tonic_host::folder::Folder;

fn own_folder() -> &'static Folder {
    static FOLDER: LazyLock<Folder> = LazyLock::new(|| {
        Folder::of_program()
            .unwrap_or_else(|_| Folder { root: PathBuf::new(), data: PathBuf::from("data"), account: PathBuf::from("data") })
    });
    &FOLDER
}

/// Whether `path` is one of Tonic's folders, or in one.
fn in_own_folder(path: &str) -> bool {
    static GUEST: LazyLock<[String; 3]> = LazyLock::new(|| {
        let own = own_folder();
        [&own.root, &own.data, &own.account].map(|f| tonic_host::folder::guest_path(f))
    });
    GUEST.iter().filter(|own| !own.is_empty()).any(|own| {
        path.as_bytes().get(..own.len()).is_some_and(|start| start.eq_ignore_ascii_case(own.as_bytes()))
            && matches!(path.as_bytes().get(own.len()), None | Some(b'/'))
    })
}

/// Where to read `path` from: the player's mod of it, if there is one.
fn read_path(path: *const c_char) -> PathBuf {
    let text = unsafe { CStr::from_ptr(path) }.to_string_lossy();
    crate::mods::in_place_of(&text).unwrap_or_else(|| host_path(path))
}

pub(crate) fn host_path(path: *const c_char) -> PathBuf {
    let path = unsafe { CStr::from_ptr(path) }.to_string_lossy();
    match path.as_ref() {
        "/dev/null" => PathBuf::from("NUL"),
        // Tonic's own folders are real; other rooted paths are the Mac's.
        p if p.starts_with('/') && !in_own_folder(p) => own_folder().account.join("system").join(p.trim_start_matches('/')),
        p => PathBuf::from(p),
    }
}

/// While debugging, says which paths Mac code asks for and how it went.
pub(crate) fn trace<T, E: std::fmt::Display>(call: &str, path: *const c_char, result: Result<T, E>) -> Result<T, E> {
    if debugging() {
        let path = unsafe { CStr::from_ptr(path) }.to_string_lossy();
        match &result {
            Ok(_) => log(call, format_args!("{path}")),
            Err(e) => log(call, format_args!("{path}: {e}")),
        }
    }
    result
}

pub(crate) fn failed(error: &std::io::Error) -> c_int {
    use std::io::ErrorKind::*;
    set_errno(match error.kind() {
        NotFound => 2,
        PermissionDenied => 13,
        AlreadyExists => 17,
        _ => 5,
    });
    -1
}

// Descriptors 0 to 2 are the standard streams; files start above them.
pub(crate) enum Handle {
    File(File),
    Socket { socket: usize, nonblocking: bool },
    Queue(Arc<Queue>),
    /// /dev/random and /dev/urandom.
    Random,
}
static OPEN: Mutex<Vec<Option<Handle>>> = Mutex::new(Vec::new());
const FIRST: c_int = 3;

/// The slot a descriptor names, if it is open.
fn slot(open: &mut [Option<Handle>], fd: c_int) -> Option<&mut Option<Handle>> {
    usize::try_from(fd - FIRST).ok().and_then(|i| open.get_mut(i)).filter(|s| s.is_some())
}

pub(crate) fn with_file<T>(fd: c_int, run: impl FnOnce(&mut File) -> T) -> Option<T> {
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    let found = match slot(&mut open, fd) {
        Some(Some(Handle::File(file))) => Some(run(file)),
        _ => None,
    };
    if found.is_none() {
        set_errno(9);
    }
    found
}

/// The socket a descriptor names and whether it is non-blocking. The table is
/// not held while the caller uses it, so that a waiting read blocks no one.
pub(crate) fn socket_of(fd: c_int) -> Option<(usize, bool)> {
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    match slot(&mut open, fd) {
        Some(Some(Handle::Socket { socket, nonblocking })) => Some((*socket, *nonblocking)),
        _ => None,
    }
}

/// Non-blocking belongs to the socket, so every descriptor of it learns it.
pub(crate) fn note_nonblocking(fd: c_int, on: bool) {
    let Some((socket, _)) = socket_of(fd) else { return };
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    for handle in open.iter_mut().flatten() {
        if let Handle::Socket { socket: s, nonblocking } = handle
            && *s == socket
        {
            *nonblocking = on;
        }
    }
}

pub(crate) fn handle_queue(fd: c_int) -> Option<Arc<Queue>> {
    match slot(&mut OPEN.lock().unwrap_or_else(|e| e.into_inner()), fd) {
        Some(Some(Handle::Queue(queue))) => Some(queue.clone()),
        _ => None,
    }
}

/// Another descriptor for a socket or a kqueue; files cannot be shared yet.
pub(crate) fn duplicate(fd: c_int) -> c_int {
    let copy = match slot(&mut OPEN.lock().unwrap_or_else(|e| e.into_inner()), fd) {
        Some(Some(Handle::Socket { socket, nonblocking })) => {
            Some(Handle::Socket { socket: *socket, nonblocking: *nonblocking })
        }
        Some(Some(Handle::Queue(queue))) => Some(Handle::Queue(queue.clone())),
        _ => None,
    };
    match copy {
        Some(handle) => keep_handle(handle),
        None => {
            set_errno(22);
            -1
        }
    }
}

fn is_random(fd: c_int) -> bool {
    matches!(slot(&mut OPEN.lock().unwrap_or_else(|e| e.into_inner()), fd), Some(Some(Handle::Random)))
}

pub(crate) fn is_open(fd: c_int) -> bool {
    (0..FIRST).contains(&fd) || slot(&mut OPEN.lock().unwrap_or_else(|e| e.into_inner()), fd).is_some()
}

pub(crate) fn keep(file: File) -> c_int {
    keep_handle(Handle::File(file))
}

pub(crate) fn keep_handle(handle: Handle) -> c_int {
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    let at = open.iter().position(Option::is_none).unwrap_or_else(|| {
        open.push(None);
        open.len() - 1
    });
    open[at] = Some(handle);
    FIRST + at as c_int
}

extern "sysv64" fn m_open(path: *const c_char, flags: c_int) -> c_int {
    let access = flags & 3;
    let mut options = OpenOptions::new();
    options
        .read(access != 1)
        .write(access != 0)
        .append(flags & 8 != 0)
        .truncate(flags & 0x400 != 0)
        .create(flags & 0x200 != 0 && access != 0)
        .create_new(flags & 0x800 != 0 && flags & 0x200 != 0);
    if matches!(unsafe { CStr::from_ptr(path) }.to_bytes(), b"/dev/random" | b"/dev/urandom") {
        return keep_handle(Handle::Random);
    }
    // Mac code opens folders to flush them; Windows needs to be told.
    if access == 0 {
        options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    // Only a file opened to be read can be one of the player's.
    let host = if access == 0 && flags & 0x600 == 0 { read_path(path) } else { host_path(path) };
    match trace("open", path, options.open(host)) {
        Ok(file) => keep(file),
        Err(e) => failed(&e),
    }
}
extern "sysv64" fn m_close(fd: c_int) -> c_int {
    if fd < FIRST {
        return 0;
    }
    let (taken, shared) = {
        let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        let taken = slot(&mut open, fd).and_then(Option::take);
        // Whether another descriptor still names the same socket or kqueue.
        let shared = open.iter().flatten().any(|other| match (&taken, other) {
            (Some(Handle::Socket { socket: a, .. }), Handle::Socket { socket: b, .. }) => a == b,
            (Some(Handle::Queue(a)), Handle::Queue(b)) => Arc::ptr_eq(a, b),
            _ => false,
        });
        (taken, shared)
    };
    if taken.is_some() {
        kqueue::forget(fd);
    }
    match taken {
        Some(Handle::Socket { socket, .. }) => {
            if !shared {
                super::net::close(socket);
            }
            0
        }
        Some(Handle::Queue(queue)) => {
            if !shared {
                queue.close();
            }
            0
        }
        Some(Handle::File(_) | Handle::Random) => 0,
        None => {
            set_errno(9);
            -1
        }
    }
}
extern "sysv64" fn m_read(fd: c_int, to: *mut u8, n: usize) -> isize {
    tonic_host::memory::touch(to, n);
    if let Some((socket, _)) = socket_of(fd) {
        let got = super::net::receive(socket, to, n);
        kqueue::rearm(fd, kqueue::READ);
        return got;
    }
    if is_random(fd) {
        let n = n.min(1 << 20);
        return unsafe { tonic_host::posix::getrandom(to, n, 0) } as isize;
    }
    let to = unsafe { std::slice::from_raw_parts_mut(to, n) };
    with_file(fd, |f| f.read(to).map_or_else(|e| failed(&e) as isize, |n| n as isize)).unwrap_or(-1)
}
pub(crate) fn read_descriptor(fd: c_int, to: *mut u8, n: usize) -> isize {
    m_read(fd, to, n)
}
pub(crate) fn sync_descriptor(fd: c_int) -> c_int {
    m_fsync(fd)
}
extern "sysv64" fn m_lseek(fd: c_int, offset: i64, whence: c_int) -> i64 {
    let from = match whence {
        0 => SeekFrom::Start(offset as u64),
        1 => SeekFrom::Current(offset),
        _ => SeekFrom::End(offset),
    };
    with_file(fd, |f| f.seek(from).map_or_else(|e| i64::from(failed(&e)), |p| p as i64)).unwrap_or(-1)
}
extern "sysv64" fn m_ftruncate(fd: c_int, length: i64) -> c_int {
    with_file(fd, |f| f.set_len(length as u64).map_or_else(|e| failed(&e), |()| 0)).unwrap_or(-1)
}
extern "sysv64" fn m_fsync(fd: c_int) -> c_int {
    // Windows refuses to flush what is open only for reading, a folder above
    // all; there is nothing of this descriptor's to lose.
    with_file(fd, |f| match f.sync_all() {
        Err(e) if e.kind() != std::io::ErrorKind::PermissionDenied => failed(&e),
        _ => 0,
    })
    .unwrap_or(-1)
}

/// Darwin's 64-bit `struct stat`.
#[repr(C)]
struct Stat {
    dev: i32,
    mode: u16,
    nlink: u16,
    ino: u64,
    uid: u32,
    gid: u32,
    rdev: i32,
    times: [[i64; 2]; 4],
    size: i64,
    blocks: i64,
    blksize: i32,
    flags: u32,
    generation: u32,
    spare: i32,
    spare2: [i64; 2],
}

/// What tells one file from another: its volume and number on it. SQLite, for
/// one, takes files with the same pair to be the same file and shares locks.
fn identity(file: &File) -> (i32, u64) {
    let mut about: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut about) } == 0 {
        return (0, 0);
    }
    let number = u64::from(about.nFileIndexHigh) << 32 | u64::from(about.nFileIndexLow);
    (about.dwVolumeSerialNumber as i32, number)
}

/// `identity` of a path, which may be a folder.
fn identity_at(path: &std::path::Path) -> (i32, u64) {
    let opened = OpenOptions::new().access_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path);
    opened.map_or((0, 0), |f| identity(&f))
}

fn describe(data: &Metadata, (volume, number): (i32, u64), out: *mut Stat) -> c_int {
    let time = |t: std::io::Result<std::time::SystemTime>| {
        let since = t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
        [since.as_secs() as i64, i64::from(since.subsec_nanos())]
    };
    let mut stat: Stat = unsafe { std::mem::zeroed() };
    (stat.dev, stat.ino) = (volume, number);
    stat.mode = if data.is_dir() { 0o040_755 } else { 0o100_644 };
    stat.nlink = 1;
    stat.uid = 501;
    stat.gid = 501;
    stat.times = [time(data.accessed()), time(data.modified()), time(data.modified()), time(data.created())];
    stat.size = data.len() as i64;
    stat.blocks = data.len().div_ceil(512) as i64;
    stat.blksize = 4096;
    unsafe { *out = stat };
    0
}
extern "sysv64" fn m_stat(path: *const c_char, out: *mut Stat) -> c_int {
    let host = read_path(path);
    trace("stat", path, std::fs::metadata(&host)).map_or_else(|e| failed(&e), |m| describe(&m, identity_at(&host), out))
}
extern "sysv64" fn m_fstat(fd: c_int, out: *mut Stat) -> c_int {
    // Roblox's random numbers (libsodium) use the device only if it is one.
    if is_random(fd) {
        let mut stat: Stat = unsafe { std::mem::zeroed() };
        stat.mode = 0o020_666;
        stat.nlink = 1;
        unsafe { *out = stat };
        return 0;
    }
    with_file(fd, |f| f.metadata().map_or_else(|e| failed(&e), |m| describe(&m, identity(f), out))).unwrap_or(-1)
}
extern "sysv64" fn m_access(path: *const c_char, _mode: c_int) -> c_int {
    trace("access", path, std::fs::metadata(read_path(path))).map_or_else(|e| failed(&e), |_| 0)
}
extern "sysv64" fn m_mkdir(path: *const c_char, _mode: c_int) -> c_int {
    trace("mkdir", path, std::fs::create_dir(host_path(path))).map_or_else(|e| failed(&e), |()| 0)
}
extern "sysv64" fn m_rmdir(path: *const c_char) -> c_int {
    std::fs::remove_dir(host_path(path)).map_or_else(|e| failed(&e), |()| 0)
}
extern "sysv64" fn m_unlink(path: *const c_char) -> c_int {
    std::fs::remove_file(host_path(path)).map_or_else(|e| failed(&e), |()| 0)
}
extern "sysv64" fn m_rename(from: *const c_char, to: *const c_char) -> c_int {
    std::fs::rename(host_path(from), host_path(to)).map_or_else(|e| failed(&e), |()| 0)
}

// Streams other than the standard three are a descriptor in a box.
struct Stream {
    fd: c_int,
    end: bool,
}
fn stream<'a>(p: usize) -> Option<&'a mut Stream> {
    if p == 0 || super::stdio::is_standard(p) { None } else { Some(unsafe { &mut *(p as *mut Stream) }) }
}

extern "sysv64" fn m_fopen(path: *const c_char, mode: *const c_char) -> usize {
    let mode = unsafe { CStr::from_ptr(mode) }.to_bytes();
    let update = mode.contains(&b'+');
    let flags = match mode.first() {
        Some(b'w') => 0x200 | 0x400 | if update { 2 } else { 1 },
        Some(b'a') => 0x200 | 8 | if update { 2 } else { 1 },
        _ => {
            if update {
                2
            } else {
                0
            }
        }
    };
    let fd = m_open(path, flags);
    if fd < 0 { 0 } else { Box::into_raw(Box::new(Stream { fd, end: false })) as usize }
}
extern "sysv64" fn m_fclose(p: usize) -> c_int {
    if stream(p).is_none() {
        return 0;
    }
    let owned = unsafe { Box::from_raw(p as *mut Stream) };
    m_close(owned.fd)
}
extern "sysv64" fn m_fread(to: *mut u8, size: usize, count: usize, p: usize) -> usize {
    let Some(s) = stream(p) else { return 0 };
    let wanted = size.saturating_mul(count);
    let mut got = 0;
    while got < wanted {
        let n = m_read(s.fd, unsafe { to.add(got) }, wanted - got);
        if n <= 0 {
            s.end = n == 0;
            break;
        }
        got += n as usize;
    }
    got.checked_div(size).unwrap_or(0)
}
extern "sysv64" fn m_fgetc(p: usize) -> c_int {
    let mut byte = 0u8;
    if m_fread(&mut byte, 1, 1, p) == 1 { byte.into() } else { -1 }
}
extern "sysv64" fn m_fgets(to: *mut u8, room: c_int, p: usize) -> *mut u8 {
    let mut n = 0;
    while n + 1 < room as usize {
        let c = m_fgetc(p);
        if c < 0 {
            break;
        }
        unsafe { *to.add(n) = c as u8 };
        n += 1;
        if c == c_int::from(b'\n') {
            break;
        }
    }
    if n == 0 {
        return std::ptr::null_mut();
    }
    unsafe { *to.add(n) = 0 };
    to
}
pub(crate) fn stream_write(p: usize, text: &[u8]) -> c_int {
    let Some(s) = stream(p) else { return -1 };
    with_file(s.fd, |f| f.write_all(text).map_or_else(|e| failed(&e), |()| text.len() as c_int)).unwrap_or(-1)
}
extern "sysv64" fn m_fseek(p: usize, offset: i64, whence: c_int) -> c_int {
    let Some(s) = stream(p) else { return -1 };
    s.end = false;
    if m_lseek(s.fd, offset, whence) < 0 { -1 } else { 0 }
}
extern "sysv64" fn m_ftell(p: usize) -> i64 {
    stream(p).map_or(-1, |s| m_lseek(s.fd, 0, 1))
}
extern "sysv64" fn m_rewind(p: usize) {
    m_fseek(p, 0, 0);
}
extern "sysv64" fn m_feof(p: usize) -> c_int {
    stream(p).map_or(0, |s| c_int::from(s.end))
}
extern "sysv64" fn m_fileno(p: usize) -> c_int {
    stream(p).map_or_else(|| super::stdio::standard_number(p), |s| s.fd)
}
extern "sysv64" fn m_zero() -> c_int {
    0
}

/// Darwin's `struct tm`: the Windows one, then the zone's offset and name.
#[repr(C)]
struct Tm {
    fields: [c_int; 9],
    offset: i64,
    zone: *const c_char,
}
unsafe extern "C" {
    fn _gmtime64_s(out: *mut [c_int; 9], time: *const i64) -> c_int;
    fn _localtime64_s(out: *mut [c_int; 9], time: *const i64) -> c_int;
    fn _mkgmtime64(tm: *mut [c_int; 9]) -> i64;
    fn _mktime64(tm: *mut [c_int; 9]) -> i64;
}
extern "sysv64" fn m_gmtime_r(time: *const i64, out: *mut Tm) -> *mut Tm {
    unsafe {
        if _gmtime64_s(&mut (*out).fields, time) != 0 {
            return std::ptr::null_mut();
        }
        (*out).offset = 0;
        (*out).zone = c"UTC".as_ptr();
    }
    out
}
extern "sysv64" fn m_localtime_r(time: *const i64, out: *mut Tm) -> *mut Tm {
    unsafe {
        if _localtime64_s(&mut (*out).fields, time) != 0 {
            return std::ptr::null_mut();
        }
        let mut copy = (*out).fields;
        (*out).offset = _mkgmtime64(&mut copy) - *time;
        (*out).zone = c"".as_ptr();
    }
    out
}
thread_local!(static SHARED_TM: std::cell::UnsafeCell<[u8; 56]> = const { std::cell::UnsafeCell::new([0; 56]) });
extern "sysv64" fn m_gmtime(time: *const i64) -> *mut Tm {
    m_gmtime_r(time, SHARED_TM.with(|t| t.get().cast()))
}
extern "sysv64" fn m_localtime(time: *const i64) -> *mut Tm {
    m_localtime_r(time, SHARED_TM.with(|t| t.get().cast()))
}
extern "sysv64" fn m_mktime(tm: *mut Tm) -> i64 {
    unsafe { _mktime64(&mut (*tm).fields) }
}
extern "sysv64" fn m_strftime(to: *mut u8, room: usize, format: *const c_char, tm: *const Tm) -> usize {
    let tm = unsafe { &*tm };
    let [second, minute, hour, day, month, year_since_1900, weekday, year_day, _] = tm.fields;
    let zone = if tm.zone.is_null() { "".into() } else { unsafe { CStr::from_ptr(tm.zone) }.to_string_lossy() };
    let time = strftime::Time {
        second, minute, hour, day, month, year_since_1900, weekday, year_day,
        offset: tm.offset,
        zone: &zone,
    };
    let text = strftime::format(unsafe { CStr::from_ptr(format) }.to_bytes(), &time);
    // 0, and nothing promised about `to`, when the text and its NUL do not fit.
    if text.len() >= room {
        return 0;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), to, text.len());
        *to.add(text.len()) = 0;
    }
    text.len()
}

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    // Folders a Mac program expects to exist.
    let _ = std::fs::create_dir_all(host_path(c"/tmp".as_ptr()));
    table! {
        c"_open" => m_open, c"_close" => m_close, c"_close$NOCANCEL" => m_close, c"_read" => m_read,
        c"_lseek" => m_lseek, c"_ftruncate" => m_ftruncate, c"_fsync" => m_fsync,
        c"_stat$INODE64" => m_stat, c"_lstat$INODE64" => m_stat, c"_fstat$INODE64" => m_fstat,
        c"_access" => m_access, c"_mkdir" => m_mkdir, c"_rmdir" => m_rmdir, c"_unlink" => m_unlink,
        c"_remove" => m_unlink, c"_rename" => m_rename, c"_chmod" => m_zero, c"_fchmod" => m_zero,
        c"_fopen" => m_fopen, c"_fopen$DARWIN_EXTSN" => m_fopen, c"_fclose" => m_fclose, c"_fread" => m_fread,
        c"_fgetc" => m_fgetc, c"_getc" => m_fgetc, c"_fgets" => m_fgets, c"_fseek" => m_fseek,
        c"_fseeko" => m_fseek, c"_ftell" => m_ftell, c"_ftello" => m_ftell, c"_rewind" => m_rewind,
        c"_feof" => m_feof, c"_ferror" => m_zero, c"_clearerr" => m_zero, c"_fileno" => m_fileno,
        c"_setvbuf" => m_zero, c"_setbuf" => m_zero, c"_flock" => m_zero, c"_gmtime" => m_gmtime,
        c"_gmtime_r" => m_gmtime_r, c"_localtime" => m_localtime, c"_localtime_r" => m_localtime_r,
        c"_mktime" => m_mktime, c"_strftime" => m_strftime,
    }
}
