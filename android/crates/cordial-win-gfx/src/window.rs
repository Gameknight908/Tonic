//! One ordinary Win32 window, with its messages taken on the thread that made
//! it: what the person does goes to the sink as [`Input`], and the engine's
//! focused text box is shown as a Windows edit control over the window.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CreateFontW, DeleteObject, GetMonitorInfoW, MonitorFromWindow, HFONT, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTDEVICE,
    RAWINPUTHEADER, RID_INPUT, RIM_TYPEMOUSE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CAPITAL, VK_CONTROL, VK_ESCAPE, VK_F11, VK_MENU, VK_RETURN,
    VK_SHIFT, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, IsWindowVisible,
    AdjustWindowRect, ClipCursor, GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowRect, SetCursor, SetCursorPos,
    SWP_NOMOVE, SWP_NOSIZE, WM_INPUT, WM_SETCURSOR, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowTextLengthW,
    GetPropW, GetWindowTextW, RemovePropW, SetPropW, LoadCursorW, LoadIconW, PeekMessageW, IsIconic, MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT, RegisterClassW, SendMessageW, SetWindowPos, SetWindowTextW,
    ShowWindow, TranslateMessage, CW_USEDEFAULT, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_PASSWORD,
    ES_WANTRETURN, IDC_ARROW, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOW, WM_CLOSE, WM_KEYDOWN,
    WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_GETMINMAXINFO, WM_SIZE, MINMAXINFO, SIZE_MINIMIZED, WS_OVERLAPPEDWINDOW, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETFONT, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_POPUP, GetWindowLongPtrW, GetWindowPlacement, SetWindowLongPtrW, SetWindowPlacement, GWL_STYLE,
    SWP_FRAMECHANGED, WINDOWPLACEMENT,
};

use crate::input::{event_code, EditBox, Input, META_ALT, META_CAPS_LOCK, META_CTRL, META_SHIFT};
use crate::vk::Surface;

static CLOSED: AtomicBool = AtomicBool::new(false);
/// What the player chose for the window and the mouse.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Cover the whole screen with no border.
    pub fullscreen: bool,
    /// Hold the pointer while the camera is turning.
    pub mouse_lock: bool,
    /// Take the mouse's own movement, without Windows' acceleration.
    pub raw_mouse: bool,
    /// How far the camera turns for a movement.
    pub sensitivity: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options { fullscreen: false, mouse_lock: true, raw_mouse: true, sensitivity: 1.0 }
    }
}

static OPTIONS: OnceLock<Options> = OnceLock::new();
static ENGINE_LOCK: AtomicBool = AtomicBool::new(false);

/// Whether the game's window is minimised, so nothing drawn is seen.
pub fn minimised() -> bool {
    let window = MAIN.load(Ordering::Relaxed);
    // SAFETY: a plain query, which answers no for a window that has gone.
    window != 0 && unsafe { IsIconic(window as HWND) } != 0
}

/// Whether the person has closed the window. Any thread may ask.
pub fn closed() -> bool {
    CLOSED.load(Ordering::Relaxed)
}

/// Sleep until this thread has a message to take, or `most` passes.
pub fn wait_for_messages(most: Duration) {
    let millis = u32::try_from(most.as_millis()).unwrap_or(u32::MAX - 1);
    // SAFETY: no handles, only this thread's message queue.
    unsafe { MsgWaitForMultipleObjectsEx(0, std::ptr::null(), millis, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
}

/// Set once, before [`open`].
pub fn set_options(options: Options) {
    let _ = OPTIONS.set(options);
}

fn options() -> Options {
    OPTIONS.get().copied().unwrap_or_default()
}

/// Whether the engine wants the pointer held: first person or shift lock. Any
/// thread may say.
pub fn set_engine_lock(wanted: bool) {
    ENGINE_LOCK.store(wanted, Ordering::Relaxed);
}

/// Whether this program's window is the one in front.
pub fn focused(window: u64) -> bool {
    // SAFETY: a plain query.
    (unsafe { GetForegroundWindow() }) as u64 == window
}

/// The window [`open`] made, or zero. Any thread may ask.
pub static MAIN: AtomicU64 = AtomicU64::new(0);

/// Asks Fizz to leave effects off, and unbuilt, while `held`: it looks for
/// this window property (`fizz/src/input/win32`).
pub fn hold_shaders(held: bool) {
    let window = MAIN.load(Ordering::Relaxed) as HWND;
    if window.is_null() {
        return;
    }
    let name = windows_sys::w!("TonicShadersHeld");
    // SAFETY: a property on our own window; the value is only a flag.
    unsafe {
        if held {
            SetPropW(window, name, 1 as _);
        } else {
            RemovePropW(window, name);
        }
    }
}
static SINK: OnceLock<Sender<Input>> = OnceLock::new();
static WANTED: Mutex<Option<EditBox>> = Mutex::new(None);

/// Where what the person does goes. Set once, before [`open`].
pub fn set_sink(sink: Sender<Input>) {
    let _ = SINK.set(sink);
}

/// The text box to show, or none. Any thread may say; the window's thread does
/// it at its next [`pump`].
pub fn set_edit_box(wanted: Option<EditBox>) {
    if let Ok(mut w) = WANTED.lock() {
        *w = wanted;
    }
}

fn send(input: Input) {
    if let Some(sink) = SINK.get() {
        let _ = sink.send(input);
    }
}

/// The edit control on screen, and what it was last given and last reported.
struct Editor {
    window: HWND,
    font: HFONT,
    shown: EditBox,
    text: String,
    caret: i32,
}

#[derive(Default)]
struct State {
    main: isize,
    editor: Option<Editor>,
    /// Keys and buttons the engine believes are down.
    keys: Vec<i32>,
    buttons: Vec<i32>,
    last: (f32, f32),
    /// Where the pointer was before it was held, while it is.
    held: Option<POINT>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn meta() -> i32 {
    // SAFETY: reads this thread's keyboard state.
    let held = |key: u16| unsafe { GetKeyState(i32::from(key)) } < 0;
    // SAFETY: as above.
    let caps = unsafe { GetKeyState(i32::from(VK_CAPITAL)) } & 1 != 0;
    [(held(VK_SHIFT), META_SHIFT), (held(VK_MENU), META_ALT), (held(VK_CONTROL), META_CTRL), (caps, META_CAPS_LOCK)]
        .iter()
        .filter(|(on, _)| *on)
        .fold(0, |bits, (_, bit)| bits | bit)
}

fn point(l: LPARAM) -> (f32, f32) {
    // Two signed 16-bit coordinates.
    (f32::from(l as u16 as i16), f32::from((l >> 16) as u16 as i16))
}

fn key(down: bool, l: LPARAM) {
    let Some(code) = event_code(((l >> 16) & 0xff) as u32, l & (1 << 24) != 0) else { return };
    let repeat = down && l & (1 << 30) != 0;
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.keys.retain(|&k| k != code);
        if down {
            s.keys.push(code);
        }
    });
    send(Input::Key { down, code, meta: meta(), repeat });
}

fn button(window: HWND, down: bool, button: i32, l: LPARAM) {
    let (x, y) = point(l);
    let any = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.buttons.retain(|&b| b != button);
        if down {
            s.buttons.push(button);
        }
        !s.buttons.is_empty()
    });
    // A drag that leaves the window still ends here.
    // SAFETY: our own window.
    unsafe {
        if down {
            SetFocus(window);
            SetCapture(window);
        } else if !any {
            ReleaseCapture();
        }
    }
    send(Input::Button { x, y, down, button });
}

/// Lets go of everything held, when the keyboard goes elsewhere.
fn release() {
    let (keys, buttons, (x, y)) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        (std::mem::take(&mut s.keys), std::mem::take(&mut s.buttons), s.last)
    });
    for code in keys {
        send(Input::Key { down: false, code, meta: 0, repeat: false });
    }
    for button in buttons {
        send(Input::Button { x, y, down: false, button });
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_CLOSE => {
            // The window stays until the process ends: the swapchain is still on it.
            CLOSED.store(true, Ordering::Relaxed);
            return 0;
        }
        WM_MOUSEMOVE => {
            let (x, y) = point(l);
            if STATE.with(|s| s.borrow().held.is_some()) {
                // Raw movement comes as WM_INPUT instead.
                if !raw_mouse() {
                    let cx = centre(window);
                    let (dx, dy) = (x - cx.x as f32, y - cx.y as f32);
                    if dx != 0.0 || dy != 0.0 {
                        look(window, dx, dy);
                        let mut to = cx;
                        // SAFETY: our own window and a point of our own.
                        unsafe {
                            ClientToScreen(window, &mut to);
                            SetCursorPos(to.x, to.y);
                        }
                    }
                }
                return 0;
            }
            STATE.with(|s| s.borrow_mut().last = (x, y));
            send(Input::Move { x, y });
        }
        WM_INPUT => {
            if raw_mouse() && STATE.with(|s| s.borrow().held.is_some()) {
                if let Some((dx, dy)) = raw_movement(l) {
                    look(window, dx, dy);
                }
            }
        }
        // No arrow while the pointer is held.
        WM_SETCURSOR if STATE.with(|s| s.borrow().held.is_some()) => {
            // SAFETY: no cursor is a valid cursor.
            unsafe { SetCursor(std::ptr::null_mut()) };
            return 1;
        }
        WM_LBUTTONDOWN => button(window, true, 0, l),
        WM_LBUTTONUP => button(window, false, 0, l),
        WM_RBUTTONDOWN => button(window, true, 1, l),
        WM_RBUTTONUP => button(window, false, 1, l),
        WM_MBUTTONDOWN => button(window, true, 2, l),
        WM_MBUTTONUP => button(window, false, 2, l),
        WM_MOUSEWHEEL => {
            // The wheel reports screen coordinates; the last move has the window's.
            let (x, y) = STATE.with(|s| s.borrow().last);
            let delta = f32::from((w >> 16) as u16 as i16) / 120.0;
            send(Input::Wheel { x, y, delta });
            return 0;
        }
        WM_KEYDOWN => key(true, l),
        WM_KEYUP => key(false, l),
        // Windows' own uses of Alt, such as Alt+F4, still happen.
        WM_SYSKEYDOWN => key(true, l),
        WM_SYSKEYUP => key(false, l),
        WM_KILLFOCUS => release(),
        // Minimising is not a new size.
        WM_SIZE if w != SIZE_MINIMIZED as usize => {
            let (width, height) = ((l & 0xffff) as i32, ((l >> 16) & 0xffff) as i32);
            if width > 0 && height > 0 {
                send(Input::Resized { width, height });
            }
        }
        // No smaller than the smallest size the settings offer.
        WM_GETMINMAXINFO => {
            // SAFETY: the structure Windows passes with this message.
            unsafe {
                let mut least = RECT { left: 0, top: 0, right: 640, bottom: 360 };
                AdjustWindowRect(&mut least, WS_OVERLAPPEDWINDOW, 0);
                let info = &mut *(l as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT { x: least.right - least.left, y: least.bottom - least.top };
            }
            return 0;
        }
        _ => {}
    }
    // SAFETY: the arguments Windows gave us.
    unsafe { DefWindowProcW(window, message, w, l) }
}

/// Whether movement is read from the mouse itself. In the sandbox it has to
/// be: the pointer cannot be moved back to the middle from there.
fn raw_mouse() -> bool {
    static BOXED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    options().raw_mouse || *BOXED.get_or_init(tonic_guard::inside)
}

/// In the sandbox only the program outside can hold the pointer still; without
/// one this does nothing.
fn ask_to_hold(held: bool) {
    let how = if held { tonic_guard::Hold::Here } else { tonic_guard::Hold::Free };
    tonic_guard::send(&tonic_guard::Note::Pointer(how));
}

/// The middle of the window's inside.
fn centre(window: HWND) -> POINT {
    // SAFETY: our own window and a rectangle of our own.
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(window, &mut r) };
    POINT { x: r.right / 2, y: r.bottom / 2 }
}

fn look(window: HWND, dx: f32, dy: f32) {
    let c = centre(window);
    let s = options().sensitivity;
    send(Input::Look { x: c.x as f32, y: c.y as f32, dx: dx * s, dy: dy * s });
}

fn raw_movement(l: LPARAM) -> Option<(f32, f32)> {
    // SAFETY: a structure of the size given, filled by Windows for this message.
    unsafe {
        let mut input: RAWINPUT = std::mem::zeroed();
        let mut size = std::mem::size_of::<RAWINPUT>() as u32;
        let header = std::mem::size_of::<RAWINPUTHEADER>() as u32;
        let read = GetRawInputData(l as HRAWINPUT, RID_INPUT, std::ptr::addr_of_mut!(input).cast(), &mut size, header);
        if read == u32::MAX || input.header.dwType != RIM_TYPEMOUSE {
            return None;
        }
        let mouse = input.data.mouse;
        // Tablets and remote desktops report places, not movements.
        if mouse.usFlags & MOUSE_MOVE_ABSOLUTE != 0 {
            return None;
        }
        Some((mouse.lLastX as f32, mouse.lLastY as f32)).filter(|&d| d != (0.0, 0.0))
    }
}

/// Holds or lets go of the pointer as the engine and the buttons ask.
fn update_lock() {
    let (main, held, dragging, typing) = STATE.with(|s| {
        let s = s.borrow();
        let dragging = s.buttons.iter().any(|&b| b == 1 || b == 2);
        (s.main as HWND, s.held, dragging, s.editor.is_some())
    });
    // SAFETY: a plain query.
    let front = unsafe { GetForegroundWindow() } == main;
    // The shader menu draws over the game and needs the pointer.
    // SAFETY: a plain query on our own window.
    let menu = !unsafe { GetPropW(main, windows_sys::w!("VKIntoxMenuOpen")) }.is_null();
    // So does a web page over the game.
    // SAFETY: a search among our own window's children.
    let page = unsafe {
        let page = FindWindowExW(main, std::ptr::null_mut(), windows_sys::w!("CordialWinPage"), std::ptr::null());
        !page.is_null() && IsWindowVisible(page) != 0
    };
    let wanted = options().mouse_lock
        && front
        && !typing
        && !menu
        && !page
        && (dragging || ENGINE_LOCK.load(Ordering::Relaxed));
    if wanted == held.is_some() {
        // Windows lets the clip go when the window moves or loses focus.
        if wanted {
            clip(main);
        }
        return;
    }
    if wanted {
        let mut before = POINT { x: 0, y: 0 };
        // SAFETY: a point of our own.
        unsafe {
            GetCursorPos(&mut before);
            SetCursor(std::ptr::null_mut());
        }
        STATE.with(|s| s.borrow_mut().held = Some(before));
        let mut to = centre(main);
        // SAFETY: our own window.
        unsafe {
            ClientToScreen(main, &mut to);
            SetCursorPos(to.x, to.y);
        }
        clip(main);
        ask_to_hold(true);
    } else if let Some(before) = held {
        STATE.with(|s| s.borrow_mut().held = None);
        ask_to_hold(false);
        // SAFETY: undoes the clip and puts the pointer back.
        unsafe {
            ClipCursor(std::ptr::null());
            if front {
                SetCursorPos(before.x, before.y);
                SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_ARROW));
            }
        }
    }
}

/// Raw movement pins the pointer to one point; otherwise it needs room to move.
fn clip(window: HWND) {
    let c = centre(window);
    let mut a = POINT { x: 0, y: 0 };
    let mut b = POINT { x: c.x * 2, y: c.y * 2 };
    if raw_mouse() {
        (a, b) = (c, POINT { x: c.x + 1, y: c.y + 1 });
    }
    // SAFETY: our own window and points of our own.
    unsafe {
        ClientToScreen(window, &mut a);
        ClientToScreen(window, &mut b);
        ClipCursor(&RECT { left: a.x, top: a.y, right: b.x, bottom: b.y });
    }
}

/// The middle of the screen's free part; the title bar stays in reach where
/// the window is bigger.
fn centre_on_screen(window: HWND) {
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
        let work = monitor.rcWork;
        let x = (work.left + (work.right - work.left - (now.right - now.left)) / 2).max(work.left);
        let y = (work.top + (work.bottom - work.top - (now.bottom - now.top)) / 2).max(work.top);
        SetWindowPos(window, std::ptr::null_mut(), x, y, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE);
    }
}

/// F11: the window over its whole monitor, and back.
fn toggle_fullscreen(window: HWND) {
    thread_local!(static WINDOWED: std::cell::Cell<Option<WINDOWPLACEMENT>> = const { std::cell::Cell::new(None) });
    // SAFETY: our own window, and structures of the sizes given. No borrow of
    // the state is held: these calls send messages back to the procedure.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_STYLE) as u32;
        let mut monitor: MONITORINFO = std::mem::zeroed();
        monitor.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut monitor) == 0 {
            return;
        }
        let all = monitor.rcMonitor;
        let (width, height) = (all.right - all.left, all.bottom - all.top);
        let none = std::ptr::null_mut();
        if style & WS_POPUP == 0 {
            let mut was: WINDOWPLACEMENT = std::mem::zeroed();
            was.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            if GetWindowPlacement(window, &mut was) == 0 {
                return;
            }
            WINDOWED.set(Some(was));
            SetWindowLongPtrW(window, GWL_STYLE, ((style & !WS_OVERLAPPEDWINDOW) | WS_POPUP) as isize);
            SetWindowPos(window, none, all.left, all.top, width, height, SWP_FRAMECHANGED);
            return;
        }
        SetWindowLongPtrW(window, GWL_STYLE, ((style & !WS_POPUP) | WS_OVERLAPPEDWINDOW) as isize);
        if let Some(was) = WINDOWED.get() {
            SetWindowPlacement(window, &was);
            SetWindowPos(window, none, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        } else {
            // It started fullscreen, so there is no size to go back to.
            SetWindowPos(window, none, 0, 0, width * 3 / 4, height * 3 / 4, SWP_FRAMECHANGED);
            centre_on_screen(window);
        }
    }
}

/// A window with a client area of `width` by `height`, which the person can
/// resize and maximise unless it fills the screen.
pub fn open(title: &str, width: i32, height: i32) -> Result<Surface, String> {
    let (class, title) = (wide("CordialWin"), wide(title));
    let fullscreen = options().fullscreen;
    let style = if fullscreen { WS_POPUP } else { WS_OVERLAPPEDWINDOW };
    // SAFETY: every pointer is to a live value for the length of its call.
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(procedure);
        wc.hInstance = module;
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        // The program's own icon, resource 1; none where it has none.
        wc.hIcon = LoadIconW(GetModuleHandleW(std::ptr::null()), 1 as *const u16);
        RegisterClassW(&wc);
        let mut r = RECT { left: 0, top: 0, right: width, bottom: height };
        AdjustWindowRect(&mut r, style, 0);
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            style,
            if fullscreen { 0 } else { CW_USEDEFAULT },
            if fullscreen { 0 } else { CW_USEDEFAULT },
            r.right - r.left,
            r.bottom - r.top,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            module,
            std::ptr::null(),
        );
        if window.is_null() {
            return Err(format!("could not open a window: {}", std::io::Error::last_os_error()));
        }
        if !fullscreen {
            centre_on_screen(window);
        }
        ShowWindow(window, SW_SHOW);
        STATE.with(|s| s.borrow_mut().main = window as isize);
        MAIN.store(window as u64, Ordering::Relaxed);
        // No game yet. Set before the engine can draw.
        hold_shaders(true);
        // The mouse's own movements, for a held pointer.
        let mouse = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: 0, hwndTarget: window };
        if raw_mouse() {
            RegisterRawInputDevices(&mouse, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
        }
        Ok(Surface::Win32 { instance: module as u64, window: window as u64 })
    }
}

/// Where the box sits on the screen now.
fn place(main: HWND, b: &EditBox) -> (i32, i32) {
    let mut p = POINT { x: b.x, y: b.y };
    // SAFETY: our own window and a point of our own.
    unsafe { ClientToScreen(main, &mut p) };
    (p.x, p.y)
}

fn create_editor(main: HWND, b: &EditBox) -> Option<Editor> {
    let mut style = WS_POPUP;
    style |= if b.multiline {
        (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32
    } else {
        ES_AUTOHSCROLL as u32
    };
    if b.password {
        style |= ES_PASSWORD as u32;
    }
    let (x, y) = place(main, b);
    let (class, text, face) = (wide("EDIT"), wide(&b.text), wide("Segoe UI"));
    // SAFETY: NUL-terminated strings that live through the calls.
    unsafe {
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            text.as_ptr(),
            style,
            x,
            y,
            b.width,
            b.height,
            main,
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        if window.is_null() {
            return None;
        }
        let font = CreateFontW(-b.font_height, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
        SendMessageW(window, WM_SETFONT, font as WPARAM, 1);
        let end = GetWindowTextLengthW(window);
        SendMessageW(window, EM_SETSEL, end as WPARAM, end as LPARAM);
        ShowWindow(window, SW_SHOW);
        SetFocus(window);
        Some(Editor { window, font, shown: b.clone(), text: b.text.clone(), caret: b.text.chars().count() as i32 })
    }
}

/// The control's text and caret, in characters.
fn read_editor(window: HWND) -> (String, i32) {
    // SAFETY: our own control, and a buffer of the length it reports.
    unsafe {
        let length = GetWindowTextLengthW(window).max(0) as usize;
        let mut buffer = vec![0u16; length + 1];
        let read = GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
        buffer.truncate(read);
        let mut end = 0u32;
        SendMessageW(window, EM_GETSEL, 0, std::ptr::addr_of_mut!(end) as LPARAM);
        let caret = String::from_utf16_lossy(&buffer[..(end as usize).min(buffer.len())]).chars().count();
        // Windows ends lines with two characters, the engine with one.
        (String::from_utf16_lossy(&buffer).replace("\r\n", "\n"), caret as i32)
    }
}

fn destroy(editor: Editor, main: HWND) {
    // SAFETY: our own control and font, destroyed once.
    unsafe {
        DestroyWindow(editor.window);
        DeleteObject(editor.font);
        SetFocus(main);
    }
}

/// Makes the screen match [`set_edit_box`], and reports what was typed.
fn update_editor() {
    let Ok(wanted) = WANTED.lock().map(|w| w.clone()) else { return };
    // Taken out of the state while worked on: these calls send messages back to
    // the procedure, which borrows it.
    let (main, editor) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        (s.main as HWND, s.editor.take())
    });
    let editor = match (editor, wanted) {
        (Some(e), None) => {
            destroy(e, main);
            None
        }
        (None, None) => None,
        (None, Some(b)) => create_editor(main, &b),
        (Some(e), Some(b)) if e.shown.focus != b.focus || e.shown.password != b.password => {
            destroy(e, main);
            create_editor(main, &b)
        }
        (Some(mut e), Some(b)) => {
            // SAFETY: our own control.
            unsafe {
                if e.shown.revision != b.revision && e.text != b.text {
                    let text = wide(&b.text.replace('\n', "\r\n"));
                    SetWindowTextW(e.window, text.as_ptr());
                    let end = GetWindowTextLengthW(e.window);
                    SendMessageW(e.window, EM_SETSEL, end as WPARAM, end as LPARAM);
                    (e.text, e.caret) = read_editor(e.window);
                }
                let (x, y) = place(main, &b);
                SetWindowPos(e.window, std::ptr::null_mut(), x, y, b.width, b.height, SWP_NOACTIVATE | SWP_NOZORDER);
            }
            let (text, caret) = read_editor(e.window);
            if text != e.text || caret != e.caret {
                (e.text, e.caret) = (text.clone(), caret);
                send(Input::Edited { text, caret });
            }
            e.shown = b;
            Some(e)
        }
    };
    STATE.with(|s| s.borrow_mut().editor = editor);
}

/// Enter, Escape and Tab in the edit control. True if the message is used up.
fn editor_key(m: &MSG) -> bool {
    if m.message != WM_KEYDOWN && m.message != WM_KEYUP {
        return false;
    }
    let found = STATE.with(|s| {
        let s = s.borrow();
        s.editor.as_ref().filter(|e| e.window == m.hwnd).map(|e| e.shown.multiline)
    });
    let Some(multiline) = found else { return false };
    let down = m.message == WM_KEYDOWN;
    let pressed = m.wParam as u16;
    if pressed == VK_RETURN && !multiline {
        if down {
            let (text, caret) = read_editor(m.hwnd);
            send(Input::Enter { text, caret });
        }
        return true;
    }
    if pressed == VK_ESCAPE || pressed == VK_TAB {
        // These are the engine's to act on.
        key(down, m.lParam);
        return true;
    }
    false
}

/// Takes the pending messages. False once the person has closed the window.
/// On another thread than the window's it only answers that.
pub fn pump() -> bool {
    if STATE.with(|s| s.borrow().main == 0) {
        return !CLOSED.load(Ordering::Relaxed);
    }
    update_editor();
    update_lock();
    // SAFETY: a message structure of our own.
    unsafe {
        let mut m: MSG = std::mem::zeroed();
        while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            // F11 is the window's, even while a text box has the keys.
            if m.wParam == VK_F11 as usize && (m.message == WM_KEYDOWN || m.message == WM_KEYUP) {
                // Bit 30: held down, not pressed again.
                if m.message == WM_KEYDOWN && m.lParam & (1 << 30) == 0 {
                    toggle_fullscreen(STATE.with(|s| s.borrow().main) as HWND);
                }
                continue;
            }
            if editor_key(&m) {
                continue;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    !CLOSED.load(Ordering::Relaxed)
}
