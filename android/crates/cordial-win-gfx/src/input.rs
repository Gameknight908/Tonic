//! What the window reports and what it is asked to show, in terms that do not
//! need Windows. Keys are named by their Linux event codes, which is what the
//! engine takes.

/// Android's `KeyEvent.META_*` bits.
pub const META_SHIFT: i32 = 1;
pub const META_ALT: i32 = 2;
pub const META_CTRL: i32 = 0x1000;
pub const META_CAPS_LOCK: i32 = 0x10_0000;

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Move { x: f32, y: f32 },
    /// Movement while the pointer is held in place: the camera's.
    Look { x: f32, y: f32, dx: f32, dy: f32 },
    /// Button 0 is the left, 1 the right, 2 the middle.
    Button { x: f32, y: f32, down: bool, button: i32 },
    /// Positive is away from the person.
    Wheel { x: f32, y: f32, delta: f32 },
    /// The window's inside is now this big.
    Resized { width: i32, height: i32 },
    Key { down: bool, code: i32, meta: i32, repeat: bool },
    /// The edit box's contents and caret, counted in characters.
    Edited { text: String, caret: i32 },
    /// Enter in a single-line edit box.
    Enter { text: String, caret: i32 },
    /// A command from Roblox's web page to the app.
    Page(String),
    /// The web page's window is gone.
    PageClosed,
    /// The person closed the game's window.
    Closed,
}

/// A text box the engine has focused. The engine leaves drawing and editing it
/// to the platform, as Android does with an `EditText` over the surface.
#[derive(Clone, Debug, PartialEq)]
pub struct EditBox {
    /// Changes when a different box is focused.
    pub focus: u32,
    /// Changes when the engine replaces the text.
    pub revision: u32,
    pub text: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub font_height: i32,
    pub password: bool,
    pub multiline: bool,
}

/// The event code for a Windows scan code. The main block of the keyboard has
/// the same numbers in both; the keys Windows marks "extended" do not.
pub fn event_code(scan: u32, extended: bool) -> Option<i32> {
    if !extended {
        return (1..=88).contains(&scan).then_some(scan as i32);
    }
    Some(match scan {
        0x1c => 96,  // keypad Enter
        0x1d => 97,  // right Control
        0x35 => 98,  // keypad divide
        0x38 => 100, // right Alt
        0x47 => 102, // Home
        0x48 => 103, // Up
        0x49 => 104, // Page Up
        0x4b => 105, // Left
        0x4d => 106, // Right
        0x4f => 107, // End
        0x50 => 108, // Down
        0x51 => 109, // Page Down
        0x52 => 110, // Insert
        0x53 => 111, // Delete
        0x5b => 125, // left Windows
        0x5c => 126, // right Windows
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_codes_become_event_codes() {
        assert_eq!(event_code(0x11, false), Some(17)); // W
        assert_eq!(event_code(0x39, false), Some(57)); // space
        assert_eq!(event_code(0x48, true), Some(103)); // Up
        assert_eq!(event_code(0x48, false), Some(72)); // keypad 8
        assert_eq!(event_code(0, false), None);
    }
}
