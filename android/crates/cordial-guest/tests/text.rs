//! `strlen`, `strcmp` and `strncmp` as guest code (`string.rs`), checked
//! through the translator against plain Rust, including strings that end at
//! the last byte of readable memory.
#![cfg(all(feature = "dynarmic", target_arch = "x86_64", unix))]
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::Arc;

use cordial_guest::{guest_call, Options, Runtime};

extern "C" {
    fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, offset: i64) -> *mut c_void;
    fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
}

/// Two readable pages with an unreadable one after them.
fn pages() -> &'static mut [u8] {
    // SAFETY: a new private anonymous mapping, whose last page is closed off.
    unsafe {
        let p = mmap(std::ptr::null_mut(), 3 * 4096, 3, 0x22, -1, 0);
        assert_ne!(p as isize, -1);
        assert_eq!(mprotect(p.byte_add(2 * 4096), 4096, 0), 0);
        std::slice::from_raw_parts_mut(p.cast(), 2 * 4096)
    }
}

fn call(rt: &Arc<Runtime>, f: u64, args: &[u64]) -> u64 {
    let before = rt.svc_calls();
    let r = guest_call(rt, f, args, &[]).expect("returned").x0;
    assert_eq!(rt.svc_calls(), before, "left the translator");
    r
}

/// Writes `bytes` and a NUL so that the NUL is `gap` bytes short of the end.
fn place(at: &mut [u8], bytes: &[u8], gap: usize) -> u64 {
    let start = at.len() - gap - bytes.len() - 1;
    at[start..start + bytes.len()].copy_from_slice(bytes);
    at[start + bytes.len()] = 0;
    at[start..].as_ptr() as u64
}

fn text(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i % 251 + 1) as u8).collect()
}

#[test]
fn strlen_at_every_length_and_distance_from_the_end() {
    let rt = Runtime::new(Options::default());
    let f = rt.text_function("strlen").unwrap();
    let at = pages();
    for n in 0..100 {
        for gap in 0..40 {
            at.fill(0x55);
            let s = place(at, &text(n), gap);
            assert_eq!(call(&rt, f, &[s]), n as u64, "n={n} gap={gap}");
        }
    }
    let s = place(at, &text(6000), 0);
    assert_eq!(call(&rt, f, &[s]), 6000);
}

#[test]
fn strcmp_and_strncmp_match_at_every_difference() {
    let rt = Runtime::new(Options::default());
    let cmp = rt.text_function("strcmp").unwrap();
    let ncmp = rt.text_function("strncmp").unwrap();
    let (first, second) = (pages(), pages());
    let sign = |r: u64| (r as i32).signum();
    for n in [0usize, 1, 7, 15, 16, 17, 31, 32, 33, 70] {
        for gap in [0usize, 1, 3, 15, 16, 17, 40] {
            for other_gap in [0usize, 2, 16, 200] {
                let a = text(n);
                // Equal, one byte differing at each place, and one cut short.
                let mut others = vec![a.clone(), a[..n / 2].to_vec()];
                for i in 0..n {
                    for v in [1u8, 0xf0] {
                        let mut b = a.clone();
                        b[i] = v;
                        others.push(b);
                    }
                }
                for b in others {
                    first.fill(0x55);
                    second.fill(0x66);
                    let pa = place(first, &a, gap);
                    let pb = place(second, &b, other_gap);
                    let ends = |s: &[u8]| s.iter().copied().chain([0]).collect::<Vec<u8>>();
                    let (x, y) = (ends(&a), ends(&b));
                    let want = |m: usize| x.iter().take(m).cmp(y.iter().take(m)) as i32;
                    assert_eq!(sign(call(&rt, cmp, &[pa, pb])), want(usize::MAX), "n={n} gap={gap} {b:?}");
                    for m in [0, 1, n / 2, n.saturating_sub(1), n, n + 1, 1000] {
                        assert_eq!(sign(call(&rt, ncmp, &[pa, pb, m as u64])), want(m), "n={n} m={m} gap={gap} {b:?}");
                    }
                }
            }
        }
    }
}
