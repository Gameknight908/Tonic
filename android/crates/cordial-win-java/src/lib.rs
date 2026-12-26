//! The Java the engine talks to, on a host with no Java: libjnivm and the
//! classes upstream writes over it, in C++, and upstream's translation of the
//! guest's `JNIEnv` onto it.

#![cfg(all(feature = "dynarmic", target_arch = "x86_64"))]
// Guest memory is host memory and every guest argument is a raw word.
#![allow(unsafe_code, clippy::undocumented_unsafe_blocks, missing_docs)]

use std::ffi::c_void;
use std::sync::Arc;

use cordial_guest::Runtime;

#[path = "../../cordial-runtime/src/guest_jni.rs"]
#[allow(dead_code)]
pub mod guest_jni;

#[path = "../../cordial-runtime/src/guest_dex.rs"]
mod guest_dex;

pub mod engine;

extern "C" {
    fn cordial_jni_create_vm() -> *mut c_void;
}

/// Makes the Java side and returns the `JavaVM*` to hand the engine's
/// `JNI_OnLoad`. Once per process.
pub fn start(rt: &Arc<Runtime>) -> Result<u64, String> {
    // SAFETY: the C++ side guards against a second VM by returning null.
    let host = unsafe { cordial_jni_create_vm() } as u64;
    if host == 0 {
        return Err("the Java side could not be started".into());
    }
    guest_jni::guest_vm(rt, host)
}
