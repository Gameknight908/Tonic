// SPDX-License-Identifier: GPL-3.0-or-later
//! libm, from Rust's own.

use std::ffi::{CStr, c_void};

use super::table;

macro_rules! unary {
    ($($d:ident, $f:ident => $m:ident;)*) => {
        $(
            extern "sysv64" fn $d(x: f64) -> f64 { x.$m() }
            extern "sysv64" fn $f(x: f32) -> f32 { x.$m() }
        )*
    };
}
macro_rules! binary {
    ($($d:ident, $f:ident => $m:ident;)*) => {
        $(
            extern "sysv64" fn $d(x: f64, y: f64) -> f64 { x.$m(y) }
            extern "sysv64" fn $f(x: f32, y: f32) -> f32 { x.$m(y) }
        )*
    };
}
unary! {
    m_sin, m_sinf => sin; m_cos, m_cosf => cos; m_tan, m_tanf => tan;
    m_asin, m_asinf => asin; m_acos, m_acosf => acos; m_atan, m_atanf => atan;
    m_sinh, m_sinhf => sinh; m_cosh, m_coshf => cosh; m_tanh, m_tanhf => tanh;
    m_exp, m_expf => exp; m_exp2, m_exp2f => exp2; m_log, m_logf => ln;
    m_log2, m_log2f => log2; m_log10, m_log10f => log10; m_cbrt, m_cbrtf => cbrt;
    m_round, m_roundf => round; m_floor, m_floorf => floor; m_ceil, m_ceilf => ceil;
}
binary! { m_atan2, m_atan2f => atan2; m_pow, m_powf => powf; m_hypot, m_hypotf => hypot; }

extern "sysv64" fn m_fmod(x: f64, y: f64) -> f64 {
    x % y
}
extern "sysv64" fn m_fmodf(x: f32, y: f32) -> f32 {
    x % y
}
extern "sysv64" fn m_lround(x: f64) -> i64 {
    x.round() as i64
}
extern "sysv64" fn m_lroundf(x: f32) -> i64 {
    x.round() as i64
}
extern "sysv64" fn m_exp10(x: f64) -> f64 {
    10f64.powf(x)
}
extern "sysv64" fn m_exp10f(x: f32) -> f32 {
    10f32.powf(x)
}

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"_sin" => m_sin, c"_sinf" => m_sinf, c"_cos" => m_cos, c"_cosf" => m_cosf, c"_tan" => m_tan,
        c"_tanf" => m_tanf, c"_asin" => m_asin, c"_asinf" => m_asinf, c"_acos" => m_acos,
        c"_acosf" => m_acosf, c"_atan" => m_atan, c"_atanf" => m_atanf, c"_sinh" => m_sinh,
        c"_sinhf" => m_sinhf, c"_cosh" => m_cosh, c"_coshf" => m_coshf, c"_tanh" => m_tanh,
        c"_tanhf" => m_tanhf, c"_exp" => m_exp, c"_expf" => m_expf, c"_exp2" => m_exp2,
        c"_exp2f" => m_exp2f, c"_log" => m_log, c"_logf" => m_logf, c"_log2" => m_log2,
        c"_log2f" => m_log2f, c"_log10" => m_log10, c"_log10f" => m_log10f, c"_cbrt" => m_cbrt,
        c"_cbrtf" => m_cbrtf, c"_round" => m_round, c"_roundf" => m_roundf, c"_floor" => m_floor,
        c"_floorf" => m_floorf, c"_ceil" => m_ceil, c"_ceilf" => m_ceilf, c"_atan2" => m_atan2,
        c"_atan2f" => m_atan2f, c"_pow" => m_pow, c"_powf" => m_powf, c"_hypot" => m_hypot,
        c"_hypotf" => m_hypotf, c"_fmod" => m_fmod, c"_fmodf" => m_fmodf, c"_lround" => m_lround,
        c"_lroundf" => m_lroundf, c"_llround" => m_lround, c"_llroundf" => m_lroundf,
        c"___exp10" => m_exp10, c"___exp10f" => m_exp10f,
    }
}
