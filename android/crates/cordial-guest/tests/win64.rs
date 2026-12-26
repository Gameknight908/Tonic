//! `invoke_win64` against functions the compiler builds for that convention,
//! which it will do on Linux as well as on Windows.

#![cfg(all(feature = "dynarmic", target_arch = "x86_64"))]
#![allow(unsafe_code)]

use std::ffi::c_void;

use cordial_guest::{invoke_win64, Ty};

extern "win64" fn nothing() -> u64 {
    41
}

extern "win64" fn mixed(a: u64, b: f64, c: u32, d: f32, e: u64, f: f64, g: i8, h: f32, i: u64) -> u64 {
    assert_eq!((a, b, c, d), (0x1111_2222_3333_4444, 2.5, 7, -1.25));
    assert_eq!((e, f, g, h, i), (99, -8.0, -3, 0.5, 0xdead));
    a ^ 1
}

extern "win64" fn floats(a: f32, b: f32) -> f32 {
    a * b
}

#[test]
fn no_arguments() {
    // SAFETY: the signature above.
    let r = unsafe { invoke_win64(nothing as *const c_void, &[], &[]) };
    assert_eq!(r.rax, 41);
}

#[test]
fn registers_and_stack_with_integers_and_floats() {
    use Ty::*;
    let args = [U64, F64, U32, F32, U64, F64, I8, F32, U64];
    let vals = [
        0x1111_2222_3333_4444,
        2.5f64.to_bits(),
        // Junk above a narrow argument, as AAPCS64 allows.
        0xffff_ffff_0000_0007,
        u64::from((-1.25f32).to_bits()),
        99,
        (-8.0f64).to_bits(),
        0xfd,
        u64::from(0.5f32.to_bits()),
        0xdead,
    ];
    // SAFETY: the signature above.
    let r = unsafe { invoke_win64(mixed as *const c_void, &args, &vals) };
    assert_eq!(r.rax, 0x1111_2222_3333_4445);
}

#[test]
fn float_return() {
    let vals = [u64::from(3.0f32.to_bits()), u64::from(1.5f32.to_bits())];
    // SAFETY: the signature above.
    let r = unsafe { invoke_win64(floats as *const c_void, &[Ty::F32, Ty::F32], &vals) };
    assert_eq!(f32::from_bits(r.xmm0[0] as u32), 4.5);
}
