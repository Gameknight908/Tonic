//! Controllers through XInput, told to the engine the way upstream's
//! `android/gamepad.rs` does it: connect, then what the pad has, then events.
//! `TONIC_GAMEPAD=0` leaves controllers alone, `TONIC_DEADZONE` is the part of
//! a stick's travel, in percent, that reads as nothing.

/// Android key codes, in the order of [`BITS`].
const KEYS: [i32; 10] = [96, 97, 99, 100, 102, 103, 109, 108, 106, 107];
/// XInput's button bits: A, B, X, Y, shoulders, Back, Start, stick presses.
const BITS: [u16; 10] = [0x1000, 0x2000, 0x4000, 0x8000, 0x0100, 0x0200, 0x0020, 0x0010, 0x0040, 0x0080];
/// Keys the pad has that arrive as axes.
const TRIGGER_KEYS: [i32; 2] = [104, 105];
/// X, Y, Z, RZ, both hats, both triggers.
const AXES: [i32; 8] = [0, 1, 11, 14, 15, 16, 17, 18];
/// `SOURCE_GAMEPAD | SOURCE_JOYSTICK`.
const SOURCE: i32 = 0x0000_0401 | 0x0100_0010;
/// Roblox's number for an Xbox pad.
const XBOX: i32 = 0;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Pad {
    pub buttons: u16,
    pub left: (i16, i16),
    pub right: (i16, i16),
    pub triggers: (u8, u8),
}

#[derive(PartialEq, Debug)]
pub enum Event {
    Button(i32, bool),
    Axis(i32, (f32, f32, f32)),
}

/// A stick with the dead middle cut out and the rest stretched to full travel.
fn stick((x, y): (i16, i16), deadzone: f32) -> (f32, f32) {
    let (x, y) = (f32::from(x) / 32767.0, f32::from(y) / 32767.0);
    let length = x.hypot(y);
    if length <= deadzone {
        return (0.0, 0.0);
    }
    let scale = ((length - deadzone) / (1.0 - deadzone)).min(1.0) / length;
    (x * scale, y * scale)
}

/// The d-pad as a hat, x right and y down as Linux has it.
fn hat(buttons: u16) -> (f32, f32) {
    let held = |bit: u16| if buttons & bit != 0 { 1.0 } else { 0.0 };
    (held(0x0008) - held(0x0004), held(0x0002) - held(0x0001))
}

/// What changed between two readings.
pub fn changes(before: &Pad, now: &Pad, deadzone: f32) -> Vec<Event> {
    let mut events = Vec::new();
    for (bit, key) in BITS.iter().zip(KEYS) {
        if (before.buttons ^ now.buttons) & bit != 0 {
            events.push(Event::Button(key, now.buttons & bit != 0));
        }
    }
    for (axis, was, is) in [(0, before.left, now.left), (11, before.right, now.right)] {
        let (was, is) = (stick(was, deadzone), stick(is, deadzone));
        if was != is {
            events.push(Event::Axis(axis, (is.0, is.1, 0.0)));
        }
    }
    for (axis, was, is) in [(17, before.triggers.0, now.triggers.0), (18, before.triggers.1, now.triggers.1)] {
        if was != is {
            events.push(Event::Axis(axis, (0.0, 0.0, f32::from(is) / 255.0)));
        }
    }
    // The engine reads a hat from z: right and up are positive.
    let ((x0, y0), (x, y)) = (hat(before.buttons), hat(now.buttons));
    if x != x0 {
        events.push(Event::Axis(15, (x, y, x)));
    }
    if y != y0 {
        events.push(Event::Axis(16, (x, y, 0.0 - y)));
    }
    events
}

#[cfg(windows)]
mod host {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    use cordial_win_java::engine::Engine;
    use windows_sys::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};

    use super::*;

    #[derive(Default)]
    pub struct Pads {
        pads: [Option<Pad>; 4],
        looked: Option<Instant>,
        off: bool,
        deadzone: f32,
    }

    /// For runs nobody watches, which have no controller: with
    /// `TONIC_PAD_TEST`, a first pad that holds A and pushes its stick for a
    /// moment, then goes, so that every one of the engine's calls is made.
    fn made_up(index: usize) -> Option<Pad> {
        static LOOKS: AtomicU32 = AtomicU32::new(0);
        std::env::var_os("TONIC_PAD_TEST")?;
        if index != 0 {
            return None;
        }
        match LOOKS.fetch_add(1, Ordering::Relaxed) {
            0..100 => Some(Pad { buttons: 0x1001, left: (0, 32767), triggers: (255, 0), ..Pad::default() }),
            100..200 => Some(Pad::default()),
            _ => None,
        }
    }

    fn read(index: usize) -> Option<Pad> {
        if let Some(pad) = made_up(index) {
            return Some(pad);
        }
        // SAFETY: a structure of XInput's own shape.
        let mut state: XINPUT_STATE = unsafe { std::mem::zeroed() };
        if unsafe { XInputGetState(index as u32, &mut state) } != 0 {
            return None;
        }
        let g = state.Gamepad;
        Some(Pad {
            buttons: g.wButtons,
            left: (g.sThumbLX, g.sThumbLY),
            right: (g.sThumbRX, g.sThumbRY),
            triggers: (g.bLeftTrigger, g.bRightTrigger),
        })
    }

    fn announce(e: &Engine, id: i32) -> Result<(), String> {
        e.gamepad_connect(id, XBOX)?;
        for key in KEYS.iter().chain(&TRIGGER_KEYS) {
            e.gamepad_has_key(id, *key, XBOX)?;
        }
        for axis in AXES {
            e.gamepad_has_motion(id, axis, SOURCE, XBOX)?;
        }
        Ok(())
    }

    fn send(e: &Engine, id: i32, event: Event) -> Result<(), String> {
        match event {
            Event::Button(code, down) => e.gamepad_button(id, code, down.into()),
            Event::Axis(axis, value) => e.gamepad_axis(id, axis, value),
        }
    }

    impl Pads {
        pub fn new() -> Pads {
            let percent: f32 =
                std::env::var("TONIC_DEADZONE").ok().and_then(|v| v.parse().ok()).unwrap_or(8.0);
            Pads {
                off: std::env::var_os("TONIC_GAMEPAD").is_some_and(|v| v == "0"),
                deadzone: (percent / 100.0).clamp(0.0, 0.9),
                ..Pads::default()
            }
        }

        /// Reads the pads and tells the engine what changed. With another
        /// window in front, everything reads as let go.
        pub fn poll(&mut self, e: &Engine, front: bool) -> Result<(), String> {
            if self.off {
                return Ok(());
            }
            // Asking an empty slot is slow: once a second is enough.
            let look = self.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(1));
            if look {
                self.looked = Some(Instant::now());
            }
            for index in 0..4 {
                if self.pads[index].is_none() && !look {
                    continue;
                }
                let id = index as i32;
                let now = read(index).map(|p| if front { p } else { Pad::default() });
                let before = self.pads[index];
                self.pads[index] = now;
                let done = match (before, now) {
                    (None, Some(now)) => announce(e, id).and_then(|()| {
                        println!("controller {} connected", id + 1);
                        changes(&Pad::default(), &now, self.deadzone).into_iter().try_for_each(|c| send(e, id, c))
                    }),
                    (Some(before), Some(now)) => {
                        changes(&before, &now, self.deadzone).into_iter().try_for_each(|c| send(e, id, c))
                    }
                    (Some(before), None) => changes(&before, &Pad::default(), self.deadzone)
                        .into_iter()
                        .try_for_each(|c| send(e, id, c))
                        .and_then(|()| e.gamepad_disconnect(id))
                        .map(|()| println!("controller {} gone", id + 1)),
                    (None, None) => Ok(()),
                };
                if let Err(why) = done {
                    // An engine without these calls stays without them.
                    self.off = true;
                    return Err(format!("controllers are off: {why}"));
                }
            }
            Ok(())
        }
    }
}

#[cfg(windows)]
pub use host::Pads;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_and_the_dpad() {
        let held = Pad { buttons: 0x1000 | 0x0001, ..Pad::default() };
        assert_eq!(
            changes(&Pad::default(), &held, 0.1),
            [Event::Button(96, true), Event::Axis(16, (0.0, -1.0, 1.0))]
        );
        assert_eq!(changes(&held, &held, 0.1), []);
    }

    #[test]
    fn a_stick_near_the_middle_is_nothing() {
        let drift = Pad { left: (2000, -2000), ..Pad::default() };
        assert_eq!(changes(&Pad::default(), &drift, 0.1), []);
        let full = Pad { left: (32767, 0), ..Pad::default() };
        assert_eq!(changes(&Pad::default(), &full, 0.1), [Event::Axis(0, (1.0, 0.0, 0.0))]);
    }
}
