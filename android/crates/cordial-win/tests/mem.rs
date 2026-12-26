//! Spec 04, test F6: random operations checked page by page against a model of
//! Linux behaviour.

#![allow(unsafe_code)]

use cordial_win::mem::{Arena, Errno, Place, PAGE, PROT_EXEC, PROT_READ, PROT_WRITE};

const PAGES: usize = 256;

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// Per page: `None` unmapped, else protection and the byte every offset 7 holds.
type Model = Vec<Option<(u32, u8)>>;

fn check(a: &Arena, m: &Model, step: usize) {
    for (i, page) in m.iter().enumerate() {
        let addr = a.base() + i * PAGE;
        assert_eq!(a.prot_at(addr), page.map(|p| p.0), "step {step} page {i}");
        if let Some((prot, byte)) = *page {
            if prot & (PROT_READ | PROT_WRITE | PROT_EXEC) != 0 {
                // SAFETY: the model says this page is mapped and readable.
                let got = unsafe { std::ptr::read_volatile((addr + 7) as *const u8) };
                assert_eq!(got, byte, "step {step} page {i} contents");
            }
        }
    }
}

#[test]
fn random_operations_match_linux_semantics() {
    let prots = [0, PROT_READ, PROT_READ | PROT_WRITE, PROT_READ | PROT_EXEC];
    for seed in 1..=8u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut a = Arena::new(PAGES * PAGE).unwrap();
        let mut m: Model = vec![None; PAGES];
        for step in 0..4000 {
            let at = rng.next(PAGES);
            let n = 1 + rng.next((PAGES - at).min(24));
            let addr = a.base() + at * PAGE;
            let prot = prots[rng.next(prots.len())];
            match rng.next(6) {
                0 => {
                    a.mmap(Place::Fixed(addr), n * PAGE, prot).unwrap();
                    m[at..at + n].fill(Some((prot, 0)));
                }
                1 => match a.mmap(Place::Hint(addr), n * PAGE - 1, prot) {
                    Ok(got) => {
                        let i = (got - a.base()) / PAGE;
                        assert!(m[i..i + n].iter().all(Option::is_none), "step {step} reused a page");
                        if m[at..at + n].iter().all(Option::is_none) {
                            assert_eq!(i, at, "step {step} ignored a free hint");
                        }
                        m[i..i + n].fill(Some((prot, 0)));
                    }
                    Err(e) => {
                        assert_eq!(e, Errno::NoMem);
                        assert!(!m.windows(n).any(|w| w.iter().all(Option::is_none)), "step {step}");
                    }
                },
                2 => {
                    a.munmap(addr, n * PAGE).unwrap();
                    m[at..at + n].fill(None);
                }
                3 => {
                    let whole = m[at..at + n].iter().all(Option::is_some);
                    let r = a.mprotect(addr, n * PAGE, prot);
                    assert_eq!(r.is_ok(), whole, "step {step}");
                    if whole {
                        for p in m[at..at + n].iter_mut().flatten() {
                            p.0 = prot;
                        }
                    }
                }
                4 => {
                    let whole = m[at..at + n].iter().all(Option::is_some);
                    assert_eq!(a.dont_need(addr, n * PAGE).is_ok(), whole, "step {step}");
                    for p in m[at..at + n].iter_mut().flatten() {
                        p.1 = 0;
                    }
                }
                _ => {
                    if let Some((p, byte)) = &mut m[at] {
                        if *p & PROT_WRITE != 0 {
                            *byte = rng.next(255) as u8 + 1;
                            // SAFETY: mapped and writable according to the model.
                            unsafe { std::ptr::write_volatile((addr + 7) as *mut u8, *byte) };
                        }
                    }
                }
            }
            if step % 97 == 0 {
                check(&a, &m, step);
            }
        }
        check(&a, &m, usize::MAX);
    }
}

#[test]
fn bad_arguments_are_refused() {
    let mut a = Arena::new(16 * PAGE).unwrap();
    assert_eq!(a.mmap(Place::Any, 0, PROT_READ), Err(Errno::Inval));
    assert_eq!(a.mmap(Place::Any, usize::MAX, PROT_READ), Err(Errno::Inval));
    assert_eq!(a.mmap(Place::Fixed(a.base() + 1), PAGE, PROT_READ), Err(Errno::Inval));
    assert_eq!(a.mmap(Place::Fixed(a.base() + 16 * PAGE), PAGE, PROT_READ), Err(Errno::NoMem));
    assert_eq!(a.mmap(Place::Any, 17 * PAGE, PROT_READ), Err(Errno::NoMem));
    assert_eq!(a.munmap(a.base(), 0), Err(Errno::Inval));
}
