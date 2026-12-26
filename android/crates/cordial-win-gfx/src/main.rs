//! `cordialwin-gfx`: the graphics check. Opens a window, has translated arm64
//! code draw changing colours in it, and says which GPU did the drawing.
//!
//! `--frames N` (default 1200), `--headless`, `--quiet` (no dialog at the end).

// One message box on Windows.
#![cfg_attr(windows, allow(unsafe_code))]

use std::io::Write;
use std::process::ExitCode;
use std::time::Instant;

use cordial_win_gfx::vk::Surface;
use cordial_win_gfx::{run, Report};

fn main() -> ExitCode {
    let mut frames = 1200u32;
    let (mut headless, mut quiet) = (!cfg!(windows), false);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--frames" => frames = args.next().and_then(|v| v.parse().ok()).unwrap_or(frames),
            "--headless" => headless = true,
            "--quiet" => quiet = true,
            other => {
                eprintln!("unrecognised argument: {other}");
                return ExitCode::from(2);
            }
        }
    }

    let started = Instant::now();
    let result = surface(headless).and_then(|s| run(s, frames));
    let seconds = started.elapsed().as_secs_f32();
    let (ok, message) = match result {
        Ok(r) if r.frames > 0 => (true, worked(&r, seconds)),
        Ok(r) => (false, format!("It did not draw: step {} failed (Vulkan result {}).\n{r:?}", -r.frames, r.vk_result)),
        Err(e) => (false, format!("It did not draw: {e}")),
    };
    println!("{message}");
    log(&message);
    if !quiet {
        dialog(ok, &message);
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn worked(r: &Report, seconds: f32) -> String {
    let kind = match r.device_type {
        1 => "integrated graphics",
        2 => "graphics card",
        4 => "software, no graphics card",
        _ => "other",
    };
    format!(
        "It worked.\nDrawn by: {} ({kind})\n{} frames at {}x{} in {seconds:.1} seconds",
        r.device, r.frames, r.width, r.height
    )
}

#[cfg(windows)]
fn surface(headless: bool) -> Result<Surface, String> {
    if headless {
        return Ok(Surface::Headless);
    }
    cordial_win_gfx::window::open("CordialWin graphics check", 1280, 720)
}

#[cfg(not(windows))]
fn surface(_headless: bool) -> Result<Surface, String> {
    Ok(Surface::Headless)
}

/// Everything CordialWin writes goes under `%LOCALAPPDATA%\CordialWin`.
fn log(message: &str) {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return };
    let dir = std::path::Path::new(&base).join("CordialWin").join("logs");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    if let Ok(mut f) = std::fs::File::create(dir.join("graphics-check.log")) {
        let _ = writeln!(f, "{message}");
    }
}

#[cfg(windows)]
fn dialog(ok: bool, message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(message), wide("CordialWin graphics check"));
    let icon = if ok { MB_ICONINFORMATION } else { MB_ICONERROR };
    // SAFETY: two NUL-terminated strings that live through the call.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), icon) };
}

#[cfg(not(windows))]
fn dialog(_ok: bool, _message: &str) {}
