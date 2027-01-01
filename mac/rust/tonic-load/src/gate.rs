// SPDX-License-Identifier: GPL-3.0-or-later
//! Keeps the shaders to games, as the Android client does: none in the app's
//! menus, on a little after a game is joined, off again on leaving it. Fizz
//! leaves effects off, and unbuilt, while the game's window has the property it
//! looks for (`fizz/src/input/win32`). Joins and leaves come from the client's
//! own log (`activity.rs`).

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

use crate::activity::{Event, Reader, new_lines};

/// The log says a game is joined before it has loaded.
const SETTLE: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Gate {
    due: Option<Instant>,
    held: bool,
}

impl Gate {
    fn event(&mut self, event: &Event, now: Instant) {
        match event {
            // A teleport keeps the shaders that are already on.
            Event::Joined { .. } => self.due = self.held.then(|| now + SETTLE),
            Event::Left { .. } => {
                self.due = None;
                self.held = true;
            }
        }
    }

    fn step(&mut self, now: Instant) {
        if self.due.is_some_and(|due| now >= due) {
            self.due = None;
            self.held = false;
        }
    }
}

/// Where the client writes its logs, set only when shaders are to be loaded.
static LOGS: OnceLock<PathBuf> = OnceLock::new();

/// Call before the client opens its window.
pub fn enable(logs: PathBuf) {
    let _ = LOGS.set(logs);
}

#[cfg(windows)]
fn hold(window: usize, held: bool) {
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::UI::WindowsAndMessaging::{RemovePropW, SetPropW};
    let window = HWND(window as *mut c_void);
    let name = windows::core::w!("TonicShadersHeld");
    // SAFETY: a property on our own window; the value is only a flag.
    unsafe {
        if held {
            let _ = SetPropW(window, name, Some(HANDLE(std::ptr::without_provenance_mut(1))));
        } else {
            let _ = RemovePropW(window, name);
        }
    }
}

#[cfg(not(windows))]
fn hold(_window: usize, _held: bool) {}

/// Called by the C++ once the game's window is made, before anything is drawn
/// in it.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_game_window(window: *mut c_void) {
    let Some(logs) = LOGS.get().cloned() else { return };
    let window = window as usize;
    if window == 0 {
        return;
    }
    hold(window, true);
    let since = SystemTime::now() - Duration::from_secs(1);
    std::thread::spawn(move || {
        let mut gate = Gate { due: None, held: true };
        let mut reader = Reader::default();
        let mut read = HashMap::new();
        loop {
            let was = gate.held;
            new_lines(&logs, since, &mut read, |line| {
                if let Some(event) = reader.read(line) {
                    gate.event(&event, Instant::now());
                }
            });
            gate.step(Instant::now());
            if gate.held != was {
                println!("[tonic] shaders: {}", if gate.held { "paused outside the game" } else { "on in the game" });
                hold(window, gate.held);
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaders_wait_for_a_game_and_stop_on_leaving() {
        let now = Instant::now();
        let joined = Event::Joined { place: 1, server: String::new() };
        let mut gate = Gate { due: None, held: true };
        gate.step(now);
        assert!(gate.held);
        gate.event(&joined, now);
        gate.step(now + SETTLE - Duration::from_millis(1));
        assert!(gate.held);
        gate.step(now + SETTLE);
        assert!(!gate.held);
        // A teleport.
        gate.event(&joined, now + SETTLE);
        gate.step(now + SETTLE);
        assert!(!gate.held);
        gate.event(&Event::Left { by_player: true }, now + SETTLE);
        assert!(gate.held);
        // Left again before the wait was over.
        gate.event(&joined, now);
        gate.event(&Event::Left { by_player: false }, now);
        gate.step(now + SETTLE);
        assert!(gate.held);
    }
}
