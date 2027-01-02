// SPDX-License-Identifier: GPL-3.0-or-later
//! More of Darwin's POSIX and Mach calls: folders, the environment, file
//! positions, waiting on an address and a few facts about the user.

use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use windows_sys::Win32::Foundation::{ERROR_TIMEOUT, GetLastError};
use windows_sys::Win32::Security::Cryptography::BCryptGenRandom;
use windows_sys::Win32::System::Threading::{WaitOnAddress, WakeByAddressAll, WakeByAddressSingle, INFINITE};

use super::basics::set_errno;
use super::files::{failed, host_path, keep, with_file};
use super::table;

const ENOENT: c_int = 2;
const EBADF: c_int = 9;
const EINVAL: c_int = 22;
const ETIMEDOUT: c_int = 60;

unsafe extern "C" {
    fn _putenv_s(name: *const c_char, value: *const c_char) -> c_int;
    fn _isatty(fd: c_int) -> c_int;
    fn malloc(size: usize) -> *mut c_void;
    fn strerror(error: c_int) -> *const c_char;
    fn atoll(s: *const c_char) -> i64;
    fn atof(s: *const c_char) -> f64;
    fn erff(x: f32) -> f32;
    fn erfcf(x: f32) -> f32;
    fn remainderf(x: f32, y: f32) -> f32;
    fn scalbn(x: f64, n: c_int) -> f64;
    fn scalbnf(x: f32, n: c_int) -> f32;
    fn ilogb(x: f64) -> c_int;
    fn nan(tag: *const c_char) -> f64;
    fn nanf(tag: *const c_char) -> f32;
}

/// A host path as Mac code should see it: inside `system` it starts at the root.
fn mac_path(path: &Path) -> Vec<u8> {
    let root = host_path(c"/".as_ptr());
    let text = match path.strip_prefix(&root) {
        Ok(inside) => format!("/{}", inside.display()),
        Err(_) => tonic_host::folder::guest_path(path),
    };
    text.replace('\\', "/").into_bytes()
}

/// Copies a string out, or fails when there is no room.
fn give(text: &[u8], to: *mut u8, room: usize) -> bool {
    if text.len() >= room {
        set_errno(34);
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), to, text.len());
        *to.add(text.len()) = 0;
    }
    true
}

extern "sysv64" fn m_chdir(path: *const c_char) -> c_int {
    std::env::set_current_dir(host_path(path)).map_or_else(|e| failed(&e), |()| 0)
}
/// Darwin's 64-bit `struct statfs`.
#[repr(C)]
struct StatFs {
    block: u32,
    io: i32,
    blocks: u64,
    free: u64,
    available: u64,
    files: u64,
    files_free: u64,
    id: [i32; 2],
    owner: u32,
    kind: u32,
    flags: u32,
    subkind: u32,
    type_name: [u8; 16],
    mounted_on: [u8; 1024],
    mounted_from: [u8; 1024],
    flags_more: u32,
    reserved: [u32; 7],
}
const _: () = assert!(size_of::<StatFs>() == 2168);

/// The room on the disk holding `path`, described as a Mac's own volume.
fn disk(path: &Path, out: *mut StatFs) -> c_int {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
    if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free) } == 0 {
        set_errno(ENOENT);
        return -1;
    }
    let mut info: StatFs = unsafe { std::mem::zeroed() };
    info.block = 4096;
    info.io = 1 << 20;
    (info.blocks, info.free, info.available) = (total / 4096, free / 4096, available / 4096);
    (info.files, info.files_free) = (1 << 30, 1 << 29);
    info.kind = 0x1a;
    info.type_name[..4].copy_from_slice(b"apfs");
    info.mounted_on[0] = b'/';
    info.mounted_from[..12].copy_from_slice(b"/dev/disk1s1");
    unsafe { *out = info };
    0
}
extern "sysv64" fn m_statfs(path: *const c_char, out: *mut StatFs) -> c_int {
    disk(&host_path(path), out)
}
extern "sysv64" fn m_fstatfs(fd: c_int, out: *mut StatFs) -> c_int {
    // Everything Mac code can open is on the program's own disk.
    if !super::files::is_open(fd) {
        set_errno(9);
        return -1;
    }
    disk(&std::env::current_dir().unwrap_or_default(), out)
}

extern "sysv64" fn m_getcwd(to: *mut u8, room: usize) -> *mut u8 {
    let Ok(here) = std::env::current_dir() else {
        set_errno(ENOENT);
        return std::ptr::null_mut();
    };
    let here = mac_path(&here);
    // With no buffer, one is allocated for the caller to free.
    let (to, room) = if to.is_null() {
        let room = if room == 0 { here.len() + 1 } else { room };
        (unsafe { malloc(room) }.cast::<u8>(), room)
    } else {
        (to, room)
    };
    if !to.is_null() && give(&here, to, room) { to } else { std::ptr::null_mut() }
}

extern "sysv64" fn m_setenv(name: *const c_char, value: *const c_char, overwrite: c_int) -> c_int {
    let key = unsafe { CStr::from_ptr(name) }.to_bytes();
    if key.is_empty() || key.contains(&b'=') {
        set_errno(EINVAL);
        return -1;
    }
    let exists = std::env::var_os(String::from_utf8_lossy(key).as_ref()).is_some();
    if overwrite != 0 || !exists {
        unsafe { _putenv_s(name, value) };
    }
    0
}
extern "sysv64" fn m_unsetenv(name: *const c_char) -> c_int {
    unsafe { _putenv_s(name, c"".as_ptr()) };
    0
}

extern "sysv64" fn m_isatty(fd: c_int) -> c_int {
    c_int::from((0..3).contains(&fd) && unsafe { _isatty(fd) } != 0)
}
extern "sysv64" fn m_getppid() -> c_int {
    1
}

pub(crate) extern "sysv64" fn m_pread(fd: c_int, to: *mut u8, n: usize, at: i64) -> isize {
    tonic_host::memory::touch(to, n);
    let to = unsafe { std::slice::from_raw_parts_mut(to, n) };
    with_file(fd, |f| {
        let back = f.stream_position().unwrap_or(0);
        let got = f.seek(SeekFrom::Start(at as u64)).and_then(|_| f.read(to));
        let _ = f.seek(SeekFrom::Start(back));
        got.map_or_else(|e| failed(&e) as isize, |n| n as isize)
    })
    .unwrap_or(-1)
}
extern "sysv64" fn m_pwrite(fd: c_int, from: *const u8, n: usize, at: i64) -> isize {
    tonic_host::memory::touch(from, n);
    let from = unsafe { std::slice::from_raw_parts(from, n) };
    with_file(fd, |f| {
        let back = f.stream_position().unwrap_or(0);
        let put = f.seek(SeekFrom::Start(at as u64)).and_then(|_| f.write_all(from));
        let _ = f.seek(SeekFrom::Start(back));
        put.map_or_else(|e| failed(&e) as isize, |()| n as isize)
    })
    .unwrap_or(-1)
}
extern "sysv64" fn m_truncate(path: *const c_char, length: i64) -> c_int {
    let file = std::fs::OpenOptions::new().write(true).open(host_path(path));
    file.and_then(|f| f.set_len(length as u64)).map_or_else(|e| failed(&e), |()| 0)
}

/// Replaces the template's trailing Xs and hands the path to `make`.
fn temporary(template: *mut u8, make: impl Fn(PathBuf) -> std::io::Result<c_int>) -> Option<c_int> {
    let length = unsafe { CStr::from_ptr(template.cast()) }.count_bytes();
    let text = unsafe { std::slice::from_raw_parts_mut(template, length) };
    let start = text.iter().rposition(|&c| c != b'X').map_or(0, |i| i + 1);
    if start == length {
        set_errno(EINVAL);
        return None;
    }
    for _ in 0..100 {
        let mut random = vec![0u8; length - start];
        unsafe { BCryptGenRandom(std::ptr::null_mut(), random.as_mut_ptr(), random.len() as u32, 2) };
        const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
        for (to, r) in text[start..].iter_mut().zip(random) {
            *to = LETTERS[usize::from(r) % LETTERS.len()];
        }
        match make(host_path(template.cast())) {
            Ok(made) => return Some(made),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                failed(&e);
                return None;
            }
        }
    }
    None
}
extern "sysv64" fn m_mkstemp(template: *mut u8) -> c_int {
    let open = |path| std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(path).map(keep);
    temporary(template, open).unwrap_or(-1)
}
extern "sysv64" fn m_mkdtemp(template: *mut u8) -> *mut u8 {
    let made = temporary(template, |path| std::fs::create_dir(path).map(|()| 0));
    if made.is_some() { template } else { std::ptr::null_mut() }
}

// Links, owners and times have nothing to act on here.
extern "sysv64" fn m_succeed() -> c_int {
    0
}
extern "sysv64" fn m_refuse() -> c_int {
    set_errno(EINVAL);
    -1
}

/// Darwin's `struct dirent` with 64-bit inode numbers.
#[repr(C)]
struct Dirent {
    ino: u64,
    seek: u64,
    length: u16,
    name_length: u16,
    kind: u8,
    name: [u8; 1024],
}
struct Dir {
    entries: std::vec::IntoIter<(Vec<u8>, bool)>,
    current: Dirent,
    number: u64,
}
extern "sysv64" fn m_opendir(path: *const c_char) -> *mut Dir {
    let listing = super::files::trace("opendir", path, std::fs::read_dir(host_path(path)));
    let listing = match listing {
        Ok(listing) => listing,
        Err(e) => {
            failed(&e);
            return std::ptr::null_mut();
        }
    };
    let mut entries = vec![(b".".to_vec(), true), (b"..".to_vec(), true)];
    entries.extend(listing.filter_map(Result::ok).map(|e| {
        let folder = e.file_type().is_ok_and(|t| t.is_dir());
        (e.file_name().to_string_lossy().into_owned().into_bytes(), folder)
    }));
    let current = unsafe { std::mem::zeroed() };
    Box::into_raw(Box::new(Dir { entries: entries.into_iter(), current, number: 0 }))
}
extern "sysv64" fn m_readdir(dir: *mut Dir) -> *mut Dirent {
    let dir = unsafe { &mut *dir };
    let Some((name, folder)) = dir.entries.next() else { return std::ptr::null_mut() };
    dir.number += 1;
    let length = name.len().min(1023);
    let entry = &mut dir.current;
    (entry.ino, entry.seek, entry.kind) = (dir.number, dir.number, if folder { 4 } else { 8 });
    (entry.length, entry.name_length) = (size_of::<Dirent>() as u16, length as u16);
    entry.name = [0; 1024];
    entry.name[..length].copy_from_slice(&name[..length]);
    entry
}
extern "sysv64" fn m_readdir_r(dir: *mut Dir, entry: *mut Dirent, result: *mut *mut Dirent) -> c_int {
    let next = m_readdir(dir);
    unsafe {
        if next.is_null() {
            *result = std::ptr::null_mut();
        } else {
            std::ptr::copy_nonoverlapping(next, entry, 1);
            *result = entry;
        }
    }
    0
}
extern "sysv64" fn m_closedir(dir: *mut Dir) -> c_int {
    if !dir.is_null() {
        drop(unsafe { Box::from_raw(dir) });
    }
    0
}

/// Darwin's futex, which libc++ waits on. Operations 1 and 3 compare 32 bits,
/// 5 compares 64; the timeout is in microseconds, 0 for none.
extern "sysv64" fn m_ulock_wait(operation: u32, address: *const c_void, value: u64, timeout: u32) -> c_int {
    let size = if operation & 0xff == 5 { 8 } else { 4 };
    let milliseconds = if timeout == 0 { INFINITE } else { timeout.div_ceil(1000) };
    let woken = unsafe { WaitOnAddress(address, (&raw const value).cast(), size, milliseconds) };
    if woken != 0 || unsafe { GetLastError() } != ERROR_TIMEOUT {
        return 0;
    }
    // With the no-errno flag the error comes back negated instead.
    if operation & 0x0100_0000 != 0 {
        return -ETIMEDOUT;
    }
    set_errno(ETIMEDOUT);
    -1
}
extern "sysv64" fn m_ulock_wake(operation: u32, address: *const c_void, _value: u64) -> c_int {
    if operation & 0x100 != 0 {
        unsafe { WakeByAddressAll(address) };
    } else {
        unsafe { WakeByAddressSingle(address) };
    }
    0
}

/// Like `posix_memalign` in basics.rs: `free` must take the block, so only
/// the 16 bytes the Windows heap aligns to is offered.
extern "sysv64" fn m_aligned_alloc(alignment: usize, size: usize) -> *mut c_void {
    if alignment > 16 {
        set_errno(12);
        return std::ptr::null_mut();
    }
    unsafe { malloc(size) }
}
extern "sysv64" fn m_strndup(s: *const c_char, most: usize) -> *mut u8 {
    let text = unsafe { CStr::from_ptr(s) }.to_bytes();
    let text = &text[..text.len().min(most)];
    let to = unsafe { malloc(text.len() + 1) }.cast::<u8>();
    if !to.is_null() {
        give(text, to, text.len() + 1);
    }
    to
}

/// Darwin's names for the errors this layer sets.
fn error_text(error: c_int) -> CString {
    static SHARED: [(c_int, &str); 5] = [
        (35, "Resource temporarily unavailable"),
        (45, "Operation not supported"),
        (60, "Operation timed out"),
        (61, "Connection refused"),
        (78, "Function not implemented"),
    ];
    match SHARED.iter().find(|(n, _)| *n == error) {
        Some((_, text)) => CString::new(*text).unwrap_or_default(),
        // The first 34 numbers agree between Darwin and Windows.
        None => unsafe { CStr::from_ptr(strerror(error)) }.to_owned(),
    }
}
extern "sysv64" fn m_strerror(error: c_int) -> *const c_char {
    static KEPT: Mutex<Option<HashMap<c_int, CString>>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    kept.get_or_insert_default().entry(error).or_insert_with(|| error_text(error)).as_ptr()
}
extern "sysv64" fn m_strerror_r(error: c_int, to: *mut u8, room: usize) -> c_int {
    if give(error_text(error).as_bytes(), to, room) { 0 } else { 34 }
}

extern "sysv64" fn m_atoll(s: *const c_char) -> i64 {
    unsafe { atoll(s) }
}
extern "sysv64" fn m_atof(s: *const c_char) -> f64 {
    unsafe { atof(s) }
}
extern "sysv64" fn m_erff(x: f32) -> f32 {
    unsafe { erff(x) }
}
extern "sysv64" fn m_erfcf(x: f32) -> f32 {
    unsafe { erfcf(x) }
}
extern "sysv64" fn m_remainderf(x: f32, y: f32) -> f32 {
    unsafe { remainderf(x, y) }
}
extern "sysv64" fn m_scalbn(x: f64, n: c_int) -> f64 {
    unsafe { scalbn(x, n) }
}
extern "sysv64" fn m_scalbnf(x: f32, n: c_int) -> f32 {
    unsafe { scalbnf(x, n) }
}
extern "sysv64" fn m_ilogb(x: f64) -> c_int {
    unsafe { ilogb(x) }
}
extern "sysv64" fn m_nan(tag: *const c_char) -> f64 {
    unsafe { nan(tag) }
}
extern "sysv64" fn m_nanf(tag: *const c_char) -> f32 {
    unsafe { nanf(tag) }
}
extern "sysv64" fn m_difftime(end: i64, start: i64) -> f64 {
    (end - start) as f64
}

extern "sysv64" fn m_priority_max(_policy: c_int) -> c_int {
    47
}
extern "sysv64" fn m_priority_min(_policy: c_int) -> c_int {
    15
}
/// `struct rlimit` is two 64-bit numbers. Files are RLIMIT_NOFILE, 8.
extern "sysv64" fn m_getrlimit(resource: c_int, out: *mut [u64; 2]) -> c_int {
    let limit = match resource {
        8 => 8192,
        3 => 8 << 20,
        _ => i64::MAX as u64,
    };
    unsafe { *out = [limit, limit] };
    0
}

extern "sysv64" fn m_uuid_generate(out: *mut [u8; 16]) {
    unsafe {
        BCryptGenRandom(std::ptr::null_mut(), out.cast(), 16, 2);
        (*out)[6] = (*out)[6] & 0x0f | 0x40;
        (*out)[8] = (*out)[8] & 0x3f | 0x80;
    }
}

/// Darwin's `struct passwd`.
#[repr(C)]
struct Passwd {
    name: *const c_char,
    password: *const c_char,
    uid: u32,
    gid: u32,
    change: i64,
    class: *const c_char,
    gecos: *const c_char,
    folder: *const c_char,
    shell: *const c_char,
    expire: i64,
}
// The pointers are to strings that are never changed or freed.
unsafe impl Send for Passwd {}
unsafe impl Sync for Passwd {}
fn user() -> &'static Passwd {
    static USER: std::sync::OnceLock<Passwd> = std::sync::OnceLock::new();
    USER.get_or_init(|| {
        let keep = |name: &str, otherwise: &str| {
            let value = std::env::var(name).unwrap_or_else(|_| otherwise.into()).replace('\\', "/");
            CString::new(value).unwrap_or_default().into_raw().cast_const()
        };
        let name = CString::new(tonic_host::private::USER).unwrap_or_default().into_raw().cast_const();
        Passwd {
            name,
            password: c"*".as_ptr(),
            uid: 501,
            gid: 20,
            change: 0,
            class: c"".as_ptr(),
            gecos: name,
            folder: keep("HOME", "/"),
            shell: c"/bin/sh".as_ptr(),
            expire: 0,
        }
    })
}
extern "sysv64" fn m_getpwuid(uid: u32) -> *const Passwd {
    if uid == 501 { user() } else { std::ptr::null() }
}
extern "sysv64" fn m_getpwuid_r(
    uid: u32,
    out: *mut Passwd,
    _buffer: *mut u8,
    _room: usize,
    result: *mut *mut Passwd,
) -> c_int {
    if uid != 501 {
        unsafe { *result = std::ptr::null_mut() };
        return ENOENT;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(user(), out, 1);
        *result = out;
    }
    0
}

extern "sysv64" fn m_dup_fails(_fd: c_int) -> c_int {
    set_errno(EBADF);
    -1
}

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"_statfs$INODE64" => m_statfs, c"_fstatfs$INODE64" => m_fstatfs, c"_chdir" => m_chdir, c"_getcwd" => m_getcwd, c"_setenv" => m_setenv, c"_unsetenv" => m_unsetenv,
        c"_isatty" => m_isatty, c"_getppid" => m_getppid, c"_pread" => m_pread, c"_pwrite" => m_pwrite,
        c"_truncate" => m_truncate, c"_mkstemp" => m_mkstemp, c"_mkdtemp" => m_mkdtemp,
        c"_chown" => m_succeed, c"_fchown" => m_succeed, c"_lchown" => m_succeed, c"_utime" => m_succeed,
        c"_utimes" => m_succeed, c"_futimes" => m_succeed, c"_lutimes" => m_succeed, c"_fchmodat" => m_succeed,
        c"_msync" => m_succeed, c"_munlock" => m_succeed, c"_os_release" => m_succeed,
        c"_setpriority" => m_succeed, c"_getpriority" => m_succeed, c"_setrlimit" => m_succeed,
        c"_link" => m_refuse, c"_symlink" => m_refuse, c"_readlink" => m_refuse, c"_dup2" => m_dup_fails,
        c"_opendir$INODE64" => m_opendir, c"_readdir$INODE64" => m_readdir,
        c"_readdir_r$INODE64" => m_readdir_r, c"_closedir" => m_closedir,
        c"___ulock_wait" => m_ulock_wait, c"___ulock_wake" => m_ulock_wake,
        c"_aligned_alloc" => m_aligned_alloc, c"_strndup" => m_strndup,
        c"_strerror" => m_strerror, c"_strerror_r" => m_strerror_r, c"_atol" => m_atoll, c"_atoll" => m_atoll,
        c"_atof" => m_atof, c"_erff" => m_erff, c"_erfcf" => m_erfcf, c"_remainderf" => m_remainderf,
        c"_scalbn" => m_scalbn, c"_scalbnf" => m_scalbnf, c"_ilogb" => m_ilogb, c"_nan" => m_nan,
        c"_nanf" => m_nanf, c"_difftime" => m_difftime,
        c"_sched_get_priority_max" => m_priority_max, c"_sched_get_priority_min" => m_priority_min,
        c"_getrlimit" => m_getrlimit, c"_uuid_generate" => m_uuid_generate,
        c"_getpwuid" => m_getpwuid, c"_getpwuid_r" => m_getpwuid_r,
    }
}
