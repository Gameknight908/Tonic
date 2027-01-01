//! What the person does in the window, passed to the engine on the thread that
//! started it, as upstream's looper does. A focused text box is edited by the
//! window and reported here, the way upstream's editor over the surface does.

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use cordial_win_gfx::input::{EditBox, Input};
use cordial_win_java::engine::{self, Engine, Focus, TextBoxInfo};

use crate::session;

type Channel = (Sender<Input>, Mutex<Receiver<Input>>);

fn channel_of() -> &'static Channel {
    static CHANNEL: OnceLock<Channel> = OnceLock::new();
    CHANNEL.get_or_init(|| {
        let (send, receive) = channel();
        (send, Mutex::new(receive))
    })
}

/// Where the window sends.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn sink() -> Sender<Input> {
    channel_of().0.clone()
}

/// Android's `textInputType` values that Roblox masks.
fn masked(kind: i32) -> bool {
    matches!(kind, 5 | 9 | 10)
}

fn edit_box(focus: u32, revision: u32, contents: &str, i: &TextBoxInfo) -> EditBox {
    let height = (i.height.round() as i32).max(16);
    let font = i.font_size.round() as i32;
    EditBox {
        focus,
        revision,
        text: contents.to_owned(),
        x: i.x.round() as i32,
        y: i.y.round() as i32,
        width: (i.width.round() as i32).max(40),
        height,
        font_height: if font > 0 { font } else { height * 2 / 3 },
        password: masked(i.text_input_type),
        multiline: i.multiline != 0,
    }
}

/// The focused box as this side knows it.
#[derive(Default)]
struct Text {
    generation: u32,
    contents: String,
    caret: i32,
    revision: u32,
    seen: u32,
    info: Option<TextBoxInfo>,
    asked: Option<Instant>,
}

impl Text {
    /// Brings the edit box on screen up to date with the engine.
    fn follow(&mut self, e: &Engine) -> Option<EditBox> {
        let Focus { generation, .. } = engine::focused_textbox()?;
        if generation != self.generation {
            *self = Text { generation, contents: engine::textbox_text(), seen: self.seen, ..Text::default() };
            self.caret = self.contents.chars().count() as i32;
        }
        let count = engine::engine_text_count();
        if count != self.seen {
            self.seen = count;
            let (contents, focus) = engine::engine_text();
            if focus == generation && contents != self.contents {
                self.contents = contents;
                self.caret = self.contents.chars().count() as i32;
                self.revision += 1;
            }
        }
        // The layout can settle after the box takes focus, and can move.
        if self.asked.is_none_or(|t| t.elapsed() > Duration::from_millis(100)) {
            self.asked = Some(Instant::now());
            let usable = |i: &TextBoxInfo| i.width > 0.0 && i.height > 0.0;
            self.info = e.textbox_info_now().filter(usable).or_else(|| engine::textbox_info().filter(usable)).or(self.info);
        }
        // With no geometry at all, a bar along the bottom still lets one type.
        let (width, height) = crate::android::size();
        let info = self.info.unwrap_or(TextBoxInfo {
            x: 40.0,
            y: (height - 60) as f32,
            width: (width - 80) as f32,
            height: 32.0,
            ..TextBoxInfo::default()
        });
        Some(edit_box(generation, self.revision, &self.contents, &info))
    }
}

/// Says once per kind of failure what went wrong.
fn report(done: Result<(), String>) {
    static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());
    if let (Err(e), Ok(mut said)) = (done, SAID.lock()) {
        if !said.contains(&e) {
            println!("input: {e}");
            said.push(e);
        }
    }
}

fn pass(e: &Engine, text: &mut Text, last: &mut Option<(f32, f32)>, closed: &str, input: Input) {
    match input {
        Input::Move { x, y } => {
            let (px, py) = last.replace((x, y)).unwrap_or((x, y));
            report(e.mouse_move(x, y, x - px, y - py));
        }
        Input::Look { x, y, dx, dy } => {
            // The next ordinary move starts from wherever the pointer then is.
            *last = None;
            report(e.mouse_move(x, y, dx, dy));
        }
        Input::Button { x, y, down, button } => {
            *last = Some((x, y));
            report(e.mouse_button(x, y, down, button));
        }
        Input::Wheel { x, y, delta } => report(e.mouse_wheel(x, y, delta)),
        Input::Key { down, code, meta, repeat } => report(e.key_event(down, code, meta, repeat)),
        Input::Edited { text: contents, caret } => {
            report(e.sync_textbox(&contents, caret));
            text.contents = contents;
            text.caret = caret;
        }
        Input::Page(command) => report(e.strings(
            "com_roblox_protocols_webview_WebViewProtocol_signalJavascriptCallback",
            "com/roblox/protocols/webview/WebViewProtocol",
            &[&command],
        )),
        // As upstream does when the check's window goes: focus is back.
        // The loop's to act on.
        Input::Closed | Input::Resized { .. } => {}
        Input::PageClosed if crate::webpage::engine_window() => {
            report(e.window_closed(closed));
            // The Robux screen only holds its page: closing that leaves the
            // screen up, so press the app's own Back as a phone would.
            if crate::webpage::closed_by_hand() && engine::screen() == "PurchaseRobux" {
                println!("web window: closed by hand on PurchaseRobux, going back");
                report(e.bridge_bare("com_roblox_engine_jni_NativeGLInterface_nativeHandleBackPressed"));
            }
        }
        Input::PageClosed => report(e.strings(
            "com_roblox_engine_jni_NativeGLInterface_nativeBroadcastEventWithNamespace",
            "com/roblox/engine/jni/NativeGLInterface",
            &["AppInput", "", "Focused"],
        )),
        Input::Enter { text: contents, caret } => {
            let Some(focus) = engine::focused_textbox() else { return };
            let manual = text.info.is_some_and(|i| i.manual_focus_release != 0);
            report(e.sync_textbox(&contents, caret));
            report(e.return_pressed(focus.handle));
            // A box that does not release its own focus is submitted by this.
            if !manual {
                report(e.finish_text(focus.handle, &contents, caret));
            }
            text.contents = contents;
            text.caret = caret;
        }
    }
}

/// What Windows is asked for each pass: whether the pointer is to be held, and
/// what the controllers are doing.
#[cfg(windows)]
struct Devices {
    pads: crate::gamepad::Pads,
    lock: bool,
}

#[cfg(windows)]
impl Devices {
    fn new() -> Devices {
        Devices { pads: crate::gamepad::Pads::new(), lock: true }
    }

    fn poll(&mut self, e: &Engine) {
        use cordial_win_gfx::window;

        // An engine that does not answer is not asked again; a held button
        // still holds the pointer.
        if self.lock {
            match e.wants_pointer_lock() {
                Ok(wanted) => window::set_engine_lock(wanted),
                Err(why) => {
                    self.lock = false;
                    window::set_engine_lock(false);
                    report(Err(format!("camera lock: {why}")));
                }
            }
        }
        let main = window::MAIN.load(std::sync::atomic::Ordering::Relaxed);
        report(self.pads.poll(e, window::focused(main)));
    }
}

#[cfg(windows)]
fn show(wanted: Option<EditBox>) {
    cordial_win_gfx::window::set_edit_box(wanted);
}

/// No window, so nothing to show.
#[cfg(not(windows))]
fn show(_wanted: Option<EditBox>) {}

/// Passes input on for `time`, which on Windows is until the window closes.
/// `closed` is the message that tells the engine its web window went.
pub fn run(e: &Engine, time: Duration, closed: &str) {
    let started = Instant::now();
    let receive = channel_of().1.lock().expect("one reader");
    let mut text = Text::default();
    let mut last = None;
    #[cfg(windows)]
    let mut devices = Devices::new();
    let (mut saved, mut flushed) = (String::new(), Instant::now());
    #[cfg(windows)]
    let (mut pointer, mut stirred) = (None, Instant::now());
    // A size the window has taken and the engine has not heard of yet.
    let mut sized: Option<((i32, i32), Instant)> = None;
    while started.elapsed() < time {
        let mut next = match receive.recv_timeout(Duration::from_millis(10)) {
            Ok(input) => Some(input),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => None,
        };
        while let Some(input) = next {
            if input == Input::Closed {
                session::flush(e, &mut saved);
                crate::end(0);
            }
            if let Input::Resized { width, height } = input {
                sized = Some(((width, height), Instant::now()));
            }
            #[cfg(windows)]
            if let Input::Move { x, y } | Input::Look { x, y, .. } | Input::Button { x, y, .. } = input {
                pointer = Some((x, y));
            }
            pass(e, &mut text, &mut last, closed, input);
            next = receive.try_recv().ok();
        }
        #[cfg(windows)]
        devices.poll(e);
        // With the pointer still the engine's menus draw one frame per move, down
        // to one a second. A move of nothing now and then keeps them near twenty.
        #[cfg(windows)]
        if stirred.elapsed() >= Duration::from_millis(45) &&!cordial_win_gfx::window::minimised() {
            stirred = Instant::now();
            let (width, height) = crate::android::size();
            let (x, y) = pointer.unwrap_or((width as f32 / 2.0, height as f32 / 2.0));
            report(e.mouse_move(x, y, 0.0, 0.0));
        }
        // Once the dragging rests: each new size makes the engine rebuild.
        if let Some((size, _)) = sized.take_if(|(_, since)| since.elapsed() >= Duration::from_millis(150)) {
            if size != crate::android::size() {
                crate::android::set_size(size.0, size.1);
                crate::game::resized(e);
            }
        }
        // A web page the engine asked for, shown with the engine's cookies.
        #[cfg(windows)]
        if let Some((address, agent)) = crate::webpage::take_asked() {
            crate::webpage::open_with(address, agent, session::page_cookies(e));
        }
        show(text.follow(e));
        crate::game::tick(e);
        if flushed.elapsed() > Duration::from_secs(10) {
            flushed = Instant::now();
            session::flush(e, &mut saved);
        }
    }
    session::flush(e, &mut saved);
}
