//! The rest of bionic the engine reaches on its way to the first screen:
//! non-local jumps, signals, sorting with a guest comparator, unwinding
//! information and odds and ends.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use cordial_guest::{guest_call, Call, Fault, Handler};

use crate::guest::{cstr, handler, leak_str, put, read, set_errno, write};

const JMP_MAGIC: u64 = 0x636f_7264_6a6d_7031; // "cordjmp1"

/// The engine's program headers, for its unwinder: the load bias, where the
/// headers are and how many. Set once by the loader.
pub static ENGINE: OnceLock<(u64, u64, u16)> = OnceLock::new();

/// `rand`'s state, set by `srand`.
pub static SEED: AtomicU64 = AtomicU64::new(1);

fn simple(f: impl Fn(&Call) -> u64 + Send + Sync + 'static) -> Option<Handler> {
    Some(handler(move |c| {
        let v = f(c);
        c.set_x(0, v);
        Ok(())
    }))
}

fn jump_owner() -> u64 {
    cordial_guest::pthread_self() ^ ((cordial_guest::thread_depth() as u64) << 56)
}

/// Upstream's `guest_sys.rs`: the callee-saved state (x19 to x30, SP, d8 to
/// d15) kept in the guest's own `jmp_buf`, with this thread and depth so that a
/// jump across a host frame is refused.
fn set_jump() -> Option<Handler> {
    simple(|c| {
        let b = c.x(0);
        // SAFETY: the guest's jmp_buf, 32 words on arm64; 23 used.
        unsafe {
            write(b, JMP_MAGIC);
            write(b + 8, jump_owner());
            for i in 0..12u32 {
                write(b + 16 + 8 * u64::from(i), c.x(19 + i));
            }
            write(b + 112, c.sp());
            for i in 0..8u32 {
                write(b + 120 + 8 * u64::from(i), c.v(8 + i)[0]);
            }
        }
        0
    })
}

fn long_jump() -> Handler {
    handler(|c| {
        let b = c.x(0);
        // SAFETY: the guest's jmp_buf.
        let (magic, who) = unsafe { (read::<u64>(b), read::<u64>(b + 8)) };
        if magic != JMP_MAGIC || who != jump_owner() {
            return Err(Fault::Unsupported { thunk: "longjmp".into(), why: "a jump this layer cannot make".into() });
        }
        let value = c.x(1) as u32;
        // SAFETY: as above, filled by `set_jump`.
        unsafe {
            for i in 0..12u32 {
                c.set_x(19 + i, read(b + 16 + 8 * u64::from(i)));
            }
            c.set_sp(read(b + 112));
            for i in 0..8u32 {
                c.set_v(8 + i, [read(b + 120 + 8 * u64::from(i)), 0]);
            }
        }
        c.set_x(0, u64::from(value.max(1)));
        Ok(())
    })
}

/// Signals are never delivered here. Handlers are remembered so that asking
/// for the old one answers truthfully.
fn signals(name: &str) -> Option<Handler> {
    static ACTIONS: Mutex<Option<HashMap<u64, [u64; 4]>>> = Mutex::new(None);
    match name {
        "sigaction" => simple(|c| {
            let (signal, new, old) = (c.x(0), c.x(1), c.x(2));
            let mut actions = ACTIONS.lock().unwrap();
            let actions = actions.get_or_insert_with(HashMap::new);
            if old != 0 {
                // SAFETY: the guest's 32-byte struct sigaction.
                unsafe { write(old, actions.get(&signal).copied().unwrap_or_default()) };
            }
            if new != 0 {
                // SAFETY: as above.
                actions.insert(signal, unsafe { read(new) });
            }
            0
        }),
        "signal" | "bsd_signal" => simple(|_| 0),
        "sigemptyset" => simple(|c| {
            // SAFETY: the guest's 8-byte sigset_t.
            unsafe { write(c.x(0), 0u64) };
            0
        }),
        "sigfillset" => simple(|c| {
            // SAFETY: as above.
            unsafe { write(c.x(0), u64::MAX) };
            0
        }),
        "sigaddset" | "sigdelset" => {
            let add = name == "sigaddset";
            simple(move |c| {
                let bit = 1u64 << (c.x(1).wrapping_sub(1) & 63);
                // SAFETY: as above.
                unsafe {
                    let s: u64 = read(c.x(0));
                    write(c.x(0), if add { s | bit } else { s & !bit });
                }
                0
            })
        }
        "pthread_sigmask" | "sigprocmask" | "sigaltstack" => simple(|_| 0),
        "raise" | "kill" | "tgkill" => Some(handler(|c| {
            Err(Fault::Unsupported { thunk: c.name().into(), why: format!("signal {} raised", c.x(0)) })
        })),
        _ => None,
    }
}

/// `qsort` with a guest comparator: a merge sort, which stays in bounds
/// whatever the comparator answers.
fn sort() -> Handler {
    handler(|c| {
        let (base, n, size, compare) = (c.x(0), c.x(1) as usize, c.x(2) as usize, c.x(3));
        if n < 2 || size == 0 {
            return Ok(());
        }
        // SAFETY: the guest's array of n elements.
        let array = unsafe { std::slice::from_raw_parts_mut(base as *mut u8, n * size) };
        // The comparator is given copies, which stay put while it looks.
        let copy = array.to_vec();
        let element = |i: usize| copy.as_ptr() as u64 + (i * size) as u64;
        let mut order: Vec<usize> = (0..n).collect();
        let mut merged = order.clone();
        let mut width = 1;
        while width < n {
            for start in (0..n).step_by(2 * width) {
                let (mid, end) = ((start + width).min(n), (start + 2 * width).min(n));
                let (mut a, mut b) = (start, mid);
                for slot in merged.iter_mut().take(end).skip(start) {
                    let from_b = a >= mid
                        || (b < end
                            && (guest_call(c.runtime(), compare, &[element(order[b]), element(order[a])], &[])?.x0
                                as i32)
                                < 0);
                    if from_b {
                        *slot = order[b];
                        b += 1;
                    } else {
                        *slot = order[a];
                        a += 1;
                    }
                }
            }
            std::mem::swap(&mut order, &mut merged);
            width *= 2;
        }
        for (to, &from) in order.iter().enumerate() {
            array[to * size..(to + 1) * size].copy_from_slice(&copy[from * size..(from + 1) * size]);
        }
        Ok(())
    })
}

/// Lists the engine alone, which is what its unwinder looks for.
fn program_headers() -> Handler {
    handler(|c| {
        let (callback, data) = (c.x(0), c.x(1));
        let mut result = 0;
        if let Some(&(bias, headers, count)) = ENGINE.get() {
            static NAME: OnceLock<u64> = OnceLock::new();
            let name = *NAME.get_or_init(|| leak_str(b"libroblox.so"));
            // struct dl_phdr_info: addr, name, phdr, phnum, adds, subs,
            // tls_modid, tls_data.
            let info: Box<[u64; 8]> = Box::new([bias, name, headers, u64::from(count), 1, 0, 0, 0]);
            let p = info.as_ptr() as u64;
            result = guest_call(c.runtime(), callback, &[p, 64, data], &[])?.x0 as u32 as u64;
        }
        c.set_x(0, result);
        Ok(())
    })
}

/// The complementary error function, to within 1.2e-7 relative.
pub fn erfc(x: f64) -> f64 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    let poly = -1.265_512_23
        + t * (1.000_023_68
            + t * (0.374_091_96
                + t * (0.096_784_18
                    + t * (-0.186_288_06
                        + t * (0.278_868_07
                            + t * (-1.135_203_98 + t * (1.488_515_87 + t * (-0.822_152_23 + t * 0.170_872_77))))))));
    let r = t * (-z * z + poly).exp();
    if x >= 0.0 {
        r
    } else {
        2.0 - r
    }
}

pub fn find(name: &str) -> Option<Handler> {
    Some(match name {
        "setjmp" | "_setjmp" | "sigsetjmp" => return set_jump(),
        "longjmp" | "_longjmp" | "siglongjmp" => long_jump(),
        "qsort" => sort(),
        "dl_iterate_phdr" => program_headers(),
        // Ten size_t counters, returned through x8. None are kept.
        "mallinfo" => handler(|c| {
            // SAFETY: the caller's 80-byte result.
            unsafe { std::ptr::write_bytes(c.x(8) as *mut u8, 0, 80) };
            Ok(())
        }),
        "sched_get_priority_max" | "sched_get_priority_min" | "sched_setscheduler" | "sched_getscheduler"
        | "setpriority" | "getpriority" | "sched_setaffinity" | "pthread_setschedparam" => return simple(|_| 0),
        "srand" => return simple(|c| {
            SEED.store(c.x(0) & 0xffff_ffff, Ordering::Relaxed);
            0
        }),
        "getentropy" => return simple(|c| {
            // SAFETY: the guest's buffer of x1 bytes.
            let b = unsafe { std::slice::from_raw_parts_mut(c.x(0) as *mut u8, c.x(1) as usize) };
            if b.len() > 256 || getrandom::getrandom(b).is_err() {
                set_errno(5);
                return u64::MAX;
            }
            0
        }),
        "ldexp" => handler(|c| {
            let v = f64::from_bits(c.v(0)[0]) * 2f64.powi((c.x(0) as i32).clamp(-2100, 2100));
            c.set_v(0, [v.to_bits(), 0]);
            Ok(())
        }),
        "erfc" => handler(|c| {
            c.set_v(0, [erfc(f64::from_bits(c.v(0)[0])).to_bits(), 0]);
            Ok(())
        }),
        "erfcf" => handler(|c| {
            let v = erfc(f64::from(f32::from_bits(c.v(0)[0] as u32))) as f32;
            c.set_v(0, [u64::from(v.to_bits()), 0]);
            Ok(())
        }),
        "strcspn" | "strspn" => {
            let inside = name == "strspn";
            return simple(move |c| {
                // SAFETY: two guest strings.
                let (s, set) = unsafe { (cstr(c.x(0)), cstr(c.x(1))) };
                s.iter().take_while(|b| set.contains(b) == inside).count() as u64
            });
        }
        "strpbrk" => return simple(|c| {
            // SAFETY: two guest strings.
            let (s, set) = unsafe { (cstr(c.x(0)), cstr(c.x(1))) };
            s.iter().position(|b| set.contains(b)).map_or(0, |i| c.x(0) + i as u64)
        }),
        // wchar_t is 32 bits on Android.
        "wmemchr" => return simple(|c| {
            (0..c.x(2))
                // SAFETY: the guest's array of x2 wide characters.
                .find(|&i| unsafe { read::<u32>(c.x(0) + 4 * i) } == c.x(1) as u32)
                .map_or(0, |i| c.x(0) + 4 * i)
        }),
        "stpcpy" => return simple(|c| {
            // SAFETY: a guest string and a buffer that holds it.
            unsafe {
                let s = cstr(c.x(1));
                put(c.x(0), s);
                write(c.x(0) + s.len() as u64, 0u8);
                c.x(0) + s.len() as u64
            }
        }),
        _ => return signals(name),
    })
}
