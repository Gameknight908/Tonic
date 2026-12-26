//! Vulkan from translated arm64 code: what the engine needs to put a picture
//! on a Windows screen.
//!
//! The engine asks Android's way: `dlopen("libvulkan.so")`, then an Android
//! surface on an `ANativeWindow`. [`vk`] answers over the host's own Vulkan,
//! with a Win32 window standing where the `ANativeWindow` would. [`run`] drives
//! it with a small arm64 program of ours (`fixture/gfx.c`) that clears the
//! window to changing colours.

#![cfg(all(feature = "dynarmic", target_arch = "x86_64"))]
// Guest memory is host memory and every guest argument is a raw word: nearly
// every unsafe block reads or writes where the guest said to.
#![allow(unsafe_code, clippy::undocumented_unsafe_blocks)]

pub mod input;
mod android;
pub mod vk;
#[cfg(windows)]
pub mod window;

use cordial_guest::{guest_call, Fault, MonitorMode, Options, Runtime};
use cordial_win::elf;

pub const FIXTURE: &[u8] = include_bytes!("../fixture/gfx.so");

/// What the guest program reported.
#[derive(Debug)]
pub struct Report {
    pub device: String,
    /// `VkPhysicalDeviceType`: 2 is a discrete GPU, 4 is a CPU.
    pub device_type: u32,
    pub width: u32,
    pub height: u32,
    /// Frames presented, or minus the step of `gfx.c` that failed.
    pub frames: i32,
    pub vk_result: i32,
}

#[repr(C)]
struct RawReport {
    device: [u8; 256],
    device_type: u32,
    width: u32,
    height: u32,
    result: i32,
}

fn load(resolve: &mut dyn FnMut(&str) -> Option<u64>) -> Result<elf::Image, elf::LoadError> {
    #[cfg(windows)]
    {
        cordial_guest::code::with_guest_arena(|arena| elf::load(FIXTURE, arena, resolve))
    }
    #[cfg(not(windows))]
    {
        let arena =
            Box::leak(Box::new(cordial_win::mem::Arena::new(1 << 26).map_err(|_| elf::LoadError::Memory)?));
        elf::load(FIXTURE, arena, resolve)
    }
}

/// Runs the guest program for up to `frames` frames on `surface`.
pub fn run(surface: vk::Surface, frames: u32) -> Result<Report, String> {
    let rt = Runtime::new(Options { monitor: MonitorMode::Ignore, ..Options::default() });
    let gipa = vk::guest_get_instance_proc_addr(&rt, surface)?;
    let dlopen = rt.register("dlopen", Box::new(|c| {
        c.set_x(0, 1);
        Ok(())
    }));
    let dlsym = rt.register("dlsym", Box::new(move |c| {
        // SAFETY: the guest's symbol name.
        let name = unsafe { std::ffi::CStr::from_ptr(c.x(1) as *const std::ffi::c_char) };
        c.set_x(0, if name.to_bytes() == b"vkGetInstanceProcAddr" { gipa } else { 0 });
        Ok(())
    }));
    let image = load(&mut |name| match name {
        "dlopen" => Some(dlopen),
        "dlsym" => Some(dlsym),
        _ => None,
    })
    .map_err(|e| format!("loading the test program: {e}"))?;
    let entry = *image.exports.get("gfx_main").ok_or("no gfx_main export")?;

    let mut report = Box::new(RawReport { device: [0; 256], device_type: 0, width: 0, height: 0, result: 0 });
    let out = std::ptr::addr_of_mut!(*report) as u64;
    let r = guest_call(&rt, entry, &[surface.native_window(), u64::from(frames), out], &[])
        .map_err(|f: Fault| format!("the test program stopped: {f:?}"))?;
    let end = report.device.iter().position(|&b| b == 0).unwrap_or(report.device.len());
    Ok(Report {
        device: String::from_utf8_lossy(&report.device[..end]).into_owned(),
        device_type: report.device_type,
        width: report.width,
        height: report.height,
        frames: r.x0 as u32 as i32,
        vk_result: report.result,
    })
}
