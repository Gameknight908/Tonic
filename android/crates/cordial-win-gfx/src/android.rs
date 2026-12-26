//! ETC2 textures for cards that cannot read them (NVIDIA's and most other
//! desktop ones): upstream's emulation, which answers that the card can and
//! converts each texture as it is uploaded (upstream ADR-049), with the little
//! of its surroundings that it reaches for.

#[path = "../../cordial-runtime/src/android/bc_encode.rs"]
#[allow(dead_code, clippy::all, clippy::pedantic)]
pub mod bc_encode;
#[path = "../../cordial-runtime/src/android/etc_decode.rs"]
#[allow(dead_code, clippy::all, clippy::pedantic)]
pub mod etc_decode;
#[path = "../../cordial-runtime/src/android/vulkan_etc.rs"]
#[allow(dead_code, clippy::all, clippy::pedantic)]
pub mod vulkan_etc;

/// Upstream's call tracing, which is off here.
pub fn tracing() -> bool {
    false
}

pub fn trace(_: std::fmt::Arguments<'_>) {}

/// The counters the emulation keeps.
pub mod glcount {
    use std::sync::atomic::AtomicU64;

    pub static ETC_UNHANDLED: AtomicU64 = AtomicU64::new(0);
    pub static ETC_IMAGE_EMULATED: AtomicU64 = AtomicU64::new(0);
    pub static ETC_REGION_DECODED: AtomicU64 = AtomicU64::new(0);
    pub static ETC_LATE_WRITE: AtomicU64 = AtomicU64::new(0);
}

pub mod vulkan {
    pub fn host_instance_proc(name: &std::ffi::CStr) -> *mut std::ffi::c_void {
        crate::vk::instance_proc(name) as *mut std::ffi::c_void
    }
}
