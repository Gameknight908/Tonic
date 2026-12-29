//! The window before Roblox: a Play button and the settings, as a page of our
//! own in WebView2. Nothing outside this program is loaded into it.

#[cfg(not(windows))]
use crate::settings::Settings;

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(PartialEq, Eq)]
pub enum Choice {
    /// The account asked for by number, else the chosen one.
    Play(Option<u32>),
    PlayMac(Option<u32>),
    Quit,
}

/// How waiting for a started game ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Waited {
    Up,
    /// The process ended first.
    Ended,
    Cancelled,
}

#[cfg(windows)]
mod loader;
#[cfg(windows)]
pub use loader::Loader;

/// The launcher's page with its font in it.
#[cfg(windows)]
fn page() -> String {
    include_str!("page.html")
        .replacen("/*FONTS*/", include_str!("../../assets/fonts/inter.css"), 1)
        .replacen("/*LOADING*/", include_str!("loading.js"), 1)
}

/// Only Windows has the window.
#[cfg(not(windows))]
pub struct Loader;

#[cfg(not(windows))]
impl Loader {
    pub fn open(_: &Settings, _: &str, _: &str) -> Option<Loader> {
        None
    }

    pub fn setup(_: &Settings, _: bool) -> Option<Loader> {
        None
    }

    pub fn choose(&self) -> Option<serde_json::Value> {
        None
    }

    pub fn cancelled(&self) -> bool {
        false
    }

    pub fn during<T: Send>(
        &self,
        _: &cordial_update::provider::Cancel,
        work: impl FnOnce(&dyn Fn(&str, Option<u8>)) -> T + Send,
    ) -> T {
        work(&|_, _| {})
    }

    pub fn wait(
        &self,
        _: &mut std::process::Child,
        _: Option<&std::path::Path>,
        _: &str,
        _: &dyn Fn() -> Option<(&'static str, Option<u8>)>,
    ) -> Waited {
        Waited::Up
    }
}

#[cfg(not(windows))]
pub fn show(_: &mut Settings, _: &str, _: Option<&std::path::Path>) -> Result<Choice, String> {
    Ok(Choice::Play(None))
}

/// Whether the player asked for the window by holding Shift.
pub fn asked_for() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
        // SAFETY: a plain query.
        (unsafe { GetAsyncKeyState(VK_SHIFT.into()) }) < 0
    }
    #[cfg(not(windows))]
    false
}

#[cfg(windows)]
pub use window::show;

#[cfg(windows)]
mod window {
    use std::cell::RefCell;
    use std::num::NonZeroIsize;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
    use serde_json::{json, Value};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR,
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, GetStockObject, MonitorFromWindow, BLACK_BRUSH, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::UI::Controls::MARGINS;
    use windows_sys::Win32::Media::Audio::{waveOutGetDevCapsW, waveOutGetNumDevs, WAVEOUTCAPSW};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{
        GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AdjustWindowRect, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetWindowRect, LoadCursorW, LoadIconW, MessageBoxW, MB_ICONWARNING,
        PostMessageW, PostQuitMessage, RegisterClassW, WM_APP, WM_TIMER, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, CW_USEDEFAULT, IDC_ARROW,
        MSG, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOW, WM_CLOSE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
    };
    use wry::{NewWindowResponse, WebContext, WebViewBuilder};

    use super::Choice;
    use crate::mac;
    use crate::mods;
    use crate::paths;
    use crate::settings::{Settings, PROFILES};
    use crate::who;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // SAFETY: the arguments Windows gave us.
        unsafe {
            if message == WM_CLOSE {
                PostQuitMessage(0);
                return 0;
            }
            DefWindowProcW(window, message, w, l)
        }
    }

    pub(super) struct Handle(pub(super) HWND);

    impl HasWindowHandle for Handle {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let hwnd = NonZeroIsize::new(self.0 as isize).ok_or(HandleError::Unavailable)?;
            // SAFETY: the window lives until the view is dropped.
            Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(hwnd))) })
        }
    }

    /// A window `size` inside at 96 dots to the inch, shown.
    pub(super) fn make_window(size: (i32, i32), extra: u32, style: u32) -> Option<HWND> {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (class, title) = (wide("CordialWinLauncher"), wide("Tonic"));
        // SAFETY: NUL-terminated strings and structures that live through the calls.
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let dpi = i32::try_from(GetDpiForSystem()).unwrap_or(96);
            let module = GetModuleHandleW(std::ptr::null());
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(procedure);
            wc.hInstance = module;
            wc.lpszClassName = class.as_ptr();
            wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
            // The program's own icon, resource 1.
            wc.hIcon = LoadIconW(module, 1 as *const u16);
            // Black is what the backdrop shows through.
            wc.hbrBackground = GetStockObject(BLACK_BRUSH);
            RegisterClassW(&wc);
            let mut r = RECT { left: 0, top: 0, right: size.0 * dpi / 96, bottom: size.1 * dpi / 96 };
            AdjustWindowRect(&mut r, style, 0);
            let window = CreateWindowExW(
                extra,
                class.as_ptr(),
                title.as_ptr(),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                r.right - r.left,
                r.bottom - r.top,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                module,
                std::ptr::null(),
            );
            if window.is_null() {
                return None;
            }
            center(window);
            ShowWindow(window, SW_SHOW);
            Some(window)
        }
    }

    /// Put the window in the middle of its screen: Windows' own choice is up
    /// and to the left.
    fn center(window: HWND) {
        // SAFETY: our own window, and structures of the sizes given.
        unsafe {
            let mut now: RECT = std::mem::zeroed();
            let mut monitor: MONITORINFO = std::mem::zeroed();
            monitor.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetWindowRect(window, &mut now) == 0
                || GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut monitor) == 0
            {
                return;
            }
            let (work, width, height) = (monitor.rcWork, now.right - now.left, now.bottom - now.top);
            // One larger than the screen keeps its title bar on it.
            let x = ((work.left + work.right - width) / 2).max(work.left);
            let y = ((work.top + work.bottom - height) / 2).max(work.top);
            SetWindowPos(window, std::ptr::null_mut(), x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    /// Asks the message loop to show the file dialog: the page's own message is
    /// still being handled when it asks, and a dialog there would hang it.
    const PICK: u32 = WM_APP + 1;
    /// A picture has arrived: the account, and whether it is the Mac's.
    const PICTURE: u32 = WM_APP + 2;

    /// What each setting that is a file may be: the dialog's filter.
    fn filter(key: &str) -> Option<&'static str> {
        match key {
            "background" => Some("Pictures\0*.png;*.jpg;*.jpeg\0"),
            mods::FONT => Some("Fonts\0*.ttf;*.otf\0"),
            k if mods::CURSORS.iter().any(|(c, _)| *c == k) => Some("PNG pictures\0*.png\0"),
            k if mods::SOUNDS.iter().any(|(s, _)| *s == k) => Some("Sounds\0*.ogg;*.mp3;*.wav\0"),
            _ => None,
        }
    }

    /// The Windows file dialog, over `window`.
    fn ask_for_file(window: HWND, filter: &str) -> Option<PathBuf> {
        let filter: Vec<u16> = filter.encode_utf16().chain([0]).collect();
        let mut name = vec![0u16; 1024];
        // SAFETY: the structure's own size, and buffers that live through the call.
        unsafe {
            let mut ask: OPENFILENAMEW = std::mem::zeroed();
            ask.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
            ask.hwndOwner = window;
            ask.lpstrFilter = filter.as_ptr();
            ask.lpstrFile = name.as_mut_ptr();
            ask.nMaxFile = name.len() as u32;
            ask.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
            if GetOpenFileNameW(&mut ask) == 0 {
                return None;
            }
        }
        let end = name.iter().position(|&c| c == 0)?;
        Some(PathBuf::from(String::from_utf16_lossy(&name[..end])))
    }

    /// Keeps a copy of the picked file, so that moving the original changes
    /// nothing. `None` if it is too big or cannot be copied.
    fn keep(key: &str, from: &Path) -> Option<PathBuf> {
        if std::fs::metadata(from).ok()?.len() > 32 * 1024 * 1024 {
            return None;
        }
        let extension = from.extension()?.to_string_lossy().to_ascii_lowercase();
        let dir = mods::picked();
        std::fs::create_dir_all(&dir).ok()?;
        let to = dir.join(format!("{key}.{extension}"));
        std::fs::copy(from, &to).ok()?;
        Some(to)
    }

    fn base64(bytes: &[u8]) -> String {
        const SET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
            for i in 0..4 {
                out.push(if i <= chunk.len() { SET[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
            }
        }
        out
    }

    /// The home page's picture, as an address the page can show.
    fn picture(settings: &Settings) -> String {
        let file = Path::new(settings.word("background"));
        let kind = if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) { "png" } else { "jpeg" };
        match std::fs::read(file) {
            Ok(bytes) if !bytes.is_empty() => format!("data:image/{kind};base64,{}", base64(&bytes)),
            _ => String::new(),
        }
    }

    /// The window's inside at 96 dots to the inch: the menu and the settings.
    /// The menu's height is what it starts at; the page then says its own.
    const MENU: (i32, i32) = (440, 430);
    const SETTINGS: (i32, i32) = (1040, 660);

    /// Resize the window to `inside`, about the same middle and on its screen.
    fn resize(window: HWND, (width, height): (i32, i32)) {
        // SAFETY: our own window, and structures of the sizes given.
        unsafe {
            let dpi = i32::try_from(GetDpiForWindow(window)).unwrap_or(96);
            let mut outer = RECT { left: 0, top: 0, right: width * dpi / 96, bottom: height * dpi / 96 };
            AdjustWindowRect(&mut outer, WS_OVERLAPPEDWINDOW, 0);
            let mut now: RECT = std::mem::zeroed();
            let mut monitor: MONITORINFO = std::mem::zeroed();
            monitor.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetWindowRect(window, &mut now) == 0
                || GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut monitor) == 0
            {
                return;
            }
            let work = monitor.rcWork;
            let width = (outer.right - outer.left).min(work.right - work.left);
            let height = (outer.bottom - outer.top).min(work.bottom - work.top);
            let x = ((now.left + now.right - width) / 2).clamp(work.left, work.right - width);
            let y = ((now.top + now.bottom - height) / 2).clamp(work.top, work.bottom - height);
            SetWindowPos(window, std::ptr::null_mut(), x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    /// Put Windows 11's material behind the window. False where there is none,
    /// and the page then paints its own background.
    pub(super) fn backdrop(window: HWND, name: &str) -> bool {
        // DWM_SYSTEMBACKDROP_TYPE: none, Mica, Acrylic, Mica Alt.
        let kind: i32 = match name {
            "solid" => 1,
            "acrylic" => 3,
            "tabbed" => 4,
            _ => 2,
        };
        let dark: i32 = 1;
        let whole = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        // SAFETY: our own window, and values of the sizes given.
        unsafe {
            DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, std::ptr::addr_of!(dark).cast(), 4);
            DwmExtendFrameIntoClientArea(window, &whole);
            // The title bar and the edge in the page's own near black, as
            // colours go to Windows: blue, green, red. Windows 10 takes neither.
            let (caption, edge): (u32, u32) = (0x000a_0a0a, 0x0026_2626);
            DwmSetWindowAttribute(window, DWMWA_CAPTION_COLOR as u32, std::ptr::addr_of!(caption).cast(), 4);
            DwmSetWindowAttribute(window, DWMWA_BORDER_COLOR as u32, std::ptr::addr_of!(edge).cast(), 4);
            DwmSetWindowAttribute(window, DWMWA_SYSTEMBACKDROP_TYPE as u32, std::ptr::addr_of!(kind).cast(), 4) >= 0
        }
    }

    fn output_devices() -> Vec<String> {
        // SAFETY: plain queries into a structure of the size given.
        unsafe {
            (0..waveOutGetNumDevs())
                .filter_map(|n| {
                    let mut caps: WAVEOUTCAPSW = std::mem::zeroed();
                    let size = std::mem::size_of::<WAVEOUTCAPSW>() as u32;
                    if waveOutGetDevCapsW(n as usize, &mut caps, size) != 0 {
                        return None;
                    }
                    // The structure is packed: copy the name out before reading it.
                    let name = std::ptr::addr_of!(caps.szPname).read_unaligned();
                    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                    Some(String::from_utf16_lossy(&name[..end]))
                })
                .collect()
        }
    }

    fn open_folder(path: &Path) {
        let _ = std::fs::create_dir_all(path);
        if let Err(e) = std::process::Command::new("explorer").arg(path).spawn() {
            println!("could not open {}: {e}", path.display());
        }
    }

    /// The account's picture as the page takes it.
    fn face(who: &who::Who, folder: &Path, ask: bool) -> Option<String> {
        who::picture(who, folder, ask).map(|bytes| format!("data:image/png;base64,{}", base64(&bytes)))
    }

    fn picture_folder(of_mac: bool, account: u32) -> PathBuf {
        if of_mac {
            paths::mac_account_dir(account).join("share")
        } else {
            paths::account_dir(account).join("account")
        }
    }

    fn signed_in(of_mac: bool, account: u32) -> Option<who::Who> {
        if of_mac {
            who::mac(account)
        } else {
            who::android(account)
        }
    }

    /// Who is signed in to each account, with the pictures. Only the chosen
    /// accounts' pictures are asked for; the rest are those already kept.
    fn accounts(android: u32, mac: u32) -> Vec<Value> {
        let about = |of_mac: bool, n: u32, ask: bool| match signed_in(of_mac, n) {
            Some(who) => {
                json!({ "name": who.name, "display": who.display, "picture": face(&who, &picture_folder(of_mac, n), ask) })
            }
            None => Value::Null,
        };
        (1..=PROFILES)
            .map(|n| {
                json!({
                    "android": about(false, n, n == android),
                    "mac": about(true, n, n == mac),
                    "android_running": paths::held(&paths::account_dir(n)),
                    "mac_running": mac::in_use(n),
                })
            })
            .collect()
    }

    /// Whether each account's Android and Mac clients are running.
    fn running_now() -> Vec<(bool, bool)> {
        (1..=PROFILES).map(|n| (paths::held(&paths::account_dir(n)), mac::in_use(n))).collect()
    }

    /// Asks Roblox for one account's picture without holding the window up,
    /// and posts [`PICTURE`] once it is kept.
    fn fetch_picture(window: HWND, of_mac: bool, account: u32) {
        let window = window as isize;
        std::thread::spawn(move || {
            let Some(who) = signed_in(of_mac, account) else { return };
            if face(&who, &picture_folder(of_mac, account), true).is_some() {
                // SAFETY: a message with two numbers; a closed window takes none.
                unsafe { PostMessageW(window as HWND, PICTURE, account as usize, isize::from(of_mac)) };
            }
        });
    }

    /// Clears one account of one client, unless it is running.
    fn reset(window: HWND, account: u32, of_mac: bool) {
        let cleared = if of_mac {
            (!mac::in_use(account)).then(|| mac::reset(account))
        } else {
            let dir = paths::account_dir(account);
            (!paths::held(&dir)).then(|| paths::wipe(&dir, &paths::ANDROID_ACCOUNT))
        };
        let problem = match cleared {
            Some(Ok(())) => return,
            Some(Err(e)) => format!("Account {account} was not cleared: {e}"),
            None => format!("Account {account} is running. Close it first."),
        };
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // SAFETY: our own window and NUL-terminated strings.
        unsafe { MessageBoxW(window, wide(&problem).as_ptr(), wide("Tonic").as_ptr(), MB_ICONWARNING) };
    }

    /// Delete one of this program's own folders.
    fn delete(path: &Path) {
        match std::fs::remove_dir_all(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => println!("{}: {e}", path.display()),
            _ => {}
        }
    }

    /// Show the window until Play or close. `roblox` is the installed version.
    pub fn show(settings: &mut Settings, roblox: &str, apk: Option<&Path>) -> Result<Choice, String> {
        let window = make_window(MENU, 0, WS_OVERLAPPEDWINDOW).ok_or("could not open a window")?;
        // Moves what both clients now share out of the Android client's file,
        // where the Mac client does not look.
        if let Err(e) = settings.save() {
            println!("settings not saved: {e}");
        }
        let dwm = backdrop(window, settings.0.get("backdrop").and_then(Value::as_str).unwrap_or("mica"));
        let state = json!({
            "values": settings.0,
            "languages": crate::i18n::LANGUAGES,
            "system_language": crate::i18n::system(),
            "tables": crate::i18n::tables(),
            "dwm": dwm,
            "shaders": crate::shaders::installed(),
            "mac": mac::settings(),
            "mac_built": mac::program().is_some(),
            "mods_unused": mods::unused(
                &mods::folder(),
                apk.map(crate::apk::asset_names).as_deref(),
                mac::resources().as_deref(),
            ),
            "logo": include_str!("../../assets/tonic-icon.svg"),
            "wordmark": include_str!("../../assets/tonic-wordmark.svg"),
            "fizz": include_str!("../../assets/fizz-icon.svg"),
            "devices": output_devices(),
            "version": match crate::update::BUILD {
                Some(build) => format!("{} ({build})", env!("CARGO_PKG_VERSION")),
                None => env!("CARGO_PKG_VERSION").to_owned(),
            },
            "roblox": roblox,
            "background": picture(settings),
            "profiles": PROFILES,
            "who": accounts(settings.profile(), settings.mac_profile()),
            "page": std::env::var("CORDIAL_WIN_LAUNCHER_PAGE").unwrap_or_default(),
        });
        let shared = Rc::new(RefCell::new((std::mem::take(settings), Choice::Quit)));
        let heard = shared.clone();
        // The setting a file is being picked for.
        let asked: Rc<RefCell<Option<String>>> = Rc::default();
        let asking = asked.clone();
        let mut context = WebContext::new(Some(paths::launcher().join("view")));
        let built = WebViewBuilder::new_with_web_context(&mut context)
            .with_html(super::page())
            .with_transparent(true)
            .with_initialization_script(format!("window.__launcher = {state};"))
            .with_navigation_handler(|to| to.starts_with("data:") || to == "about:blank")
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_ipc_handler(move |request| {
                let Ok(message) = serde_json::from_str::<Value>(request.body()) else { return };
                let mut heard = heard.borrow_mut();
                if let Some(key) = message["set"].as_str() {
                    heard.0 .0.insert(key.to_owned(), message["value"].clone());
                    if let Err(e) = heard.0.save() {
                        println!("settings not saved: {e}");
                    }
                    if key == "backdrop" {
                        backdrop(window, message["value"].as_str().unwrap_or("mica"));
                    }
                }
                if let Some(key) = message["set_mac"].as_str() {
                    if let Err(e) = mac::set(key, message["value"].clone()) {
                        println!("Mac settings not saved: {e}");
                    }
                }
                if let Some(key) = message["pick"].as_str().filter(|k| filter(k).is_some()) {
                    *asking.borrow_mut() = Some(key.to_owned());
                    // SAFETY: our own window.
                    unsafe { PostMessageW(window, PICK, 0, 0) };
                }
                match message["view"].as_str() {
                    Some("menu") => {
                        let height = message["height"].as_u64().map_or(MENU.1, |h| (h.min(720) as i32).max(360));
                        resize(window, (MENU.0, height));
                    }
                    Some("settings") => resize(window, SETTINGS),
                    _ => {}
                }
                let base = paths::base();
                // The account an action is about, where the page names one.
                let named = message["account"].as_u64().map(|n| (n as u32).clamp(1, PROFILES));
                if let (Some(of_mac), Some(account)) = (message["picture"].as_bool(), named) {
                    fetch_picture(window, of_mac, account);
                }
                match message["act"].as_str() {
                    Some(act @ ("play" | "play_mac")) => {
                        heard.1 = if act == "play" { Choice::Play(named) } else { Choice::PlayMac(named) };
                        // SAFETY: ends this thread's message loop.
                        unsafe { PostQuitMessage(0) };
                    }
                    Some("open_mac_logs") => open_folder(&paths::mac().join("logs")),
                    Some("open_mac_config") => open_folder(&paths::mac().join("config")),
                    Some("open_mac_data") => open_folder(&paths::mac_account_dir(heard.0.mac_profile()).join("home")),
                    Some("mac_reinstall") => delete(&paths::mac().join("client")),
                    Some("mac_clear_cache") => {
                        for n in 1..=PROFILES {
                            delete(&paths::mac_account_dir(n).join("home").join("Library").join("Caches"));
                        }
                    }
                    Some(act @ ("reset_android" | "reset_mac")) => {
                        let of_mac = act == "reset_mac";
                        let chosen = if of_mac { heard.0.mac_profile() } else { heard.0.profile() };
                        reset(window, named.unwrap_or(chosen), of_mac);
                    }
                    Some("open_data") => open_folder(&paths::account_dir(heard.0.profile()).join("data")),
                    Some("open_mods") => open_folder(&mods::folder().join("content")),
                    Some("open_logs") => open_folder(&base.join("logs")),
                    Some("open_config") => open_folder(&base.join("config")),
                    Some("open_shaders") => open_folder(&crate::shaders::folder()),
                    Some("reinstall") => delete(&base.join("roblox")),
                    Some("clear_cache") => {
                        for n in 1..=PROFILES {
                            delete(&paths::account_dir(n).join("data").join("cache"));
                        }
                    }
                    _ => {}
                }
            })
            .build(&Handle(window));
        let view = match built {
            Ok(v) => v,
            Err(e) => {
                // SAFETY: our own window.
                unsafe { DestroyWindow(window) };
                *settings = std::mem::take(&mut shared.borrow_mut().0);
                return Err(format!("could not show the window (is Microsoft Edge WebView2 installed?): {e}"));
            }
        };
        // SAFETY: this thread's window and messages.
        unsafe {
            // For runs nobody watches: close by itself.
            if let Some(s) = std::env::var("CORDIAL_WIN_LAUNCHER_SECONDS").ok().and_then(|s| s.parse::<u32>().ok()) {
                unsafe extern "system" fn over(_: HWND, _: u32, _: usize, _: u32) {
                    // SAFETY: ends this thread's message loop.
                    unsafe { PostQuitMessage(0) };
                }
                SetTimer(std::ptr::null_mut(), 0, s * 1000, Some(over));
            }
            // Which accounts are running, looked at again every two seconds.
            let watch = SetTimer(window, 1, 2000, None);
            let mut running = running_now();
            let mut message: MSG = std::mem::zeroed();
            while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                if message.message == WM_TIMER && message.hwnd == window && message.wParam == watch {
                    let now = running_now();
                    if now != running {
                        running = now;
                        if let Err(e) = view.evaluate_script(&format!("window.running?.({})", json!(running))) {
                            println!("the page was not told: {e}");
                        }
                    }
                    continue;
                }
                if message.message == PICTURE && message.hwnd == window {
                    let (account, of_mac) = (message.wParam as u32, message.lParam != 0);
                    let found = signed_in(of_mac, account).and_then(|who| face(&who, &picture_folder(of_mac, account), false));
                    let client = if of_mac { "mac" } else { "android" };
                    let call = format!("pictured({}, {account}, {})", json!(client), json!(found));
                    if let Err(e) = view.evaluate_script(&call) {
                        println!("the page was not told: {e}");
                    }
                    continue;
                }
                if message.message == PICK && message.hwnd == window {
                    let Some(key) = asked.borrow_mut().take() else { continue };
                    let Some(kind) = filter(&key) else { continue };
                    let Some(chosen) = ask_for_file(window, kind) else { continue };
                    let Some(kept) = keep(&key, &chosen) else {
                        println!("could not take {} (is it over 32 MB?)", chosen.display());
                        continue;
                    };
                    let (value, background) = {
                        let mut shared = shared.borrow_mut();
                        let value = kept.display().to_string();
                        shared.0 .0.insert(key.clone(), Value::String(value.clone()));
                        if let Err(e) = shared.0.save() {
                            println!("settings not saved: {e}");
                        }
                        (value, picture(&shared.0))
                    };
                    let call = format!("picked({}, {}, {})", json!(key), json!(value), json!(background));
                    if let Err(e) = view.evaluate_script(&call) {
                        println!("the page was not told: {e}");
                    }
                    continue;
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            drop(view);
            DestroyWindow(window);
        }
        let mut shared = shared.borrow_mut();
        *settings = std::mem::take(&mut shared.0);
        Ok(std::mem::replace(&mut shared.1, Choice::Quit))
    }
}
