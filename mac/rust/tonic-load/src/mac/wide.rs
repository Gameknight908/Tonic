// SPDX-License-Identifier: GPL-3.0-or-later
//! Wide strings, the `_l` locale forms and `sscanf`. Mac's `wchar_t` is 32
//! bits and its multibyte text is UTF-8; every locale acts as "C".

use std::ffi::{CStr, c_char, c_int, c_void};

use super::basics::set_errno;
use super::format::VaList;
use super::table;

const EILSEQ: c_int = 92;

unsafe extern "C" {
    fn strtod(s: *const c_char, end: *mut *mut c_char) -> f64;
    fn _strtoi64(s: *const c_char, end: *mut *mut c_char, base: c_int) -> i64;
    fn _strtoui64(s: *const c_char, end: *mut *mut c_char, base: c_int) -> u64;
    fn strcoll(a: *const c_char, b: *const c_char) -> c_int;
    fn strftime(to: *mut u8, room: usize, format: *const c_char, tm: *const c_void) -> usize;
    fn tolower(c: c_int) -> c_int;
    fn toupper(c: c_int) -> c_int;
    #[link_name = "sscanf"]
    fn scan(text: *const c_char, format: *const c_char, ...) -> c_int;
}

/// The text up to its terminator.
unsafe fn wide<'a>(s: *const u32) -> &'a [u32] {
    let mut n = 0;
    while unsafe { *s.add(n) } != 0 {
        n += 1;
    }
    unsafe { std::slice::from_raw_parts(s, n) }
}

extern "sysv64" fn m_wcscmp(a: *const u32, b: *const u32) -> c_int {
    let (a, b) = unsafe { (wide(a), wide(b)) };
    a.cmp(b) as c_int
}
extern "sysv64" fn m_wcscoll(a: *const u32, b: *const u32, _locale: usize) -> c_int {
    m_wcscmp(a, b)
}
extern "sysv64" fn m_wcscpy(to: *mut u32, from: *const u32) -> *mut u32 {
    let from = unsafe { wide(from) };
    unsafe {
        std::ptr::copy_nonoverlapping(from.as_ptr(), to, from.len());
        *to.add(from.len()) = 0;
    }
    to
}
extern "sysv64" fn m_wcsncpy(to: *mut u32, from: *const u32, n: usize) -> *mut u32 {
    let from = unsafe { wide(from) };
    let taken = from.len().min(n);
    unsafe {
        std::ptr::copy_nonoverlapping(from.as_ptr(), to, taken);
        std::ptr::write_bytes(to.add(taken), 0, n - taken);
    }
    to
}
/// With no locale's ordering, the transformed string is the string.
extern "sysv64" fn m_wcsxfrm(to: *mut u32, from: *const u32, n: usize, _locale: usize) -> usize {
    let length = unsafe { wide(from) }.len();
    if length < n {
        m_wcscpy(to, from);
    }
    length
}
extern "sysv64" fn m_strxfrm(to: *mut u8, from: *const c_char, n: usize, _locale: usize) -> usize {
    let text = unsafe { CStr::from_ptr(from) }.to_bytes_with_nul();
    if text.len() <= n {
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), to, text.len()) };
    }
    text.len() - 1
}

/// Decodes one character from at most `n` bytes: the value and its length, 0
/// bytes when more are needed, or an error.
fn decode(bytes: &[u8]) -> Result<(u32, usize), ()> {
    let Some(&first) = bytes.first() else { return Ok((0, 0)) };
    let length = match first {
        0..0x80 => 1,
        0xc2..0xe0 => 2,
        0xe0..0xf0 => 3,
        0xf0..0xf5 => 4,
        _ => return Err(()),
    };
    let Some(sequence) = bytes.get(..length) else { return Ok((0, 0)) };
    let text = std::str::from_utf8(sequence).map_err(|_| ())?;
    text.chars().next().map(|c| (c.into(), length)).ok_or(())
}

/// Returns the bytes used, 0 for the terminator, -2 for half a character and -1
/// for bad input. A character split across calls is not remembered.
extern "sysv64" fn m_mbrtowc(to: *mut u32, from: *const u8, n: usize, _state: *mut c_void, _locale: usize) -> isize {
    if from.is_null() {
        return 0;
    }
    let mut taken = 0;
    while taken < n.min(4) && unsafe { *from.add(taken) } != 0 {
        taken += 1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(from, taken.max(usize::from(n != 0))) };
    match decode(bytes) {
        Ok((_, 0)) => -2,
        Ok((value, length)) => {
            if !to.is_null() {
                unsafe { *to = value };
            }
            if value == 0 { 0 } else { length as isize }
        }
        Err(()) => {
            set_errno(EILSEQ);
            -1
        }
    }
}
extern "sysv64" fn m_mbrlen(from: *const u8, n: usize, state: *mut c_void, locale: usize) -> isize {
    m_mbrtowc(std::ptr::null_mut(), from, n, state, locale)
}
extern "sysv64" fn m_btowc(c: c_int, _locale: usize) -> u32 {
    if (0..0x80).contains(&c) { c as u32 } else { u32::MAX }
}
extern "sysv64" fn m_wctob(c: u32, _locale: usize) -> c_int {
    if c < 0x80 { c as c_int } else { -1 }
}
extern "sysv64" fn m_wcrtomb(to: *mut u8, c: u32, _state: *mut c_void, _locale: usize) -> isize {
    if to.is_null() {
        return 1;
    }
    let Some(c) = char::from_u32(c) else {
        set_errno(EILSEQ);
        return -1;
    };
    let mut bytes = [0; 4];
    let text = c.encode_utf8(&mut bytes);
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), to, text.len()) };
    text.len() as isize
}
/// Converts up to `count` bytes (all, up to the terminator, when `count` is
/// `usize::MAX`) into at most `room` wide characters.
fn widen(to: *mut u32, from: &mut *const u8, count: usize, room: usize) -> isize {
    let mut at = *from;
    let (mut made, mut used) = (0, 0);
    while (to.is_null() || made < room) && used < count {
        let mut value = 0;
        let step = m_mbrtowc(&mut value, at, (count - used).min(4), std::ptr::null_mut(), 0);
        match step {
            -1 => return -1,
            -2 => break,
            0 => {
                if !to.is_null() {
                    unsafe { *to.add(made) = 0 };
                    *from = std::ptr::null();
                }
                return made as isize;
            }
            _ => {}
        }
        if !to.is_null() {
            unsafe { *to.add(made) = value };
        }
        made += 1;
        used += step as usize;
        at = unsafe { at.add(step as usize) };
    }
    if !to.is_null() {
        *from = at;
    }
    made as isize
}
extern "sysv64" fn m_mbsrtowcs(to: *mut u32, from: *mut *const u8, room: usize, _state: *mut c_void, _l: usize) -> isize {
    widen(to, unsafe { &mut *from }, usize::MAX, room)
}
extern "sysv64" fn m_mbsnrtowcs(
    to: *mut u32,
    from: *mut *const u8,
    count: usize,
    room: usize,
    _state: *mut c_void,
    _locale: usize,
) -> isize {
    widen(to, unsafe { &mut *from }, count, room)
}
extern "sysv64" fn m_wcsnrtombs(
    to: *mut u8,
    from: *mut *const u32,
    count: usize,
    room: usize,
    _state: *mut c_void,
    _locale: usize,
) -> isize {
    let mut at = unsafe { *from };
    let mut made = 0;
    for _ in 0..count {
        let c = unsafe { *at };
        let mut bytes = [0; 4];
        let length = m_wcrtomb(bytes.as_mut_ptr(), c, std::ptr::null_mut(), 0);
        if length < 0 {
            return -1;
        }
        let length = length as usize;
        if !to.is_null() {
            if made + length > room {
                break;
            }
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), to.add(made), length) };
        }
        if c == 0 {
            if !to.is_null() {
                unsafe { *from = std::ptr::null() };
            }
            return made as isize;
        }
        made += length;
        at = unsafe { at.add(1) };
    }
    if !to.is_null() {
        unsafe { *from = at };
    }
    made as isize
}

/// The ASCII start of a wide string, for the number parsers.
fn narrow(s: *const u32) -> Vec<u8> {
    let mut text: Vec<u8> = unsafe { wide(s) }.iter().map_while(|&c| u8::try_from(c).ok()).collect();
    text.push(0);
    text
}
/// Runs a narrow parser on a wide string and maps its end pointer back.
fn parse<T>(s: *const u32, end: *mut *const u32, run: impl Fn(*const c_char, *mut *mut c_char) -> T) -> T {
    let text = narrow(s);
    let mut stopped = std::ptr::null_mut();
    let value = run(text.as_ptr().cast(), &mut stopped);
    if !end.is_null() {
        let used = stopped as usize - text.as_ptr() as usize;
        unsafe { *end = s.add(used) };
    }
    value
}
extern "sysv64" fn m_wcstod(s: *const u32, end: *mut *const u32) -> f64 {
    parse(s, end, |s, e| unsafe { strtod(s, e) })
}
extern "sysv64" fn m_wcstof(s: *const u32, end: *mut *const u32) -> f32 {
    m_wcstod(s, end) as f32
}
extern "sysv64" fn m_wcstol(s: *const u32, end: *mut *const u32, base: c_int) -> i64 {
    parse(s, end, |s, e| unsafe { _strtoi64(s, e, base) })
}
extern "sysv64" fn m_wcstoul(s: *const u32, end: *mut *const u32, base: c_int) -> u64 {
    parse(s, end, |s, e| unsafe { _strtoui64(s, e, base) })
}
extern "sysv64" fn m_strtod_l(s: *const c_char, end: *mut *mut c_char, _locale: usize) -> f64 {
    unsafe { strtod(s, end) }
}
extern "sysv64" fn m_strtof_l(s: *const c_char, end: *mut *mut c_char, _locale: usize) -> f32 {
    unsafe { strtod(s, end) as f32 }
}
extern "sysv64" fn m_strcoll_l(a: *const c_char, b: *const c_char, _locale: usize) -> c_int {
    unsafe { strcoll(a, b) }
}
extern "sysv64" fn m_strftime_l(to: *mut u8, room: usize, format: *const c_char, tm: *const c_void, _l: usize) -> usize {
    // Darwin's struct tm begins with the C runtime's nine fields.
    unsafe { strftime(to, room, format, tm) }
}
extern "sysv64" fn m_tolower_l(c: c_int, _locale: usize) -> c_int {
    if (0..0x80).contains(&c) { unsafe { tolower(c) } } else { c }
}
extern "sysv64" fn m_toupper_l(c: c_int, _locale: usize) -> c_int {
    if (0..0x80).contains(&c) { unsafe { toupper(c) } } else { c }
}
extern "sysv64" fn m_mb_cur_max_l(_locale: usize) -> c_int {
    4
}

/// `sscanf` over a System V argument list: each conversion is read on its own,
/// with `%n` to see how far it got.
extern "sysv64" fn m_vsscanf(text: *const c_char, format: *const c_char, args: &mut VaList) -> c_int {
    let input = unsafe { CStr::from_ptr(text) }.to_bytes_with_nul();
    let format = unsafe { CStr::from_ptr(format) }.to_bytes();
    let space = |c: &u8| c.is_ascii_whitespace() || *c == 0x0b;
    let (mut at, mut i, mut assigned, mut converted) = (0, 0, 0, false);
    let end = input.len() - 1;
    let done = |assigned, converted: bool, at| if !converted && at >= end { -1 } else { assigned };
    while i < format.len() {
        if space(&format[i]) {
            i += 1;
            at += input[at..end].iter().take_while(|c| space(c)).count();
            continue;
        }
        if format[i] != b'%' || format.get(i + 1) == Some(&b'%') {
            let literal = format[i];
            if literal == b'%' {
                i += 1;
                at += input[at..end].iter().take_while(|c| space(c)).count();
            }
            if at >= end || input[at] != literal {
                return done(assigned, converted, at);
            }
            (at, i) = (at + 1, i + 1);
            continue;
        }
        i += 1;
        let mut spec = vec![b'%'];
        let skip = format.get(i) == Some(&b'*');
        if skip {
            spec.push(b'*');
            i += 1;
        }
        while format.get(i).is_some_and(u8::is_ascii_digit) {
            spec.push(format[i]);
            i += 1;
        }
        let mut length = Vec::new();
        while format.get(i).is_some_and(|c| b"hljztLq".contains(c)) {
            length.push(format[i]);
            i += 1;
        }
        let Some(&conversion) = format.get(i) else { break };
        i += 1;
        // Darwin's long is 64 bits.
        match length.as_slice() {
            b"l" if b"diouxXn".contains(&conversion) => spec.extend_from_slice(b"ll"),
            b"z" | b"j" | b"t" | b"q" => spec.extend_from_slice(b"ll"),
            other => spec.extend_from_slice(other),
        }
        if conversion == b'n' {
            let to = unsafe { args.integer() } as *mut c_void;
            unsafe {
                match spec.get(1..) {
                    Some(b"ll") => *to.cast::<u64>() = at as u64,
                    _ => *to.cast::<c_int>() = at as c_int,
                }
            }
            continue;
        }
        spec.push(conversion);
        if conversion == b'[' {
            // A leading ']' belongs to the set.
            let start = i;
            i += usize::from(format.get(i) == Some(&b'^'));
            i += usize::from(format.get(i) == Some(&b']'));
            while format.get(i).is_some_and(|&c| c != b']') {
                i += 1;
            }
            i += 1;
            spec.extend_from_slice(&format[start..i.min(format.len())]);
        }
        spec.extend_from_slice(b"%n\0");
        let mut used: c_int = -1;
        let here = input[at..].as_ptr().cast();
        let spec = spec.as_ptr().cast();
        let result = if skip {
            unsafe { scan(here, spec, &mut used) }
        } else {
            let to = unsafe { args.integer() } as *mut c_void;
            unsafe { scan(here, spec, to, &mut used) }
        };
        if used < 0 || result < 0 {
            return done(assigned, converted, at);
        }
        converted = true;
        assigned += c_int::from(!skip);
        at += used as usize;
    }
    assigned
}
extern "sysv64" fn m_vsscanf_l(text: *const c_char, _locale: usize, format: *const c_char, args: &mut VaList) -> c_int {
    m_vsscanf(text, format, args)
}
super::format::variadic!(tonic_sscanf, "2", "rdx", m_vsscanf);
super::format::variadic!(tonic_sscanf_l, "3", "rcx", m_vsscanf_l);

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"_sscanf" => tonic_sscanf, c"_sscanf_l" => tonic_sscanf_l, c"_vsscanf" => m_vsscanf,
        c"_wcscmp" => m_wcscmp, c"_wcscoll_l" => m_wcscoll, c"_wcscpy" => m_wcscpy, c"_wcsncpy" => m_wcsncpy,
        c"_wcsxfrm_l" => m_wcsxfrm, c"_strxfrm_l" => m_strxfrm, c"_mbrtowc_l" => m_mbrtowc,
        c"_mbrlen_l" => m_mbrlen, c"_btowc_l" => m_btowc, c"_wctob_l" => m_wctob, c"_wcrtomb_l" => m_wcrtomb,
        c"_mbsrtowcs_l" => m_mbsrtowcs, c"_mbsnrtowcs_l" => m_mbsnrtowcs, c"_wcsnrtombs_l" => m_wcsnrtombs,
        c"_wcstod" => m_wcstod, c"_wcstof" => m_wcstof, c"_wcstol" => m_wcstol, c"_wcstoll" => m_wcstol,
        c"_wcstoul" => m_wcstoul, c"_wcstoull" => m_wcstoul, c"_strtod_l" => m_strtod_l,
        c"_strtof_l" => m_strtof_l, c"_strcoll_l" => m_strcoll_l, c"_strftime_l" => m_strftime_l,
        c"____tolower_l" => m_tolower_l, c"____toupper_l" => m_toupper_l,
        c"____mb_cur_max_l" => m_mb_cur_max_l,
    }
}
