// SPDX-License-Identifier: GPL-3.0-or-later
//! Lets Mac code (System V) reach Windows C++ (Microsoft x64). The compiler
//! does the conversion, in one adapter per signature (darwin_abi.h); the stub
//! built here tells the adapter which function it stands for.
//! The stubs carry no unwind tables, so exceptions must not cross them.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use gs_patch::{TEB_TLS_SLOT_COUNT, TEB_TLS_SLOTS};

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TlsAlloc};

use crate::thunk_code::build;

const POOL: usize = 64 * 1024;

/// Bump allocator for code that lives as long as the process.
static NEXT: Mutex<(usize, usize)> = Mutex::new((0, 0));

/// The TLS index a stub uses to hand its adapter the function to call.
pub(crate) fn target_slot() -> u32 {
    static SLOT: OnceLock<u32> = OnceLock::new();
    *SLOT.get_or_init(|| {
        let slot = unsafe { TlsAlloc() };
        assert!(slot < TEB_TLS_SLOT_COUNT, "no inline TLS slot left");
        slot
    })
}

/// Where adapters read it from: `%gs` offset of that slot.
#[unsafe(no_mangle)]
pub static mut tonic_adapter_offset: u32 = 0;

#[unsafe(no_mangle)]
pub extern "C" fn tonic_sysv_entry(function: *const c_void, adapter: *const c_void) -> *const c_void {
    static MADE: Mutex<BTreeMap<(usize, usize), usize>> = Mutex::new(BTreeMap::new());
    let key = (function as usize, adapter as usize);
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&stub) = made.get(&key) {
        return stub as *const c_void;
    }
    let offset = TEB_TLS_SLOTS + 8 * target_slot();
    // Written before any stub exists to use it, and always with this value.
    unsafe { (&raw mut tonic_adapter_offset).write_volatile(offset) };
    let code = build(function as u64, adapter as u64, offset);
    let size = code.len().next_multiple_of(16);
    let mut pool = NEXT.lock().unwrap_or_else(|e| e.into_inner());
    if pool.0 + size > pool.1 {
        let memory = unsafe {
            VirtualAlloc(std::ptr::null(), POOL, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE)
        };
        assert!(!memory.is_null(), "no memory for thunks");
        *pool = (memory as usize, memory as usize + POOL);
    }
    let at = pool.0 as *mut u8;
    pool.0 += size;
    unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), at, code.len());
        FlushInstructionCache(GetCurrentProcess(), at.cast(), code.len());
    }
    made.insert(key, at as usize);
    at.cast()
}

extern "sysv64" fn variadic_not_built() -> u64 {
    static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    // The first calls say where from, so the function can be named.
    if CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 3 {
        crate::report::report_stop("a variadic function that is not built for Windows was called", None);
    }
    eprintln!("[tonic] a variadic function that is not built for Windows was called; returning 0");
    0
}

/// What Mac code gets for a variadic function nobody has written by hand.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_variadic_stub() -> *const c_void {
    variadic_not_built as *const c_void
}
