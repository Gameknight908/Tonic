//! The engine's `Java_*` natives, called the way upstream's `cordial-run` calls
//! them: through upstream's C++, which builds the Java arguments.

use std::collections::{BTreeMap, HashMap};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::sync::{Arc, Mutex};

use cordial_guest::Runtime;

use crate::{guest_dex, guest_jni};

type P = *mut c_void;
type E = *mut c_char;
type S = *const c_char;

extern "C" {
    fn cordial_win_setenv(name: S, value: S);
    fn cordial_set_files_dir(dir: S);
    fn cordial_set_display_size(width: c_int, height: c_int);
    fn cordial_set_ui_mode_night(night: c_int);
    fn cordial_call_static_strings(f: P, class: S, args: *const S, n: usize, err: E, len: usize) -> c_int;
    fn cordial_call_static_bool_string(f: P, class: S, flag: c_int, text: S, err: E, len: usize) -> c_int;
    fn cordial_call_static_activity(f: P, class: S, err: E, len: usize) -> c_int;
    fn cordial_call_bare(f: P, err: E, len: usize) -> c_int;
    fn cordial_set_device_info(f: P, width: c_int, height: c_int, err: E, len: usize) -> c_int;
    fn cordial_init_storage_manager(f: P, files: S, cache: S, err: E, len: usize) -> c_int;
    fn cordial_storage_init(f: P, files: S, cache: S, err: E, len: usize) -> c_int;
    fn cordial_asset_manager_init(f: P, err: E, len: usize) -> c_int;
    fn cordial_set_init_params(f: P, assets: S, width: c_int, height: c_int, err: E, len: usize) -> c_int;
    fn cordial_update_screen_orientation(f: P, width: c_int, height: c_int, err: E, len: usize) -> c_int;
    fn cordial_pass_current_refresh_rate(f: P, hz: f32, err: E, len: usize) -> c_int;
    fn cordial_pass_supported_refresh_rates(f: P, rates: *const f32, count: usize, err: E, len: usize) -> c_int;
    fn cordial_init_client_settings(f: P, a: S, b: S, c: S, out: *mut c_int, err: E, len: usize) -> c_int;
    fn cordial_post_client_settings_loaded(f: P, err: E, len: usize) -> c_int;
    fn cordial_init_flags(f: P, names: S, err: E, len: usize) -> c_int;
    fn cordial_read_local_flags(f: P, err: E, len: usize) -> c_int;
    fn cordial_activity_lifecycle(f: P, activity: S, err: E, len: usize) -> c_int;
    fn cordial_appbridge_call_bare(f: P, err: E, len: usize) -> c_int;
    fn cordial_appbridge_init(f: P, assets: S, width: c_int, height: c_int, err: E, len: usize) -> c_int;
    fn cordial_appbridge_start_app(f: P, assets: S, width: c_int, height: c_int, err: E, len: usize) -> c_int;
    fn cordial_appbridge_update_surface_app(f: P, assets: S, width: c_int, height: c_int, err: E, len: usize)
        -> c_int;
    fn cordial_call_static_bare_bool(f: P, class: S, out: *mut c_int, err: E, len: usize) -> c_int;
    fn cordial_input_gamepad_connect(f: P, id: c_int, kind: c_int, err: E, len: usize) -> c_int;
    fn cordial_input_gamepad_disconnect(f: P, id: c_int, err: E, len: usize) -> c_int;
    fn cordial_input_gamepad_button(f: P, id: c_int, code: c_int, value: c_int, err: E, len: usize) -> c_int;
    fn cordial_input_gamepad_axis(f: P, id: c_int, axis: c_int, x: f32, y: f32, z: f32, err: E, len: usize) -> c_int;
    fn cordial_input_gamepad_supported_key(f: P, id: c_int, code: c_int, has: c_int, kind: c_int, err: E, len: usize)
        -> c_int;
    fn cordial_input_gamepad_supported_motion(
        f: P,
        id: c_int,
        axis: c_int,
        source: c_int,
        has: c_int,
        kind: c_int,
        err: E,
        len: usize,
    ) -> c_int;
    fn cordial_input_mouse_move(f: P, x: f32, y: f32, dx: f32, dy: f32, err: E, len: usize) -> c_int;
    fn cordial_input_mouse_button(f: P, x: f32, y: f32, down: c_int, button: c_int, err: E, len: usize) -> c_int;
    fn cordial_input_mouse_wheel(f: P, x: f32, y: f32, delta: f32, err: E, len: usize) -> c_int;
    fn cordial_input_key_event(f: P, down: c_int, code: c_int, meta: c_int, repeat: c_int, err: E, len: usize)
        -> c_int;
    fn cordial_input_sync_textbox(f: P, text: S, caret: c_int, err: E, len: usize) -> c_int;
    fn cordial_input_return_pressed(f: P, which: i64, err: E, len: usize) -> c_int;
    fn cordial_input_pass_text(f: P, which: i64, text: S, done: c_int, caret: c_int, err: E, len: usize) -> c_int;
    fn cordial_build_user_agent(buf: E, n: usize) -> usize;
    fn cordial_local_storage_set_platform_impl(f: P, err: E, len: usize) -> c_int;
    fn cordial_win_set_storage(get: StorageGet, set: StorageSet, delete: StorageDelete);
    fn cordial_identity_publish(id: i64, name: S, display: S, membership: i64, under13: c_int, subscription: c_int);
    fn cordial_identity_clear();
    fn cordial_identity_set_sinks(login: unsafe extern "C" fn(S), logout: extern "C" fn());
    fn cordial_cookies_set_host_sink(sink: unsafe extern "C" fn(S));
    fn cordial_cookies_register_handler(f: P, err: E, len: usize) -> c_int;
    fn cordial_cookies_get_for_domain(
        f: P,
        class: S,
        domain: S,
        out: E,
        out_len: usize,
        needed: *mut usize,
        err: E,
        len: usize,
    ) -> c_int;
    fn cordial_app_bridge_set_sink(sink: Option<unsafe extern "C" fn(S, S)>);
    fn cordial_appbridge_start_game(
        f: P,
        assets: S,
        width: c_int,
        height: c_int,
        fields: *const StartGameFields,
        out: *mut c_int,
        err: E,
        len: usize,
    ) -> c_int;
    fn cordial_appbridge_leave_game(f: P, err: E, len: usize) -> c_int;
    fn cordial_appbridge_update_surface_game(f: P, assets: S, width: c_int, height: c_int, err: E, len: usize)
        -> c_int;
    fn cordial_take_game_left() -> c_int;
    fn cordial_games_loaded() -> u32;
    fn cordial_last_place() -> i64;
    fn cordial_app_ready_set_sink(sink: Option<unsafe extern "C" fn(S)>);
    fn cordial_deeplink_protocol_init(f: P, class: S, err: E, len: usize) -> c_int;
    fn cordial_deeplink_protocol_string(f: P, class: S, out: E, out_len: usize, err: E, len: usize) -> c_int;
    fn cordial_deeplink_two_strings_ret_string(
        f: P,
        class: S,
        a: S,
        b: S,
        out: E,
        out_len: usize,
        err: E,
        len: usize,
    ) -> c_int;
    fn cordial_messagebus_subscribe(
        f: P,
        id: S,
        sink: Option<unsafe extern "C" fn(S)>,
        err: E,
        len: usize,
    ) -> c_int;
    fn cordial_textbox_handle() -> i64;
    fn cordial_textbox_generation() -> u32;
    fn cordial_textbox_text(buf: E, n: c_int) -> c_int;
    fn cordial_textbox_info(out: *mut TextBoxInfo) -> c_int;
    fn cordial_textbox_info_now(f: P, out: *mut TextBoxInfo, err: E, len: usize) -> c_int;
    fn cordial_textbox_engine_text_generation() -> u32;
    fn cordial_textbox_engine_text(buf: E, n: c_int, focus: *mut u32) -> c_int;
}

/// Where and how the engine wants the focused text box drawn: the C++ side's
/// `CordialTextBoxInfo`, field for field.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct TextBoxInfo {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
    pub multiline: c_int,
    pub x_alignment: c_int,
    pub y_alignment: c_int,
    pub text_color: c_int,
    pub font: c_int,
    pub text_input_type: c_int,
    pub return_key_type: c_int,
    pub manual_focus_release: c_int,
    pub text_wrapped: c_int,
    pub z14: c_int,
}

/// The focused text box.
#[derive(Clone, Copy, Debug)]
pub struct Focus {
    /// The engine's name for the box.
    pub handle: i64,
    /// Changes at each change of focus.
    pub generation: u32,
}

pub fn focused_textbox() -> Option<Focus> {
    // SAFETY: two reads of the C++ side's atomics.
    let (handle, generation) = unsafe { (cordial_textbox_handle(), cordial_textbox_generation()) };
    (handle != 0).then_some(Focus { handle, generation })
}

/// What the focused box held when it took focus.
pub fn textbox_text() -> String {
    let mut buf = vec![0u8; 1 << 16];
    // SAFETY: the buffer and its length.
    let n = unsafe { cordial_textbox_text(buf.as_mut_ptr().cast(), buf.len() as c_int) };
    buf.truncate(n.max(0) as usize);
    String::from_utf8_lossy(&buf).into_owned()
}

/// The geometry the engine gave when it asked for the keyboard.
pub fn textbox_info() -> Option<TextBoxInfo> {
    let mut info = TextBoxInfo::default();
    // SAFETY: a structure of the layout the callee writes.
    (unsafe { cordial_textbox_info(&mut info) } == 1).then_some(info)
}

/// Text the engine put in a box, and which focus it was for. The count changes
/// with each one.
pub fn engine_text_count() -> u32 {
    // SAFETY: an atomic read.
    unsafe { cordial_textbox_engine_text_generation() }
}

pub fn engine_text() -> (String, u32) {
    let mut buf = vec![0u8; 1 << 16];
    let mut focus = 0;
    // SAFETY: the buffer, its length and a word for the focus.
    let n = unsafe { cordial_textbox_engine_text(buf.as_mut_ptr().cast(), buf.len() as c_int, &mut focus) };
    buf.truncate((n.max(0) as usize).min(buf.len() - 1));
    (String::from_utf8_lossy(&buf).into_owned(), focus)
}

/// The `User-Agent` the engine sends.
pub fn user_agent() -> String {
    let mut buf = vec![0u8; 2048];
    // SAFETY: the buffer and its length.
    let n = unsafe { cordial_build_user_agent(buf.as_mut_ptr().cast(), buf.len()) };
    buf.truncate(if n < buf.len() { n } else { 0 });
    String::from_utf8_lossy(&buf).into_owned()
}

static CHECKS: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();

unsafe extern "C" fn app_bridge(kind: S, data: S) {
    if kind.is_null() || data.is_null() {
        return;
    }
    // SAFETY: the C++ side's strings, which live for the call.
    let (kind, data) = unsafe { (CStr::from_ptr(kind), CStr::from_ptr(data)) };
    if kind.to_bytes() == b"OPEN_CAPTCHA_VIEW" {
        if let (Some(on), Ok(data)) = (CHECKS.get(), data.to_str()) {
            on(data);
        }
    }
}

/// Where the engine's ask for a security check goes. It calls on its own
/// thread, with the check's description, which names an account: never log it.
pub fn on_security_check(on: fn(&str)) {
    let _ = CHECKS.set(on);
    // SAFETY: a function of the signature the C++ side declares.
    unsafe { cordial_app_bridge_set_sink(Some(app_bridge)) }
}

const PAD: &str = "com_roblox_engine_jni_NativeInputInterface_native";
const PAD_SET: &str = "com_roblox_engine_jni_NativeInputInterface_nativeSetGamepad";

/// `cordial::StartGameFields` in `native/init_params.cpp`, field for field.
#[repr(C)]
struct StartGameFields {
    strings: [S; 13],
    place_id: i64,
    conversation_id: i64,
    referred_by_player_id: i64,
    join_request_type: i32,
}

/// What to join.
#[derive(Default)]
pub struct StartGame {
    /// `StartGameFields`' strings, in its order.
    pub strings: [String; 13],
    pub place_id: i64,
    pub conversation_id: i64,
    pub referred_by_player_id: i64,
    pub join_request_type: i32,
}

static LAUNCH: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();

unsafe extern "C" fn launch(json: S) {
    // SAFETY: the C++ side's string, for the call.
    if let (Some(on), Some(json)) = (LAUNCH.get(), unsafe { borrowed(json) }) {
        on(json);
    }
}

/// Whether the engine has left a game since this was last asked.
pub fn game_left() -> bool {
    // SAFETY: an atomic swap.
    unsafe { cordial_take_game_left() != 0 }
}

/// How many times the engine has said a game loaded. The app's own screens
/// count too, as place 0.
pub fn games_loaded() -> u32 {
    // SAFETY: an atomic read.
    unsafe { cordial_games_loaded() }
}

/// The place of the latest of those.
pub fn last_place() -> i64 {
    // SAFETY: an atomic read.
    unsafe { cordial_last_place() }
}

const WEB_VIEW: &str = "com/roblox/protocols/webview/WebViewProtocol";
const BUS: &str = "com/roblox/universalapp/messagebus/MessageBus";

struct Windows {
    open: fn(&str),
    close: fn(),
}

static WINDOWS: std::sync::OnceLock<Windows> = std::sync::OnceLock::new();
static SCREEN: Mutex<String> = Mutex::new(String::new());

unsafe extern "C" fn window_open(json: S) {
    // SAFETY: the C++ side's string, for the call.
    if let (Some(w), Some(json)) = (WINDOWS.get(), unsafe { borrowed(json) }) {
        (w.open)(json);
    }
}

unsafe extern "C" fn window_close(_json: S) {
    if let Some(w) = WINDOWS.get() {
        (w.close)();
    }
}

unsafe extern "C" fn screen_ready(name: S) {
    // SAFETY: the C++ side's string, for the call.
    if let (Some(name), Ok(mut screen)) = (unsafe { borrowed(name) }, SCREEN.lock()) {
        name.clone_into(&mut screen);
    }
}

/// The screen the engine last said it had ready, or nothing.
pub fn screen() -> String {
    SCREEN.lock().map(|s| s.clone()).unwrap_or_default()
}

/// What opening and closing the engine's web windows needs, in this build's
/// own words.
pub struct WindowNames {
    /// Where an `openWindow` message keeps the address.
    pub url_key: String,
    /// The message that reports a window as closed.
    pub closed: String,
}

type StorageGet = unsafe extern "C" fn(i64, S, E, usize, *mut c_int, *mut usize) -> c_int;
type StorageSet = unsafe extern "C" fn(i64, S, S, usize) -> c_int;
type StorageDelete = unsafe extern "C" fn(i64, S) -> c_int;

/// Where the Lua app's values are kept, by user.
pub struct Storage {
    pub get: fn(i64, &str) -> Option<String>,
    /// False if it was not kept.
    pub set: fn(i64, &str, &str) -> bool,
    /// No key is every value of the user.
    pub delete: fn(i64, Option<&str>) -> bool,
}

static STORAGE: std::sync::OnceLock<Storage> = std::sync::OnceLock::new();

/// # Safety
/// `p` is null or a C string that lives for the call.
unsafe fn borrowed<'a>(p: S) -> Option<&'a str> {
    // SAFETY: the caller's.
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_str().ok()).flatten()
}

unsafe extern "C" fn storage_get(user: i64, key: S, out: E, cap: usize, found: *mut c_int, len: *mut usize) -> c_int {
    // SAFETY: the C++ side's key, buffer and two out-pointers.
    unsafe {
        let (Some(storage), Some(key)) = (STORAGE.get(), borrowed(key)) else { return -1 };
        if out.is_null() || found.is_null() || len.is_null() {
            return -1;
        }
        *found = 0;
        *len = 0;
        if let Some(value) = (storage.get)(user, key) {
            *len = value.len();
            if value.len() < cap {
                std::ptr::copy_nonoverlapping(value.as_ptr(), out.cast(), value.len());
                *out.add(value.len()) = 0;
                *found = 1;
            }
        }
    }
    0
}

unsafe extern "C" fn storage_set(user: i64, key: S, value: S, len: usize) -> c_int {
    // SAFETY: the C++ side's key and `len` bytes of value.
    let (key, value) = unsafe {
        if value.is_null() {
            return -1;
        }
        (borrowed(key), std::str::from_utf8(std::slice::from_raw_parts(value.cast::<u8>(), len)))
    };
    match (STORAGE.get(), key, value) {
        (Some(storage), Some(key), Ok(value)) if (storage.set)(user, key, value) => 0,
        _ => -1,
    }
}

unsafe extern "C" fn storage_delete(user: i64, key: S) -> c_int {
    // SAFETY: the C++ side's key, or null.
    let key = unsafe { borrowed(key) };
    match STORAGE.get() {
        Some(storage) if (storage.delete)(user, key) => 0,
        _ => -1,
    }
}

pub fn set_storage(storage: Storage) {
    let _ = STORAGE.set(storage);
    // SAFETY: functions of the types the C++ side declares.
    unsafe { cordial_win_set_storage(storage_get, storage_set, storage_delete) }
}

struct Sinks {
    login: fn(&str),
    logout: fn(),
    cookie_host: fn(&str),
}

static SINKS: std::sync::OnceLock<Sinks> = std::sync::OnceLock::new();

unsafe extern "C" fn login(data: S) {
    // SAFETY: the C++ side's string, for the call.
    if let (Some(sinks), Some(data)) = (SINKS.get(), unsafe { borrowed(data) }) {
        (sinks.login)(data);
    }
}

extern "C" fn logout() {
    if let Some(sinks) = SINKS.get() {
        (sinks.logout)();
    }
}

unsafe extern "C" fn cookie_host(host: S) {
    // SAFETY: the C++ side's string, for the call.
    if let (Some(sinks), Some(host)) = (SINKS.get(), unsafe { borrowed(host) }) {
        (sinks.cookie_host)(host);
    }
}

/// Hear of sign-ins, sign-outs and hosts that set cookies. The sign-in data
/// names the account: never log it.
pub fn on_account(on_login: fn(&str), on_logout: fn(), on_cookie_host: fn(&str)) {
    let _ = SINKS.set(Sinks { login: on_login, logout: on_logout, cookie_host: on_cookie_host });
    // SAFETY: functions of the signatures the C++ side declares.
    unsafe {
        cordial_identity_set_sinks(login, logout);
        cordial_cookies_set_host_sink(cookie_host);
    }
}

/// Who the Java side says is signed in.
pub struct User<'a> {
    pub id: i64,
    pub name: &'a str,
    pub display_name: &'a str,
    pub membership: i64,
    pub under13: bool,
    pub subscription: bool,
}

/// `None` for nobody.
pub fn set_user(user: Option<User>) {
    let Some(u) = user else {
        // SAFETY: clears the C++ side's record.
        unsafe { cordial_identity_clear() };
        return;
    };
    if let (Ok(name), Ok(display)) = (text(u.name), text(u.display_name)) {
        // SAFETY: C strings, copied by the callee.
        unsafe {
            cordial_identity_publish(
                u.id,
                name.as_ptr(),
                display.as_ptr(),
                u.membership,
                u.under13.into(),
                u.subscription.into(),
            );
        }
    }
}

fn text(s: &str) -> Result<CString, String> {
    CString::new(s).map_err(|_| "a NUL inside a string".into())
}

/// Sets a variable where the C++ side will read it.
pub fn set_env(name: &str, value: &str) {
    if let (Ok(n), Ok(v)) = (text(name), text(value)) {
        // SAFETY: two C strings, before any other thread reads them.
        unsafe { cordial_win_setenv(n.as_ptr(), v.as_ptr()) }
    }
}

/// The directory the Java side gives the engine as the app's own.
pub fn set_files_dir(dir: &str) {
    if let Ok(d) = text(dir) {
        // SAFETY: a C string, copied by the callee.
        unsafe { cordial_set_files_dir(d.as_ptr()) }
    }
}

pub fn set_display(width: i32, height: i32) {
    // SAFETY: plain values.
    unsafe {
        cordial_set_display_size(width, height);
        cordial_set_ui_mode_night(1);
    }
}

/// What one of upstream's C++ callers said.
fn answered(call: impl FnOnce(E, usize) -> c_int) -> Result<(), String> {
    let mut err = [0 as c_char; 512];
    if call(err.as_mut_ptr(), err.len()) == 0 {
        return Ok(());
    }
    err[err.len() - 1] = 0;
    // SAFETY: the buffer ends in a NUL.
    Err(unsafe { CStr::from_ptr(err.as_ptr()) }.to_string_lossy().into_owned())
}

/// The loaded engine's natives.
pub struct Engine {
    rt: Arc<Runtime>,
    exports: BTreeMap<String, u64>,
    descriptors: HashMap<String, String>,
    made: Mutex<HashMap<String, usize>>,
}

// Each wrapper below passes a host entry for a native of the engine, and C
// strings that live for the call, to the C++ function of the same name.
impl Engine {
    pub fn new(rt: &Arc<Runtime>, exports: &BTreeMap<String, u64>, apk: &Path) -> Result<Engine, String> {
        Ok(Engine {
            rt: rt.clone(),
            exports: exports.clone(),
            descriptors: guest_dex::native_descriptors(apk)?,
            made: Mutex::new(HashMap::new()),
        })
    }

    /// The export `Java_<name>`, callable from the host.
    fn native(&self, name: &str) -> Result<P, String> {
        let name = format!("Java_{name}");
        let mut made = self.made.lock().map_err(|_| "poisoned")?;
        if let Some(&e) = made.get(&name) {
            return Ok(e as P);
        }
        let pc = *self.exports.get(&name).ok_or("not exported by this build")?;
        let sig = self.descriptors.get(&name).ok_or("not declared in the APK's dex")?;
        let entry = guest_jni::export_entry(&self.rt, &name, pc, sig)? as usize;
        made.insert(name, entry);
        Ok(entry as P)
    }

    /// A native that answers with a string, of no arguments or of two.
    fn ask(&self, name: &str, class: &str, args: Option<(&str, &str)>) -> Result<String, String> {
        let f = self.native(name)?;
        let class = text(class)?;
        let args = match args {
            Some((a, b)) => Some((text(a)?, text(b)?)),
            None => None,
        };
        let mut out = vec![0u8; 512];
        let to = out.as_mut_ptr().cast::<c_char>();
        answered(|e, n| match &args {
            // SAFETY: see the `impl`; the answer's buffer and its length.
            Some((a, b)) => unsafe {
                cordial_deeplink_two_strings_ret_string(f, class.as_ptr(), a.as_ptr(), b.as_ptr(), to, 512, e, n)
            },
            // SAFETY: as above.
            None => unsafe { cordial_deeplink_protocol_string(f, class.as_ptr(), to, 512, e, n) },
        })?;
        let end = out.iter().position(|&b| b == 0).unwrap_or(out.len());
        Ok(String::from_utf8_lossy(&out[..end]).into_owned())
    }

    fn subscribe(&self, id: &str, sink: unsafe extern "C" fn(S)) -> Result<(), String> {
        let f = self.native("com_roblox_universalapp_messagebus_MessageBus_doSubscribeRaw")?;
        let id = text(id)?;
        // SAFETY: see the `impl`; the sink lives for the program.
        answered(|e, n| unsafe { cordial_messagebus_subscribe(f, id.as_ptr(), Some(sink), e, n) })
    }

    /// Hear the engine ask for a web window (`open` gets the message, which may
    /// name the account: never log it) and ask for it to go.
    pub fn watch_windows(&self, open: fn(&str), close: fn()) -> Result<WindowNames, String> {
        let _ = WINDOWS.set(Windows { open, close });
        // SAFETY: a function of the signature the C++ side declares.
        unsafe { cordial_app_ready_set_sink(Some(screen_ready)) }
        let init = self.native("com_roblox_protocols_webview_WebViewProtocol_initializeAndroidWebViewProtocol");
        if let (Ok(f), Ok(class)) = (init, text(WEB_VIEW)) {
            // SAFETY: see the `impl`.
            answered(|e, n| unsafe { cordial_deeplink_protocol_init(f, class.as_ptr(), e, n) })?;
        }
        let get = |name: &str| {
            self.ask(&format!("com_roblox_protocols_webview_WebViewProtocol_{name}"), WEB_VIEW, None)
        };
        let protocol = get("getProtocolName")?;
        let message = |method: &str| {
            self.ask("com_roblox_universalapp_messagebus_MessageBus_getMessageId", BUS, Some((&protocol, method)))
        };
        let url_key = get("getUrlKey")?;
        self.subscribe(&message(&get("getOpenWindowId")?)?, window_open)?;
        self.subscribe(&message(&get("getCloseWindowId")?)?, window_close)?;
        let closed = message(&get("getHandleWindowCloseId")?)?;
        Ok(WindowNames { url_key, closed })
    }

    /// Tell the engine its window has gone.
    pub fn window_closed(&self, closed: &str) -> Result<(), String> {
        self.strings("com_roblox_universalapp_messagebus_MessageBus_publishRaw", BUS, &[closed, "{}"])
    }

    /// Hear the app shell ask to join a game. The message may carry a private
    /// server's codes: never log it.
    pub fn watch_launches(&self, on: fn(&str)) -> Result<(), String> {
        let _ = LAUNCH.set(on);
        self.subscribe("Game.launch", launch)
    }

    /// Starts the game half; the engine's own answer.
    pub fn start_game(
        &self,
        name: &str,
        assets: &str,
        width: i32,
        height: i32,
        game: &StartGame,
    ) -> Result<i32, String> {
        let f = self.native(name)?;
        let assets = text(assets)?;
        let strings = game.strings.iter().map(|s| text(s)).collect::<Result<Vec<_>, _>>()?;
        let fields = StartGameFields {
            strings: std::array::from_fn(|i| strings[i].as_ptr()),
            place_id: game.place_id,
            conversation_id: game.conversation_id,
            referred_by_player_id: game.referred_by_player_id,
            join_request_type: game.join_request_type,
        };
        let mut out = 0;
        // SAFETY: see the `impl`; the strings outlive the call.
        answered(|e, n| unsafe {
            cordial_appbridge_start_game(f, assets.as_ptr(), width, height, &fields, &mut out, e, n)
        })?;
        Ok(out)
    }

    /// A native of no arguments on `NativeGLInterface`, the game half's kind.
    pub fn bare_bridge_call(&self, name: &str) -> Result<(), String> {
        let f = self.native(name)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_appbridge_leave_game(f, e, n) })
    }

    pub fn update_game_surface(&self, name: &str, assets: &str, width: i32, height: i32) -> Result<(), String> {
        let f = self.native(name)?;
        let assets = text(assets)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_appbridge_update_surface_game(f, assets.as_ptr(), width, height, e, n) })
    }

    pub fn bare(&self, name: &str) -> Result<(), String> {
        let f = self.native(name)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_call_bare(f, e, n) })
    }

    pub fn bridge_bare(&self, name: &str) -> Result<(), String> {
        let f = self.native(name)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_appbridge_call_bare(f, e, n) })
    }

    pub fn strings(&self, name: &str, class: &str, args: &[&str]) -> Result<(), String> {
        let f = self.native(name)?;
        let class = text(class)?;
        let args = args.iter().map(|a| text(a)).collect::<Result<Vec<_>, _>>()?;
        let ptrs: Vec<S> = args.iter().map(|a| a.as_ptr()).collect();
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_call_static_strings(f, class.as_ptr(), ptrs.as_ptr(), ptrs.len(), e, n) })
    }

    pub fn bool_string(&self, name: &str, class: &str, flag: bool, value: &str) -> Result<(), String> {
        let f = self.native(name)?;
        let (class, value) = (text(class)?, text(value)?);
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe {
            cordial_call_static_bool_string(f, class.as_ptr(), flag.into(), value.as_ptr(), e, n)
        })
    }

    pub fn with_activity(&self, name: &str, class: &str) -> Result<(), String> {
        let f = self.native(name)?;
        let class = text(class)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_call_static_activity(f, class.as_ptr(), e, n) })
    }

    pub fn device_info(&self, name: &str, width: i32, height: i32) -> Result<(), String> {
        let f = self.native(name)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_set_device_info(f, width, height, e, n) })
    }

    pub fn storage_manager(&self, name: &str, files: &str, cache: &str) -> Result<(), String> {
        let f = self.native(name)?;
        let (files, cache) = (text(files)?, text(cache)?);
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_init_storage_manager(f, files.as_ptr(), cache.as_ptr(), e, n) })
    }

    pub fn storage(&self, name: &str, files: &str, cache: &str) -> Result<(), String> {
        let f = self.native(name)?;
        let (files, cache) = (text(files)?, text(cache)?);
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_storage_init(f, files.as_ptr(), cache.as_ptr(), e, n) })
    }

    pub fn asset_manager(&self, name: &str) -> Result<(), String> {
        let f = self.native(name)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_asset_manager_init(f, e, n) })
    }

    pub fn init_params(&self, name: &str, assets: &str, width: i32, height: i32) -> Result<(), String> {
        let f = self.native(name)?;
        let assets = text(assets)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_set_init_params(f, assets.as_ptr(), width, height, e, n) })
    }

    pub fn orientation(&self, name: &str, width: i32, height: i32) -> Result<(), String> {
        let f = self.native(name)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_update_screen_orientation(f, width, height, e, n) })
    }

    pub fn current_refresh_rate(&self, name: &str, hz: f32) -> Result<(), String> {
        let f = self.native(name)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_pass_current_refresh_rate(f, hz, e, n) })
    }

    pub fn supported_refresh_rates(&self, name: &str, rates: &[f32]) -> Result<(), String> {
        let f = self.native(name)?;
        // SAFETY: see the `impl`; `rates` outlives the call.
        answered(|e, n| unsafe { cordial_pass_supported_refresh_rates(f, rates.as_ptr(), rates.len(), e, n) })
    }

    /// Returns the engine's own result code.
    pub fn client_settings(&self, name: &str, settings: &str) -> Result<i32, String> {
        let f = self.native(name)?;
        let (settings, none) = (text(settings)?, text("")?);
        let mut out = 0;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe {
            cordial_init_client_settings(f, settings.as_ptr(), none.as_ptr(), none.as_ptr(), &mut out, e, n)
        })?;
        Ok(out)
    }

    pub fn settings_loaded(&self, name: &str) -> Result<(), String> {
        let f = self.native(name)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_post_client_settings_loaded(f, e, n) })
    }

    pub fn flags(&self, name: &str, names: &str) -> Result<(), String> {
        let f = self.native(name)?;
        let names = text(names)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_init_flags(f, names.as_ptr(), e, n) })
    }

    pub fn local_flags(&self, name: &str) -> Result<(), String> {
        let f = self.native(name)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_read_local_flags(f, e, n) })
    }

    pub fn lifecycle(&self, name: &str, activity: &str) -> Result<(), String> {
        let f = self.native(name)?;
        let activity = text(activity)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_activity_lifecycle(f, activity.as_ptr(), e, n) })
    }

    pub fn bridge_init(&self, name: &str, assets: &str, width: i32, height: i32) -> Result<(), String> {
        let f = self.native(name)?;
        let assets = text(assets)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_appbridge_init(f, assets.as_ptr(), width, height, e, n) })
    }

    pub fn start_app(&self, name: &str, assets: &str, width: i32, height: i32) -> Result<(), String> {
        let f = self.native(name)?;
        let assets = text(assets)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_appbridge_start_app(f, assets.as_ptr(), width, height, e, n) })
    }

    pub fn update_surface(&self, name: &str, assets: &str, width: i32, height: i32) -> Result<(), String> {
        let f = self.native(name)?;
        let assets = text(assets)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_appbridge_update_surface_app(f, assets.as_ptr(), width, height, e, n) })
    }

    /// Whether the engine is turning the camera with the mouse, and so wants
    /// the pointer held: first person or shift lock.
    pub fn wants_pointer_lock(&self) -> Result<bool, String> {
        let f = self.native("com_roblox_engine_jni_NativeInputInterface_nativeGetMainWindowIsMouseLockedCenter")?;
        let class = text("com/roblox/engine/jni/NativeInputInterface")?;
        let mut out = 0;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_call_static_bare_bool(f, class.as_ptr(), &mut out, e, n) })?;
        Ok(out != 0)
    }

    /// `kind` is Roblox's: 0 for an Xbox pad.
    pub fn gamepad_connect(&self, id: i32, kind: i32) -> Result<(), String> {
        let f = self.native(&format!("{PAD}GamepadConnectEventWithGamepadType"))?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_gamepad_connect(f, id, kind, e, n) })
    }

    pub fn gamepad_disconnect(&self, id: i32) -> Result<(), String> {
        let f = self.native(&format!("{PAD}GamepadDisconnectEvent"))?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_gamepad_disconnect(f, id, e, n) })
    }

    /// `code` is Android's key code; `value` 1 held, 0 let go.
    pub fn gamepad_button(&self, id: i32, code: i32, value: i32) -> Result<(), String> {
        let f = self.native(&format!("{PAD}GamepadButtonEvent"))?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_gamepad_button(f, id, code, value, e, n) })
    }

    /// `axis` is Android's.
    pub fn gamepad_axis(&self, id: i32, axis: i32, (x, y, z): (f32, f32, f32)) -> Result<(), String> {
        let f = self.native(&format!("{PAD}GamepadAxisEvent"))?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_gamepad_axis(f, id, axis, x, y, z, e, n) })
    }

    pub fn gamepad_has_key(&self, id: i32, code: i32, kind: i32) -> Result<(), String> {
        let f = self.native(&format!("{PAD_SET}SupportedKeyWithGamepadType"))?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_gamepad_supported_key(f, id, code, 1, kind, e, n) })
    }

    pub fn gamepad_has_motion(&self, id: i32, axis: i32, source: i32, kind: i32) -> Result<(), String> {
        let f = self.native(&format!("{PAD_SET}SupportedMotionWithGamepadType"))?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_gamepad_supported_motion(f, id, axis, source, 1, kind, e, n) })
    }

    pub fn mouse_move(&self, x: f32, y: f32, dx: f32, dy: f32) -> Result<(), String> {
        let f = self.native("com_roblox_engine_jni_NativeInputInterface_nativePassMouseMove")?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_mouse_move(f, x, y, dx, dy, e, n) })
    }

    pub fn mouse_button(&self, x: f32, y: f32, down: bool, button: i32) -> Result<(), String> {
        let f = self.native("com_roblox_engine_jni_NativeInputInterface_nativePassMouseButton")?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_mouse_button(f, x, y, down.into(), button, e, n) })
    }

    pub fn mouse_wheel(&self, x: f32, y: f32, delta: f32) -> Result<(), String> {
        let f = self.native("com_roblox_engine_jni_NativeInputInterface_nativePassMouseWheel")?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_mouse_wheel(f, x, y, delta, e, n) })
    }

    /// `code` is a Linux event code and `meta` Android's modifier bits.
    pub fn key_event(&self, down: bool, code: i32, meta: i32, repeat: bool) -> Result<(), String> {
        let f = self.native("com_roblox_engine_jni_NativeGLInterface_nativePassKeyEvent")?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_key_event(f, down.into(), code, meta, repeat.into(), e, n) })
    }

    /// The focused box's whole contents and caret, after an edit.
    pub fn sync_textbox(&self, contents: &str, caret: i32) -> Result<(), String> {
        let f = self.native("com_roblox_engine_jni_NativeGLInterface_syncTextboxTextAndCursorPosition2")?;
        let contents = text(contents)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_sync_textbox(f, contents.as_ptr(), caret, e, n) })
    }

    pub fn return_pressed(&self, which: i64) -> Result<(), String> {
        let f = self.native("com_roblox_engine_jni_NativeGLInterface_nativeReturnPressedFromOnScreenKeyboard")?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_return_pressed(f, which, e, n) })
    }

    /// The box is finished with, holding `contents`.
    pub fn finish_text(&self, which: i64, contents: &str, caret: i32) -> Result<(), String> {
        let f = self.native("com_roblox_engine_jni_NativeGLInterface_nativePassText")?;
        let contents = text(contents)?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_input_pass_text(f, which, contents.as_ptr(), 1, caret, e, n) })
    }

    /// The focused box's geometry as it is laid out now.
    pub fn textbox_info_now(&self) -> Option<TextBoxInfo> {
        let f = self.native("com_roblox_engine_jni_NativeGLInterface_nativeGetTextBoxInfo").ok()?;
        let mut info = TextBoxInfo::default();
        let mut err = [0 as c_char; 256];
        // SAFETY: see the `impl`; the structure has the layout the callee writes.
        let known = unsafe { cordial_textbox_info_now(f, &mut info, err.as_mut_ptr(), err.len()) };
        (known == 1).then_some(info)
    }

    pub fn local_storage_handler(&self) -> Result<(), String> {
        let f = self.native(
            "com_roblox_protocols_localstorageplatforminterface_generated_ILocalStorageHandlerCore_setPlatformImpl",
        )?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_local_storage_set_platform_impl(f, e, n) })
    }

    pub fn cookie_handler(&self) -> Result<(), String> {
        let f = self.native("com_roblox_universalapp_cookie_JNICookieProtocol_updateOnSetCookieHandler")?;
        // SAFETY: see the `impl`.
        answered(|e, n| unsafe { cordial_cookies_register_handler(f, e, n) })
    }

    /// The engine's cookies for `host`, in its own form. A live session: never
    /// log them.
    pub fn cookies_for(&self, host: &str) -> Result<String, String> {
        let f = self.native("com_roblox_engine_jni_NativeSettingsInterface_nativeGetCookiesForDomain")?;
        let class = text("com/roblox/engine/jni/NativeSettingsInterface")?;
        let host = text(host)?;
        let mut out = vec![0u8; 1 << 16];
        let mut needed = 0;
        answered(|e, n| {
            // SAFETY: see the `impl`; the buffer and its length.
            unsafe {
                cordial_cookies_get_for_domain(
                    f,
                    class.as_ptr(),
                    host.as_ptr(),
                    out.as_mut_ptr().cast(),
                    out.len(),
                    &mut needed,
                    e,
                    n,
                )
            }
        })?;
        out.truncate(needed.min(out.len()));
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
}
