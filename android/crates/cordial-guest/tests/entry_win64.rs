//! A `win64` caller reaching arm64 code, as libjnivm does on Windows when it
//! calls a native the engine registered.

#![cfg(all(feature = "dynarmic", target_arch = "x86_64"))]
#![allow(unsafe_code)]

use cordial_guest::{host_entry, host_entry_win64, Mapping, Options, Ret, Runtime, Ty};

/// `x0 = x0 + 10*x1 + ... ` over the eight argument registers and two stack
/// words, so a swapped or missing argument changes the answer.
const WEIGH: [u32; 24] = [
    0xd2800149, // mov  x9, #10
    0xf94007ea, // ldr  x10, [sp, #8]
    0xf94003eb, // ldr  x11, [sp]
    0x9b092d4a, // madd x10, x10, x9, x11
    0x9b091d4a, // madd x10, x10, x9, x7
    0x9b09194a, // madd x10, x10, x9, x6
    0x9b09154a, // madd x10, x10, x9, x5
    0x9b09114a, // madd x10, x10, x9, x4
    0x9b090d4a, // madd x10, x10, x9, x3
    0x9b09094a, // madd x10, x10, x9, x2
    0x9b09054a, // madd x10, x10, x9, x1
    0x9b090140, // madd x0, x10, x9, x0
    0xd65f03c0, // ret
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// `d0 = d0 * d1 + x0`.
const FUSE: [u32; 4] = [
    0x9e620002, // scvtf d2, x0
    0x1f410800, // fmadd d0, d0, d1, d2
    0xd65f03c0, // ret
    0,
];

fn code(words: &[u32]) -> (Mapping, u64) {
    let m = Mapping::new(4096);
    // SAFETY: a fresh writable page.
    unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), m.addr() as *mut u32, words.len()) };
    let a = m.addr();
    (m, a)
}

#[test]
fn integers_beyond_the_registers() {
    let rt = Runtime::new(Options::default());
    let (_m, pc) = code(&WEIGH);
    let args = vec![Ty::U64; 10];
    let entry = host_entry_win64(&rt, "weigh", pc, args.clone(), Ret::Int(Ty::U64), None).unwrap();
    type Ten = extern "win64" fn(u64, u64, u64, u64, u64, u64, u64, u64, u64, u64) -> u64;
    // SAFETY: the entry was made for this signature.
    let f: Ten = unsafe { std::mem::transmute(entry) };
    assert_eq!(f(0, 1, 2, 3, 4, 5, 6, 7, 8, 9), 9_876_543_210);

    // A System V entry made afterwards still works beside it.
    let entry = host_entry(&rt, "weigh", pc, args, Ret::Int(Ty::U64), None).unwrap();
    type Same = extern "sysv64" fn(u64, u64, u64, u64, u64, u64, u64, u64, u64, u64) -> u64;
    // SAFETY: as above.
    let f: Same = unsafe { std::mem::transmute(entry) };
    assert_eq!(f(0, 1, 2, 3, 4, 5, 6, 7, 8, 9), 9_876_543_210);
}

#[test]
fn floats_by_position() {
    let rt = Runtime::new(Options::default());
    let (_m, pc) = code(&FUSE);
    let entry = host_entry_win64(&rt, "fuse", pc, vec![Ty::U64, Ty::F64, Ty::F64], Ret::F64, None).unwrap();
    // SAFETY: the entry was made for this signature.
    let f: extern "win64" fn(u64, f64, f64) -> f64 = unsafe { std::mem::transmute(entry) };
    assert_eq!(f(7, 2.5, 4.0), 17.0);
}
