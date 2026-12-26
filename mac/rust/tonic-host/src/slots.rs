// SPDX-License-Identifier: GPL-3.0-or-later
//! Where Mac code's `%gs` slots live on Windows, and the load-time rewrite
//! that points at them. PLAN.md states exactly what is rewritten.

use std::sync::OnceLock;

use gs_patch::{Form, TEB_TLS_SLOT_COUNT, TEB_TLS_SLOTS};
use windows_sys::Win32::System::Threading::{GetCurrentThreadId, TlsAlloc, TlsSetValue};

/// The TLS index standing in for Darwin slot 0, the thread's id.
fn thread_id_slot() -> u32 {
    static SLOT: OnceLock<u32> = OnceLock::new();
    *SLOT.get_or_init(|| {
        let slot = unsafe { TlsAlloc() };
        // Only the slots inside the TEB can be named by a displacement.
        assert!(slot < TEB_TLS_SLOT_COUNT, "no inline TLS slot left");
        slot
    })
}

/// Takes the slots named by code now: this one and the thunks'. Windows has 64
/// of them inside the TEB, and graphics drivers and LLVM use them up as they
/// load, so this comes before them.
pub fn reserve() {
    thread_id_slot();
    crate::thunk::target_slot();
}

/// Sets the calling thread's Darwin slot 0.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_set_thread_id(value: usize) {
    unsafe { TlsSetValue(thread_id_slot(), value as *const _) };
}

#[repr(C)]
pub struct SlotRewrite {
    pub rewritten: usize,
    /// `mov` accesses to any other slot or form, which are left alone.
    pub unsupported: usize,
}

/// Rewrites a loaded code section, which must still be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tonic_rewrite_thread_slots(code: *mut u8, length: usize) -> SlotRewrite {
    let code = unsafe { std::slice::from_raw_parts_mut(code, length) };
    let target = TEB_TLS_SLOTS + 8 * thread_id_slot();
    let mut result = SlotRewrite { rewritten: 0, unsupported: 0 };
    for access in gs_patch::scan(code).accesses.iter().filter(|a| a.is_mov) {
        match access.disp32_at {
            Some(at) if access.form == Form::Absolute && access.displacement == 0 => {
                code[at..at + 4].copy_from_slice(&target.to_le_bytes());
                result.rewritten += 1;
            }
            _ => result.unsupported += 1,
        }
    }
    result
}

static MAIN_THREAD: OnceLock<u32> = OnceLock::new();

/// Records the calling thread as the program's main thread.
pub fn set_main_thread() {
    let _ = MAIN_THREAD.set(unsafe { GetCurrentThreadId() });
}

#[unsafe(no_mangle)]
pub extern "C" fn gettid() -> std::ffi::c_int {
    let id = unsafe { GetCurrentThreadId() };
    if MAIN_THREAD.get() == Some(&id) { std::process::id() as _ } else { id as _ }
}
