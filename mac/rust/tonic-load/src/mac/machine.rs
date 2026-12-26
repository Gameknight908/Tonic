// SPDX-License-Identifier: GPL-3.0-or-later
//! Random numbers, processor time and the two-result math calls.

use std::ffi::{CStr, c_int, c_void};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use super::table;

extern "sysv64" fn m_arc4random() -> u32 {
    let mut value = 0u32;
    unsafe {
        windows_sys::Win32::Security::Cryptography::BCryptGenRandom(
            std::ptr::null_mut(),
            (&raw mut value).cast(),
            4,
            2,
        );
    }
    value
}

static SEED: AtomicU64 = AtomicU64::new(1);
/// Darwin's `rand` covers 31 bits.
extern "sysv64" fn m_rand() -> c_int {
    let next = SEED.load(Ordering::Relaxed).wrapping_mul(6364136223846793005).wrapping_add(1);
    SEED.store(next, Ordering::Relaxed);
    (next >> 33) as c_int
}
extern "sysv64" fn m_srand(seed: u32) {
    SEED.store(seed.into(), Ordering::Relaxed);
}

/// Darwin counts `clock` in microseconds.
extern "sysv64" fn m_clock() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_micros() as u64
}

#[repr(C)]
struct Pair {
    sine: f64,
    cosine: f64,
}
#[repr(C)]
struct PairF {
    sine: f32,
    cosine: f32,
}
extern "sysv64" fn m_sincos(x: f64) -> Pair {
    let (sine, cosine) = x.sin_cos();
    Pair { sine, cosine }
}
extern "sysv64" fn m_sincosf(x: f32) -> PairF {
    let (sine, cosine) = x.sin_cos();
    PairF { sine, cosine }
}

extern "sysv64" fn m_backtrace() -> c_int {
    0
}
extern "sysv64" fn m_null() -> usize {
    0
}

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"_arc4random" => m_arc4random, c"_rand" => m_rand, c"_random" => m_rand, c"_srand" => m_srand,
        c"_clock" => m_clock, c"___sincos_stret" => m_sincos, c"___sincosf_stret" => m_sincosf,
        c"_backtrace" => m_backtrace, c"_backtrace_symbols" => m_null,
    }
}
