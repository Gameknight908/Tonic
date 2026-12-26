//! Translated arm64 code draws through the host's Vulkan, on a surface that
//! shows nothing. Skipped on a computer with no Vulkan at all, unless
//! `CORDIAL_REQUIRE_VULKAN` says there has to be one.

#![cfg(all(feature = "dynarmic", target_arch = "x86_64"))]

use cordial_win_gfx::run;
use cordial_win_gfx::vk::Surface;

#[test]
fn guest_code_presents_frames() {
    match run(Surface::Headless, 30) {
        // Step -4: the driver offers no headless surface, as NVIDIA's on
        // Windows does not. The window path is `cordialwin-gfx`'s to check.
        Ok(r) if r.frames == -4 && std::env::var_os("CORDIAL_REQUIRE_VULKAN").is_none() => {
            eprintln!("skipped: no headless Vulkan surface")
        }
        Ok(r) => {
            assert_eq!(r.frames, 30, "{r:?}");
            assert!(!r.device.is_empty());
        }
        Err(e) if std::env::var_os("CORDIAL_REQUIRE_VULKAN").is_none() => eprintln!("skipped: {e}"),
        Err(e) => panic!("{e}"),
    }
}
