// SPDX-License-Identifier: GPL-3.0-or-later
//! The printf family. Darwin's x86-64 `va_list` is System V's, which the
//! Windows C runtime cannot read, so each conversion is pulled out here and
//! formatted on its own.

use std::ffi::{CStr, c_char, c_int, c_void};

use super::table;

/// System V's `va_list`.
#[repr(C)]
pub struct VaList {
    gp_offset: u32,
    fp_offset: u32,
    overflow: *const u64,
    registers: *const u8,
}

impl VaList {
    pub unsafe fn integer(&mut self) -> u64 {
        unsafe {
            if self.gp_offset < 48 {
                let value = self.registers.add(self.gp_offset as usize).cast::<u64>().read();
                self.gp_offset += 8;
                value
            } else {
                let value = self.overflow.read();
                self.overflow = self.overflow.add(1);
                value
            }
        }
    }

    unsafe fn double(&mut self) -> f64 {
        unsafe {
            if self.fp_offset < 176 {
                let value = self.registers.add(self.fp_offset as usize).cast::<f64>().read();
                self.fp_offset += 16;
                value
            } else {
                let value = self.overflow.cast::<f64>().read();
                self.overflow = self.overflow.add(1);
                value
            }
        }
    }
}

unsafe extern "C" {
    fn _snprintf(to: *mut u8, n: usize, format: *const u8, ...) -> c_int;
}

/// Formats one conversion with the runtime, growing until it fits.
fn one(out: &mut Vec<u8>, write: impl Fn(*mut u8, usize) -> c_int) {
    let mut size = 128;
    loop {
        let mut buffer = vec![0u8; size];
        let n = write(buffer.as_mut_ptr(), size);
        if n >= 0 && (n as usize) < size {
            out.extend_from_slice(&buffer[..n as usize]);
            return;
        }
        if size > 1 << 20 {
            return;
        }
        size *= 4;
    }
}

unsafe fn format(format: *const c_char, args: &mut VaList) -> Vec<u8> {
    let format = unsafe { CStr::from_ptr(format) }.to_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < format.len() {
        if format[i] != b'%' {
            out.push(format[i]);
            i += 1;
            continue;
        }
        i += 1;
        let mut spec = vec![b'%'];
        while i < format.len() && b"-+ #0123456789.*".contains(&format[i]) {
            if format[i] == b'*' {
                let width = unsafe { args.integer() } as i32;
                spec.extend_from_slice(width.to_string().as_bytes());
            } else {
                spec.push(format[i]);
            }
            i += 1;
        }
        let mut long = false;
        let mut half = 0;
        while i < format.len() && b"hljztLq".contains(&format[i]) {
            long |= b"ljztq".contains(&format[i]);
            half += u8::from(format[i] == b'h');
            i += 1;
        }
        let Some(&conversion) = format.get(i) else { break };
        i += 1;
        match conversion {
            b'%' => out.push(b'%'),
            b'd' | b'i' | b'u' | b'x' | b'X' | b'o' => {
                let raw = unsafe { args.integer() };
                let signed = matches!(conversion, b'd' | b'i');
                let value = match (long, half, signed) {
                    (true, _, _) => raw,
                    (_, 1, true) => raw as i16 as u64,
                    (_, 1, false) => u64::from(raw as u16),
                    (_, 2, true) => raw as i8 as u64,
                    (_, 2, false) => u64::from(raw as u8),
                    (_, _, true) => raw as i32 as u64,
                    _ => u64::from(raw as u32),
                };
                spec.extend_from_slice(&[b'l', b'l', conversion, 0]);
                one(&mut out, |to, n| unsafe { _snprintf(to, n, spec.as_ptr(), value) });
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => {
                let value = unsafe { args.double() };
                spec.extend_from_slice(&[conversion, 0]);
                one(&mut out, |to, n| unsafe { _snprintf(to, n, spec.as_ptr(), value) });
            }
            b'c' => {
                let value = unsafe { args.integer() } as c_int;
                spec.extend_from_slice(&[b'c', 0]);
                one(&mut out, |to, n| unsafe { _snprintf(to, n, spec.as_ptr(), value) });
            }
            b's' | b'@' => {
                let value = unsafe { args.integer() } as *const c_char;
                let value = if value.is_null() { c"(null)".as_ptr() } else { value };
                spec.extend_from_slice(&[b's', 0]);
                one(&mut out, |to, n| unsafe { _snprintf(to, n, spec.as_ptr(), value) });
            }
            b'p' => out.extend_from_slice(format!("{:#x}", unsafe { args.integer() }).as_bytes()),
            _ => out.extend_from_slice(&spec),
        }
    }
    out
}

unsafe fn into(buffer: *mut u8, size: usize, text: &[u8]) -> c_int {
    if size > 0 && !buffer.is_null() {
        let n = text.len().min(size - 1);
        unsafe {
            std::ptr::copy_nonoverlapping(text.as_ptr(), buffer, n);
            *buffer.add(n) = 0;
        }
    }
    text.len() as c_int
}

extern "sysv64" fn m_vsnprintf(b: *mut u8, n: usize, f: *const c_char, args: &mut VaList) -> c_int {
    unsafe { into(b, n, &format(f, args)) }
}
extern "sysv64" fn m_vsnprintf_l(b: *mut u8, n: usize, _locale: usize, f: *const c_char, args: &mut VaList) -> c_int {
    unsafe { into(b, n, &format(f, args)) }
}
extern "sysv64" fn m_vsprintf(b: *mut u8, f: *const c_char, args: &mut VaList) -> c_int {
    unsafe { into(b, usize::MAX, &format(f, args)) }
}
extern "sysv64" fn m_vasprintf(out: *mut *mut u8, f: *const c_char, args: &mut VaList) -> c_int {
    let text = unsafe { format(f, args) };
    unsafe extern "C" {
        fn malloc(n: usize) -> *mut c_void;
    }
    unsafe {
        *out = malloc(text.len() + 1).cast();
        into(*out, text.len() + 1, &text)
    }
}
extern "sysv64" fn m_vasprintf_l(out: *mut *mut u8, _locale: usize, f: *const c_char, args: &mut VaList) -> c_int {
    m_vasprintf(out, f, args)
}
extern "sysv64" fn m_vprintf(f: *const c_char, args: &mut VaList) -> c_int {
    super::stdio::write_out(1, &unsafe { format(f, args) })
}
extern "sysv64" fn m_vfprintf(stream: usize, f: *const c_char, args: &mut VaList) -> c_int {
    super::stdio::write_stream(stream, &unsafe { format(f, args) })
}

// A variadic entry point: spill the argument registers as a System V prologue
// does, build the va_list, and call the va_list form with the fixed arguments
// still in place. `$next` is the register that follows them.
macro_rules! variadic {
    ($entry:ident, $fixed:literal, $next:literal, $target:ident) => {
        std::arch::global_asm!(
            concat!(".globl ", stringify!($entry)),
            concat!(stringify!($entry), ":"),
            "push rbp",
            "mov rbp, rsp",
            "sub rsp, 208",
            "mov [rsp + 32], rdi",
            "mov [rsp + 40], rsi",
            "mov [rsp + 48], rdx",
            "mov [rsp + 56], rcx",
            "mov [rsp + 64], r8",
            "mov [rsp + 72], r9",
            "movaps [rsp + 80], xmm0",
            "movaps [rsp + 96], xmm1",
            "movaps [rsp + 112], xmm2",
            "movaps [rsp + 128], xmm3",
            "movaps [rsp + 144], xmm4",
            "movaps [rsp + 160], xmm5",
            "movaps [rsp + 176], xmm6",
            "movaps [rsp + 192], xmm7",
            concat!("mov dword ptr [rsp], 8 * ", $fixed),
            "mov dword ptr [rsp + 4], 48",
            "lea rax, [rbp + 16]",
            "mov [rsp + 8], rax",
            "lea rax, [rsp + 32]",
            "mov [rsp + 16], rax",
            concat!("mov ", $next, ", rsp"),
            "call {target}",
            "leave",
            "ret",
            target = sym $target,
        );
        unsafe extern "C" {
            fn $entry();
        }
    };
}
pub(crate) use variadic;

variadic!(tonic_printf, "1", "rsi", m_vprintf);
variadic!(tonic_fprintf, "2", "rdx", m_vfprintf);
variadic!(tonic_sprintf, "2", "rdx", m_vsprintf);
variadic!(tonic_asprintf, "2", "rdx", m_vasprintf);
variadic!(tonic_snprintf, "3", "rcx", m_vsnprintf);
variadic!(tonic_asprintf_l, "3", "rcx", m_vasprintf_l);
variadic!(tonic_snprintf_l, "4", "r8", m_vsnprintf_l);

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"_printf" => tonic_printf, c"_fprintf" => tonic_fprintf, c"_sprintf" => tonic_sprintf,
        c"_asprintf" => tonic_asprintf, c"_snprintf" => tonic_snprintf, c"_asprintf_l" => tonic_asprintf_l,
        c"_snprintf_l" => tonic_snprintf_l, c"_vsnprintf" => m_vsnprintf, c"_vsnprintf_l" => m_vsnprintf_l,
        c"_vsprintf" => m_vsprintf, c"_vasprintf" => m_vasprintf, c"_vasprintf_l" => m_vasprintf_l,
        c"_vfprintf" => m_vfprintf, c"_vprintf" => m_vprintf,
    }
}
