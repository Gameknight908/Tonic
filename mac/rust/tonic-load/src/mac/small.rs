// SPDX-License-Identifier: GPL-3.0-or-later
//! Small C library functions the client imports only in some places. A missing
//! one stops the program the first time a game reaches it: `lldiv` did.

use std::ffi::{CStr, c_char, c_int, c_void};

use super::table;

/// `ldiv_t`, `lldiv_t` and `imaxdiv_t`: on Mac all are two 64-bit numbers.
#[repr(C)]
struct Quotient {
    quot: i64,
    rem: i64,
}

extern "sysv64" fn m_lldiv(n: i64, by: i64) -> Quotient {
    Quotient { quot: n.checked_div(by).unwrap_or(0), rem: n.checked_rem(by).unwrap_or(0) }
}
extern "sysv64" fn m_llabs(x: i64) -> i64 {
    x.wrapping_abs()
}
extern "sysv64" fn m_ffs(x: c_int) -> c_int {
    if x == 0 { 0 } else { x.trailing_zeros() as c_int + 1 }
}
extern "sysv64" fn m_ffsll(x: i64) -> c_int {
    if x == 0 { 0 } else { x.trailing_zeros() as c_int + 1 }
}
extern "sysv64" fn m_fls(x: c_int) -> c_int {
    32 - x.leading_zeros() as c_int
}
extern "sysv64" fn m_flsll(x: i64) -> c_int {
    64 - x.leading_zeros() as c_int
}

extern "sysv64" fn m_stpcpy(to: *mut u8, from: *const c_char) -> *mut u8 {
    let bytes = unsafe { CStr::from_ptr(from) }.to_bytes_with_nul();
    unsafe {
        std::ptr::copy(bytes.as_ptr(), to, bytes.len());
        to.add(bytes.len() - 1)
    }
}
extern "sysv64" fn m_stpncpy(to: *mut u8, from: *const u8, n: usize) -> *mut u8 {
    let mut len = 0;
    while len < n && unsafe { *from.add(len) } != 0 {
        len += 1;
    }
    unsafe {
        std::ptr::copy(from, to, len);
        std::ptr::write_bytes(to.add(len), 0, n - len);
        to.add(len)
    }
}
extern "sysv64" fn m_strsep(text: *mut *mut u8, separators: *const c_char) -> *mut u8 {
    let start = unsafe { *text };
    if start.is_null() {
        return start;
    }
    let separators = unsafe { CStr::from_ptr(separators) }.to_bytes();
    let mut at = start;
    unsafe {
        while *at != 0 {
            if separators.contains(&*at) {
                *at = 0;
                *text = at.add(1);
                return start;
            }
            at = at.add(1);
        }
        *text = std::ptr::null_mut();
    }
    start
}
extern "sysv64" fn m_memccpy(to: *mut u8, from: *const u8, stop: c_int, n: usize) -> *mut u8 {
    for i in 0..n {
        let byte = unsafe { *from.add(i) };
        unsafe { *to.add(i) = byte };
        if byte == stop as u8 {
            return unsafe { to.add(i + 1) };
        }
    }
    std::ptr::null_mut()
}
extern "sysv64" fn m_memrchr(from: *const u8, byte: c_int, n: usize) -> *const u8 {
    (0..n).rev().map(|i| unsafe { from.add(i) }).find(|&p| unsafe { *p } == byte as u8).unwrap_or(std::ptr::null())
}
extern "sysv64" fn m_memmem(all: *const u8, len: usize, part: *const u8, part_len: usize) -> *const u8 {
    if part_len == 0 || part_len > len {
        return std::ptr::null();
    }
    let (all, part) =
        unsafe { (std::slice::from_raw_parts(all, len), std::slice::from_raw_parts(part, part_len)) };
    all.windows(part.len()).position(|w| w == part).map_or(std::ptr::null(), |i| all[i..].as_ptr())
}

// `wchar_t` is 32 bits on Mac, so Windows' own functions would not do.
extern "sysv64" fn m_wmemcpy(to: *mut u32, from: *const u32, n: usize) -> *mut u32 {
    unsafe { std::ptr::copy(from, to, n) };
    to
}
extern "sysv64" fn m_wmemset(to: *mut u32, c: u32, n: usize) -> *mut u32 {
    for i in 0..n {
        unsafe { *to.add(i) = c };
    }
    to
}

unsafe extern "C" {
    fn erf(x: f64) -> f64;
    fn erfc(x: f64) -> f64;
    fn tgamma(x: f64) -> f64;
    fn lgamma(x: f64) -> f64;
}
extern "sysv64" fn m_erf(x: f64) -> f64 {
    unsafe { erf(x) }
}
extern "sysv64" fn m_erfc(x: f64) -> f64 {
    unsafe { erfc(x) }
}
extern "sysv64" fn m_tgamma(x: f64) -> f64 {
    unsafe { tgamma(x) }
}
extern "sysv64" fn m_lgamma(x: f64) -> f64 {
    unsafe { lgamma(x) }
}
extern "sysv64" fn m_acosh(x: f64) -> f64 {
    x.acosh()
}
extern "sysv64" fn m_asinh(x: f64) -> f64 {
    x.asinh()
}
extern "sysv64" fn m_atanh(x: f64) -> f64 {
    x.atanh()
}
extern "sysv64" fn m_fma(x: f64, y: f64, z: f64) -> f64 {
    x.mul_add(y, z)
}
extern "sysv64" fn m_fmaf(x: f32, y: f32, z: f32) -> f32 {
    x.mul_add(y, z)
}
// Written so that a NaN stays one.
extern "sysv64" fn m_fdim(x: f64, y: f64) -> f64 {
    if x <= y { 0.0 } else { x - y }
}
extern "sysv64" fn m_fdimf(x: f32, y: f32) -> f32 {
    if x <= y { 0.0 } else { x - y }
}
extern "sysv64" fn m_rint(x: f64) -> f64 {
    x.round_ties_even()
}
extern "sysv64" fn m_rintf(x: f32) -> f32 {
    x.round_ties_even()
}
extern "sysv64" fn m_lrint(x: f64) -> i64 {
    x.round_ties_even() as i64
}
extern "sysv64" fn m_lrintf(x: f32) -> i64 {
    x.round_ties_even() as i64
}

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"_ldiv" => m_lldiv, c"_lldiv" => m_lldiv, c"_imaxdiv" => m_lldiv,
        c"_labs" => m_llabs, c"_llabs" => m_llabs, c"_imaxabs" => m_llabs,
        c"_ffs" => m_ffs, c"_ffsl" => m_ffsll, c"_ffsll" => m_ffsll, c"_fls" => m_fls, c"_flsl" => m_flsll,
        c"_stpcpy" => m_stpcpy, c"_stpncpy" => m_stpncpy, c"_strsep" => m_strsep,
        c"_memccpy" => m_memccpy, c"_memrchr" => m_memrchr, c"_memmem" => m_memmem,
        c"_wmemcpy" => m_wmemcpy, c"_wmemmove" => m_wmemcpy, c"_wmemset" => m_wmemset,
        c"_erf" => m_erf, c"_erfc" => m_erfc, c"_tgamma" => m_tgamma, c"_lgamma" => m_lgamma,
        c"_acosh" => m_acosh, c"_asinh" => m_asinh, c"_atanh" => m_atanh,
        c"_fma" => m_fma, c"_fmaf" => m_fmaf, c"_fdim" => m_fdim, c"_fdimf" => m_fdimf,
        c"_rint" => m_rint, c"_rintf" => m_rintf, c"_nearbyint" => m_rint, c"_nearbyintf" => m_rintf,
        c"_lrint" => m_lrint, c"_lrintf" => m_lrintf, c"_llrint" => m_lrint, c"_llrintf" => m_lrintf,
    }
}
