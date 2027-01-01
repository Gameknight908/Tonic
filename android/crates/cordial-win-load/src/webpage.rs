//! Roblox's own web pages, shown by WebView2 inside the game's window. The engine asks for one
//! with `openWindow` (the challenges of sign-up among them), or with
//! `OPEN_CAPTCHA_VIEW` for the security check, and the page answers through the
//! bridge the Android app gives its web views.
//!
//! The addresses, the bridge and the order of steps are upstream's
//! (`cordial-runtime/src/webview.rs`, `cordial-window/src/webview.rs`, both
//! after mocktail). Nothing here answers the check itself.

/// Where the page to show for an `OPEN_CAPTCHA_VIEW` description is. The
/// sign-in check needs the name being signed in with; the sign-up one nothing.
/// Errors never quote the description.
pub fn check_address(description: &str) -> Result<String, &'static str> {
    if description.len() > 64 * 1024 {
        return Err("the description is too large");
    }
    let value: serde_json::Value = serde_json::from_str(description).map_err(|_| "not JSON")?;
    let kind = value["captchaType"].as_str().ok_or("no captchaType")?;
    if kind != "login" {
        return Ok("https://www.roblox.com/captcha/app/signup?hybrid-return-token=1".into());
    }
    let credential_type = match value["cvalueType"].as_str() {
        Some("username") => "username",
        Some("email") => "email",
        Some("phone_number") => "phonenumber",
        _ => return Err("an unknown kind of sign-in name"),
    };
    let name = value["cvalue"].as_str().ok_or("no sign-in name")?;
    if name.is_empty() || name.len() > 4096 || name.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("an unusable sign-in name");
    }
    let mut encoded = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(b));
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    Ok(format!(
        "https://www.roblox.com/captcha/app/login?credentialsType={credential_type}&credentialsValue={encoded}\
         &hybrid-return-token=1"
    ))
}

/// The address an `openWindow` message asks for, if it is one of Roblox's own
/// pages. Errors never quote the message.
pub fn window_address(message: &str, url_key: &str) -> Result<String, &'static str> {
    if message.len() > 64 * 1024 {
        return Err("the message is too large");
    }
    let value: serde_json::Value = serde_json::from_str(message).map_err(|_| "not JSON")?;
    let address = value[url_key].as_str().ok_or("no address")?;
    if !is_roblox_page(address) {
        return Err("not one of Roblox's own pages");
    }
    Ok(address.to_owned())
}

/// Whose window went: the engine is told differently for each.
static FOR_ENGINE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the window the engine asked for with `openWindow` is the one up.
pub fn engine_window() -> bool {
    FOR_ENGINE.load(std::sync::atomic::Ordering::Acquire)
}

pub fn set_engine_window(yes: bool) {
    FOR_ENGINE.store(yes, std::sync::atomic::Ordering::Release);
}

/// Whether the person closed the page, with ✕: not the engine, nor a passed check.
static BY_HAND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn closed_by_hand() -> bool {
    BY_HAND.swap(false, std::sync::atomic::Ordering::AcqRel)
}

/// Whether a page is Roblox's own, over HTTPS on the usual port: the only kind
/// the window goes to and the only kind the bridge listens to.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_roblox_page(address: &str) -> bool {
    let Some(rest) = address.strip_prefix("https://") else { return false };
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let host = authority.strip_suffix(":443").unwrap_or(authority).to_ascii_lowercase();
    !host.contains(['@', ':']) && (host == "roblox.com" || host.ends_with(".roblox.com"))
}

/// The `User-Agent` under which Roblox's pages talk to the app: they only do
/// for one naming an Android app with a hybrid layer. It says Tonic, as the engine's does.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn page_user_agent(engine: &str) -> Option<String> {
    let version: String = engine
        .split("RobloxApp/")
        .nth(1)?
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    (!version.is_empty()).then(|| {
        format!(
            "Mozilla/5.0 AppleWebKit/605.1.15 (KHTML, like Gecko)  ROBLOX Android App \
             {version} Tablet Hybrid()  Tonic RobloxApp/{version} (GlobalDist; Tonic)"
        )
    })
}

/// The engine's cookies a web view gets, and whether the page's own script
/// must not see them: the sign-in, then the three that name this device.
const PAGE_COOKIES: [(&str, bool); 4] = [
    (".ROBLOSECURITY", true),
    ("RBXEventTrackerV2", false),
    ("GuestData", false),
    ("RBXAppDeviceIdentifier", true),
];

/// [`PAGE_COOKIES`] out of `name=value; ...` jars, the first of each name. As
/// upstream (`extract_device_cookies`): Android copies these into its web view,
/// and without them the page makes up a second device, so a security check is
/// answered by a different device from the one signing in. Values that could
/// not go in a header are left out. None is ever printed.
pub fn page_cookies(jars: &[String]) -> Vec<(&'static str, String, bool)> {
    let pairs: Vec<(&str, &str)> =
        jars.iter().flat_map(|jar| jar.split(';')).filter_map(|p| p.trim().split_once('=')).collect();
    PAGE_COOKIES
        .iter()
        .filter_map(|&(name, hidden)| {
            let usable = |v: &str| {
                !v.is_empty()
                    && v.len() <= 4096
                    && v.bytes().all(|b| (b' '..=b'~').contains(&b) && !matches!(b, b'"' | b',' | b';' | b'\\'))
            };
            let (_, value) = pairs.iter().find(|(n, v)| *n == name && usable(v))?;
            Some((name, (*value).to_owned(), hidden))
        })
        .collect()
}

#[cfg(windows)]
pub use window::{close, open, open_with, take_asked, tick, warm};

#[cfg(windows)]
mod window {
    use std::cell::{Cell, RefCell};
    use std::num::NonZeroIsize;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use cordial_webview_core::captcha::{callback_script, parse_captcha_event, CaptchaEventKind};
    use cordial_win_gfx::input::Input;
    use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{
        GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AdjustWindowRect, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, LoadCursorW, RegisterClassW, SetWindowPos, ShowWindow, TranslateMessage, CW_USEDEFAULT, HWND_TOP,
        IDC_ARROW, MSG, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOW, WM_CLOSE, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN,
        WS_CLIPSIBLINGS, WS_EX_NOPARENTNOTIFY, WS_OVERLAPPEDWINDOW,
    };
    use wry::cookie::Cookie;
    use wry::dpi::{PhysicalPosition, PhysicalSize};
    use wry::{NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewExtWindows};

    use super::is_roblox_page;

    /// The bridge Android gives the page: `executeRoblox` takes a command as
    /// JSON text, `RobloxWKHybrid` an envelope holding one.
    const BRIDGE: &str = r#"(() => {
  "use strict";
  if (window.top !== window) { return; }
  const post = (s) => window.ipc.postMessage(s);
  const handlers = Object.freeze({
    executeRoblox: { postMessage: (v) => { if (v && typeof v === "object") { post(JSON.stringify(v)); } } },
    RobloxWKHybrid: { postMessage: (v) => { if (v && typeof v.command === "string") { post(v.command); } } },
  });
  const webkit = window.webkit || {};
  webkit.messageHandlers = handlers;
  window.webkit = webkit;
  const bridge = Object.freeze({ executeRoblox: (q) => handlers.executeRoblox.postMessage(JSON.parse(q)) });
  Object.defineProperty(window, "__globalRobloxAndroidBridge__", { value: bridge, enumerable: true });
})();"#;

    /// A page asked for, waiting for the app's cookies.
    static ASKED: Mutex<Option<(String, String)>> = Mutex::new(None);
    type Wanted = (String, String, Vec<(&'static str, String, bool)>);
    static WANTED: Mutex<Option<Wanted>> = Mutex::new(None);
    static CLOSING: AtomicBool = AtomicBool::new(false);

    /// The strip above a page inside the game's window, which has no title bar.
    const BAR: &str = "<!doctype html><meta charset=utf-8><style>html,body{margin:0;height:100%;overflow:hidden;\
background:#111214;user-select:none}body{display:flex;justify-content:flex-end}button{border:0;width:48px;\
background:none;color:#d5d7da;font:16px 'Segoe UI';cursor:pointer}button:hover{background:#26282c;color:#fff}\
</style><button title=Close aria-label=Close onclick=\"window.ipc.postMessage('close')\">&#10005;</button>";

    struct Page {
        window: HWND,
        /// The game's window the page sits in; null when it has its own.
        parent: HWND,
        /// Where the game's window last was: corner, then size.
        at: Cell<(i32, i32, i32, i32)>,
        /// The strip with the close button, which only a page inside has.
        bar: Option<WebView>,
        view: WebView,
        // Outlives the view made from it.
        _context: Box<WebContext>,
        /// Scripts the page's messages ask for, run outside their handler.
        answers: Arc<Mutex<Vec<(String, bool)>>>,
    }

    thread_local! {
        static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
    }

    /// Ask for the page. Any thread.
    pub fn open(address: String, agent: String) {
        if let Ok(mut a) = ASKED.lock() {
            *a = Some((address, agent));
        }
    }

    /// The address and agent of a page asked for since the last call. Whoever
    /// can ask the engine for its cookies takes it on to [`open_with`].
    pub fn take_asked() -> Option<(String, String)> {
        ASKED.lock().ok().and_then(|mut a| a.take())
    }

    pub fn open_with(address: String, agent: String, cookies: Vec<(&'static str, String, bool)>) {
        if let Ok(mut w) = WANTED.lock() {
            *w = Some((address, agent, cookies));
        }
    }

    pub fn close() {
        // One not shown yet is not to be shown after all.
        if let Ok(mut a) = ASKED.lock() {
            *a = None;
        }
        if let Ok(mut w) = WANTED.lock() {
            *w = None;
        }
        CLOSING.store(true, Ordering::Release);
    }

    fn close_by_hand() {
        super::BY_HAND.store(true, Ordering::Release);
        close();
    }

    unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if message == WM_CLOSE {
            close_by_hand();
            return 0;
        }
        // SAFETY: the arguments Windows gave us.
        unsafe { DefWindowProcW(window, message, w, l) }
    }

    struct Handle(HWND);

    impl HasWindowHandle for Handle {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let hwnd = NonZeroIsize::new(self.0 as isize).ok_or(HandleError::Unavailable)?;
            // SAFETY: the window lives until the view is dropped.
            Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(hwnd))) })
        }
    }

    /// A window for a page: inside `parent`, or one of its own when that is null.
    fn make_window(shown: bool, parent: HWND) -> Option<HWND> {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (class, title) = (wide("CordialWinPage"), wide("Roblox"));
        // SAFETY: NUL-terminated strings and structures that live through the calls.
        unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(procedure);
            wc.hInstance = module;
            wc.lpszClassName = class.as_ptr();
            wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
            RegisterClassW(&wc);
            let mut r = RECT { left: 0, top: 0, right: 480, bottom: 640 };
            let (ex, style, at) = if parent.is_null() {
                AdjustWindowRect(&mut r, WS_OVERLAPPEDWINDOW, 0);
                (0, WS_OVERLAPPEDWINDOW, CW_USEDEFAULT)
            } else {
                GetClientRect(parent, &mut r);
                (WS_EX_NOPARENTNOTIFY, WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS, 0)
            };
            let window = CreateWindowExW(
                ex,
                class.as_ptr(),
                title.as_ptr(),
                style,
                at,
                at,
                r.right - r.left,
                r.bottom - r.top,
                parent,
                std::ptr::null_mut(),
                module,
                std::ptr::null(),
            );
            if window.is_null() {
                return None;
            }
            if shown {
                ShowWindow(window, SW_SHOW);
                if !parent.is_null() {
                    SetWindowPos(window, HWND_TOP, 0, 0, r.right, r.bottom, SWP_NOACTIVATE);
                }
            }
            Some(window)
        }
    }

    /// Where the close strip and the page go in a window of this size.
    fn areas(window: HWND, width: i32, height: i32) -> (Rect, Rect) {
        // SAFETY: a plain query.
        let bar = 40 * unsafe { GetDpiForWindow(window) }.max(96) as i32 / 96;
        let rect = |top: i32, tall: i32| Rect {
            position: PhysicalPosition::new(0, top).into(),
            size: PhysicalSize::new(width.max(1), tall.max(1)).into(),
        };
        (rect(0, bar), rect(bar, height - bar))
    }

    /// Keeps a page inside the game's window the size of it. The game's window
    /// is this thread's.
    fn follow(page: &Page) {
        if page.parent.is_null() {
            return;
        }
        // SAFETY: plain queries into values of our own, then our own window.
        unsafe {
            let mut area: RECT = std::mem::zeroed();
            let mut corner = std::mem::zeroed();
            // Nothing to follow while it is minimised.
            if GetClientRect(page.parent, &mut area) == 0
                || area.right <= 0
                || ClientToScreen(page.parent, &mut corner) == 0
            {
                return;
            }
            let now = (corner.x, corner.y, area.right, area.bottom);
            if page.at.replace(now) == now {
                return;
            }
            SetWindowPos(page.window, std::ptr::null_mut(), 0, 0, area.right, area.bottom, SWP_NOZORDER | SWP_NOACTIVATE);
            let (bar, view) = areas(page.window, area.right, area.bottom);
            if let Some(strip) = &page.bar {
                let _ = strip.set_bounds(bar);
            }
            let _ = page.view.set_bounds(view);
            let _ = page.view.controller().NotifyParentWindowPositionChanged();
        }
    }

    fn make(
        address: &str,
        agent: &str,
        cookies: &[(&'static str, String, bool)],
        send: &std::sync::mpsc::Sender<Input>,
    ) -> Result<Page, String> {
        let parent = cordial_win_gfx::window::MAIN.load(Ordering::Relaxed) as HWND;
        let window = make_window(true, parent).ok_or("could not open a window")?;
        let mut context = Box::new(WebContext::new(Some(crate::paths::own_dir().join("webview"))));
        let answers: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
        let (to_engine, to_page) = (send.clone(), answers.clone());
        let mut builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_user_agent(agent)
            .with_initialization_script(BRIDGE)
            .with_navigation_handler(|to| is_roblox_page(&to) || to == "about:blank")
            .with_new_window_req_handler(|_, _| {
                println!("web page: a new window was refused");
                NewWindowResponse::Deny
            })
            .with_ipc_handler(move |request| {
                // Only Roblox's own page may speak to the app.
                if !is_roblox_page(&request.uri().to_string()) || request.body().len() > 64 * 1024 {
                    return;
                }
                let command = request.body();
                let _ = to_engine.send(Input::Page(command.clone()));
                // The event's name only: the rest can name the account.
                match parse_captcha_event(command) {
                    Some(event) => println!("web page: {}", event.kind.name()),
                    None => println!("web page: a message to the app"),
                }
                // The page waits to be answered before it counts as passed.
                if let Some(event) = parse_captcha_event(command) {
                    if let (Some(script), Ok(mut q)) = (callback_script(&event.callback_id), to_page.lock()) {
                        q.push((script, event.kind == CaptchaEventKind::Success));
                    }
                }
            });
        let mut size = (0, 0);
        if !parent.is_null() {
            // SAFETY: a plain query into a value of our own.
            unsafe {
                let mut area: RECT = std::mem::zeroed();
                GetClientRect(window, &mut area);
                size = (area.right, area.bottom);
            }
            builder = builder.with_bounds(areas(window, size.0, size.1).1);
        }
        let built = if parent.is_null() {
            builder.build(&Handle(window))
        } else {
            builder.build_as_child(&Handle(window))
        };
        let view = built.map_err(|e| {
            // SAFETY: our own window.
            unsafe { DestroyWindow(window) };
            format!("could not show the page (is Microsoft Edge WebView2 installed?): {e}")
        })?;
        // The same context as the page, so that it needs no new program.
        let bar = (!parent.is_null())
            .then(|| {
                WebViewBuilder::new_with_web_context(&mut context)
                    .with_html(BAR)
                    .with_focused(false)
                    .with_bounds(areas(window, size.0, size.1).0)
                    .with_ipc_handler(|request| {
                        if request.body() == "close" {
                            close_by_hand();
                        }
                    })
                    .build_as_child(&Handle(window))
                    .map_err(|e| println!("web page: the close button could not be shown: {e}"))
                    .ok()
            })
            .flatten();
        // Before the first request, so the page starts as the device the app is.
        let mut given = 0;
        for (name, value, hidden) in cookies {
            let cookie = Cookie::build((*name, value.as_str()))
                .domain(".roblox.com")
                .path("/")
                .secure(true)
                .http_only(*hidden)
                .build();
            match view.set_cookie(&cookie) {
                Ok(()) => given += 1,
                Err(e) => println!("web page: the {name} cookie could not be set: {e}"),
            }
        }
        println!("web page: {given} of the app's cookies given to it");
        let page = Page { window, parent, at: Cell::default(), bar, view, _context: context, answers };
        if let Err(e) = page.view.load_url(address) {
            drop_page(page);
            return Err(format!("could not load the page: {e}"));
        }
        Ok(page)
    }

    fn drop_page(page: Page) {
        let (window, parent) = (page.window, page.parent);
        drop(page);
        // SAFETY: our own window, once, and then the keys go back to the game.
        unsafe {
            DestroyWindow(window);
            if !parent.is_null() {
                SetFocus(parent);
            }
        }
    }

    /// Starts WebView2's own programs now and holds them with a page nobody
    /// sees, so that pages still open once this process may start none.
    pub fn warm() -> bool {
        // WebView2 refuses new pages once a process's DPI awareness is not what
        // it was at the first. The game's window can set this one later.
        if std::env::var_os("CORDIAL_WIN_HIGH_DPI").is_some()
            || std::env::var("TONIC_WINDOW").is_ok_and(|w| w == "fullscreen")
        {
            // SAFETY: a setting of this process, made before its first window.
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        }
        let (ready, waited) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let Some(window) = make_window(false, std::ptr::null_mut()) else { return };
            let mut context = WebContext::new(Some(crate::paths::own_dir().join("webview")));
            let view = WebViewBuilder::new_with_web_context(&mut context)
                .with_visible(false)
                .with_url("about:blank")
                .build(&Handle(window));
            if let Err(e) = &view {
                println!("web page: WebView2 did not start in the sandbox: {e}");
            }
            let _ = ready.send(view.is_ok());
            if view.is_err() {
                return;
            }
            // SAFETY: a message structure that lives through each call.
            unsafe {
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        });
        waited.recv_timeout(std::time::Duration::from_secs(20)).unwrap_or(false)
    }

    /// The window thread's share: called between its messages.
    pub fn tick(send: &std::sync::mpsc::Sender<Input>) {
        let wanted = WANTED.lock().ok().and_then(|mut w| w.take());
        if let Some((address, agent, cookies)) = wanted {
            if let Some(old) = PAGE.with(|p| p.borrow_mut().take()) {
                drop_page(old);
            }
            CLOSING.store(false, Ordering::Release);
            super::BY_HAND.store(false, Ordering::Release);
            match make(&address, &agent, &cookies, send) {
                Ok(page) => PAGE.with(|p| *p.borrow_mut() = Some(page)),
                Err(e) => {
                    println!("web page: {e}");
                    let _ = send.send(Input::PageClosed);
                }
            }
        }
        if CLOSING.swap(false, Ordering::AcqRel) {
            if let Some(page) = PAGE.with(|p| p.borrow_mut().take()) {
                drop_page(page);
                let _ = send.send(Input::PageClosed);
            }
        }
        PAGE.with(|p| {
            let p = p.borrow();
            let Some(page) = p.as_ref() else { return };
            follow(page);
            let due = page.answers.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
            for (script, passed) in due {
                // Closed once the page has taken the answer, not on a guess.
                let _ = page.view.evaluate_script_with_callback(&script, move |result| {
                    if passed && result == "true" {
                        close();
                    }
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_robloxs_own_pages() {
        assert!(is_roblox_page("https://www.roblox.com/captcha/app/signup?a=1"));
        assert!(is_roblox_page("https://roblox.com:443/x"));
        for no in [
            "http://www.roblox.com/",
            "https://notroblox.com/",
            "https://roblox.com.example.org/",
            "https://roblox.com@example.org/",
            "https://www.roblox.com:8443/",
        ] {
            assert!(!is_roblox_page(no), "{no}");
        }
    }

    #[test]
    fn the_page_gets_the_apps_cookies() {
        let jars = [
            "other=1; GuestData=UserID=-5; RBXAppDeviceIdentifier=".to_owned(),
            "GuestData=UserID=-9; RBXEventTrackerV2=CreateDate=1/2 3; .ROBLOSECURITY=a,b".to_owned(),
        ];
        let got = page_cookies(&jars);
        assert_eq!(
            got,
            vec![
                ("RBXEventTrackerV2", "CreateDate=1/2 3".to_owned(), false),
                ("GuestData", "UserID=-5".to_owned(), false),
            ]
        );
    }

    #[test]
    fn check_addresses() {
        let signup = check_address(r#"{"captchaType":"signup"}"#).unwrap();
        assert!(signup.ends_with("/signup?hybrid-return-token=1"));
        let login = check_address(r#"{"captchaType":"login","cvalueType":"email","cvalue":"a b+c@d.e"}"#).unwrap();
        assert!(login.contains("credentialsValue=a%20b%2Bc%40d.e&"));
        assert!(check_address("{}").is_err());
        assert_eq!(window_address(r#"{"url":"https://www.roblox.com/x"}"#, "url").unwrap(), "https://www.roblox.com/x");
        assert!(window_address(r#"{"url":"https://example.org/"}"#, "url").is_err());
    }

    #[test]
    fn the_page_user_agent_names_cordial() {
        let ua = page_user_agent("x RobloxApp/2.749.1427 (GlobalDist)").unwrap();
        assert!(ua.contains("ROBLOX Android App 2.749.1427") && ua.contains("Tonic"));
    }
}
