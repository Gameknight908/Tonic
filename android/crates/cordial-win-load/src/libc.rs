//! The part of bionic's `libc` and `libm` the engine calls while loading,
//! written against Rust's standard library so it is the same on every host.

use std::sync::atomic::Ordering;
use std::sync::Mutex;

use cordial_guest::{Call, Fault, Handler};

use crate::guest::{self, cstr, handler, leak, leak_str, put, read, set_errno, text, write};

const ENOENT: i32 = 2;
const ENOMEM: i32 = 12;
const EINVAL: i32 = 22;
const ENOSYS: i32 = 38;
/// `(uint64_t)-1`.
const FAIL: u64 = u64::MAX;

/// A function of the argument registers alone.
fn simple(f: impl Fn(&Call) -> u64 + Send + Sync + 'static) -> Option<Handler> {
    Some(handler(move |c| {
        let v = f(c);
        c.set_x(0, v);
        Ok(())
    }))
}

fn void(f: impl Fn(&Call) + Send + Sync + 'static) -> Option<Handler> {
    Some(handler(move |c| {
        f(c);
        Ok(())
    }))
}

fn d1(f: fn(f64) -> f64) -> Option<Handler> {
    void(move |c| c.set_v(0, [f(f64::from_bits(c.v(0)[0])).to_bits(), 0]))
}
fn d2(f: fn(f64, f64) -> f64) -> Option<Handler> {
    void(move |c| c.set_v(0, [f(f64::from_bits(c.v(0)[0]), f64::from_bits(c.v(1)[0])).to_bits(), 0]))
}
fn f32_at(c: &Call, i: u32) -> f32 {
    f32::from_bits(c.v(i)[0] as u32)
}
fn s1(f: fn(f32) -> f32) -> Option<Handler> {
    void(move |c| c.set_v(0, [u64::from(f(f32_at(c, 0)).to_bits()), 0]))
}
fn s2(f: fn(f32, f32) -> f32) -> Option<Handler> {
    void(move |c| c.set_v(0, [u64::from(f(f32_at(c, 0), f32_at(c, 1)).to_bits()), 0]))
}

fn math(name: &str) -> Option<Handler> {
    match name {
        "exp" => d1(f64::exp),
        "exp2" => d1(f64::exp2),
        "expm1" => d1(f64::exp_m1),
        "log" => d1(f64::ln),
        "log2" => d1(f64::log2),
        "log10" => d1(f64::log10),
        "sin" => d1(f64::sin),
        "cos" => d1(f64::cos),
        "tan" => d1(f64::tan),
        "asin" => d1(f64::asin),
        "acos" => d1(f64::acos),
        "atan" => d1(f64::atan),
        "sinh" => d1(f64::sinh),
        "cosh" => d1(f64::cosh),
        "cbrt" => d1(f64::cbrt),
        "round" => d1(f64::round),
        "pow" => d2(f64::powf),
        "atan2" => d2(f64::atan2),
        "fmod" => d2(|a, b| a % b),
        "expf" => s1(f32::exp),
        "exp2f" => s1(f32::exp2),
        "logf" => s1(f32::ln),
        "log2f" => s1(f32::log2),
        "log10f" => s1(f32::log10),
        "sinf" => s1(f32::sin),
        "cosf" => s1(f32::cos),
        "tanf" => s1(f32::tan),
        "asinf" => s1(f32::asin),
        "acosf" => s1(f32::acos),
        "atanf" => s1(f32::atan),
        "cbrtf" => s1(f32::cbrt),
        "powf" => s2(f32::powf),
        "atan2f" => s2(f32::atan2),
        "fmodf" => s2(|a, b| a % b),
        "hypotf" => s2(f32::hypot),
        "sincos" => void(|c| {
            let (s, co) = f64::from_bits(c.v(0)[0]).sin_cos();
            // SAFETY: the guest's two out-pointers.
            unsafe {
                write(c.x(0), s);
                write(c.x(1), co);
            }
        }),
        "sincosf" => void(|c| {
            let (s, co) = f32_at(c, 0).sin_cos();
            // SAFETY: the guest's two out-pointers.
            unsafe {
                write(c.x(0), s);
                write(c.x(1), co);
            }
        }),
        _ => None,
    }
}

/// # Safety
/// Both must be guest C strings.
unsafe fn compare(a: u64, b: u64, limit: u64, fold: bool) -> u64 {
    let mut i = 0;
    while i < limit {
        // SAFETY: both strings are readable up to their NUL.
        let (mut x, mut y) = unsafe { (read::<u8>(a + i), read::<u8>(b + i)) };
        if fold {
            x = x.to_ascii_lowercase();
            y = y.to_ascii_lowercase();
        }
        if x != y || x == 0 {
            return (i32::from(x) - i32::from(y)) as i64 as u64;
        }
        i += 1;
    }
    0
}

fn strnlen(p: u64, limit: u64) -> u64 {
    let mut n = 0;
    // SAFETY: the guest's string, read no further than its NUL or the limit.
    while n < limit && unsafe { read::<u8>(p + n) } != 0 {
        n += 1;
    }
    n
}

/// bionic's wording for the errors this layer can produce.
fn message(e: i32) -> String {
    match e {
        0 => "Success".into(),
        1 => "Operation not permitted".into(),
        2 => "No such file or directory".into(),
        9 => "Bad file descriptor".into(),
        11 => "Try again".into(),
        12 => "Out of memory".into(),
        13 => "Permission denied".into(),
        16 => "Device or resource busy".into(),
        22 => "Invalid argument".into(),
        38 => "Function not implemented".into(),
        110 => "Connection timed out".into(),
        other => format!("Unknown error {other}"),
    }
}

/// Copies `s` and a NUL into a buffer of `size`, cutting it to fit.
fn copy_out(dest: u64, size: u64, s: &[u8]) {
    if size > 0 {
        let n = s.len().min(size as usize - 1);
        // SAFETY: the guest's buffer of `size` bytes.
        unsafe {
            put(dest, &s[..n]);
            write(dest + n as u64, 0u8);
        }
    }
}

/// `strtol` and friends: the value and how many bytes it used. Out of range
/// saturates and sets `ERANGE`.
fn integer(s: &[u8], base: u32, signed: bool) -> (u64, usize) {
    let mut i = s.iter().take_while(|b| b.is_ascii_whitespace()).count();
    let negative = s.get(i) == Some(&b'-');
    if matches!(s.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    let mut base = base;
    if (base == 0 || base == 16)
        && s.get(i) == Some(&b'0')
        && s.get(i + 1).is_some_and(|b| b.eq_ignore_ascii_case(&b'x'))
        && s.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
    {
        i += 2;
        base = 16;
    }
    if base == 0 {
        base = if s.get(i) == Some(&b'0') { 8 } else { 10 };
    }
    let (start, mut value, mut over) = (i, 0u64, false);
    while let Some(d) = s.get(i).and_then(|&b| (b as char).to_digit(base)) {
        match value.checked_mul(u64::from(base)).and_then(|v| v.checked_add(u64::from(d))) {
            Some(v) => value = v,
            None => over = true,
        }
        i += 1;
    }
    if i == start {
        return (0, 0);
    }
    if signed {
        let limit = i64::MAX as u64 + u64::from(negative);
        if over || value > limit {
            over = true;
            value = limit;
        }
    } else if over {
        value = u64::MAX;
    }
    if over {
        set_errno(34);
    }
    if negative && !(over && !signed) {
        value = value.wrapping_neg();
    }
    (value, i)
}

/// The longest prefix of `s` that reads as a decimal float.
fn float(s: &[u8]) -> (f64, usize) {
    let lead = s.iter().take_while(|b| b.is_ascii_whitespace()).count();
    let mut end = lead;
    let mut best = (0.0, 0);
    while end < s.len() && end - lead < 400 {
        end += 1;
        if let Some(v) = std::str::from_utf8(&s[lead..end]).ok().and_then(|t| t.parse::<f64>().ok()) {
            best = (v, end);
        }
    }
    best
}

fn numbers(name: &str) -> Option<Handler> {
    let whole = |signed: bool| {
        simple(move |c| {
            // SAFETY: a guest string.
            let (v, used) = integer(unsafe { cstr(c.x(0)) }, c.x(2) as u32, signed);
            if c.x(1) != 0 {
                // SAFETY: the guest's `char**`.
                unsafe { write(c.x(1), c.x(0) + used as u64) };
            }
            v
        })
    };
    let real = |single: bool| {
        void(move |c| {
            // SAFETY: a guest string.
            let (v, used) = float(unsafe { cstr(c.x(0)) });
            if c.x(1) != 0 {
                // SAFETY: the guest's `char**`.
                unsafe { write(c.x(1), c.x(0) + used as u64) };
            }
            let bits = if single { u64::from((v as f32).to_bits()) } else { v.to_bits() };
            c.set_v(0, [bits, 0]);
        })
    };
    match name {
        "strtol" | "strtoll" | "strtoll_l" => whole(true),
        "strtoul" | "strtoull" | "strtoull_l" => whole(false),
        "strtod" => real(false),
        "strtof" => real(true),
        // SAFETY (each): a guest string.
        "atoi" | "atol" | "atoll" => simple(|c| integer(unsafe { cstr(c.x(0)) }, 10, true).0),
        "atof" => void(|c| c.set_v(0, [float(unsafe { cstr(c.x(0)) }).0.to_bits(), 0])),
        "isspace" => simple(|c| u64::from(matches!(c.x(0) as u8, 9..=13 | 32))),
        "tolower" => simple(|c| u64::from((c.x(0) as u8).to_ascii_lowercase())),
        "toupper" => simple(|c| u64::from((c.x(0) as u8).to_ascii_uppercase())),
        _ => None,
    }
}

fn strings(name: &str) -> Option<Handler> {
    match name {
        "strrchr" => simple(|c| {
            // SAFETY: a guest string.
            let s = unsafe { cstr(c.x(0)) };
            let want = c.x(1) as u8;
            if want == 0 {
                return c.x(0) + s.len() as u64;
            }
            s.iter().rposition(|&b| b == want).map_or(0, |i| c.x(0) + i as u64)
        }),
        "memrchr" => simple(|c| {
            // SAFETY: the guest's buffer of x2 bytes.
            let s = unsafe { std::slice::from_raw_parts(c.x(0) as *const u8, c.x(2) as usize) };
            s.iter().rposition(|&b| b == c.x(1) as u8).map_or(0, |i| c.x(0) + i as u64)
        }),
        "strcpy" | "__strcpy_chk" => simple(|c| {
            // SAFETY: a guest string and a buffer that holds it.
            unsafe {
                let s = cstr(c.x(1));
                std::ptr::copy(s.as_ptr(), c.x(0) as *mut u8, s.len() + 1);
            }
            c.x(0)
        }),
        "strcat" | "__strcat_chk" => simple(|c| {
            // SAFETY: guest strings, the first with room for both.
            unsafe {
                let end = c.x(0) + cstr(c.x(0)).len() as u64;
                let s = cstr(c.x(1));
                std::ptr::copy(s.as_ptr(), end as *mut u8, s.len() + 1);
            }
            c.x(0)
        }),
        "strncat" => simple(|c| {
            // SAFETY: as above; at most x2 bytes of the second and a NUL.
            unsafe {
                let end = c.x(0) + cstr(c.x(0)).len() as u64;
                let n = strnlen(c.x(1), c.x(2));
                std::ptr::copy(c.x(1) as *const u8, end as *mut u8, n as usize);
                write(end + n, 0u8);
            }
            c.x(0)
        }),
        "strerror" => simple(|c| leak_str(message(c.x(0) as i32).as_bytes())),
        // POSIX `strerror_r` returns 0; GNU's returns the buffer.
        "strerror_r" | "__gnu_strerror_r" => {
            let gnu = name == "__gnu_strerror_r";
            simple(move |c| {
                copy_out(c.x(1), c.x(2), message(c.x(0) as i32).as_bytes());
                if gnu {
                    c.x(1)
                } else {
                    0
                }
            })
        }
        // SAFETY (each): the guest's own C strings and buffers.
        "strcmp" => simple(|c| unsafe { compare(c.x(0), c.x(1), u64::MAX, false) }),
        "strncmp" => simple(|c| unsafe { compare(c.x(0), c.x(1), c.x(2), false) }),
        "strcasecmp" => simple(|c| unsafe { compare(c.x(0), c.x(1), u64::MAX, true) }),
        "strncasecmp" => simple(|c| unsafe { compare(c.x(0), c.x(1), c.x(2), true) }),
        "strlen" | "__strlen_chk" => simple(|c| unsafe { cstr(c.x(0)) }.len() as u64),
        "strnlen" => simple(|c| strnlen(c.x(0), c.x(1))),
        "strncpy" | "__strncpy_chk" | "__strncpy_chk2" => simple(|c| {
            let (d, s, n) = (c.x(0), c.x(1), c.x(2));
            let len = strnlen(s, n);
            // SAFETY: the guest's buffers; strncpy writes exactly n bytes.
            unsafe {
                std::ptr::copy(s as *const u8, d as *mut u8, len as usize);
                std::ptr::write_bytes((d + len) as *mut u8, 0, (n - len) as usize);
            }
            d
        }),
        "strstr" => simple(|c| {
            // SAFETY: two guest strings.
            let (h, n) = unsafe { (cstr(c.x(0)), cstr(c.x(1))) };
            if n.is_empty() {
                return c.x(0);
            }
            h.windows(n.len()).position(|w| w == n).map_or(0, |i| c.x(0) + i as u64)
        }),
        "strchr" | "__strchr_chk" => simple(|c| {
            // SAFETY: a guest string.
            let s = unsafe { cstr(c.x(0)) };
            let want = c.x(1) as u8;
            if want == 0 {
                return c.x(0) + s.len() as u64;
            }
            s.iter().position(|&b| b == want).map_or(0, |i| c.x(0) + i as u64)
        }),
        "memchr" => simple(|c| {
            // SAFETY: the guest's buffer of x2 bytes.
            let s = unsafe { std::slice::from_raw_parts(c.x(0) as *const u8, c.x(2) as usize) };
            s.iter().position(|&b| b == c.x(1) as u8).map_or(0, |i| c.x(0) + i as u64)
        }),
        "memcpy" | "memmove" | "__memcpy_chk" | "__memmove_chk" => simple(|c| {
            // SAFETY: the guest's buffers; `copy` allows overlap.
            unsafe { std::ptr::copy(c.x(1) as *const u8, c.x(0) as *mut u8, c.x(2) as usize) };
            c.x(0)
        }),
        "memset" | "__memset_chk" => simple(|c| {
            // SAFETY: the guest's buffer.
            unsafe { std::ptr::write_bytes(c.x(0) as *mut u8, c.x(1) as u8, c.x(2) as usize) };
            c.x(0)
        }),
        "memcmp" => simple(|c| {
            let n = c.x(2) as usize;
            // SAFETY: two guest buffers of n bytes.
            let (a, b) = unsafe {
                (std::slice::from_raw_parts(c.x(0) as *const u8, n), std::slice::from_raw_parts(c.x(1) as *const u8, n))
            };
            a.cmp(b) as i32 as i64 as u64
        }),
        _ => None,
    }
}

/// `malloc` over Rust's allocator, with the size kept in the 16 bytes before
/// the block.
pub fn allocate(size: u64, align: u64) -> u64 {
    let align = align.max(16);
    let Some(total) = size.checked_add(align).filter(|&t| t < 1 << 40) else {
        set_errno(ENOMEM);
        return 0;
    };
    let Ok(layout) = std::alloc::Layout::from_size_align(total as usize, align as usize) else {
        set_errno(ENOMEM);
        return 0;
    };
    // SAFETY: the size is at least `align`, so not zero.
    let p = unsafe { std::alloc::alloc_zeroed(layout) } as u64;
    if p == 0 {
        set_errno(ENOMEM);
        return 0;
    }
    let user = p + align;
    // SAFETY: the 16 bytes before `user` are inside the block.
    unsafe {
        write(user - 16, size);
        write(user - 8, align);
    }
    user
}

pub fn release(p: u64) {
    if p == 0 {
        return;
    }
    // SAFETY: a block from `allocate`, whose header says its layout.
    unsafe {
        let (size, align): (u64, u64) = (read(p - 16), read(p - 8));
        let layout = std::alloc::Layout::from_size_align_unchecked((size + align) as usize, align as usize);
        std::alloc::dealloc((p - align) as *mut u8, layout);
    }
}

fn heap(name: &str) -> Option<Handler> {
    match name {
        "malloc" => simple(|c| allocate(c.x(0), 16)),
        "calloc" => simple(|c| c.x(0).checked_mul(c.x(1)).map_or(0, |n| allocate(n, 16))),
        "memalign" | "aligned_alloc" => simple(|c| allocate(c.x(1), c.x(0))),
        "posix_memalign" => simple(|c| {
            let p = allocate(c.x(2), c.x(1));
            if p == 0 {
                return ENOMEM as u64;
            }
            // SAFETY: the guest's out-pointer.
            unsafe { write(c.x(0), p) };
            0
        }),
        "free" => void(|c| release(c.x(0))),
        "realloc" => simple(|c| {
            let (old, size) = (c.x(0), c.x(1));
            let new = allocate(size, 16);
            if old != 0 && new != 0 {
                // SAFETY: `old` is a live block whose header holds its size.
                unsafe {
                    let n = read::<u64>(old - 16).min(size);
                    std::ptr::copy_nonoverlapping(old as *const u8, new as *mut u8, n as usize);
                }
                release(old);
            }
            new
        }),
        "strdup" => simple(|c| {
            // SAFETY: a guest string.
            let s = unsafe { cstr(c.x(0)) };
            let p = allocate(s.len() as u64 + 1, 16);
            if p != 0 {
                // SAFETY: the new block is one longer than `s` and zeroed.
                unsafe { put(p, s) };
            }
            p
        }),
        _ => None,
    }
}

// The CPU the translator implements (upstream guest_libc.rs, design §1.3):
// FP, ASIMD, AES, PMULL, SHA1, SHA2, CRC32, FCMA, ASIMDDP. No LSE atomics.
pub const HWCAP: u64 = 1 | 2 | 8 | 16 | 32 | 64 | 128 | (1 << 14) | (1 << 20);

/// `/proc/self/auxv` and `getauxval` answer from the same list.
pub fn auxv() -> Vec<(u64, u64)> {
    static FIXED: std::sync::OnceLock<(u64, u64)> = std::sync::OnceLock::new();
    let &(platform, random) = FIXED.get_or_init(|| {
        let random = leak(16);
        let mut bytes = [0u8; 16];
        let _ = getrandom::getrandom(&mut bytes);
        // SAFETY: a 16-byte block.
        unsafe { put(random, &bytes) };
        (leak_str(b"aarch64"), random)
    });
    vec![
        (16, HWCAP),
        (26, 0),
        (6, 4096),
        (17, 100),
        (15, platform),
        (25, random),
        (11, 1000),
        (12, 1000),
        (13, 1000),
        (14, 1000),
        (23, 0),
    ]
}

pub fn cpus() -> u64 {
    std::thread::available_parallelism().map_or(1, |n| n.get() as u64)
}

/// The processor this thread is on, under the count [`cpus`] gives. The engine
/// sorts some of its work by it, and one answer for every thread would put them
/// all in the same place.
fn current_cpu() -> u64 {
    #[cfg(windows)]
    // SAFETY: a plain query.
    let n = u64::from(unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessorNumber() });
    #[cfg(unix)]
    // SAFETY: a plain query.
    let n = u64::try_from(unsafe { libc::sched_getcpu() }).unwrap_or(0);
    n % cpus().max(1)
}

/// Upstream's `bionic/mod.rs` property table, naming Tonic.
const PROPERTIES: &[(&str, &str)] = &[
    ("ro.build.version.sdk", "33"),
    ("ro.build.version.release", "13"),
    ("ro.product.model", "Tonic"),
    ("ro.product.manufacturer", "Tonic"),
    ("ro.product.brand", "tonic"),
    ("ro.product.device", "linux"),
    ("ro.product.name", "tonic"),
    ("ro.hardware", "tonic"),
    ("ro.board.platform", "tonic"),
    ("ro.debuggable", "0"),
    ("ro.secure", "1"),
];

/// Bytes of memory the guest is told the machine has.
const MEMORY: u64 = 8 << 30;

/// A line for the detailed log, the first time only: the engine asks for some
/// things it is refused thousands of times.
pub(crate) fn say_once(line: String) {
    if !crate::logs::detailed() {
        return;
    }
    static SAID: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);
    let Ok(mut said) = SAID.lock() else { return };
    let said = said.get_or_insert_default();
    if said.len() < 2000 && said.insert(line.clone()) {
        crate::logs::detail(line);
    }
}

fn process(name: &str) -> Option<Handler> {
    match name {
        "__errno" => simple(|_| guest::errno_address()),
        "getauxval" => simple(|c| {
            auxv().iter().find(|(t, _)| *t == c.x(0)).map_or_else(
                || {
                    set_errno(ENOENT);
                    0
                },
                |&(_, v)| v,
            )
        }),
        // bionic's selector numbers.
        "sysconf" => simple(|c| match c.x(0) as i32 {
            6 => 100,
            11 => 1024,
            39 | 40 => 4096,
            96 | 97 => cpus(),
            98 => MEMORY / 4096,
            99 => MEMORY / 8192,
            other => {
                println!("sysconf({other}) unknown");
                set_errno(EINVAL);
                FAIL
            }
        }),
        "sysinfo" => simple(|c| {
            let p = c.x(0);
            // SAFETY: the guest's 112-byte struct sysinfo.
            unsafe {
                std::ptr::write_bytes(p as *mut u8, 0, 112);
                write(p, cordial_guest::monotonic()[0]);
                write(p + 32, MEMORY);
                write(p + 40, MEMORY / 2);
                write(p + 80, 1u16);
                write(p + 104, 1u32);
            }
            0
        }),
        "getpagesize" => simple(|_| 4096),
        "getpid" => simple(|_| u64::from(std::process::id())),
        "gettid" => simple(|_| cordial_guest::pthread_self() & 0x7fff_ffff),
        "getuid" | "geteuid" => simple(|_| 1000),
        "sched_getcpu" => simple(|_| current_cpu()),
        "sched_yield" => simple(|_| {
            std::thread::yield_now();
            0
        }),
        // PR_SET_DUMPABLE, PR_SET_NAME, PR_SET_THP_DISABLE, PR_GET_THP_DISABLE
        // and PR_SET_VMA ask for nothing we keep.
        "prctl" => simple(|c| match c.x(0) {
            // PR_SET_NAME, which the timing log shows.
            15 if cordial_guest::timing::on() => {
                cordial_guest::timing::name_thread(cordial_guest::pthread_self(), text(c.x(1)));
                0
            }
            4 | 15 | 41 | 42 | 0x5356_4d41 => 0,
            other => {
                crate::logs::detail(format_args!("prctl({other}) refused"));
                set_errno(EINVAL);
                FAIL
            }
        }),
        "getenv" => simple(|c| {
            say_once(format!("getenv({}) -> unset", text(c.x(0))));
            0
        }),
        "__system_property_get" => simple(|c| {
            let key = text(c.x(0));
            let value = PROPERTIES.iter().find(|(k, _)| *k == key).map_or("", |(_, v)| *v);
            if c.x(1) == 0 {
                return 0;
            }
            // SAFETY: the guest's PROP_VALUE_MAX (92) buffer; every value is shorter.
            unsafe {
                put(c.x(1), value.as_bytes());
                write(c.x(1) + value.len() as u64, 0u8);
            }
            value.len() as u64
        }),
        "android_get_device_api_level" => simple(|_| 33),
        "abort" | "__stack_chk_fail" => Some(handler(|c| {
            Err(Fault::Unsupported { thunk: c.name().into(), why: format!("the engine aborted, from {:#x}", c.x(30)) })
        })),
        // Nothing unloads and the process ends without running them.
        "__cxa_atexit" | "__cxa_thread_atexit_impl" => simple(|_| 0),
        "__cxa_finalize" => void(|_| {}),
        "__android_log_write" => simple(|c| {
            crate::logs::engine(&text(c.x(1)), &text(c.x(2)));
            1
        }),
        "arc4random_buf" => void(|c| {
            // SAFETY: the guest's buffer of x1 bytes.
            let b = unsafe { std::slice::from_raw_parts_mut(c.x(0) as *mut u8, c.x(1) as usize) };
            getrandom::getrandom(b).expect("the system's random source");
        }),
        "rand" => simple(|_| {
            let state = &crate::system::SEED;
            let next = |s: u64| s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let old = state.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |s| Some(next(s))).unwrap_or(1);
            (next(old) >> 33) & 0x7fff_ffff
        }),
        _ => None,
    }
}

fn now() -> std::time::Duration {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default()
}

fn time(name: &str) -> Option<Handler> {
    match name {
        "time" => simple(|c| {
            let t = now().as_secs();
            if c.x(0) != 0 {
                // SAFETY: the guest's time_t.
                unsafe { write(c.x(0), t) };
            }
            t
        }),
        // CLOCKS_PER_SEC is a million; wall time since the first call stands in
        // for processor time.
        "clock" => simple(|_| {
            static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            START.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64
        }),
        "gettimeofday" => simple(|c| {
            let t = now();
            if c.x(0) != 0 {
                // SAFETY: the guest's struct timeval.
                unsafe {
                    write(c.x(0), t.as_secs());
                    write(c.x(0) + 8, u64::from(t.subsec_micros()));
                }
            }
            0
        }),
        "clock_gettime" => simple(|c| {
            let t = match c.x(0) as i32 {
                0 | 5 => [now().as_secs() as i64, i64::from(now().subsec_nanos())],
                1 | 2 | 3 | 4 | 6 | 7 => cordial_guest::monotonic(),
                _ => {
                    set_errno(EINVAL);
                    return FAIL;
                }
            };
            // SAFETY: the guest's struct timespec.
            unsafe { write(c.x(1), t) };
            0
        }),
        "nanosleep" => simple(|c| {
            // SAFETY: the guest's struct timespec.
            let [s, n]: [u64; 2] = unsafe { read(c.x(0)) };
            std::thread::sleep(std::time::Duration::new(s, n.min(999_999_999) as u32));
            0
        }),
        "usleep" => simple(|c| {
            std::thread::sleep(std::time::Duration::from_micros(c.x(0)));
            0
        }),
        _ => None,
    }
}

fn locale(name: &str) -> Option<Handler> {
    // One locale, UTF-8. The handles only have to be distinct and non-null.
    match name {
        "newlocale" => simple(|_| leak(8)),
        "uselocale" => simple(|c| {
            static CURRENT: Mutex<u64> = Mutex::new(FAIL);
            let mut cur = CURRENT.lock().unwrap();
            let old = *cur;
            if c.x(0) != 0 {
                *cur = c.x(0);
            }
            old
        }),
        "freelocale" => void(|_| {}),
        "__ctype_get_mb_cur_max" => simple(|_| 4),
        "mbtowc" => simple(|c| {
            let (out, s, n) = (c.x(0), c.x(1), c.x(2) as usize);
            if s == 0 {
                return 0;
            }
            // SAFETY: the guest says `n` bytes are readable, up to a NUL.
            let bytes: Vec<u8> = (0..n.min(4)).map(|i| unsafe { read::<u8>(s + i as u64) }).collect();
            let valid = match std::str::from_utf8(&bytes) {
                Ok(v) => v,
                Err(e) => std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or(""),
            };
            let Some(ch) = valid.chars().next() else { return FAIL };
            if out != 0 {
                // SAFETY: the guest's wchar_t.
                unsafe { write(out, u32::from(ch)) };
            }
            if ch == '\0' {
                0
            } else {
                ch.len_utf8() as u64
            }
        }),
        _ => None,
    }
}

/// `mmap`, files included. The arena only maps anonymous memory, so a file is
/// read into some, which the engine cannot tell apart unless the file changes
/// underneath. A shared mapping it can write to would have to reach the file,
/// so that is still refused.
fn map(a: u64, len: u64, prot: u64, flags: u64, fd: u64, off: u64, site: u64) -> Result<Result<u64, std::ffi::c_int>, Fault> {
    use cordial_guest::code;
    const SHARED: u64 = 1;
    const PRIVATE: u64 = 2;
    const FIXED: u64 = 0x10;
    const ANONYMOUS: u64 = 0x20;
    const WRITE: u64 = 2;
    if !cfg!(windows) || flags & ANONYMOUS != 0 || (flags & SHARED != 0 && flags & PRIVATE == 0 && prot & WRITE != 0) {
        return code::mmap(a, len, prot, flags, fd, off, site);
    }
    let anonymous = flags & FIXED | PRIVATE | ANONYMOUS;
    let at = match code::mmap(a, len, 3, anonymous, u64::MAX, 0, site)? {
        Ok(at) => at,
        Err(e) => return Ok(Err(e)),
    };
    // SAFETY: just mapped, `len` bytes, writable, and not yet given out.
    let into = unsafe { std::slice::from_raw_parts_mut(at as *mut u8, len as usize) };
    let done = match crate::fd::read_at(fd as i32, off, into) {
        Ok(_) => code::mprotect(at, len, prot, site)?.map(|_| at),
        Err(e) => Err(e),
    };
    if done.is_err() {
        let _ = code::munmap(at, len, site)?;
    }
    Ok(done)
}

#[cfg(all(test, windows))]
mod map_tests {
    use super::*;

    #[test]
    fn a_file_is_mapped_by_reading_it() {
        let path = std::env::temp_dir().join(format!("tonic-map-{}", std::process::id()));
        std::fs::write(&path, b"abcdefgh".repeat(1024)).unwrap();
        let fd = crate::fd::add(crate::fd::Node::File(std::fs::File::open(&path).unwrap()), 0) as u64;
        // Read-only and shared, as the engine maps its cache.
        let at = map(0, 8192, 1, 0x4001, fd, 4096, 0).unwrap().unwrap();
        // SAFETY: just mapped, readable.
        assert_eq!(unsafe { std::slice::from_raw_parts(at as *const u8, 8) }, b"abcdefgh");
        assert!(map(0, 8192, 3, 1, fd, 0, 0).unwrap().is_err(), "writes would be lost");
        cordial_guest::code::munmap(at, 8192, 0).unwrap().unwrap();
        crate::fd::close(fd as i32).unwrap();
        std::fs::remove_file(path).unwrap();
    }
}

fn mapping(name: &str) -> Option<Handler> {
    use cordial_guest::code;
    fn done(c: &Call, r: Result<Result<u64, std::ffi::c_int>, Fault>) -> Result<(), Fault> {
        match r? {
            Ok(v) => c.set_x(0, v),
            Err(e) => {
                set_errno(e);
                c.set_x(0, FAIL);
            }
        }
        Ok(())
    }
    Some(match name {
        "mmap" | "mmap64" => handler(|c| done(c, map(c.x(0), c.x(1), c.x(2), c.x(3), c.x(4), c.x(5), c.x(30)))),
        "munmap" => handler(|c| done(c, code::munmap(c.x(0), c.x(1), c.x(30)))),
        "mprotect" => handler(|c| done(c, code::mprotect(c.x(0), c.x(1), c.x(2), c.x(30)))),
        "madvise" => handler(|c| done(c, code::madvise(c.x(0), c.x(1), c.x(2) as std::ffi::c_int, c.x(30)))),
        _ => return None,
    })
}

/// `dlopen` and friends over the imports already answered and the engine's own
/// exports. Nothing else is loaded from disk.
fn dynamic(name: &str) -> Option<Handler> {
    static ERROR: Mutex<Option<String>> = Mutex::new(None);
    match name {
        "dlopen" => simple(|c| {
            let file = if c.x(0) == 0 { String::new() } else { text(c.x(0)) };
            if file == "libvulkan.so" || file == "libvulkan.so.1" {
                if crate::graphics::available() {
                    return crate::graphics::HANDLE;
                }
                *ERROR.lock().unwrap() = Some("dlopen failed: no Vulkan on this computer".into());
                return 0;
            }
            const HERE: [&str; 11] = [
                "",
                "libc.so",
                "libm.so",
                "libdl.so",
                "liblog.so",
                "libandroid.so",
                "libEGL.so",
                "libGLESv2.so",
                "libmediandk.so",
                "libOpenSLES.so",
                "libroblox.so",
            ];
            let base = file.rsplit('/').next().unwrap_or("");
            match HERE.iter().position(|n| *n == base) {
                Some(i) => 0x1000 + i as u64,
                None => {
                    crate::logs::detail(format_args!("dlopen({file}) -> not available"));
                    *ERROR.lock().unwrap() = Some(format!("dlopen failed: library \"{file}\" not found"));
                    0
                }
            }
        }),
        "dlsym" => simple(|c| {
            let symbol = text(c.x(1));
            let found = if c.x(0) == crate::graphics::HANDLE || symbol.starts_with("vk") {
                crate::graphics::symbol(c.runtime(), &symbol)
            } else {
                guest::SYMBOLS.lock().unwrap().get(&symbol).copied()
            };
            found.unwrap_or_else(|| {
                crate::logs::detail(format_args!("dlsym({symbol}) -> not found"));
                *ERROR.lock().unwrap() = Some(format!("undefined symbol: {symbol}"));
                0
            })
        }),
        "dlerror" => simple(|_| ERROR.lock().unwrap().take().map_or(0, |e| leak_str(e.as_bytes()))),
        "dlclose" => simple(|_| 0),
        _ => None,
    }
}

/// An arm64 Linux system call, from `syscall()` or a raw `svc #0`.
fn system(nr: u64, args: [u64; 6]) -> Result<i64, Fault> {
    Ok(match nr {
        98 => crate::futex::futex(args),
        172 => i64::from(std::process::id()),
        178 => (cordial_guest::pthread_self() & 0x7fff_ffff) as i64,
        278 => {
            // SAFETY: the guest's buffer and its length.
            let buffer = unsafe { std::slice::from_raw_parts_mut(args[0] as *mut u8, args[1] as usize) };
            match getrandom::getrandom(buffer) {
                Ok(()) => args[1] as i64,
                Err(_) => -i64::from(ENOSYS),
            }
        }
        93 | 94 => return Err(Fault::Exit { function: "syscall".into(), status: args[0] as i32 }),
        43 | 44 | 56 | 57 | 62 | 63 | 64 | 79 | 80 => match crate::files::raw(nr, args) {
            Some(Ok(v)) => v as i64,
            Some(Err(e)) => -i64::from(e),
            None => -i64::from(ENOSYS),
        },
        _ => {
            println!("syscall {nr} is not written; ENOSYS");
            -i64::from(ENOSYS)
        }
    })
}

pub fn raw_syscall() -> Handler {
    handler(|c| {
        let r = system(c.x(8), [c.x(0), c.x(1), c.x(2), c.x(3), c.x(4), c.x(5)])?;
        c.set_x(0, r as u64);
        Ok(())
    })
}

pub fn find(name: &str) -> Option<Handler> {
    if let Some(h) = crate::android::find(name) {
        return Some(h);
    }
    // No OpenSL ES here: `SL_RESULT_FEATURE_UNSUPPORTED`, so that the sound
    // library moves on to Android's `AudioTrack`, which plays (`wave_out.cpp`).
    if name == "slCreateEngine" {
        return simple(|_| 12);
    }
    if name == "syscall" {
        return Some(handler(|c| {
            let r = system(c.x(0), [c.x(1), c.x(2), c.x(3), c.x(4), c.x(5), c.x(6)])?;
            if r < 0 {
                set_errno(-r as i32);
                c.set_x(0, FAIL);
            } else {
                c.set_x(0, r as u64);
            }
            Ok(())
        }));
    }
    math(name)
        .or_else(|| strings(name))
        .or_else(|| numbers(name))
        .or_else(|| heap(name))
        .or_else(|| process(name))
        .or_else(|| time(name))
        .or_else(|| locale(name))
        .or_else(|| mapping(name))
        .or_else(|| dynamic(name))
        .or_else(|| crate::files::find(name))
        .or_else(|| crate::net::find(name))
        .or_else(|| crate::time::find(name))
        .or_else(|| crate::scan::find(name))
        .or_else(|| crate::system::find(name))
        .or_else(|| crate::rest::find(name))
}
