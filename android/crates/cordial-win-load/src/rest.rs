//! The rest of the engine's imports: everything it asks for that the other
//! modules do not answer, so that no call stops a thread for want of a
//! function. What this host has none of (video codecs, OpenGL ES, other
//! processes) refuses the way Android would.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use cordial_guest::{guest_call, Call, Fault, Handler};

use crate::guest::{cstr, handler, leak, leak_str, put, read, set_errno, text, write};

const EPERM: i32 = 1;
const ENXIO: i32 = 6;
const ENOMEM: i32 = 12;
const EINVAL: i32 = 22;
const ENOTTY: i32 = 25;
const ENOSYS: i32 = 38;
const EILSEQ: i32 = 84;
const FAIL: u64 = u64::MAX;
/// `(size_t)-2`: the bytes so far do not make a whole character.
const INCOMPLETE: u64 = u64::MAX - 1;
/// `media_status_t`'s `AMEDIA_ERROR_UNKNOWN`.
const MEDIA_ERROR: u64 = -10000i64 as u64;

fn simple(f: impl Fn(&Call) -> u64 + Send + Sync + 'static) -> Option<Handler> {
    Some(handler(move |c| {
        let v = f(c);
        c.set_x(0, v);
        Ok(())
    }))
}

fn answer(v: u64) -> Option<Handler> {
    simple(move |_| v)
}

/// Fails with `errno`.
fn refuse(errno: i32) -> Option<Handler> {
    simple(move |_| {
        set_errno(errno);
        FAIL
    })
}

fn double(c: &Call, i: u32) -> f64 {
    f64::from_bits(c.v(i)[0])
}
fn single(c: &Call, i: u32) -> f32 {
    f32::from_bits(c.v(i)[0] as u32)
}
fn give_double(c: &Call, v: f64) {
    c.set_v(0, [v.to_bits(), 0]);
}
fn give_single(c: &Call, v: f32) {
    c.set_v(0, [u64::from(v.to_bits()), 0]);
}

/// arm64's `long double` is a 128-bit float; the host's arithmetic is done in
/// 64 bits.
fn narrow([low, high]: [u64; 2]) -> f64 {
    let sign = high >> 63 << 63;
    let exponent = (high >> 48 & 0x7fff) as i64;
    let fraction = (high & 0xffff_ffff_ffff) << 4 | low >> 60;
    let bits = if exponent == 0x7fff {
        let nan = u64::from(fraction != 0 || low << 4 != 0);
        0x7ff0_0000_0000_0000 | nan << 51
    } else {
        match exponent - 16383 + 1023 {
            e if e >= 0x7ff => 0x7ff0_0000_0000_0000,
            e if e <= 0 => 0,
            // The carry of rounding up goes into the exponent, as it should.
            e => ((e as u64) << 52 | fraction) + (low >> 59 & 1),
        }
    };
    f64::from_bits(sign | bits)
}

fn widen(v: f64) -> [u64; 2] {
    let bits = v.to_bits();
    let sign = bits >> 63 << 63;
    let exponent = bits >> 52 & 0x7ff;
    let fraction = bits & 0xf_ffff_ffff_ffff;
    let exponent = match exponent {
        0 => 0,
        0x7ff => 0x7fff,
        e => e + 16383 - 1023,
    };
    let fraction = if exponent == 0 { 0 } else { fraction };
    [fraction << 60, sign | exponent << 48 | fraction >> 4]
}

/// `frexp`: a fraction in [0.5, 1) and the power of two.
fn split(v: f64) -> (f64, i32) {
    if v == 0.0 || !v.is_finite() {
        return (v, 0);
    }
    let (scaled, extra) = if v.abs() < f64::MIN_POSITIVE { (v * 2f64.powi(54), -54) } else { (v, 0) };
    let bits = scaled.to_bits();
    let exponent = (bits >> 52 & 0x7ff) as i32 - 1022;
    (f64::from_bits(bits & !(0x7ff << 52) | 1022 << 52), exponent + extra)
}

fn scale(v: f64, by: i32) -> f64 {
    // In two steps, so the power itself does not overflow first.
    let by = by.clamp(-2200, 2200);
    v * 2f64.powi(by / 2) * 2f64.powi(by - by / 2)
}

/// C's `remquo`: the IEEE remainder and the low bits of the quotient.
fn remainder(x: f64, y: f64) -> (f64, i32) {
    if x.is_nan() || y.is_nan() || x.is_infinite() || y == 0.0 {
        return (f64::NAN, 0);
    }
    if y.is_infinite() {
        return (x, 0);
    }
    let q = (x / y).round_ties_even();
    ((-q).mul_add(y, x), (q.abs() % 8.0) as i32 * if q < 0.0 { -1 } else { 1 })
}

/// The next `float` from `x` towards `y`.
fn next_after(x: f32, y: f64) -> f32 {
    let wide = f64::from(x);
    if x.is_nan() || y.is_nan() {
        f32::NAN
    } else if wide == y {
        y as f32
    } else if x == 0.0 {
        f32::from_bits(1).copysign(y as f32)
    } else if (wide < y) == (x > 0.0) {
        f32::from_bits(x.to_bits() + 1)
    } else {
        f32::from_bits(x.to_bits() - 1)
    }
}

fn math(name: &str) -> Option<Handler> {
    let one = |f: fn(&Call)| {
        Some(handler(move |c| {
            f(c);
            Ok(())
        }))
    };
    match name {
        "nan" => one(|c| give_double(c, f64::NAN)),
        "nanf" => one(|c| give_single(c, f32::NAN)),
        "coshf" => one(|c| give_single(c, single(c, 0).cosh())),
        "sinhf" => one(|c| give_single(c, single(c, 0).sinh())),
        "tanhf" => one(|c| give_single(c, single(c, 0).tanh())),
        "tanh" => one(|c| give_double(c, double(c, 0).tanh())),
        "hypot" => one(|c| give_double(c, double(c, 0).hypot(double(c, 1)))),
        "erff" => one(|c| give_single(c, 1.0 - crate::system::erfc(f64::from(single(c, 0))) as f32)),
        "finitef" => one(|c| c.set_x(0, u64::from(single(c, 0).is_finite()))),
        "frexp" => one(|c| {
            let (fraction, exponent) = split(double(c, 0));
            // SAFETY: the guest's int*.
            unsafe { write(c.x(0), exponent) };
            give_double(c, fraction);
        }),
        "frexpf" => one(|c| {
            let (fraction, exponent) = split(f64::from(single(c, 0)));
            // SAFETY: the guest's int*.
            unsafe { write(c.x(0), exponent) };
            give_single(c, fraction as f32);
        }),
        "ilogb" => one(|c| {
            let v = double(c, 0);
            let exponent = if v == 0.0 { i32::MIN + 1 } else if !v.is_finite() { i32::MAX } else { split(v).1 - 1 };
            c.set_x(0, exponent as i64 as u64);
        }),
        "ldexpf" => one(|c| give_single(c, scale(f64::from(single(c, 0)), c.x(0) as i32) as f32)),
        "scalbn" => one(|c| give_double(c, scale(double(c, 0), c.x(0) as i32))),
        "modf" => one(|c| {
            let v = double(c, 0);
            // SAFETY: the guest's double*.
            unsafe { write(c.x(0), v.trunc()) };
            give_double(c, if v.is_infinite() { 0.0f64.copysign(v) } else { (v - v.trunc()).copysign(v) });
        }),
        "modff" => one(|c| {
            let v = single(c, 0);
            // SAFETY: the guest's float*.
            unsafe { write(c.x(0), v.trunc()) };
            give_single(c, if v.is_infinite() { 0.0f32.copysign(v) } else { (v - v.trunc()).copysign(v) });
        }),
        "nextafterf" => one(|c| give_single(c, next_after(single(c, 0), f64::from(single(c, 1))))),
        "remainderf" => one(|c| give_single(c, remainder(f64::from(single(c, 0)), f64::from(single(c, 1))).0 as f32)),
        "remquof" => one(|c| {
            let (r, q) = remainder(f64::from(single(c, 0)), f64::from(single(c, 1)));
            // SAFETY: the guest's int*.
            unsafe { write(c.x(0), q) };
            give_single(c, r as f32);
        }),
        "fmal" => one(|c| c.set_v(0, widen(narrow(c.v(0)).mul_add(narrow(c.v(1)), narrow(c.v(2)))))),
        "powl" => one(|c| c.set_v(0, widen(narrow(c.v(0)).powf(narrow(c.v(1)))))),
        "roundl" => one(|c| c.set_v(0, widen(narrow(c.v(0)).round()))),
        "llroundl" => one(|c| c.set_x(0, narrow(c.v(0)).round() as i64 as u64)),
        "difftime" => one(|c| give_double(c, (c.x(0) as i64 - c.x(1) as i64) as f64)),
        "ldiv" => one(|c| {
            let (a, b) = (c.x(0) as i64, c.x(1) as i64);
            c.set_x(0, a.checked_div(b).unwrap_or(0) as u64);
            c.set_x(1, a.checked_rem(b).unwrap_or(0) as u64);
        }),
        _ => None,
    }
}

/// One character of UTF-8 at the start of `bytes`: it and its length, or
/// `INCOMPLETE`, or `FAIL`.
fn decode(bytes: &[u8]) -> Result<(char, usize), u64> {
    let Some(&first) = bytes.first() else { return Err(INCOMPLETE) };
    let length = match first {
        0x00..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return Err(FAIL),
    };
    let have = &bytes[..bytes.len().min(length)];
    match std::str::from_utf8(have) {
        Ok(s) if have.len() == length => s.chars().next().map(|ch| (ch, length)).ok_or(FAIL),
        Ok(_) => Err(INCOMPLETE),
        Err(e) if e.error_len().is_none() => Err(INCOMPLETE),
        Err(_) => Err(FAIL),
    }
}

/// Up to four bytes of the guest's, no further than a NUL or `limit`.
fn some_bytes(p: u64, limit: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while (out.len() as u64) < limit.min(4) {
        // SAFETY: the guest says these are readable, up to a NUL.
        let b = unsafe { read::<u8>(p + out.len() as u64) };
        out.push(b);
        if b == 0 {
            break;
        }
    }
    out
}

/// `mbsnrtowcs`, and `mbsrtowcs` with no limit on the bytes read.
fn to_wide(dest: u64, source: u64, bytes: u64, length: u64) -> u64 {
    // SAFETY: the guest's `const char**`.
    let start: u64 = unsafe { read(source) };
    let (mut at, mut n) = (0u64, 0u64);
    while (dest == 0 || n < length) && at < bytes {
        match decode(&some_bytes(start + at, bytes - at)) {
            Ok((ch, used)) => {
                if dest != 0 {
                    // SAFETY: room for `length` wide characters.
                    unsafe { write(dest + 4 * n, u32::from(ch)) };
                }
                if ch == '\0' {
                    if dest != 0 {
                        // SAFETY: as above.
                        unsafe { write(source, 0u64) };
                    }
                    return n;
                }
                at += used as u64;
                n += 1;
            }
            Err(INCOMPLETE) => break,
            Err(e) => {
                set_errno(EILSEQ);
                return e;
            }
        }
    }
    if dest != 0 {
        // SAFETY: the guest's `const char**`.
        unsafe { write(source, start + at) };
    }
    n
}

/// `wcsnrtombs`.
fn to_bytes(dest: u64, source: u64, count: u64, length: u64) -> u64 {
    // SAFETY: the guest's `const wchar_t**`.
    let start: u64 = unsafe { read(source) };
    let (mut i, mut n) = (0u64, 0u64);
    while i < count {
        // SAFETY: the guest's wide string.
        let w: u32 = unsafe { read(start + 4 * i) };
        let Some(ch) = char::from_u32(w) else {
            set_errno(EILSEQ);
            return FAIL;
        };
        let mut encoded = [0u8; 4];
        let encoded = ch.encode_utf8(&mut encoded).as_bytes();
        if dest != 0 {
            if n + encoded.len() as u64 > length {
                break;
            }
            // SAFETY: room for `length` bytes.
            unsafe { put(dest + n, encoded) };
        }
        if w == 0 {
            if dest != 0 {
                // SAFETY: as above.
                unsafe { write(source, 0u64) };
            }
            return n;
        }
        n += encoded.len() as u64;
        i += 1;
    }
    if dest != 0 {
        // SAFETY: as above.
        unsafe { write(source, start + 4 * i) };
    }
    n
}

fn wide_string(mut p: u64) -> Vec<u32> {
    let mut out = Vec::new();
    loop {
        // SAFETY: a guest wide string, read no further than its NUL.
        let w: u32 = unsafe { read(p) };
        if w == 0 {
            return out;
        }
        out.push(w);
        p += 4;
    }
}

fn order(o: std::cmp::Ordering) -> u64 {
    o as i32 as i64 as u64
}

fn class(f: fn(char) -> bool) -> Option<Handler> {
    simple(move |c| u64::from(char::from_u32(c.x(0) as u32).is_some_and(f)))
}

/// A case change of one character; what has none, or more than one, stays.
fn case(upper: bool) -> Option<Handler> {
    simple(move |c| {
        let w = c.x(0) as u32;
        let Some(ch) = char::from_u32(w) else { return u64::from(w) };
        let mut to: Vec<char> =
            if upper { ch.to_uppercase().collect() } else { ch.to_lowercase().collect() };
        u64::from(if to.len() == 1 { u32::from(to.remove(0)) } else { w })
    })
}

/// bionic's `struct lconv` for its one locale.
fn conventions() -> u64 {
    static AT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *AT.get_or_init(|| {
        let p = leak(128);
        let empty = leak_str(b"");
        // SAFETY: our own block: ten pointers, then the `char` fields, each
        // "not available".
        unsafe {
            for i in 0..10 {
                write(p + 8 * i, empty);
            }
            write(p, leak_str(b"."));
            std::ptr::write_bytes((p + 80) as *mut u8, 127, 14);
        }
        p
    })
}

fn wide_text(name: &str) -> Option<Handler> {
    match name {
        "btowc" => simple(|c| if (c.x(0) as u32) < 128 { c.x(0) & 0x7f } else { u64::from(u32::MAX) }),
        "wctob" => simple(|c| if (c.x(0) as u32) < 128 { c.x(0) & 0x7f } else { FAIL }),
        "wcslen" => simple(|c| wide_string(c.x(0)).len() as u64),
        "wmemcmp" => simple(|c| {
            for i in 0..c.x(2) {
                // SAFETY: two guest buffers of x2 wide characters.
                let (a, b): (i32, i32) = unsafe { (read(c.x(0) + 4 * i), read(c.x(1) + 4 * i)) };
                if a != b {
                    return order(a.cmp(&b));
                }
            }
            0
        }),
        "mbrtowc" => simple(|c| {
            let (out, s, n) = (c.x(0), c.x(1), c.x(2));
            if s == 0 {
                return 0;
            }
            match decode(&some_bytes(s, n)) {
                Ok((ch, used)) => {
                    if out != 0 {
                        // SAFETY: the guest's wchar_t.
                        unsafe { write(out, u32::from(ch)) };
                    }
                    if ch == '\0' {
                        0
                    } else {
                        used as u64
                    }
                }
                Err(e) => {
                    if e == FAIL {
                        set_errno(EILSEQ);
                    }
                    e
                }
            }
        }),
        "mbrlen" => simple(|c| {
            let (s, n) = (c.x(0), c.x(1));
            if s == 0 {
                return 0;
            }
            match decode(&some_bytes(s, n)) {
                Ok((ch, used)) => {
                    if ch == '\0' {
                        0
                    } else {
                        used as u64
                    }
                }
                Err(e) => e,
            }
        }),
        "wcrtomb" => simple(|c| {
            let (s, w) = (c.x(0), c.x(1) as u32);
            if s == 0 {
                return 1;
            }
            let Some(ch) = char::from_u32(w) else {
                set_errno(EILSEQ);
                return FAIL;
            };
            let mut encoded = [0u8; 4];
            let encoded = ch.encode_utf8(&mut encoded).as_bytes();
            // SAFETY: the guest's MB_CUR_MAX buffer.
            unsafe { put(s, encoded) };
            encoded.len() as u64
        }),
        "mbsrtowcs" => simple(|c| to_wide(c.x(0), c.x(1), u64::MAX, c.x(2))),
        "mbsnrtowcs" => simple(|c| to_wide(c.x(0), c.x(1), c.x(2), c.x(3))),
        "wcsnrtombs" => simple(|c| to_bytes(c.x(0), c.x(1), c.x(2), c.x(3))),
        "iswalpha_l" => class(char::is_alphabetic),
        "iswblank_l" => class(|c| c == ' ' || c == '\t'),
        "iswcntrl_l" => class(char::is_control),
        "iswdigit_l" => class(|c| c.is_ascii_digit()),
        "iswlower_l" => class(char::is_lowercase),
        "iswprint_l" => class(|c| !c.is_control()),
        "iswpunct_l" => class(|c| c.is_ascii_punctuation()),
        "iswspace_l" => class(char::is_whitespace),
        "iswupper_l" => class(char::is_uppercase),
        "iswxdigit_l" => class(|c| c.is_ascii_hexdigit()),
        "towlower_l" => case(false),
        "towupper_l" => case(true),
        // SAFETY (the two below): guest C strings and buffers.
        "strcoll_l" => simple(|c| order(unsafe { cstr(c.x(0)).cmp(cstr(c.x(1))) })),
        "strxfrm_l" => simple(|c| {
            let s = unsafe { cstr(c.x(1)) };
            if (s.len() as u64) < c.x(2) {
                unsafe {
                    put(c.x(0), s);
                    write(c.x(0) + s.len() as u64, 0u8);
                }
            }
            s.len() as u64
        }),
        "wcscoll_l" => simple(|c| order(wide_string(c.x(0)).cmp(&wide_string(c.x(1))))),
        "wcsxfrm_l" => simple(|c| {
            let s = wide_string(c.x(1));
            if (s.len() as u64) < c.x(2) {
                for (i, w) in s.iter().chain([&0]).enumerate() {
                    // SAFETY: room for x2 wide characters.
                    unsafe { write(c.x(0) + 4 * i as u64, *w) };
                }
            }
            s.len() as u64
        }),
        "strtold_l" => Some(handler(|c| {
            // SAFETY: a guest string.
            let s = unsafe { cstr(c.x(0)) };
            let lead = s.iter().take_while(|b| b.is_ascii_whitespace()).count();
            let mut best = (0.0, 0);
            for end in lead + 1..=s.len().min(lead + 400) {
                if let Some(v) = std::str::from_utf8(&s[lead..end]).ok().and_then(|t| t.parse::<f64>().ok()) {
                    best = (v, end);
                }
            }
            if c.x(1) != 0 {
                // SAFETY: the guest's `char**`.
                unsafe { write(c.x(1), c.x(0) + best.1 as u64) };
            }
            c.set_v(0, widen(best.0));
            Ok(())
        })),
        "localeconv" => simple(|_| conventions()),
        "fputwc" => simple(|c| {
            let ch = char::from_u32(c.x(0) as u32).unwrap_or('?');
            crate::files::write_stream(c.x(1), ch.encode_utf8(&mut [0u8; 4]).as_bytes());
            c.x(0)
        }),
        "getwc" => simple(|c| {
            let mut bytes = Vec::new();
            while let Some(b) = crate::files::read_byte(c.x(0)) {
                bytes.push(b);
                match decode(&bytes) {
                    Ok((ch, _)) => return u64::from(u32::from(ch)),
                    Err(INCOMPLETE) => {}
                    Err(_) => break,
                }
            }
            u64::from(u32::MAX)
        }),
        // Pushing back what was just read is a step back in the file.
        "ungetc" => simple(|c| {
            if c.x(0) as i32 == -1 || !crate::files::step_back(c.x(1), 1) {
                return FAIL;
            }
            c.x(0) & 0xff
        }),
        "ungetwc" => simple(|c| {
            let length = char::from_u32(c.x(0) as u32).map_or(0, char::len_utf8);
            if length == 0 || !crate::files::step_back(c.x(1), length as i64) {
                return u64::from(u32::MAX);
            }
            c.x(0)
        }),
        _ => None,
    }
}

/// An `ALooper`: the descriptors it watches and whether it was woken.
#[derive(Default)]
struct Looper {
    /// Descriptor, identifier, `ALOOPER_EVENT_*`, callback, its data.
    watches: Vec<(i32, i32, u32, u64, u64)>,
    woken: bool,
}

#[derive(Default)]
struct Loopers {
    by_thread: HashMap<u64, u64>,
    all: HashMap<u64, Looper>,
}

static LOOPERS: Mutex<Option<Loopers>> = Mutex::new(None);

fn loopers<R>(f: impl FnOnce(&mut Loopers) -> R) -> R {
    f(LOOPERS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Loopers::default))
}

fn prepare() -> u64 {
    loopers(|l| {
        let handle = *l.by_thread.entry(cordial_guest::pthread_self()).or_insert_with(|| leak(8));
        l.all.entry(handle).or_default();
        handle
    })
}

/// `ALooper_pollOnce`.
fn poll_once() -> Handler {
    handler(|c| {
        let (timeout, out_fd, out_events, out_data) = (c.x(0) as i32, c.x(1), c.x(2), c.x(3));
        let me = prepare();
        let end = (timeout >= 0).then(|| Instant::now() + Duration::from_millis(timeout as u64));
        let result: i64 = loop {
            let (woken, watches) = loopers(|l| {
                let looper = l.all.entry(me).or_default();
                (std::mem::take(&mut looper.woken), looper.watches.clone())
            });
            if woken {
                break -1;
            }
            let found = watches.iter().find_map(|&w| {
                // `ALOOPER_EVENT_*` to `POLL*` and back.
                let got = crate::net::ready_now(w.0, (w.2 & 1) | (w.2 & 2) << 1);
                let events = (got & 1) | (got & 4) >> 1 | (got & 8) >> 1 | (got & 16) >> 1;
                (events != 0).then_some((w, events))
            });
            if let Some(((fd, ident, _, callback, data), events)) = found {
                if callback != 0 {
                    let keep = guest_call(c.runtime(), callback, &[fd as u64, u64::from(events), data], &[])?;
                    if keep.x0 as i32 == 0 {
                        loopers(|l| l.all.entry(me).or_default().watches.retain(|w| w.0 != fd));
                    }
                    break -2;
                }
                // SAFETY: the guest's out-pointers, each of which may be null.
                unsafe {
                    if out_fd != 0 {
                        write(out_fd, fd);
                    }
                    if out_events != 0 {
                        write(out_events, events);
                    }
                    if out_data != 0 {
                        write(out_data, data);
                    }
                }
                break i64::from(ident);
            }
            if end.is_some_and(|e| Instant::now() >= e) {
                break -3;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        c.set_x(0, result as u64);
        Ok(())
    })
}

fn android(name: &str) -> Option<Handler> {
    match name {
        "ALooper_prepare" => simple(|_| prepare()),
        "ALooper_forThread" => {
            simple(|_| loopers(|l| l.by_thread.get(&cordial_guest::pthread_self()).copied().unwrap_or(0)))
        }
        "ALooper_acquire" | "ALooper_release" => answer(0),
        "ALooper_pollOnce" => Some(poll_once()),
        "ALooper_wake" => simple(|c| {
            loopers(|l| l.all.entry(c.x(0)).or_default().woken = true);
            0
        }),
        "ALooper_addFd" => simple(|c| {
            let watch = (c.x(1) as i32, c.x(2) as i32, c.x(3) as u32, c.x(4), c.x(5));
            loopers(|l| {
                let looper = l.all.entry(c.x(0)).or_default();
                looper.watches.retain(|w| w.0 != watch.0);
                looper.watches.push(watch);
            });
            1
        }),
        "ALooper_removeFd" => simple(|c| {
            loopers(|l| {
                let watches = &mut l.all.entry(c.x(0)).or_default().watches;
                let had = watches.len();
                watches.retain(|w| w.0 != c.x(1) as i32);
                u64::from(watches.len() != had)
            })
        }),
        "AConfiguration_new" => {
            let configuration = leak(8);
            answer(configuration)
        }
        "AConfiguration_delete" | "AConfiguration_fromAssetManager" => answer(0),
        // SAFETY (the two below): the guest's two-character buffer.
        "AConfiguration_getLanguage" => simple(|c| {
            unsafe { put(c.x(1), b"en") };
            0
        }),
        "AConfiguration_getCountry" => simple(|c| {
            unsafe { put(c.x(1), b"US") };
            0
        }),
        "AConfiguration_getScreenWidthDp" => answer(crate::android::size().0 as u64),
        "AConfiguration_getScreenHeightDp" => answer(crate::android::size().1 as u64),
        // `ACONFIGURATION_SCREENSIZE_LARGE`, `ACONFIGURATION_NAVHIDDEN_YES`.
        "AConfiguration_getScreenSize" => answer(3),
        "AConfiguration_getNavHidden" => answer(2),

        // No video codecs: everything that would make one says so.
        "AMediaCodec_createCodecByName" | "AMediaCodec_createDecoderByType" | "AMediaCodec_createEncoderByType" => {
            answer(0)
        }
        "AMediaCodec_getInputBuffer" | "AMediaCodec_getOutputBuffer" | "AMediaCodec_getOutputFormat" => answer(0),
        // `AMEDIACODEC_INFO_TRY_AGAIN_LATER`.
        "AMediaCodec_dequeueInputBuffer" | "AMediaCodec_dequeueOutputBuffer" => answer(FAIL),
        "AMediaCodec_configure" | "AMediaCodec_delete" | "AMediaCodec_flush" | "AMediaCodec_queueInputBuffer"
        | "AMediaCodec_releaseOutputBuffer" | "AMediaCodec_start" | "AMediaCodec_stop" => answer(MEDIA_ERROR),
        "AMediaFormat_new" => simple(|_| leak(8)),
        "AMediaFormat_delete" | "AMediaFormat_setBuffer" | "AMediaFormat_setFloat" | "AMediaFormat_setInt32"
        | "AMediaFormat_setString" | "AMediaFormat_getBuffer" | "AMediaFormat_getInt32" => answer(0),
        "AMediaFormat_toString" => {
            let empty = leak_str(b"");
            answer(empty)
        }
        "AImageReader_newWithUsage" | "AImageReader_acquireNextImage" | "AImageReader_getWindow"
        | "AImage_getHardwareBuffer" | "AImage_getTimestamp" => answer(MEDIA_ERROR),
        "AImageReader_delete" | "AImage_delete" | "AHardwareBuffer_acquire" | "AHardwareBuffer_release" => answer(0),
        _ => None,
    }
}

/// OpenGL ES, which this host does not have: the engine draws with Vulkan, and
/// is told here that there is no display.
fn graphics(name: &str) -> Option<Handler> {
    let gl = name.strip_prefix("gl").is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()));
    if name == "eglGetError" {
        // `EGL_BAD_DISPLAY`.
        answer(0x3008)
    } else if gl || name.starts_with("egl") {
        answer(0)
    } else {
        None
    }
}

/// A call with a buffer size tacked on: the plain call answers it.
fn checked(name: &str) -> Option<Handler> {
    match name {
        "__fread_chk" => crate::files::find("fread"),
        "__fwrite_chk" => crate::files::find("fwrite"),
        "__pread_chk" => crate::files::find("pread"),
        "__readlink_chk" => crate::files::find("readlink"),
        "__write_chk" => crate::files::find("write"),
        "__sendto_chk" => {
            // Here the size is the fourth argument, ahead of the last three.
            let send = crate::net::find("sendto")?;
            Some(handler(move |c| {
                for i in 3..6 {
                    c.set_x(i, c.x(i + 1));
                }
                send(c)
            }))
        }
        // `fd_set` is an array of 64-bit words.
        "__FD_SET_chk" | "__FD_CLR_chk" | "__FD_ISSET_chk" => {
            let kind = name.as_bytes()[5];
            simple(move |c| {
                let n = c.x(0);
                if n >= 1024 {
                    return 0;
                }
                let (at, bit) = (c.x(1) + n / 64 * 8, 1u64 << (n % 64));
                // SAFETY: the guest's fd_set.
                unsafe {
                    let word: u64 = read(at);
                    match kind {
                        b'S' => write(at, word | bit),
                        b'C' => write(at, word & !bit),
                        _ => return u64::from(word & bit != 0),
                    }
                }
                0
            })
        }
        _ => None,
    }
}

fn gave_up(c: &Call, message: String) -> Result<(), Fault> {
    Err(Fault::Unsupported { thunk: c.name().into(), why: message })
}

fn system(name: &str) -> Option<Handler> {
    match name {
        "exit" | "_exit" | "_Exit" => Some(handler(|c| {
            println!("the engine ended the program, with {}", c.x(0) as i32);
            crate::end(c.x(0) as i32);
        })),
        "__assert" => Some(handler(|c| {
            let why = format!("assertion failed at {}:{}: {}", text(c.x(0)), c.x(1), text(c.x(2)));
            gave_up(c, why)
        })),
        "__android_log_assert" => Some(handler(|c| {
            let why = if c.x(2) != 0 { text(c.x(2)) } else { text(c.x(0)) };
            gave_up(c, format!("{}: {why}", text(c.x(1))))
        })),
        "android_set_abort_message" => simple(|c| {
            println!("[engine] about to abort: {}", text(c.x(0)));
            0
        }),
        "__android_log_buf_write" => simple(|c| {
            println!("[engine] {}: {}", text(c.x(2)), text(c.x(3)));
            1
        }),
        "openlog" | "closelog" | "syslog" | "tzset" | "__register_atfork" => answer(0),
        // There are no other processes here.
        "fork" | "execv" | "execve" | "system" | "waitpid" | "ptrace" => refuse(EPERM),
        "getppid" => answer(1),
        "fchown" | "utime" | "utimes" | "mlock" | "msync" => answer(0),
        "mremap" => refuse(ENOMEM),
        "socketpair" => refuse(ENOSYS),
        "tcgetattr" | "tcsetattr" => refuse(ENOTTY),
        "getopt_long" => answer(FAIL),
        "dladdr" | "gethostbyname" | "__cmsg_nxthdr" => answer(0),
        "gai_strerror" => {
            let message = leak_str(b"name lookup failed");
            answer(message)
        }
        "if_nametoindex" | "if_indextoname" => simple(|_| {
            set_errno(ENXIO);
            0
        }),
        // Six fields of 65 bytes: an arm64 Linux, which is what runs here.
        "uname" => simple(|c| {
            if c.x(0) == 0 {
                set_errno(EINVAL);
                return FAIL;
            }
            let fields = ["Linux", "localhost", "5.10.0-cordial", "#1 SMP", "aarch64", "(none)"];
            // SAFETY: the guest's struct utsname.
            unsafe {
                std::ptr::write_bytes(c.x(0) as *mut u8, 0, 6 * 65);
                for (i, field) in fields.iter().enumerate() {
                    put(c.x(0) + 65 * i as u64, field.as_bytes());
                }
            }
            0
        }),
        "bsearch" => Some(handler(|c| {
            let (key, base, count, size, compare) = (c.x(0), c.x(1), c.x(2), c.x(3), c.x(4));
            let (mut low, mut high, mut found) = (0, count, 0);
            while low < high {
                let middle = low + (high - low) / 2;
                let element = base + middle * size;
                match (guest_call(c.runtime(), compare, &[key, element], &[])?.x0 as i32).cmp(&0) {
                    std::cmp::Ordering::Less => high = middle,
                    std::cmp::Ordering::Greater => low = middle + 1,
                    std::cmp::Ordering::Equal => {
                        found = element;
                        break;
                    }
                }
            }
            c.set_x(0, found);
            Ok(())
        })),
        _ => None,
    }
}

pub fn find(name: &str) -> Option<Handler> {
    math(name)
        .or_else(|| wide_text(name))
        .or_else(|| android(name))
        .or_else(|| graphics(name))
        .or_else(|| checked(name))
        .or_else(|| system(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_doubles_go_both_ways() {
        for v in [0.0, -0.0, 1.0, -2.5, 1e300, 1.0 / 3.0, f64::INFINITY, f64::MIN_POSITIVE] {
            assert_eq!(narrow(widen(v)).to_bits(), v.to_bits(), "{v}");
        }
        assert!(narrow(widen(f64::NAN)).is_nan());
        // 1.0 as a 128-bit float.
        assert_eq!(widen(1.0), [0, 0x3fff_0000_0000_0000]);
    }

    #[test]
    fn parts_of_numbers() {
        assert_eq!(split(8.0), (0.5, 4));
        assert_eq!(split(-0.75), (-0.75, 0));
        assert_eq!(scale(0.5, 4), 8.0);
        assert_eq!(remainder(5.0, 3.0), (-1.0, 2));
        assert!(next_after(1.0, 2.0) > 1.0 && next_after(-1.0, 0.0) > -1.0);
    }

    #[test]
    fn characters() {
        assert_eq!(decode("é".as_bytes()), Ok(('é', 2)));
        assert_eq!(decode(&[0xe2, 0x82]), Err(INCOMPLETE));
        assert_eq!(decode(&[0xff]), Err(FAIL));
    }
}
