//! The small window shown from Play until the game is up: the loading animation,
//! what is happening, and a button to stop waiting. The page is the launcher's own.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::process::Child;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use cordial_update::provider::Cancel;
use serde_json::{json, Value};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, LPARAM, RECT};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, EnumWindows, GetClassNameW, GetWindowRect, GetWindowThreadProcessId,
    IsWindowVisible, PeekMessageW, SetForegroundWindow, TranslateMessage, MSG, PM_REMOVE, WM_QUIT, WS_CAPTION,
    WS_EX_TOPMOST, WS_SYSMENU,
};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

use super::window::{backdrop, make_window, Handle};
use super::Waited;
use crate::paths;
use crate::settings::Settings;

/// The window's inside at 96 dots to the inch.
const SIZE: (i32, i32) = (380, 360);
/// The setup's, with room for its choices.
const SETUP: (i32, i32) = (440, 600);

pub struct Loader {
    // Dropped first: it lives in the window.
    view: WebView,
    _context: WebContext,
    window: HWND,
    cancelled: Rc<Cell<bool>>,
    /// The page has finished its way out.
    left: Rc<Cell<bool>>,
    /// What the setup page's button was pressed with.
    chosen: Rc<RefCell<Option<Value>>>,
}

impl Loader {
    /// `None` if it cannot be shown; the game starts without it then.
    pub fn open(settings: &Settings, title: &str, button: &str) -> Option<Loader> {
        let state = json!({ "page": "loading", "title": title, "cancel": button, "status": title });
        Loader::page(settings, state, SIZE, WS_EX_TOPMOST)
    }

    /// The setup's window; `update` where Tonic is installed already.
    pub fn setup(settings: &Settings, update: bool) -> Option<Loader> {
        let state = json!({ "page": "setup", "update": update, "version": env!("CARGO_PKG_VERSION") });
        Loader::page(settings, state, SETUP, 0)
    }

    fn page(settings: &Settings, mut state: Value, size: (i32, i32), extra: u32) -> Option<Loader> {
        let window = make_window(size, extra, WS_CAPTION | WS_SYSMENU)?;
        let dwm = backdrop(window, settings.0.get("backdrop").and_then(Value::as_str).unwrap_or("mica"));
        for (key, value) in [
            ("dwm", json!(dwm)),
            ("values", json!(settings.0)),
            ("mac", json!({})),
            ("devices", json!([])),
            ("logo", json!(include_str!("../../assets/tonic-icon.svg"))),
            ("languages", json!(crate::i18n::LANGUAGES)),
            ("system_language", json!(crate::i18n::system())),
            ("tables", crate::i18n::tables()),
        ] {
            state[key] = value;
        }
        let cancelled = Rc::new(Cell::new(false));
        let pressed = cancelled.clone();
        let left = Rc::new(Cell::new(false));
        let gone = left.clone();
        let chosen: Rc<RefCell<Option<Value>>> = Rc::default();
        let choosing = chosen.clone();
        let mut context = WebContext::new(Some(paths::launcher().join("view")));
        let built = WebViewBuilder::new_with_web_context(&mut context)
            .with_html(super::page())
            .with_transparent(true)
            .with_initialization_script(format!("window.__launcher = {state};"))
            .with_navigation_handler(|to| to.starts_with("data:") || to == "about:blank")
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_ipc_handler(move |request| {
                let Ok(message) = serde_json::from_str::<Value>(request.body()) else { return };
                match message["act"].as_str() {
                    Some("cancel") => pressed.set(true),
                    Some("done") => gone.set(true),
                    Some("install") => *choosing.borrow_mut() = Some(message),
                    _ => {}
                }
            })
            .build(&Handle(window));
        match built {
            Ok(view) => Some(Loader { view, _context: context, window, cancelled, left, chosen }),
            Err(e) => {
                println!("the loading window could not be shown: {e}");
                // SAFETY: our own window.
                unsafe { DestroyWindow(window) };
                None
            }
        }
    }

    /// Waits for the setup page's button. `None` if the window was closed.
    pub fn choose(&self) -> Option<Value> {
        loop {
            self.pump();
            if let Some(choice) = self.chosen.borrow_mut().take() {
                return Some(choice);
            }
            if self.cancelled() {
                return None;
            }
            std::thread::sleep(Duration::from_millis(16));
        }
    }

    /// Whether the button was pressed or the window closed.
    pub fn cancelled(&self) -> bool {
        self.cancelled.get()
    }

    fn pump(&self) {
        // SAFETY: this thread's messages, into a structure of its own.
        unsafe {
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                // Closing the window posts this.
                if message.message == WM_QUIT {
                    self.cancelled.set(true);
                    continue;
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    /// What it is doing, and how far along in percent if that is known.
    fn show(&self, text: &str, percent: Option<u8>) {
        let _ = self.view.evaluate_script(&format!("window.progress?.({}, {})", json!(text), json!(percent)));
    }

    /// Lets the animation leave, now that the game is up.
    fn finish(&self) {
        let _ = self.view.evaluate_script("window.ready?.()");
        let asked = Instant::now();
        // The limit is for a page that never answers.
        while !self.left.get() && !self.cancelled() && asked.elapsed() < Duration::from_millis(2500) {
            self.pump();
            std::thread::sleep(Duration::from_millis(16));
        }
    }

    /// Runs `work` beside the window, which stays alive and says what `work`
    /// reports. The button stops `cancel`.
    pub fn during<T: Send>(&self, cancel: &Cancel, work: impl FnOnce(&dyn Fn(&str, Option<u8>)) -> T + Send) -> T {
        let (send, receive) = mpsc::channel::<(String, Option<u8>)>();
        std::thread::scope(|scope| {
            let worker = scope.spawn(move || work(&|text, percent| drop(send.send((text.to_owned(), percent)))));
            let mut latest: Option<(String, Option<u8>)> = None;
            let mut told = Instant::now();
            while !worker.is_finished() {
                self.pump();
                if self.cancelled() {
                    cancel.stop();
                }
                let mut fresh = false;
                for said in receive.try_iter() {
                    latest = Some(said);
                    fresh = true;
                }
                // Said again now and then: the page may not have been there yet.
                if let Some((text, percent)) = latest.as_ref().filter(|_| fresh || told.elapsed().as_millis() > 300) {
                    self.show(text, *percent);
                    told = Instant::now();
                }
                std::thread::sleep(Duration::from_millis(16));
            }
            worker.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        })
    }

    /// Waits for `child`'s game. With a `log`, that is its first frame there;
    /// without one, a window of it or of what it started. While `said` has
    /// something, such as a download, that is shown and no time is counted.
    pub fn wait(
        &self,
        child: &mut Child,
        log: Option<&Path>,
        text: &str,
        said: &dyn Fn() -> Option<(&'static str, Option<u8>)>,
    ) -> Waited {
        let mut started = Instant::now();
        let mut windowed: Option<Instant> = None;
        let mut looked = Instant::now();
        loop {
            self.pump();
            if self.cancelled() {
                return Waited::Cancelled;
            }
            if !matches!(child.try_wait(), Ok(None)) {
                return Waited::Ended;
            }
            if looked.elapsed().as_millis() >= 200 {
                looked = Instant::now();
                if let Some((what, percent)) = said() {
                    self.show(what, percent);
                    started = Instant::now();
                    windowed = None;
                    continue;
                }
                let game = game_window(child.id());
                // With a log, its window comes a while before its first frame.
                self.show(if log.is_some() && windowed.is_some() { "Almost ready" } else { text }, None);
                if game.is_some() {
                    windowed.get_or_insert_with(Instant::now);
                }
                let up = match (log, windowed) {
                    (_, None) => false,
                    // A window that never says it drew is shown all the same.
                    (Some(log), Some(since)) => drawn(log) || since.elapsed().as_secs() >= 45,
                    (None, Some(since)) => since.elapsed().as_secs() >= 2,
                };
                if up || started.elapsed().as_secs() >= 180 {
                    self.finish();
                    if let Some(game) = game {
                        // Ours to give while this window is in front.
                        // SAFETY: a window handle; a closed one takes nothing.
                        unsafe { SetForegroundWindow(game) };
                    }
                    return Waited::Up;
                }
            }
            std::thread::sleep(Duration::from_millis(16));
        }
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        // SAFETY: our own window; the view goes with it.
        unsafe { DestroyWindow(self.window) };
    }
}

fn drawn(log: &Path) -> bool {
    std::fs::read(log).is_ok_and(|text| String::from_utf8_lossy(&text).contains("first frame"))
}

/// `root` and every process it started.
fn family(root: u32) -> HashSet<u32> {
    let mut all = Vec::new();
    // SAFETY: a snapshot of this function's own, read into an entry of the size given.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot != INVALID_HANDLE_VALUE {
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot, &mut entry);
            while more != 0 {
                all.push((entry.th32ProcessID, entry.th32ParentProcessID));
                more = Process32NextW(snapshot, &mut entry);
            }
            CloseHandle(snapshot);
        }
    }
    let mut family = HashSet::from([root]);
    loop {
        let before = family.len();
        for &(process, parent) in &all {
            if process != 0 && family.contains(&parent) {
                family.insert(process);
            }
        }
        if family.len() == before {
            return family;
        }
    }
}

struct Search {
    family: HashSet<u32>,
    found: Option<HWND>,
}

unsafe extern "system" fn each(window: HWND, search: LPARAM) -> i32 {
    // SAFETY: the pointer `game_window` passed, alive for the whole call.
    let search = unsafe { &mut *(search as *mut Search) };
    // SAFETY: the window Windows gave us, and buffers of the sizes given.
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, &mut process);
        let mut at: RECT = std::mem::zeroed();
        if !search.family.contains(&process)
            || IsWindowVisible(window) == 0
            || GetWindowRect(window, &mut at) == 0
            || at.right - at.left < 200
            || at.bottom - at.top < 150
        {
            return 1;
        }
        let mut class = [0u16; 64];
        let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
        // A console is not the game.
        if String::from_utf16_lossy(&class[..length.max(0) as usize]).contains("Console") {
            return 1;
        }
    }
    search.found = Some(window);
    0
}

/// A visible window of `root` or of what it started.
fn game_window(root: u32) -> Option<HWND> {
    let mut search = Search { family: family(root), found: None };
    // SAFETY: the callback gets the pointer to `search`, which outlives the call.
    unsafe { EnumWindows(Some(each), std::ptr::addr_of_mut!(search) as LPARAM) };
    search.found
}
