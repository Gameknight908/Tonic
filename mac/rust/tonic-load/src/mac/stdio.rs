// SPDX-License-Identifier: GPL-3.0-or-later
//! The standard streams only; files wait for Nightcap's stdio.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::io::Write;

use super::table;

/// What `stdin`, `stdout` and `stderr` point at: only their addresses matter.
static STREAMS: [u8; 3] = [0; 3];
static STDIN: Stream = Stream(&raw const STREAMS[0]);
static STDOUT: Stream = Stream(&raw const STREAMS[1]);
static STDERR: Stream = Stream(&raw const STREAMS[2]);

#[repr(transparent)]
struct Stream(*const u8);
unsafe impl Sync for Stream {}

pub fn write_out(to: c_int, text: &[u8]) -> c_int {
    tonic_host::report::watch_output(text);
    let ok = if to == 2 { std::io::stderr().write_all(text) } else { std::io::stdout().write_all(text) };
    let _ = std::io::stdout().flush();
    if ok.is_ok() { text.len() as c_int } else { -1 }
}

pub fn write_stream(stream: usize, text: &[u8]) -> c_int {
    tonic_host::report::watch_output(text);
    if stream == STDOUT.0 as usize {
        write_out(1, text)
    } else if stream == STDERR.0 as usize {
        write_out(2, text)
    } else {
        super::files::stream_write(stream, text)
    }
}

pub fn is_standard(stream: usize) -> bool {
    stream == STDIN.0 as usize || stream == STDOUT.0 as usize || stream == STDERR.0 as usize
}
pub fn standard_number(stream: usize) -> c_int {
    if stream == STDOUT.0 as usize { 1 } else if stream == STDERR.0 as usize { 2 } else { 0 }
}

unsafe fn bytes<'a>(p: *const u8, n: usize) -> &'a [u8] {
    if n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p, n) } }
}

extern "sysv64" fn m_fwrite(p: *const u8, size: usize, count: usize, stream: usize) -> usize {
    tonic_host::memory::touch(p, size * count);
    if write_stream(stream, unsafe { bytes(p, size * count) }) < 0 { 0 } else { count }
}
extern "sysv64" fn m_fputs(s: *const c_char, stream: usize) -> c_int {
    write_stream(stream, unsafe { CStr::from_ptr(s) }.to_bytes())
}
extern "sysv64" fn m_fputc(c: c_int, stream: usize) -> c_int {
    write_stream(stream, &[c as u8]);
    c
}
extern "sysv64" fn m_puts(s: *const c_char) -> c_int {
    write_out(1, unsafe { CStr::from_ptr(s) }.to_bytes());
    write_out(1, b"\n")
}
extern "sysv64" fn m_putchar(c: c_int) -> c_int {
    write_out(1, &[c as u8]);
    c
}
extern "sysv64" fn m_write(fd: c_int, p: *const u8, n: usize) -> isize {
    tonic_host::memory::touch(p, n);
    if let Some((socket, _)) = super::files::socket_of(fd) {
        let put = super::net::send(socket, p, n);
        super::net::sent(fd, put, n);
        return put;
    }
    tonic_host::report::watch_output(unsafe { bytes(p, n) });
    if fd == 1 || fd == 2 {
        write_out(fd, unsafe { bytes(p, n) });
        n as isize
    } else {
        super::files::with_file(fd, |f| f.write_all(unsafe { bytes(p, n) }).map_or(-1, |()| n as isize)).unwrap_or(-1)
    }
}
pub(crate) fn write_descriptor(fd: c_int, p: *const u8, n: usize) -> isize {
    m_write(fd, p, n)
}
extern "sysv64" fn m_fflush(_stream: usize) -> c_int {
    let _ = std::io::stdout().flush();
    0
}

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"___stdinp" => &raw const STDIN, c"___stdoutp" => &raw const STDOUT, c"___stderrp" => &raw const STDERR,
        c"_fwrite" => m_fwrite, c"_fputs" => m_fputs, c"_fputc" => m_fputc, c"_puts" => m_puts,
        c"_putchar" => m_putchar, c"_write" => m_write, c"_fflush" => m_fflush,
    }
}
