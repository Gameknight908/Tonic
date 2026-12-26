// SPDX-License-Identifier: GPL-3.0-or-later
//! Smaller POSIX functions Nightcap's Foundation asks for.

use std::ffi::{c_char, c_int, c_void, CStr};

use windows_sys::Win32::Foundation::{GetLastError, ERROR_TIMEOUT};
use windows_sys::Win32::Security::Cryptography::BCryptGenRandom;
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExA;
use windows_sys::Win32::System::Threading::{WaitOnAddress, WakeByAddressAll, WakeByAddressSingle, INFINITE};

unsafe extern "C" {
    fn _commit(fd: c_int) -> c_int;
    fn _mktime64(tm: *mut [c_int; 9]) -> i64;
    fn _mkgmtime64(tm: *mut [c_int; 9]) -> i64;
    fn _localtime64_s(out: *mut [c_int; 9], time: *const i64) -> c_int;
}

/// # Safety
/// `word` must point to four readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tonic_futex_wait(word: *const c_void, expected: u32, nanoseconds: i64) -> bool {
    // Rounded up, so that a short wait is not no wait.
    let limit = u64::try_from(nanoseconds)
        .map_or(INFINITE, |ns| ns.div_ceil(1_000_000).min(u64::from(INFINITE - 1)) as u32);
    let woken = unsafe { WaitOnAddress(word, (&raw const expected).cast(), size_of::<u32>(), limit) };
    woken != 0 || unsafe { GetLastError() } != ERROR_TIMEOUT
}

/// # Safety
/// `word` must point to four readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tonic_futex_wake(word: *const c_void, count: c_int) {
    if count == 1 {
        unsafe { WakeByAddressSingle(word) };
    } else {
        unsafe { WakeByAddressAll(word) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn fsync(fd: c_int) -> c_int {
    unsafe { _commit(fd) }
}

/// The name every Tonic user's Mac client is given, in place of the PC's.
///
/// # Safety
/// `name` must have room for `length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gethostname(name: *mut c_char, length: usize) -> c_int {
    let text = crate::private::COMPUTER.as_bytes();
    if name.is_null() || length == 0 {
        return -1;
    }
    let n = text.len().min(length - 1);
    // SAFETY: the caller's room holds `length` bytes, and `n` is less.
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), name.cast::<u8>(), n);
        name.add(n).write(0);
    }
    0
}

/// # Safety
/// `to` must have room for `length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn getrandom(to: *mut u8, length: usize, _flags: u32) -> i64 {
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), to, length as u32, 2) };
    if status == 0 { length as i64 } else { -1 }
}

/// No child processes are started on Windows yet.
#[unsafe(no_mangle)]
pub extern "C" fn waitpid(_pid: c_int, _status: *mut c_int, _options: c_int) -> c_int {
    -1
}

#[unsafe(no_mangle)]
pub extern "C" fn kill(_pid: c_int, _signal: c_int) -> c_int {
    -1
}

#[repr(C)]
pub struct StatVfs {
    fields: [u64; 11],
}

/// Reports the disk's size and free space, in 4 KiB blocks.
///
/// # Safety
/// `path` must be a string and `out` valid for writing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn statvfs(path: *const c_char, out: *mut StatVfs) -> c_int {
    const BLOCK: u64 = 4096;
    let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
    let path = unsafe { CStr::from_ptr(path) };
    if unsafe { GetDiskFreeSpaceExA(path.as_ptr().cast(), &mut available, &mut total, &mut free) } == 0 {
        return -1;
    }
    // f_bsize, f_frsize, f_blocks, f_bfree, f_bavail, f_files .. f_flag, f_namemax
    let fields = [BLOCK, BLOCK, total / BLOCK, free / BLOCK, available / BLOCK, 0, 0, 0, 0, 0, 255];
    unsafe { *out = StatVfs { fields } };
    0
}

/// Seconds east of Greenwich at the moment `when`.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_gmtoff(when: i64) -> i64 {
    let mut local = [0; 9];
    if unsafe { _localtime64_s(&mut local, &when) } != 0 {
        return 0;
    }
    unsafe { _mkgmtime64(&mut local) - when }
}

/// Windows names zones in full, not as Mac's abbreviations: left empty.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_zone(_when: i64) -> *const c_char {
    c"".as_ptr()
}

/// The "C" locale's strings, by the numbers in `langinfo.h`.
#[unsafe(no_mangle)]
pub extern "C" fn nl_langinfo(item: c_int) -> *const c_char {
    const ABDAY: [&CStr; 7] = [c"Sun", c"Mon", c"Tue", c"Wed", c"Thu", c"Fri", c"Sat"];
    const DAY: [&CStr; 7] = [c"Sunday", c"Monday", c"Tuesday", c"Wednesday", c"Thursday", c"Friday", c"Saturday"];
    const ABMON: [&CStr; 12] =
        [c"Jan", c"Feb", c"Mar", c"Apr", c"May", c"Jun", c"Jul", c"Aug", c"Sep", c"Oct", c"Nov", c"Dec"];
    const MON: [&CStr; 12] = [
        c"January", c"February", c"March", c"April", c"May", c"June", c"July", c"August", c"September", c"October",
        c"November", c"December",
    ];
    const TAIL: [&CStr; 6] = [c"AM", c"PM", c"%a %b %e %H:%M:%S %Y", c"%m/%d/%y", c"%H:%M:%S", c"%I:%M:%S %p"];
    let text = match item {
        14 => c"UTF-8",
        0x20000..0x20007 => ABDAY[item as usize - 0x20000],
        0x20007..0x2000e => DAY[item as usize - 0x20007],
        0x2000e..0x2001a => ABMON[item as usize - 0x2000e],
        0x2001a..0x20026 => MON[item as usize - 0x2001a],
        0x20026..0x2002c => TAIL[item as usize - 0x20026],
        _ => c"",
    };
    text.as_ptr()
}
