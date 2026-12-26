//! The arm64 loader against objects built by `fixtures/build.sh`.

#![allow(unsafe_code)]

use cordial_win::elf::{load, Image, LoadError, RelocCounts};
use cordial_win::mem::{Arena, PROT_EXEC, PROT_READ, PROT_WRITE};
use std::collections::BTreeMap;

const PLAIN: &[u8] = include_bytes!("fixtures/plain.so");
const RELR: &[u8] = include_bytes!("fixtures/relr.so");
const ANDROID: &[u8] = include_bytes!("fixtures/android.so");
const ANDROID_RELR: &[u8] = include_bytes!("fixtures/android-relr.so");

const IMPORTS: [(&str, u64); 4] =
    [("host_add", 0x1111_0000), ("host_log", 0x2222_0000), ("host_value", 0x3333_0000), ("unused", 0)];

fn resolver(name: &str) -> Option<u64> {
    IMPORTS.iter().find(|i| i.0 == name).map(|i| i.1)
}

fn read(image: &Image, symbol: &str, index: usize) -> u64 {
    let addr = image.exports[symbol] as usize + index * 8;
    assert!(addr >= image.start && addr + 8 <= image.start + image.len);
    // SAFETY: inside the loaded, readable image.
    unsafe { std::ptr::read_unaligned(addr as *const u64) }
}

/// Every relocated word, expressed relative to the image so loads at different
/// addresses compare equal.
fn check(file: &[u8], relr: bool) -> (RelocCounts, BTreeMap<String, u64>) {
    let mut arena = Arena::new(1 << 24).unwrap();
    let image = load(file, &mut arena, &mut resolver).unwrap();
    let exported = |n: &str| image.exports[n];
    let inside = |v: u64| v >= image.start as u64 && v < (image.start + image.len) as u64;

    let ptr = |v: u64| {
        assert!(inside(v), "{v:#x} is outside the image");
        // SAFETY: just checked.
        unsafe { std::ptr::read_unaligned(v as *const i32) }
    };
    assert_eq!([0, 1, 2, 3].map(|i| ptr(read(&image, "table", i))), [1, 2, 3, 4]);
    assert_eq!(ptr(read(&image, "mutable_table", 0)), 1);
    assert_eq!(ptr(read(&image, "mutable_table", 1)), 2);
    assert_eq!(read(&image, "mutable_table", 2), 0);
    assert_eq!(ptr(read(&image, "mutable_table", 69)), 4);
    assert_eq!(read(&image, "value_ptr", 0), 0x3333_0000);
    assert_eq!(read(&image, "add_ptr", 0), 0x1111_0000);
    assert_eq!(read(&image, "exported_ptr", 0), exported("exported"));

    assert_eq!(image.init.len(), 2);
    assert!(image.init.iter().all(|&f| inside(f) && arena.prot_at(f as usize).unwrap() & PROT_EXEC != 0));
    assert_eq!(arena.prot_at(exported("table") as usize), Some(PROT_READ), "RELRO");
    assert_eq!(arena.prot_at(exported("zeroed") as usize + 19_999), Some(PROT_READ | PROT_WRITE));
    assert_eq!(arena.prot_at(exported("call") as usize), Some(PROT_READ | PROT_EXEC));
    assert_eq!(image.counts.relr > 0, relr);

    let layout = image.exports.iter().map(|(n, v)| (n.clone(), v - image.start as u64)).collect();
    (image.counts, layout)
}

/// The counts `llvm-readelf -r` prints for these objects.
#[test]
fn all_four_encodings_relocate_the_same_way() {
    let (plain, symbols) = check(PLAIN, false);
    assert_eq!(plain, RelocCounts { relative: 9, abs64: 3, glob_dat: 2, jump_slot: 2, relr: 0 });
    assert!(symbols.contains_key("twice"));

    let (android, _) = check(ANDROID, false);
    assert_eq!(android, plain);
    for file in [RELR, ANDROID_RELR] {
        let (c, _) = check(file, true);
        assert_eq!((c.abs64, c.glob_dat, c.jump_slot), (3, 2, 2));
        assert_eq!(c.relative + c.relr, 9);
    }
}

#[test]
fn missing_strong_imports_are_named_and_nothing_stays_mapped() {
    let mut arena = Arena::new(1 << 24).unwrap();
    let err = load(PLAIN, &mut arena, &mut |_| None).unwrap_err();
    let LoadError::Unresolved(names) = err else { panic!("{err}") };
    assert_eq!(names, ["host_add", "host_log", "host_value"]);
    assert!(arena.is_empty());
}

#[test]
fn other_machines_are_refused() {
    let mut file = PLAIN.to_vec();
    file[18] = 62; // x86-64
    let mut arena = Arena::new(1 << 24).unwrap();
    assert!(matches!(load(&file, &mut arena, &mut resolver), Err(LoadError::Unsupported(_))));
}

/// Damaged files must come back as errors or load; never panic or leak.
#[test]
fn damaged_files_never_panic() {
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut arena = Arena::new(1 << 24).unwrap();
    for file in [PLAIN, RELR, ANDROID, ANDROID_RELR] {
        for len in (0..file.len()).step_by(61) {
            if let Ok(i) = load(&file[..len], &mut arena, &mut resolver) {
                arena.munmap(i.start, i.len).unwrap();
            }
        }
        for _ in 0..4000 {
            let mut bad = file.to_vec();
            for _ in 0..1 + next(4) {
                let at = next(bad.len());
                bad[at] = [0, 1, 0x7f, 0xff, next(256) as u8][next(5)];
            }
            if let Ok(i) = load(&bad, &mut arena, &mut resolver) {
                arena.munmap(i.start, i.len).unwrap();
            }
            assert!(arena.is_empty());
        }
    }
}
