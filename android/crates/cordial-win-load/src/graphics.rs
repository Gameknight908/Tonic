//! The engine's picture: the host's Vulkan behind `dlopen("libvulkan.so")`,
//! drawing into a window of ours on Windows and into nothing elsewhere.

use std::sync::{Arc, OnceLock};

use cordial_guest::Runtime;
use cordial_win_gfx::vk::{Surface, Vulkan};

/// What `dlopen` of the Vulkan loader answers.
pub const HANDLE: u64 = 0x564b_0000;

static VULKAN: OnceLock<Option<Vulkan>> = OnceLock::new();

/// The window is made and served by a thread of its own, since the engine's
/// threads that draw do not take its messages.
#[cfg(windows)]
fn surface() -> Result<Surface, String> {
    use cordial_win_gfx::window;

    window::set_sink(crate::input::sink());
    let on = |name: &str, or: bool| std::env::var_os(name).map_or(or, |v| v != "0");
    let defaults = window::Options::default();
    window::set_options(window::Options {
        fullscreen: std::env::var_os("TONIC_WINDOW").is_some_and(|v| v == "fullscreen"),
        mouse_lock: on("TONIC_MOUSE_LOCK", defaults.mouse_lock),
        raw_mouse: on("TONIC_RAW_MOUSE", defaults.raw_mouse),
        sensitivity: std::env::var("TONIC_SENSITIVITY")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .map_or(1.0, |v| v.clamp(0.1, 10.0)),
        fps_counter: on("TONIC_FPS_COUNTER", false),
    });
    let page_events = crate::input::sink();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (width, height) = crate::android::size();
        println!("window: {width}x{height}");
        let opened = window::open("Tonic", width, height);
        let ok = opened.is_ok();
        let _ = send.send(opened);
        while ok {
            if !window::pump() {
                // Closing the window ends the program, once the sign-in is
                // saved, or after five seconds if the engine is stuck.
                let _ = page_events.send(cordial_win_gfx::input::Input::Closed);
                std::thread::sleep(std::time::Duration::from_secs(5));
                crate::end(0);
            }
            crate::webpage::tick(&page_events);
            // Woken at once by input, so it does not wait out the rest.
            window::wait_for_messages(std::time::Duration::from_millis(5));
        }
    });
    receive.recv().map_err(|_| "the window thread stopped")?
}

#[cfg(not(windows))]
fn surface() -> Result<Surface, String> {
    Ok(Surface::Headless)
}

fn high_dpi() {
    #[cfg(windows)]
    if std::env::var_os("CORDIAL_WIN_HIGH_DPI").is_some() {
        use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        // SAFETY: a setting of this process, made before its first window.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    }
}

fn vulkan() -> Option<&'static Vulkan> {
    VULKAN
        .get_or_init(|| match {
            high_dpi();
            surface().and_then(Vulkan::new)
        } {
            Ok(v) => Some(v),
            Err(e) => {
                println!("graphics: {e}");
                None
            }
        })
        .as_ref()
}

pub fn available() -> bool {
    vulkan().is_some()
}

pub fn symbol(rt: &Arc<Runtime>, name: &str) -> Option<u64> {
    let found = vulkan()?.symbol(rt, name);
    (found != 0).then_some(found)
}
