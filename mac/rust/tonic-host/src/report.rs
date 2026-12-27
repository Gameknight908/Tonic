// SPDX-License-Identifier: GPL-3.0-or-later
//! Says where a run stopped: which initializer was running, and for a fault
//! the program file and offset it happened at.

use std::collections::VecDeque;
use std::ffi::{CStr, c_char};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Instant;

use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, ReadProcessMemory, SetUnhandledExceptionFilter,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
    GetModuleHandleA, GetModuleHandleExW,
};
use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId, GetCurrentThreadStackLimits};

static IMAGES: Mutex<Vec<(u64, String)>> = Mutex::new(Vec::new());
static PROGRESS: Mutex<String> = Mutex::new(String::new());

fn text(s: *const c_char) -> String {
    unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
}

/// Names an address as `image+offset`.
fn place(address: u64) -> String {
    let Ok(images) = IMAGES.try_lock() else { return format!("{address:#x}") };
    images
        .iter()
        .filter(|(base, _)| *base <= address && address - *base < 0x2000_0000)
        .max_by_key(|(base, _)| *base)
        .map_or_else(|| windows_place(address), |(base, name)| format!("{name}+{:#x}", address - base))
}

/// An address outside the Mac images, named by the DLL that holds it, so that
/// a crash in a driver or in Fizz says whose it was.
fn windows_place(address: u64) -> String {
    let mut module = std::ptr::null_mut();
    let how = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    if unsafe { GetModuleHandleExW(how, address as *const u16, &mut module) } == 0 {
        return format!("{address:#x}");
    }
    let mut path = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
    let path = String::from_utf16_lossy(&path[..n.min(path.len())]);
    // The file's name only: its folder can name the Windows account.
    let name = path.rsplit('\\').next().unwrap_or_default();
    format!("{name}+{:#x}", address - module as u64)
}

#[unsafe(no_mangle)]
pub extern "C" fn tonic_note_image(name: *const c_char, base: u64) {
    if let Ok(mut images) = IMAGES.lock() {
        images.push((base, text(name)));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn tonic_progress(image: *const c_char, index: u64, count: u64) {
    if let Ok(mut progress) = PROGRESS.lock() {
        *progress = format!("running initializer {index} of {count} in {}", text(image));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn tonic_report_progress() {
    if let Ok(progress) = PROGRESS.try_lock() {
        eprintln!("stopped while {}", if progress.is_empty() { "starting" } else { progress.as_str() });
    }
}

/// The bytes at `address` in this process, or None where nothing is mapped.
fn peek(address: u64, to: &mut [u8]) -> Option<()> {
    let mut read = 0;
    let ok = unsafe {
        ReadProcessMemory(GetCurrentProcess(), address as *const _, to.as_mut_ptr().cast(), to.len(), &mut read)
    };
    (ok != 0 && read == to.len()).then_some(())
}

/// The text at `address`, if a short printable C string is there.
fn words(address: u64) -> Option<String> {
    let mut found = Vec::new();
    let mut byte = [0u8];
    while found.len() < 160 {
        peek(address + found.len() as u64, &mut byte)?;
        match byte[0] {
            0 => break,
            b' '..=b'~' | b'\n' | b'\t' => found.push(byte[0]),
            _ => return None,
        }
    }
    (found.len() >= 4).then(|| String::from_utf8_lossy(&found).escape_debug().to_string())
}

/// The strings that code just before `after` refers to: most often
/// the message of whatever check led to the call that returns there.
fn strings_before(after: u64) -> Vec<String> {
    let mut code = [0u8; 384];
    let start = after.saturating_sub(code.len() as u64);
    if peek(start, &mut code).is_none() {
        return Vec::new();
    }
    let mut found = Vec::new();
    // `lea` or `mov reg, [rip + offset]`: a REX.W prefix, 8D or 8B, a
    // RIP-relative ModRM. A `mov` loads a pointer, such as a selector's name.
    for (at, bytes) in code.windows(7).enumerate() {
        if matches!(bytes[0], 0x48 | 0x4c) && matches!(bytes[1], 0x8d | 0x8b) && bytes[2] & 0xc7 == 0x05 {
            let offset = i32::from_le_bytes([bytes[3], bytes[4], bytes[5], bytes[6]]);
            let mut target = (start + at as u64 + 7).wrapping_add_signed(offset.into());
            if bytes[1] == 0x8b {
                let mut pointer = [0u8; 8];
                if peek(target, &mut pointer).is_none() {
                    continue;
                }
                target = u64::from_le_bytes(pointer);
            }
            found.extend(words(target));
        }
    }
    found.split_off(found.len().saturating_sub(8))
}

/// The Mac code that made a call: where it returns to and its frame pointer.
/// Mac code always keeps one, so these lead to every caller above.
#[derive(Clone, Copy)]
pub struct Caller {
    pub returns_to: u64,
    pub frame: u64,
}

fn print_frames(caller: Caller, low: u64, high: u64) {
    let Caller { returns_to: mut back, mut frame } = caller;
    for _ in 0..48 {
        if back == 0 {
            break;
        }
        let at = place(back);
        let about = if at.starts_with("tonic+") { String::new() } else { details(back) };
        eprintln!("  from {at}{about}");
        if frame < low || frame + 16 > high || !frame.is_multiple_of(8) {
            break;
        }
        let mut pair = [0u8; 16];
        if peek(frame, &mut pair).is_none() {
            break;
        }
        let next = u64::from_le_bytes(pair[..8].try_into().unwrap());
        let above = u64::from_le_bytes(pair[8..].try_into().unwrap());
        if next <= frame {
            break;
        }
        (frame, back) = (next, above);
    }
}

/// Whether the instruction ending at `back` is a call, so `back` can be where
/// one returns to.
fn follows_call(back: u64) -> bool {
    let mut code = [0u8; 6];
    peek(back.wrapping_sub(6), &mut code).is_some()
        && (code[1] == 0xe8
            || (code[0] == 0xff && code[1] == 0x15)
            || (code[4] == 0xff && code[5] & 0xf8 == 0xd0)
            || (code[3] == 0xff && code[4] & 0xf8 == 0x50)
            || (code[0] == 0xff && code[1] & 0xf8 == 0x90))
}

/// The import called by the instruction before `back`: a call to a stub, which
/// jumps through a pointer the loader filled in.
fn called_import(back: u64) -> Option<String> {
    let mut call = [0u8; 5];
    peek(back.checked_sub(5)?, &mut call)?;
    if call[0] != 0xe8 {
        return None;
    }
    let stub = back.wrapping_add_signed(i32::from_le_bytes(call[1..].try_into().ok()?).into());
    let mut jump = [0u8; 6];
    peek(stub, &mut jump)?;
    if jump[..2] != [0xff, 0x25] {
        return None;
    }
    let slot = (stub + 6).wrapping_add_signed(i32::from_le_bytes(jump[2..].try_into().ok()?).into());
    let mut pointer = [0u8; 8];
    peek(slot, &mut pointer)?;
    let target = u64::from_le_bytes(pointer);
    let name = IMPORT_NAME.get().map_or(std::ptr::null(), |name| name(target));
    Some(if name.is_null() { place(target) } else { text(name) })
}

static IMPORT_NAME: OnceLock<fn(u64) -> *const c_char> = OnceLock::new();

/// Tells the traces how to name what an import is bound to.
pub fn name_imports_with(name: fn(u64) -> *const c_char) {
    let _ = IMPORT_NAME.set(name);
}

/// The call before `back` and the strings near it, ready to print after it.
fn details(back: u64) -> String {
    let mut out = String::new();
    if let Some(import) = called_import(back) {
        out = format!("  calls {import}");
    }
    let near = strings_before(back);
    if !near.is_empty() {
        out += &format!("  \"{}\"", near.join("\" \""));
    }
    out
}

/// Without a frame to follow: every return address on the stack that belongs to
/// the Mac program, with its strings.
fn print_scanned(stack: &[u64]) {
    let calls = stack.iter().filter(|&&back| place(back).starts_with("RobloxPlayer+") && follows_call(back));
    for &back in calls.take(32) {
        eprintln!("  near {}{}", place(back), details(back));
    }
}

/// Whether the run was started with --debug (or TONIC_DEBUG set).
pub fn debugging() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("TONIC_DEBUG").is_some());
    *ON
}

/// One line of the debug log: seconds since the first line, the thread, what.
pub fn log(kind: &str, message: std::fmt::Arguments) {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    let seconds = START.elapsed().as_secs_f64();
    let thread = unsafe { GetCurrentThreadId() };
    eprintln!("[debug {seconds:8.3} {thread:5}] {kind} {message}");
}

fn print_sent() {
    if let Ok(sent) = SENT.try_lock() {
        let last: Vec<&str> = sent.iter().map(String::as_str).collect();
        eprintln!("  last messages looked up: {}", last.join(" "));
    }
}

/// Where each Mac program and library was loaded, to place raw addresses.
fn print_images() {
    if let Ok(images) = IMAGES.try_lock() {
        let each: Vec<String> = images.iter().map(|(base, name)| format!("{name}={base:#x}")).collect();
        eprintln!("  images: {}", each.join(" "));
    }
}

static WANTED: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| std::env::var("TONIC_STOP_AT").ok().filter(|t| !t.is_empty()).map(String::into_bytes));
/// The last messages Mac code sent that the runtime had to look up: the first
/// of each kind normally, all of them while debugging.
static SENT: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Notes a message the runtime had to look up. True while debugging, so that
/// the runtime looks every message up instead of caching.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_note_send(class: *const c_char, selector: *const c_char) -> bool {
    if let Ok(mut sent) = SENT.lock() {
        sent.push_back(format!("[{} {}]", text(class), text(selector)));
        if sent.len() > 120 {
            sent.pop_front();
        }
    }
    debugging() || WANTED.is_some()
}

/// With TONIC_STOP_AT set to some text, says what led up to the first time the
/// Mac program wrote it. The program carries on.
pub fn watch_output(written: &[u8]) {
    static SAID: AtomicBool = AtomicBool::new(false);
    let Some(wanted) = WANTED.as_deref() else { return };
    if written.windows(wanted.len()).any(|w| w == wanted) && !SAID.swap(true, Ordering::Relaxed) {
        report_stop("the program wrote the watched text", None);
        print_sent();
    }
}

/// Says that the program is ending itself, and who on the stack asked.
pub fn report_stop(what: &str, caller: Option<Caller>) {
    let here = 0u64;
    let stack = &raw const here;
    // Stay inside this thread's stack, however shallow the caller is.
    let (mut low, mut high) = (0usize, 0usize);
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    // Mac code also runs tasks on stacks of its own, outside the thread's.
    if !(low..high).contains(&(stack as usize)) {
        let mut region: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        unsafe { VirtualQuery(stack.cast(), &mut region, size_of::<MEMORY_BASIC_INFORMATION>()) };
        (low, high) = (stack as usize, region.BaseAddress as usize + region.RegionSize);
    }
    let room = high.saturating_sub(stack as usize) / 8;
    let words: Vec<u64> = (0..room.min(4096)).map(|i| unsafe { stack.add(i).read_volatile() }).collect();
    eprintln!("[tonic] {what}");
    match caller {
        Some(caller) => print_frames(caller, stack as u64, high as u64),
        None => print_scanned(&words),
    }
    let callers: Vec<String> = words.iter().map(|&w| place(w)).filter(|p| p.contains('+')).take(40).collect();
    eprintln!("  stack: {}", callers.join(" "));
    print_sent();
    print_images();
    tonic_report_progress();
}

#[unsafe(no_mangle)]
pub extern "C" fn tonic_report_stop(what: *const c_char) {
    report_stop(&text(what), None);
}

unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
    let record = unsafe { &*(*info).ExceptionRecord };
    let code = record.ExceptionCode as u32;
    // Access violation, illegal instruction, privileged instruction, breakpoint,
    // divide by zero, stack overflow, heap corruption, verifier stop. Others are part of
    // normal running.
    if [0xC000_0005, 0xC000_001D, 0xC000_0096, 0x8000_0003, 0xC000_0094, 0xC000_00FD, 0xC000_0374, 0xC000_0421].contains(&code) {
        let context = unsafe { &*(*info).ContextRecord };
        eprintln!("crash {code:#x} at {}", place(context.Rip));
        if code == 0xC000_0005 {
            let what = ["reading", "writing"].get(record.ExceptionInformation[0]).copied().unwrap_or("running");
            eprintln!("  {what} {:#x}", record.ExceptionInformation[1]);
        }
        // The return addresses near the top of the stack, to see who called.
        let stack = context.Rsp as *const u64;
        // Far enough down to see past Windows' own frames after heap damage.
        let callers: Vec<String> = (0..192)
            .map(|i| unsafe { stack.add(i).read_unaligned() })
            .map(place)
            .filter(|p| p.contains('+'))
            .take(16)
            .collect();
        eprintln!("  stack: {}", callers.join(" "));
        eprintln!(
            "  rax {:#x} rcx {:#x} rdx {:#x} rdi {:#x} rsi {:#x} rbp {:#x} rsp {:#x}",
            context.Rax, context.Rcx, context.Rdx, context.Rdi, context.Rsi, context.Rbp, context.Rsp
        );
        // Meaningful where the frame pointer is Mac code's.
        let caller = Caller { returns_to: context.Rip, frame: context.Rbp };
        print_frames(caller, context.Rsp, context.Rsp.saturating_add(8 << 20));
        let near: Vec<u64> = (0..192).map(|i| unsafe { stack.add(i).read_unaligned() }).collect();
        print_scanned(&near);
        // A crash in objc_msgSend leaves the selector in rsi.
        if let Some(selector) = words(context.Rsi) {
            eprintln!("  selector {selector}, receiver {:#x}", context.Rdi);
        }
        print_sent();
        print_images();
        let mut code = [0u8; 24];
        if peek(context.Rip.wrapping_sub(8), &mut code).is_some() {
            eprintln!("  code {code:02x?}");
        }
        tonic_report_progress();
        std::process::exit(70);
    }
    // A debugger notice (OutputDebugString, which Windows' own libraries use) is
    // harmless, but Windows looks for its handler on the thread's own stack and
    // ends the process when Mac code raised it from a stack of its own.
    if code == 0x4001_0006 || code == 0x4001_000A {
        return EXCEPTION_CONTINUE_EXECUTION;
    }
    // C++ exceptions and debugger notices are part of normal running.
    if debugging() && ![0xE06D_7363, 0x406D_1388, 0x2147_4353].contains(&code) {
        log("exception", format_args!("{code:#x} at {}", place(unsafe { &*(*info).ContextRecord }.Rip)));
    }
    EXCEPTION_CONTINUE_SEARCH
}

/// The last word before Windows ends the process over an exception nothing
/// handled, whatever its code.
unsafe extern "system" fn on_unhandled(info: *const EXCEPTION_POINTERS) -> i32 {
    let record = unsafe { &*(*info).ExceptionRecord };
    let context = unsafe { &*(*info).ContextRecord };
    eprintln!("unhandled exception {:#x} at {}", record.ExceptionCode as u32, place(context.Rip));
    let caller = Caller { returns_to: context.Rip, frame: context.Rbp };
    print_frames(caller, context.Rsp, context.Rsp.saturating_add(8 << 20));
    print_sent();
    print_images();
    EXCEPTION_CONTINUE_SEARCH
}

/// The C runtime calls this for a bad argument and carries on. While
/// debugging, say who passed it, once for each place.
unsafe extern "C" fn on_bad_argument(_: *const u16, _: *const u16, _: *const u16, _: u32, _: usize) {
    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    if !debugging() {
        return;
    }
    let here = 0u64;
    let stack = &raw const here;
    let callers: Vec<String> = (0..96)
        .map(|i| place(unsafe { stack.add(i).read_volatile() }))
        .filter(|p| p.contains('+'))
        .take(10)
        .collect();
    let callers = callers.join(" ");
    if let Ok(mut seen) = SEEN.try_lock()
        && seen.len() < 20
        && !seen.contains(&callers)
    {
        log("bad argument to the C runtime", format_args!("{callers}"));
        seen.push(callers);
    }
}

type BadArgument = unsafe extern "C" fn(*const u16, *const u16, *const u16, u32, usize);
unsafe extern "C" {
    fn _set_invalid_parameter_handler(handler: Option<BadArgument>) -> Option<BadArgument>;
}

pub fn watch_for_faults() {
    // Our own program, so its functions show up in the stack too.
    let base = unsafe { GetModuleHandleA(std::ptr::null()) } as u64;
    tonic_note_image(c"tonic".as_ptr(), base);
    unsafe { AddVectoredExceptionHandler(1, Some(on_fault)) };
    unsafe { SetUnhandledExceptionFilter(Some(on_unhandled)) };
    unsafe { _set_invalid_parameter_handler(Some(on_bad_argument)) };
}
