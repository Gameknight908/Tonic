//! Web pages inside Roblox. Upstream shows them with a WebKitGTK helper
//! program; here Edge's WebView2 engine shows them, inside the game's window.
//!
//! Every WebView2 object lives on one thread of our own. The game's threads ask
//! it for things through `replace/web_page.cc`, in JSON, and take its events.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::{CStr, CString, c_char, c_int};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w};

unsafe extern "C" {
    /// Has the game's main queue collect what the pages reported.
    fn tonic_web_wake();
}

struct Shared {
    events: VecDeque<String>,
    running: bool,
}

static PAGES: Mutex<BTreeMap<u64, Shared>> = Mutex::new(BTreeMap::new());

enum Command {
    Warm(Sender<bool>),
    Open(u64, Value),
    Control(u64, Value),
    Close(u64),
}

struct Host {
    commands: Sender<Command>,
    /// The hidden window that wakes the web thread.
    window: isize,
}

static HOST: OnceLock<Option<Host>> = OnceLock::new();

fn say(what: std::fmt::Arguments) {
    eprintln!("[tonic] web: {what}");
}

fn trace(what: std::fmt::Arguments) {
    if tonic_host::report::debugging() {
        tonic_host::report::log("web", what);
    }
}

/// Without its query and fragment, which can hold sign-in tickets.
fn shown(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or("")
}

fn report(id: u64, event: Value) {
    if let Some(page) = PAGES.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&id) {
        page.events.push_back(event.to_string());
    }
    unsafe { tonic_web_wake() };
}

/// The page is gone without the game having closed it: tell the game.
fn ended(id: u64) {
    if let Some(page) = PAGES.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&id) {
        page.running = false;
    }
    unsafe { tonic_web_wake() };
}

fn runtime_version() -> Option<String> {
    unsafe {
        let mut version = PWSTR::null();
        GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version).ok()?;
        let found = (!version.is_null()).then(|| version.to_string().unwrap_or_default());
        CoTaskMemFree(Some(version.0 as _));
        found
    }
}

fn host() -> Option<&'static Host> {
    HOST.get_or_init(|| {
        let Some(version) = runtime_version() else {
            say(format_args!("Microsoft's WebView2 runtime is not installed, so pages open in your browser"));
            return None;
        };
        say(format_args!("showing pages with WebView2 {version}"));
        let (commands, inbox) = channel();
        let (ready, window) = channel();
        std::thread::Builder::new()
            .name("web".into())
            .spawn(move || run(inbox, ready))
            .ok()?;
        Some(Host { commands, window: window.recv().ok()? })
    })
    .as_ref()
}

fn post(command: Command) {
    if let Some(host) = host()
        && host.commands.send(command).is_ok()
    {
        unsafe {
            let _ = PostMessageW(Some(HWND(host.window as _)), WM_APP, WPARAM(0), LPARAM(0));
        }
    }
}

// ---- What `replace/web_page.cc` calls.

unsafe fn text_of<'a>(json: *const c_char) -> &'a str {
    if json.is_null() { "" } else { unsafe { CStr::from_ptr(json) }.to_str().unwrap_or("") }
}

fn parsed(json: &str) -> Value {
    serde_json::from_str(json).unwrap_or(Value::Null)
}

/// Opens a page; 0 when none can be shown.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_web_open(start: *const c_char) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    if host().is_none() {
        return 0;
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    PAGES.lock().unwrap_or_else(|e| e.into_inner()).insert(id, Shared { events: VecDeque::new(), running: true });
    post(Command::Open(id, parsed(unsafe { text_of(start) })));
    id
}

#[unsafe(no_mangle)]
pub extern "C" fn tonic_web_send(id: u64, control: *const c_char) {
    post(Command::Control(id, parsed(unsafe { text_of(control) })));
}

/// The page's next event, to be given back to `tonic_web_free`; null when none.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_web_next(id: u64) -> *mut c_char {
    let event = PAGES.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&id).and_then(|p| p.events.pop_front());
    event.and_then(|e| CString::new(e).ok()).map_or(std::ptr::null_mut(), CString::into_raw)
}

#[unsafe(no_mangle)]
pub extern "C" fn tonic_web_free(event: *mut c_char) {
    if !event.is_null() {
        drop(unsafe { CString::from_raw(event) });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn tonic_web_running(id: u64) -> c_int {
    c_int::from(PAGES.lock().unwrap_or_else(|e| e.into_inner()).get(&id).is_some_and(|p| p.running))
}

#[unsafe(no_mangle)]
pub extern "C" fn tonic_web_close(id: u64) {
    if PAGES.lock().unwrap_or_else(|e| e.into_inner()).remove(&id).is_some() {
        post(Command::Close(id));
    }
}

/// Opens a web address in the person's own browser.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_web_browse(url: *const c_char) -> c_int {
    let url = unsafe { text_of(url) };
    c_int::from(browse(url))
}

fn browse(url: &str) -> bool {
    // Only web addresses, with no quotes or spaces to break out with: the shell
    // would run a file or a program as readily.
    if !tonic_guard::is_web_address(url) {
        say(format_args!("an address that is not a plain web address was not opened"));
        return false;
    }
    say(format_args!("opening {} in your browser", shown(url)));
    // From the box, the program outside opens it.
    if tonic_guard::inside() {
        return tonic_guard::send(&tonic_guard::Note::Browse(url.to_owned()));
    }
    let result = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL) };
    result.0 as isize > 32
}

// ---- Everything below runs on the web thread.

struct Page {
    id: u64,
    window: HWND,
    /// The game's window the page sits in; null when it has its own.
    parent: HWND,
    /// Where the game's window last was: corner, then size.
    at: Cell<(i32, i32, i32, i32)>,
    /// The strip with the close button, which only a page inside has.
    bar: RefCell<Option<ICoreWebView2Controller>>,
    start: Value,
    controller: RefCell<Option<ICoreWebView2Controller>>,
    view: RefCell<Option<ICoreWebView2>>,
    /// What was asked before the engine was up.
    waiting: RefCell<Vec<Value>>,
    visible: Cell<bool>,
    host_decides: Cell<bool>,
    /// The address the game just allowed, so it is not asked about again.
    allowed: RefCell<String>,
    asked: RefCell<HashMap<u64, String>>,
    last_request: Cell<u64>,
    /// A form is being sent, which cannot be held and sent again.
    form: Cell<bool>,
    /// The sign-in the page is known to hold.
    signed_in: RefCell<String>,
}

#[derive(Default)]
struct State {
    pages: HashMap<u64, Rc<Page>>,
    environment: Option<ICoreWebView2Environment>,
    starting: bool,
    /// The window that wakes this thread.
    wake: isize,
    /// Who waits for the held page, and the page.
    warming: Option<Sender<bool>>,
    held: Option<ICoreWebView2Controller>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static INBOX: RefCell<Option<Receiver<Command>>> = const { RefCell::new(None) };
}

fn page(id: u64) -> Option<Rc<Page>> {
    STATE.with(|s| s.borrow().pages.get(&id).cloned())
}

fn page_of(window: HWND) -> Option<Rc<Page>> {
    STATE.with(|s| s.try_borrow().ok()?.pages.values().find(|p| p.window == window).cloned())
}

const CLASS: PCWSTR = w!("TonicWeb");

fn run(inbox: Receiver<Command>, ready: Sender<isize>) {
    INBOX.with(|i| *i.borrow_mut() = Some(inbox));
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let wake = CreateWindowExW(
            Default::default(),
            CLASS,
            w!(""),
            Default::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        );
        let Ok(wake) = wake else { return };
        STATE.with(|s| s.borrow_mut().wake = wake.0 as isize);
        // Nothing says when the game's window changes size, so look.
        SetTimer(Some(wake), 1, 100, None);
        let _ = ready.send(wake.0 as isize);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_APP => {
            while let Some(command) = INBOX.with(|i| i.borrow().as_ref().and_then(|i| i.try_recv().ok())) {
                obey(command);
            }
        }
        WM_TIMER => follow(),
        WM_SIZE | WM_SETFOCUS | WM_MOVE => {
            if let Some(page) = page_of(window)
                && let Some(controller) = page.controller.borrow().clone()
            {
                unsafe {
                    match message {
                        WM_SIZE => fit(&page),
                        WM_MOVE => {
                            let _ = controller.NotifyParentWindowPositionChanged();
                        }
                        _ => {
                            let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                        }
                    }
                }
            }
        }
        // The person closes the page with its window.
        WM_CLOSE => {
            if let Some(page) = page_of(window) {
                trace(format_args!("page {} closed by its window", page.id));
                close(page.id);
                ended(page.id);
                return LRESULT(0);
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, w, l) }
}

/// The close strip's height, in this screen's pixels.
fn bar_height(page: &Page) -> i32 {
    if page.parent.is_invalid() {
        return 0;
    }
    40 * unsafe { GetDpiForWindow(page.window) }.max(96) as i32 / 96
}

fn fit(page: &Page) {
    let mut area = RECT::default();
    if unsafe { GetClientRect(page.window, &mut area) }.is_err() {
        return;
    }
    let height = bar_height(page);
    let bar = page.bar.borrow().clone();
    let view = page.controller.borrow().clone();
    unsafe {
        if let Some(bar) = bar {
            let _ = bar.SetBounds(RECT { bottom: height, ..area });
        }
        if let Some(view) = view {
            let _ = view.SetBounds(RECT { top: height, ..area });
        }
    }
}

/// Keeps pages inside the game's window the size of it.
fn follow() {
    let pages: Vec<Rc<Page>> = STATE.with(|s| s.borrow().pages.values().cloned().collect());
    for page in pages {
        if page.parent.is_invalid() {
            continue;
        }
        let (mut area, mut corner) = (RECT::default(), POINT::default());
        unsafe {
            // Nothing to follow while it is minimised.
            if GetClientRect(page.parent, &mut area).is_err()
                || area.right <= 0
                || !ClientToScreen(page.parent, &mut corner).as_bool()
            {
                continue;
            }
        }
        let now = (corner.x, corner.y, area.right, area.bottom);
        if page.at.replace(now) == now {
            continue;
        }
        let controller = page.controller.borrow().clone();
        unsafe {
            let _ = SetWindowPos(page.window, None, 0, 0, area.right, area.bottom, SWP_NOZORDER | SWP_NOACTIVATE);
            if let Some(controller) = controller {
                let _ = controller.NotifyParentWindowPositionChanged();
            }
        }
    }
}

/// The game's window: the first visible one of this process that is not ours.
fn game_window() -> Option<HWND> {
    unsafe extern "system" fn check(window: HWND, found: LPARAM) -> BOOL {
        let mut process = 0;
        let mut class = [0u16; 16];
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut process));
            let length = GetClassNameW(window, &mut class) as usize;
            if process == GetCurrentProcessId()
                && IsWindowVisible(window).as_bool()
                && String::from_utf16_lossy(&class[..length]) != "TonicWeb"
                && GetConsoleLikeSize(window)
            {
                *(found.0 as *mut Option<HWND>) = Some(window);
                return false.into();
            }
        }
        true.into()
    }
    // Skips the tiny helper windows libraries make.
    #[allow(non_snake_case)]
    unsafe fn GetConsoleLikeSize(window: HWND) -> bool {
        let mut area = RECT::default();
        unsafe { GetClientRect(window, &mut area).is_ok() && area.right > 200 && area.bottom > 200 }
    }
    let mut found: Option<HWND> = None;
    unsafe {
        let _ = EnumWindows(Some(check), LPARAM(&raw mut found as isize));
    }
    found
}

/// A window for a page and, where it sits inside the game's, that window. The
/// game runs on another thread, so the page sends it no notices.
fn make_window() -> Option<(HWND, HWND)> {
    let instance = unsafe { GetModuleHandleW(None) }.ok().map(Into::into);
    if let Some(game) = game_window() {
        let mut area = RECT::default();
        let window = unsafe {
            GetClientRect(game, &mut area).ok()?;
            CreateWindowExW(
                WS_EX_NOPARENTNOTIFY,
                CLASS,
                w!("Roblox web page"),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                0,
                0,
                area.right,
                area.bottom,
                Some(game),
                None,
                instance,
                None,
            )
        };
        return window.ok().map(|window| (window, game));
    }
    // No game window to sit in, so one of its own.
    let window = unsafe {
        CreateWindowExW(
            Default::default(),
            CLASS,
            w!("Roblox web page"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1100,
            750,
            None,
            None,
            instance,
            None,
        )
    };
    window.ok().map(|window| (window, HWND::default()))
}

/// Starts WebView2's own programs now and holds them with a page nobody sees,
/// so that pages still open once this process may start none.
pub fn warm() -> bool {
    // WebView2 refuses new pages once a process's DPI awareness is not what it
    // was at the first. The game's window library sets this one later.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let (ready, waited) = channel();
    post(Command::Warm(ready));
    waited.recv_timeout(std::time::Duration::from_secs(20)).unwrap_or(false)
}

/// Makes the held page once the engine is up.
fn hold_engine() {
    let (environment, waiting) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        (s.environment.clone(), s.warming.take())
    });
    let (Some(environment), Some(ready)) = (environment, waiting) else { return };
    let owner = STATE.with(|s| s.borrow().wake);
    let told = ready.clone();
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
        let _ = told.send(result.is_ok() && controller.is_some());
        STATE.with(|s| s.borrow_mut().held = controller);
        Ok(())
    }));
    if unsafe { environment.CreateCoreWebView2Controller(HWND(owner as _), &handler) }.is_err() {
        let _ = ready.send(false);
    }
}

fn obey(command: Command) {
    match command {
        Command::Warm(ready) => {
            let up = STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.warming = Some(ready);
                s.environment.is_some()
            });
            if up {
                hold_engine();
            } else {
                start_engine();
            }
        }
        Command::Open(id, start) => open(id, start),
        Command::Control(id, control) => {
            if let Some(page) = page(id) {
                if page.view.borrow().is_some() {
                    obey_control(&page, &control);
                } else {
                    page.waiting.borrow_mut().push(control);
                }
            }
        }
        Command::Close(id) => close(id),
    }
}

fn close(id: u64) {
    let Some(page) = STATE.with(|s| s.borrow_mut().pages.remove(&id)) else { return };
    page.view.borrow_mut().take();
    let controller = page.controller.borrow_mut().take();
    let bar = page.bar.borrow_mut().take();
    unsafe {
        if let Some(bar) = bar {
            let _ = bar.Close();
        }
        if let Some(controller) = controller {
            let _ = controller.Close();
        }
        let _ = DestroyWindow(page.window);
        // The keys go back to the game.
        if page.visible.get() && !page.parent.is_invalid() {
            let _ = SetFocus(Some(page.parent));
        }
    }
}

fn give_up(id: u64, why: &str) {
    say(format_args!("the page could not be shown: {why}"));
    close(id);
    ended(id);
}

fn open(id: u64, start: Value) {
    let Some((window, parent)) = make_window() else {
        return give_up(id, "no window could be made");
    };
    let page = Rc::new(Page {
        id,
        window,
        parent,
        at: Cell::default(),
        bar: RefCell::default(),
        controller: RefCell::default(),
        view: RefCell::default(),
        waiting: RefCell::default(),
        visible: Cell::new(!start["hidden"].as_bool().unwrap_or(false)),
        host_decides: Cell::new(start["host_decides"].as_bool().unwrap_or(false)),
        allowed: RefCell::default(),
        asked: RefCell::default(),
        last_request: Cell::new(0),
        form: Cell::new(false),
        signed_in: RefCell::default(),
        start,
    });
    let environment = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.pages.insert(id, page.clone());
        s.environment.clone()
    });
    match environment {
        Some(environment) => attach(&environment, &page),
        None => start_engine(),
    }
}

/// Starts the engine once, keeping what it saves inside Tonic's folder.
fn start_engine() {
    if STATE.with(|s| std::mem::replace(&mut s.borrow_mut().starting, true)) {
        return;
    }
    let data = std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| ".".into());
    let data = std::path::absolute(std::path::Path::new(&data).join("webview2")).unwrap_or_default();
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(|result, environment| {
        let waiting: Vec<Rc<Page>> = STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.starting = false;
            s.environment = environment.clone();
            s.pages.values().cloned().collect()
        });
        for page in waiting {
            match &environment {
                Some(environment) => attach(environment, &page),
                None => give_up(page.id, &format!("the engine did not start ({result:?})")),
            }
        }
        if environment.is_some() {
            hold_engine();
        } else if let Some(ready) = STATE.with(|s| s.borrow_mut().warming.take()) {
            let _ = ready.send(false);
        }
        Ok(())
    }));
    let made = unsafe {
        CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(data.as_os_str()), None, &handler)
    };
    if let Err(error) = made {
        STATE.with(|s| s.borrow_mut().starting = false);
        let waiting: Vec<u64> = STATE.with(|s| s.borrow().pages.keys().copied().collect());
        for id in waiting {
            give_up(id, &format!("the engine did not start ({error})"));
        }
    }
}

/// Puts the engine's view into the page's window.
fn attach(environment: &ICoreWebView2Environment, page: &Rc<Page>) {
    let id = page.id;
    let again = environment.clone();
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
        match (self::page(id), controller) {
            (Some(page), Some(controller)) => {
                if let Err(error) = set_up(&page, controller) {
                    give_up(id, &format!("setting it up failed ({error})"));
                } else if !page.parent.is_invalid() {
                    add_bar(&again, &page);
                }
            }
            // Closed while the engine was starting.
            (None, Some(controller)) => unsafe {
                let _ = controller.Close();
            },
            (_, None) => give_up(id, &format!("no view could be made ({result:?})")),
        }
        Ok(())
    }));
    let private = page.start["private"].as_bool().unwrap_or(false);
    let made = unsafe {
        match environment.cast::<ICoreWebView2Environment10>() {
            Ok(environment) if private => environment.CreateCoreWebView2ControllerOptions().and_then(|options| {
                options.SetIsInPrivateModeEnabled(true)?;
                environment.CreateCoreWebView2ControllerWithOptions(page.window, &options, &handler)
            }),
            _ => environment.CreateCoreWebView2Controller(page.window, &handler),
        }
    };
    if let Err(error) = made {
        give_up(id, &format!("no view could be made ({error})"));
    }
}

/// The strip above a page inside the game's window, which has no title bar.
const BAR: PCWSTR = w!(
    "<!doctype html><meta charset=utf-8><style>html,body{margin:0;height:100%;overflow:hidden;\
background:#111214;user-select:none}body{display:flex;justify-content:flex-end}button{border:0;width:48px;\
background:none;color:#d5d7da;font:16px 'Segoe UI';cursor:pointer}button:hover{background:#26282c;color:#fff}\
</style><button title=Close aria-label=Close onclick=\"chrome.webview.postMessage('close')\">&#10005;</button>"
);

fn add_bar(environment: &ICoreWebView2Environment, page: &Rc<Page>) {
    let id = page.id;
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |_, controller| {
        let Some(controller) = controller else {
            say(format_args!("the close button could not be shown"));
            return Ok(());
        };
        // Closed while it was being made.
        let Some(page) = self::page(id) else { return unsafe { controller.Close() } };
        let window = page.window.0 as isize;
        let pressed = WebMessageReceivedEventHandler::create(Box::new(move |_, _| unsafe {
            // Closed from the window's own turn, not from inside the strip.
            PostMessageW(Some(HWND(window as _)), WM_CLOSE, WPARAM(0), LPARAM(0))
        }));
        let mut token = 0i64;
        unsafe {
            let view = controller.CoreWebView2()?;
            view.Settings()?.SetAreDefaultContextMenusEnabled(false)?;
            view.add_WebMessageReceived(&pressed, &mut token)?;
            view.NavigateToString(BAR)?;
            controller.SetIsVisible(page.visible.get())?;
        }
        *page.bar.borrow_mut() = Some(controller);
        fit(&page);
        Ok(())
    }));
    if let Err(error) = unsafe { environment.CreateCoreWebView2Controller(page.window, &handler) } {
        say(format_args!("the close button could not be shown: {error}"));
    }
}

/// The page script's way to the game, with the names Roblox's pages use.
const BRIDGE: &str = "(()=>{if(window.top!==window)return;\
const send=(h,c)=>window.chrome.webview.postMessage({h,c});\
const handlers={RobloxWKHybrid:Object.freeze({postMessage:(m)=>{if(m&&typeof m.command==='string')send('hybrid',m.command);}})%ADS%};\
Object.defineProperty(window,'webkit',{value:Object.freeze({messageHandlers:Object.freeze(handlers)})});\
document.addEventListener('submit',()=>send('form',''),true);})();";
const ADS: &str = ",RobloxAdPlayer:Object.freeze({postMessage:(m)=>{if(typeof m==='string')send('ad',m);}})";

/// Reads one of the engine's strings, which the caller frees.
fn taken(read: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut text = PWSTR::null();
    if read(&mut text).is_err() || text.is_null() {
        return String::new();
    }
    let owned = unsafe { text.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(text.0 as _)) };
    owned
}

/// An https address on roblox.com, which may talk to the game.
fn roblox(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.strip_suffix(":443").unwrap_or(host).to_ascii_lowercase();
    host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        && (host == "roblox.com" || host.ends_with(".roblox.com"))
}

fn launch_link(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("roblox") || scheme.eq_ignore_ascii_case("roblox-player")
    })
}

fn set_up(page: &Rc<Page>, controller: ICoreWebView2Controller) -> windows::core::Result<()> {
    let id = page.id;
    let view = unsafe { controller.CoreWebView2()? };
    *page.controller.borrow_mut() = Some(controller.clone());
    unsafe {
        fit(page);
        let settings = view.Settings()?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetAreDevToolsEnabled(tonic_host::report::debugging())?;
        // Roblox's pages know the app by the name it adds to the user agent.
        let name = page.start["app_name"].as_str().unwrap_or("");
        if !name.is_empty()
            && let Ok(settings) = settings.cast::<ICoreWebView2Settings2>()
        {
            let agent = taken(|out| settings.UserAgent(out));
            settings.SetUserAgent(&HSTRING::from(format!("{agent} {name}")))?;
        }
    }
    listen(id, &view)?;
    let ads = if page.start["ad_messages"].as_bool().unwrap_or(false) { ADS } else { "" };
    let script = HSTRING::from(BRIDGE.replace("%ADS%", ads));
    let scripted = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, _| {
        // The page loads only once the script is in place.
        let Some(page) = self::page(id) else { return Ok(()) };
        start_page(&page);
        Ok(())
    }));
    *page.view.borrow_mut() = Some(view.clone());
    unsafe { view.AddScriptToExecuteOnDocumentCreated(&script, &scripted)? };
    Ok(())
}

/// Gives the new page its cookies, loads it and shows it.
fn start_page(page: &Rc<Page>) {
    let Some(view) = page.view.borrow().clone() else { return };
    for cookie in page.start["cookies"].as_array().into_iter().flatten() {
        set_cookie(&view, cookie);
    }
    match page.start["sign_in"].as_str() {
        Some("set") => sign_in(page, &view, page.start["sign_in_value"].as_str().unwrap_or("")),
        Some("clear") => sign_in(page, &view, ""),
        _ => {}
    }
    let url = page.start["url"].as_str().unwrap_or("");
    navigate(page, &view, url);
    show(page, page.visible.get());
    report(page.id, json!({"kind": "ready"}));
    let waiting = std::mem::take(&mut *page.waiting.borrow_mut());
    for control in waiting {
        obey_control(page, &control);
    }
}

fn navigate(page: &Page, view: &ICoreWebView2, url: &str) {
    url.clone_into(&mut page.allowed.borrow_mut());
    if let Err(error) = unsafe { view.Navigate(&HSTRING::from(url)) } {
        say(format_args!("{} could not be loaded: {error}", shown(url)));
    }
}

fn show(page: &Page, visible: bool) {
    let was = page.visible.replace(visible);
    let controller = page.controller.borrow().clone();
    let bar = page.bar.borrow().clone();
    let inside = !page.parent.is_invalid();
    unsafe {
        let _ = ShowWindow(page.window, if visible { SW_SHOW } else { SW_HIDE });
        if let Some(bar) = bar {
            let _ = bar.SetIsVisible(visible);
        }
        if inside && was && !visible {
            let _ = SetFocus(Some(page.parent));
        }
        if let Some(controller) = controller {
            let _ = controller.SetIsVisible(visible);
            if visible {
                if inside {
                    let _ = SetWindowPos(page.window, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                } else {
                    let _ = SetForegroundWindow(page.window);
                }
                let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        }
    }
}

fn cookies(view: &ICoreWebView2) -> windows::core::Result<ICoreWebView2CookieManager> {
    unsafe { view.cast::<ICoreWebView2_2>()?.CookieManager() }
}

const SIGN_IN: PCWSTR = w!(".ROBLOSECURITY");

fn sign_in(page: &Page, view: &ICoreWebView2, value: &str) {
    value.clone_into(&mut page.signed_in.borrow_mut());
    let Ok(manager) = cookies(view) else { return };
    unsafe {
        let _ = if value.is_empty() {
            manager.DeleteCookiesWithDomainAndPath(SIGN_IN, w!(".roblox.com"), w!("/"))
        } else {
            // No expiry: the engine forgets it with the session.
            manager.CreateCookie(SIGN_IN, &HSTRING::from(value), w!(".roblox.com"), w!("/")).and_then(|cookie| {
                cookie.SetIsSecure(true)?;
                cookie.SetIsHttpOnly(true)?;
                cookie.SetSameSite(COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX)?;
                manager.AddOrUpdateCookie(&cookie)
            })
        };
    }
}

fn set_cookie(view: &ICoreWebView2, cookie: &Value) {
    let text = |key: &str| HSTRING::from(cookie[key].as_str().unwrap_or(""));
    let Ok(manager) = cookies(view) else { return };
    let made = unsafe {
        manager.CreateCookie(&text("name"), &text("value"), &text("domain"), &text("path")).and_then(|made| {
            made.SetIsSecure(cookie["secure"].as_bool().unwrap_or(false))?;
            manager.AddOrUpdateCookie(&made)
        })
    };
    if let Err(error) = made {
        say(format_args!("a cookie was not accepted: {error}"));
    }
}

fn delete_cookie(view: &ICoreWebView2, cookie: &Value) {
    let text = |key: &str| HSTRING::from(cookie[key].as_str().unwrap_or(""));
    if let Ok(manager) = cookies(view) {
        unsafe {
            let _ = manager.DeleteCookiesWithDomainAndPath(&text("name"), &text("domain"), &text("path"));
        }
    }
}

/// Tells the game when the page signed in or out by itself.
fn check_sign_in(page: &Page, view: &ICoreWebView2) {
    if page.start["private"].as_bool().unwrap_or(false) {
        return;
    }
    let Ok(manager) = cookies(view) else { return };
    let id = page.id;
    let handler = GetCookiesCompletedHandler::create(Box::new(move |_, list| {
        let (Some(page), Some(list)) = (self::page(id), list) else { return Ok(()) };
        let mut count = 0;
        unsafe { list.Count(&mut count)? };
        let mut value = String::new();
        for index in 0..count {
            let cookie = unsafe { list.GetValueAtIndex(index)? };
            if taken(|out| unsafe { cookie.Name(out) }) == ".ROBLOSECURITY" {
                value = taken(|out| unsafe { cookie.Value(out) });
            }
        }
        if value != *page.signed_in.borrow() {
            let event = if value.is_empty() { json!({"kind": "signedout"}) } else { json!({"kind": "signin", "text": value}) };
            value.clone_into(&mut page.signed_in.borrow_mut());
            report(id, event);
        }
        Ok(())
    }));
    unsafe {
        let _ = manager.GetCookies(w!("https://www.roblox.com/"), &handler);
    }
}

fn state(page: &Page, view: &ICoreWebView2, stage: &str) {
    let url = taken(|out| unsafe { view.Source(out) });
    let (mut back, mut forward) = (BOOL(0), BOOL(0));
    unsafe {
        let _ = view.CanGoBack(&mut back);
        let _ = view.CanGoForward(&mut forward);
    }
    trace(format_args!("page {} {stage} {}", page.id, shown(&url)));
    report(
        page.id,
        json!({"kind": "state", "stage": stage, "back": back.as_bool(), "forward": forward.as_bool(), "url": url}),
    );
}

/// Asks the game whether the page may go to `url`.
fn ask(page: &Page, url: String, new_window: bool) {
    let id = page.last_request.get() + 1;
    page.last_request.set(id);
    page.asked.borrow_mut().insert(id, url.clone());
    report(page.id, json!({"kind": "request", "id": id, "url": url, "new_window": new_window}));
}

/// Registers for what the engine reports.
fn listen(id: u64, view: &ICoreWebView2) -> windows::core::Result<()> {
    let mut token = 0i64;
    let starting = NavigationStartingEventHandler::create(Box::new(move |view, args| {
        let (Some(page), Some(view), Some(args)) = (page(id), view, args) else { return Ok(()) };
        let url = taken(|out| unsafe { args.Uri(out) });
        let (mut by_person, mut redirect) = (BOOL(0), BOOL(0));
        unsafe {
            args.IsUserInitiated(&mut by_person)?;
            args.IsRedirected(&mut redirect)?;
        }
        let form = page.form.replace(false);
        trace(format_args!("page {id} going to {}", shown(&url)));
        let cancel = if launch_link(&url) {
            // Only Roblox's own pages may start a game.
            if roblox(&taken(|out| unsafe { view.Source(out) })) {
                report(id, json!({"kind": "launch", "text": url}));
            }
            true
        } else if !(url.starts_with("https://") || url == "about:blank" || url == "about:srcdoc") {
            say(format_args!("a page was kept from going to {}", shown(&url)));
            true
        } else if page.host_decides.get()
            && by_person.as_bool()
            && !redirect.as_bool()
            && !form
            && roblox(&url)
            && *page.allowed.borrow() != url
        {
            ask(&page, url, false);
            true
        } else {
            false
        };
        unsafe { args.SetCancel(cancel) }
    }));
    let loading = ContentLoadingEventHandler::create(Box::new(move |view, _| {
        if let (Some(page), Some(view)) = (page(id), view) {
            state(&page, &view, "committed");
            check_sign_in(&page, &view);
        }
        Ok(())
    }));
    let completed = NavigationCompletedEventHandler::create(Box::new(move |view, args| {
        let (Some(page), Some(view), Some(args)) = (page(id), view, args) else { return Ok(()) };
        let mut succeeded = BOOL(0);
        let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
        unsafe {
            args.IsSuccess(&mut succeeded)?;
            args.WebErrorStatus(&mut status)?;
        }
        if succeeded.as_bool() {
            state(&page, &view, "finished");
            check_sign_in(&page, &view);
        } else if status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
            say(format_args!("a page failed to load (WebView2 error {})", status.0));
            state(&page, &view, "failed");
        }
        Ok(())
    }));
    let window = NewWindowRequestedEventHandler::create(Box::new(move |view, args| {
        let (Some(page), Some(view), Some(args)) = (page(id), view, args) else { return Ok(()) };
        let url = taken(|out| unsafe { args.Uri(out) });
        unsafe { args.SetHandled(true)? };
        if launch_link(&url) {
            if roblox(&taken(|out| unsafe { view.Source(out) })) {
                report(id, json!({"kind": "launch", "text": url}));
            }
        } else if !roblox(&url) {
            browse(&url);
        } else if page.host_decides.get() {
            ask(&page, url, true);
        } else {
            navigate(&page, &view, &url);
        }
        Ok(())
    }));
    let message = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
        let (Some(page), Some(args)) = (page(id), args) else { return Ok(()) };
        if !roblox(&taken(|out| unsafe { args.Source(out) })) {
            return Ok(());
        }
        let message = parsed(&taken(|out| unsafe { args.WebMessageAsJson(out) }));
        let text = message["c"].as_str().unwrap_or("");
        match message["h"].as_str() {
            Some("form") => page.form.set(true),
            Some(kind @ ("hybrid" | "ad")) if !text.is_empty() && text.len() <= 65536 => {
                trace(format_args!("page {id} sent the game a {kind} message"));
                report(id, json!({"kind": kind, "text": text}));
            }
            _ => {}
        }
        Ok(())
    }));
    let closing = WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
        close(id);
        ended(id);
        Ok(())
    }));
    let failed = ProcessFailedEventHandler::create(Box::new(move |_, _| {
        say(format_args!("the web page's process stopped"));
        report(id, json!({"kind": "terminated"}));
        Ok(())
    }));
    unsafe {
        view.add_NavigationStarting(&starting, &mut token)?;
        view.add_ContentLoading(&loading, &mut token)?;
        view.add_NavigationCompleted(&completed, &mut token)?;
        view.add_NewWindowRequested(&window, &mut token)?;
        view.add_WebMessageReceived(&message, &mut token)?;
        view.add_WindowCloseRequested(&closing, &mut token)?;
        view.add_ProcessFailed(&failed, &mut token)?;
    }
    Ok(())
}

fn obey_control(page: &Rc<Page>, control: &Value) {
    let Some(view) = page.view.borrow().clone() else { return };
    let text = control["text"].as_str().unwrap_or("");
    let op = control["op"].as_str().unwrap_or("");
    trace(format_args!("page {} is asked to {op}", page.id));
    unsafe {
        match op {
            "load" => navigate(page, &view, text),
            "evaluate" => {
                let done = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
                let _ = view.ExecuteScript(&HSTRING::from(text), &done);
            }
            "close" => {
                close(page.id);
                ended(page.id);
            }
            "sign_in_set" => sign_in(page, &view, text),
            "sign_in_clear" => sign_in(page, &view, ""),
            "back" => {
                let _ = view.GoBack();
            }
            "forward" => {
                let _ = view.GoForward();
            }
            "set_cookie" => set_cookie(&view, &control["cookie"]),
            "delete_cookie" => delete_cookie(&view, &control["cookie"]),
            "decide" => {
                let url = control["id"].as_u64().and_then(|id| page.asked.borrow_mut().remove(&id));
                if let Some(url) = url
                    && control["allow"].as_bool().unwrap_or(false)
                {
                    navigate(page, &view, &url);
                }
            }
            "policy" => page.host_decides.set(control["flag"].as_bool().unwrap_or(false)),
            "show" => show(page, control["flag"].as_bool().unwrap_or(false)),
            "stop" => {
                let _ = view.Stop();
            }
            _ => {}
        }
    }
}
