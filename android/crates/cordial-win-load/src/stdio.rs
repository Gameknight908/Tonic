//! `printf` formatting, a few read-only files the engine looks at while
//! loading, and Android's log.
//!
//! The files are made here, not read from the host: Windows has no `/proc`,
//! and a Linux host's would describe an x86 CPU.


use cordial_guest::{Call, Handler, Ty, VaList};

use crate::data::{standard_files, FILE_BYTES};
use crate::guest::{cstr, handler, put, text};


/// Where the next variadic argument comes from.
pub enum Args<'a> {
    /// A `...` call: what follows the named arguments, by AAPCS64.
    Registers {
        call: &'a Call<'a>,
        x: u32,
        v: u32,
        stack: u64,
    },
    List(VaList),
}

impl<'a> Args<'a> {
    pub fn after(call: &'a Call<'a>, named: u32) -> Args<'a> {
        Args::Registers { call, x: named, v: 0, stack: 0 }
    }

    pub(crate) fn next(&mut self, ty: Ty) -> u64 {
        match self {
            Args::List(l) => l.next(ty),
            Args::Registers { call, x, v, stack } => {
                if ty.is_fp() && *v < 8 {
                    *v += 1;
                    call.v(*v - 1)[0]
                } else if !ty.is_fp() && *x < 8 {
                    *x += 1;
                    call.x(*x - 1)
                } else {
                    *stack += 1;
                    call.stack_word(*stack - 1)
                }
            }
        }
    }
}

#[derive(Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
}

impl Spec {
    /// Pads `sign` + `body` to the width.
    fn emit(&self, out: &mut Vec<u8>, sign: &str, body: &[u8], zeros_allowed: bool) {
        let pad = self.width.saturating_sub(sign.len() + body.len());
        let zeros = self.zero && zeros_allowed && !self.left;
        if !self.left && !zeros {
            out.resize(out.len() + pad, b' ');
        }
        out.extend_from_slice(sign.as_bytes());
        if zeros {
            out.resize(out.len() + pad, b'0');
        }
        out.extend_from_slice(body);
        if self.left {
            out.resize(out.len() + pad, b' ');
        }
    }
}

fn trim_zeros(s: &str) -> String {
    let (digits, exp) = s.find('e').map_or((s, ""), |i| s.split_at(i));
    let digits = if digits.contains('.') { digits.trim_end_matches('0').trim_end_matches('.') } else { digits };
    format!("{digits}{exp}")
}

/// C's `%e`: at least two exponent digits and always a sign.
fn exponential(v: f64, precision: usize) -> String {
    let s = format!("{v:.precision$e}");
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let e: i32 = e.parse().unwrap_or(0);
    format!("{m}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs())
}

/// The magnitude of `v` as conversion `conv` writes it.
fn float_body(v: f64, conv: u8, precision: Option<usize>, alt: bool) -> String {
    let v = v.abs();
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return "inf".into();
    }
    let p = precision.unwrap_or(6).min(1000);
    match conv.to_ascii_lowercase() {
        b'f' => format!("{v:.p$}"),
        b'e' => exponential(v, p),
        _ => {
            let p = p.max(1);
            let rounded = exponential(v, p - 1);
            let x: i64 = rounded.split_once('e').and_then(|(_, e)| e.parse().ok()).unwrap_or(0);
            let s = if x < -4 || x >= p as i64 { rounded } else { format!("{v:.*}", (p as i64 - 1 - x) as usize) };
            if alt {
                s
            } else {
                trim_zeros(&s)
            }
        }
    }
}

/// `printf` as bionic does it, for the conversions in ordinary use.
///
/// # Safety
/// `fmt` and every `%s` argument must be guest strings.
pub unsafe fn format(fmt: &[u8], args: &mut Args) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < fmt.len() {
        if fmt[i] != b'%' {
            out.push(fmt[i]);
            i += 1;
            continue;
        }
        i += 1;
        let mut s = Spec::default();
        while let Some(&f) = fmt.get(i) {
            match f {
                b'-' => s.left = true,
                b'+' => s.plus = true,
                b' ' => s.space = true,
                b'#' => s.alt = true,
                b'0' => s.zero = true,
                b'\'' => {}
                _ => break,
            }
            i += 1;
        }
        let number = |i: &mut usize| {
            let mut n = 0usize;
            while let Some(d) = fmt.get(*i).filter(|d| d.is_ascii_digit()) {
                n = (n * 10 + usize::from(d - b'0')).min(1 << 20);
                *i += 1;
            }
            n
        };
        if fmt.get(i) == Some(&b'*') {
            let w = args.next(Ty::I32) as i32;
            s.left |= w < 0;
            s.width = (w.unsigned_abs() as usize).min(1 << 20);
            i += 1;
        } else {
            s.width = number(&mut i);
        }
        if fmt.get(i) == Some(&b'.') {
            i += 1;
            if fmt.get(i) == Some(&b'*') {
                let p = args.next(Ty::I32) as i32;
                s.precision = (p >= 0).then_some((p as usize).min(1 << 20));
                i += 1;
            } else {
                s.precision = Some(number(&mut i));
            }
        }
        // Length: the number of bits an integer argument has.
        let mut bits = 32;
        while let Some(&l) = fmt.get(i) {
            bits = match l {
                b'h' if bits == 16 => 8,
                b'h' => 16,
                b'l' | b'j' | b'z' | b't' | b'q' | b'L' => 64,
                _ => break,
            };
            i += 1;
        }
        let Some(&conv) = fmt.get(i) else { break };
        i += 1;
        match conv {
            b'%' => out.push(b'%'),
            b'c' => {
                let c = args.next(Ty::I32) as u8;
                s.emit(&mut out, "", &[c], false);
            }
            b's' => {
                let p = args.next(Ty::Ptr);
                let text = if p == 0 {
                    b"(null)".as_slice()
                } else if let Some(limit) = s.precision {
                    // Not to be read past `limit`: it may have no NUL.
                    let mut n = 0;
                    // SAFETY: the caller's.
                    while n < limit && unsafe { *((p as usize + n) as *const u8) } != 0 {
                        n += 1;
                    }
                    // SAFETY: `n` readable bytes.
                    unsafe { std::slice::from_raw_parts(p as *const u8, n) }
                } else {
                    // SAFETY: the caller's.
                    unsafe { cstr(p) }
                };
                s.emit(&mut out, "", text, false);
            }
            b'd' | b'i' | b'u' | b'x' | b'X' | b'o' | b'p' => {
                let raw = args.next(if bits == 64 || conv == b'p' { Ty::I64 } else { Ty::I32 });
                let bits = if conv == b'p' { 64 } else { bits };
                let signed = matches!(conv, b'd' | b'i');
                let shift = 64 - bits;
                let value =
                    if signed { (((raw << shift) as i64) >> shift).unsigned_abs() } else { (raw << shift) >> shift };
                let negative = signed && ((raw << shift) as i64) < 0;
                let mut body = match conv {
                    b'x' | b'p' => format!("{value:x}"),
                    b'X' => format!("{value:X}"),
                    b'o' => format!("{value:o}"),
                    _ => value.to_string(),
                };
                if let Some(p) = s.precision {
                    if p == 0 && value == 0 {
                        body.clear();
                    }
                    while body.len() < p {
                        body.insert(0, '0');
                    }
                }
                let sign = match conv {
                    b'd' | b'i' if negative => "-",
                    b'd' | b'i' if s.plus => "+",
                    b'd' | b'i' if s.space => " ",
                    b'x' if s.alt && value != 0 => "0x",
                    b'X' if s.alt && value != 0 => "0X",
                    b'o' if s.alt && !body.starts_with('0') => "0",
                    b'p' => "0x",
                    _ => "",
                };
                let zeros = s.precision.is_none();
                s.emit(&mut out, sign, body.as_bytes(), zeros);
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' => {
                let v = f64::from_bits(args.next(Ty::F64));
                let mut body = float_body(v, conv, s.precision, s.alt);
                if conv.is_ascii_uppercase() {
                    body = body.to_uppercase();
                }
                let sign = if v.is_sign_negative() && !v.is_nan() {
                    "-"
                } else if s.plus {
                    "+"
                } else if s.space {
                    " "
                } else {
                    ""
                };
                s.emit(&mut out, sign, body.as_bytes(), v.is_finite());
            }
            other => {
                println!("printf conversion %{} is not written", other as char);
                out.push(b'?');
            }
        }
    }
    out
}

/// `snprintf`'s ending: write what fits, NUL included, and return the length
/// the whole string has.
fn bounded(dest: u64, size: u64, text: &[u8]) -> u64 {
    if size > 0 {
        let n = text.len().min(size as usize - 1);
        // SAFETY: the guest's buffer of `size` bytes.
        unsafe {
            put(dest, &text[..n]);
            *((dest as usize + n) as *mut u8) = 0;
        }
    }
    text.len() as u64
}

fn write_stream(stream: u64, bytes: &[u8]) {
    crate::files::write_stream(stream, bytes);
}

fn simple(f: impl Fn(&Call) -> u64 + Send + Sync + 'static) -> Option<Handler> {
    Some(handler(move |c| {
        let v = f(c);
        c.set_x(0, v);
        Ok(())
    }))
}

/// A printing call: the format is argument `fmt`, and what follows it is
/// either variadic or one `va_list`.
///
/// # Safety
/// As `format`.
unsafe fn render(c: &Call, fmt: u32, list: bool) -> Vec<u8> {
    let mut args = if list {
        // SAFETY: the argument after the format is the caller's `va_list`.
        Args::List(unsafe { VaList::read(c.x(fmt + 1)) })
    } else {
        Args::after(c, fmt + 1)
    };
    // SAFETY: the caller's.
    unsafe { format(cstr(c.x(fmt)), &mut args) }
}

pub fn find(name: &str) -> Option<Handler> {
    // SAFETY (the printing arms): the guest's own format and arguments.
    match name {
        "snprintf" => simple(|c| bounded(c.x(0), c.x(1), &unsafe { render(c, 2, false) })),
        "vsnprintf" => simple(|c| bounded(c.x(0), c.x(1), &unsafe { render(c, 2, true) })),
        "__vsnprintf_chk" => simple(|c| bounded(c.x(0), c.x(1), &unsafe { render(c, 4, true) })),
        "sprintf" => simple(|c| bounded(c.x(0), u64::MAX >> 16, &unsafe { render(c, 1, false) })),
        "__vsprintf_chk" => simple(|c| bounded(c.x(0), c.x(2), &unsafe { render(c, 3, true) })),
        "vasprintf" => simple(|c| {
            let t = unsafe { render(c, 1, true) };
            let p = crate::libc::allocate(t.len() as u64 + 1, 16);
            if p != 0 {
                unsafe { put(p, &t) };
            }
            // SAFETY: the guest's `char**`.
            unsafe { *(c.x(0) as *mut u64) = p };
            if p == 0 {
                u64::MAX
            } else {
                t.len() as u64
            }
        }),
        "printf" => simple(|c| {
            let t = unsafe { render(c, 0, false) };
            write_stream(standard_files() + FILE_BYTES as u64, &t);
            t.len() as u64
        }),
        "fprintf" | "vfprintf" => {
            let list = name == "vfprintf";
            simple(move |c| {
                let t = unsafe { render(c, 1, list) };
                write_stream(c.x(0), &t);
                t.len() as u64
            })
        }
        "__android_log_print" => simple(|c| {
            let t = unsafe { render(c, 2, false) };
            println!("[engine] {}: {}", text(c.x(1)), String::from_utf8_lossy(&t));
            1
        }),
        "__android_log_vprint" => simple(|c| {
            let t = unsafe { render(c, 2, true) };
            println!("[engine] {}: {}", text(c.x(1)), String::from_utf8_lossy(&t));
            1
        }),
        "puts" => simple(|c| {
            println!("{}", text(c.x(0)));
            0
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_match_c() {
        // Values as glibc prints them.
        for (conv, precision, v, want) in [
            (b'f', None, 3.5, "3.500000"),
            (b'f', Some(2), 0.005, "0.01"),
            (b'e', Some(3), 1234.5, "1.234e+03"),
            (b'g', None, 100.0, "100"),
            (b'g', None, 1e-5, "1e-05"),
            (b'g', None, 1234567.0, "1.23457e+06"),
            (b'g', None, 0.0001, "0.0001"),
            (b'g', Some(3), 999.9, "1e+03"),
            (b'g', None, 0.0, "0"),
        ] {
            assert_eq!(float_body(v, conv, precision, false), want, "%{} {v}", conv as char);
        }
    }
}
