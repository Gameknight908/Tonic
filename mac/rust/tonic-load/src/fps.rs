// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame rate, written to the log every few seconds, counted where each
//! frame reaches the window so that OpenGL and Metal compare like for like.
//! With "Show frame rate" on it is also shown over the window's top left corner.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Count {
    since: Option<Instant>,
    frames: u32,
    longest: Duration,
    last: Option<Instant>,
}

static COUNT: Mutex<Count> = Mutex::new(Count { since: None, frames: 0, longest: Duration::ZERO, last: None });
static SHOWN: AtomicU64 = AtomicU64::new(0);

/// Called for every frame shown; `game` is whether it came from a game.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_frame(game: bool) {
    SHOWN.fetch_add(1, Ordering::Relaxed);
    let Ok(mut count) = COUNT.lock() else { return };
    let now = Instant::now();
    if let Some(last) = count.last.replace(now) {
        count.longest = count.longest.max(now - last);
    }
    let Some(since) = count.since else {
        count.since = Some(now);
        return;
    };
    count.frames += 1;
    let time = now - since;
    if time >= WINDOW {
        let renderer = crate::renderer::name();
        println!(
            "[tonic] fps: {:.1} ({renderer}{}), slowest frame {:.0} ms",
            f64::from(count.frames) / time.as_secs_f64(),
            if game { ", in game" } else { "" },
            count.longest.as_secs_f64() * 1000.0,
        );
        count.since = Some(now);
        count.frames = 0;
        count.longest = Duration::ZERO;
    }
}

/// Keeps a small counter over this process's window while it is in front. It
/// has a thread of its own, which looks after the counter's messages.
pub fn show_counter() {
    std::thread::spawn(|| {
        use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
        use windows::Win32::Graphics::Gdi::ClientToScreen;
        use windows::Win32::UI::WindowsAndMessaging::*;
        use windows::core::{HSTRING, w};

        /// `SS_CENTER`, which lives with the controls this crate leaves out.
        const CENTRED: u32 = 1;

        // SAFETY: a window of the system's own "static" class.
        let counter = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
                w!("STATIC"),
                w!(""),
                WS_POPUP | WINDOW_STYLE(CENTRED),
                0,
                0,
                84,
                22,
                None,
                None,
                None,
                None,
            )
        };
        let Ok(counter) = counter else { return };
        // SAFETY: the window made above, on this thread.
        let _ = unsafe { SetLayeredWindowAttributes(counter, COLORREF(0), 210, LWA_ALPHA) };
        let (mut since, mut from) = (Instant::now(), SHOWN.load(Ordering::Relaxed));
        loop {
            std::thread::sleep(Duration::from_millis(100));
            // SAFETY: this thread's messages, and questions about windows.
            unsafe {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                let front: HWND = GetForegroundWindow();
                let mut owner = 0;
                GetWindowThreadProcessId(front, Some(&mut owner));
                let mut area = RECT::default();
                let mut corner = POINT::default();
                let ours = owner == std::process::id()
                    && front != counter
                    && GetClientRect(front, &mut area).is_ok()
                    && area.right > 320
                    && ClientToScreen(front, &mut corner).as_bool();
                if ours {
                    let flags = SWP_NOACTIVATE | SWP_NOSIZE | SWP_SHOWWINDOW;
                    let _ = SetWindowPos(counter, Some(HWND_TOPMOST), corner.x + 8, corner.y + 8, 0, 0, flags);
                } else {
                    let _ = ShowWindow(counter, SW_HIDE);
                }
                let time = since.elapsed();
                if time >= Duration::from_secs(1) {
                    let shown = SHOWN.load(Ordering::Relaxed);
                    let rate = (shown - from) as f64 / time.as_secs_f64();
                    let _ = SetWindowTextW(counter, &HSTRING::from(format!("{rate:.0} FPS")));
                    (since, from) = (Instant::now(), shown);
                }
            }
        }
    });
}
