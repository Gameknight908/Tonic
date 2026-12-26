//! The settings panel. Nightcap's lives in its Linux launcher; this one offers
//! the settings of it that work here, with its wording, in a window drawn by
//! WebView2. They are kept in config/settings.json in the data folder and
//! applied at each start of the game.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Map, Value, json};
use tonic_host::folder::Folder;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

fn file(folder: &Folder) -> PathBuf {
    folder.data.join("config").join("settings.json")
}

/// What was saved, or nothing: every setting has its default.
pub fn load(folder: &Folder) -> Value {
    let saved = std::fs::read(file(folder)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    saved.filter(Value::is_object).unwrap_or_else(|| Value::Object(Map::new()))
}

fn save(folder: &Folder, settings: &Value) -> std::io::Result<()> {
    let path = file(folder);
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    std::fs::write(path, serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?)
}

/// The FFlags typed in: one JSON object of names and simple values.
fn flags(text: &str) -> std::result::Result<Map<String, Value>, String> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    let value: Value = serde_json::from_str(text).map_err(|e| format!("That is not valid JSON: {e}"))?;
    let Value::Object(map) = value else {
        return Err("FFlags must be one JSON object, like { \"FFlagName\": \"True\" }".into());
    };
    if let Some((name, _)) = map.iter().find(|(_, v)| v.is_object() || v.is_array()) {
        return Err(format!("{name} must be a single value"));
    }
    Ok(map)
}

fn refresh_rate() -> u32 {
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    let found = unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool();
    if found && mode.dmDisplayFrequency > 1 { mode.dmDisplayFrequency } else { 60 }
}

/// The frame cap to write, if the setting is not left to Roblox.
fn frame_cap(setting: &str, display: u32) -> Option<u32> {
    match setting {
        "" | "roblox" => None,
        // Upstream's number for no limit.
        "unlimited" => Some(9999),
        "display" => Some(display),
        other => other.parse().ok().filter(|n| (1..=9999).contains(n)),
    }
}

/// The client keeps its frame cap among its own saved settings; this puts
/// `cap` there, leaving the rest as it is.
fn with_cap(saved: Option<&str>, cap: u32) -> Option<String> {
    const OPEN: &str = "<int name=\"FramerateCap\">";
    let element = format!("{OPEN}{cap}</int>");
    let Some(saved) = saved else {
        return Some(format!(
            "<roblox version=\"4\">\n\t<Item class=\"UserGameSettings\" referent=\"RBX0\">\n\t\t<Properties>\n\t\t\t{element}\n\t\t</Properties>\n\t</Item>\n</roblox>\n"
        ));
    };
    if let Some(start) = saved.find(OPEN) {
        let end = start + saved[start..].find("</int>")? + "</int>".len();
        return Some(format!("{}{element}{}", &saved[..start], &saved[end..]));
    }
    let at = saved.find("<Properties>")? + "<Properties>".len();
    Some(format!("{}{element}{}", &saved[..at], &saved[at..]))
}

/// Writes what the client reads from disk, before it starts. `program` is the
/// client's executable inside its bundle.
pub fn apply_files(folder: &Folder, settings: &Value, program: &Path) {
    if let Some(cap) = frame_cap(settings["frame_rate"].as_str().unwrap_or(""), refresh_rate()) {
        let file = folder.account.join("home").join("Library").join("Roblox");
        let file = file.join("GlobalBasicSettings_13.xml");
        let saved = std::fs::read_to_string(&file).ok();
        let written = with_cap(saved.as_deref(), cap).map(|text| {
            std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
            std::fs::write(&file, text)
        });
        match written {
            Some(Ok(())) => println!("[tonic] settings: frame rate limit {cap}"),
            _ => println!("[tonic] settings: the frame rate limit could not be set"),
        }
    }
    // The client reads FFlags from its own bundle. The file there is ours
    // alone, so it goes when there are none.
    let Some(bundle) = program.parent() else { return };
    let file = bundle.join("ClientSettings").join("ClientAppSettings.json");
    let marker = bundle.join("ClientSettings").join("from-tonic");
    match flags(settings["fflags"].as_str().unwrap_or("")) {
        Ok(map) if !map.is_empty() => {
            let count = map.len();
            let written = std::fs::create_dir_all(bundle.join("ClientSettings"))
                .and_then(|()| std::fs::write(&file, Value::Object(map).to_string()))
                .and_then(|()| std::fs::write(&marker, ""));
            match written {
                Ok(()) => println!("[tonic] settings: {count} FFlags"),
                Err(e) => println!("[tonic] settings: FFlags could not be written: {e}"),
            }
        }
        Ok(_) if marker.exists() => {
            let _ = std::fs::remove_file(file);
            let _ = std::fs::remove_file(marker);
        }
        Ok(_) => {}
        Err(e) => println!("[tonic] settings: FFlags ignored: {e}"),
    }
}

const PAGE: &str = include_str!("settings.html");

fn page(folder: &Folder) -> String {
    let shaders = crate::shaders::folder().is_some();
    let data = json!({"settings": load(folder), "display": refresh_rate(), "shaders": shaders});
    // Inside a script element, "</" would end it.
    PAGE.replace("/*DATA*/null", &data.to_string().replace("</", "<\\/"))
}

thread_local! {
    static CONTROLLER: std::cell::RefCell<Option<ICoreWebView2Controller>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_SIZE => CONTROLLER.with(|c| {
            if let Some(controller) = c.borrow().as_ref() {
                let mut area = RECT::default();
                unsafe {
                    let _ = GetClientRect(window, &mut area);
                    let _ = controller.SetBounds(area);
                }
            }
        }),
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, w, l) }
}

fn open_folder(path: &Path) {
    let _ = std::fs::create_dir_all(path);
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path.as_os_str()), None, None, SW_SHOWNORMAL);
    }
}

/// Shows the panel until it is closed. True if the person pressed Play.
/// `None` if no window could be made.
pub fn show(folder: &Folder) -> Option<bool> {
    let play = Rc::new(Cell::new(false));
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let instance = GetModuleHandleW(None).ok()?;
        let class = w!("TonicSettings");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            // The program's own icon, resource 1 (build.rs).
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as *const u16)).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        });
        let window = CreateWindowExW(
            Default::default(),
            class,
            w!("Tonic settings"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            760,
            820,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        let controller = make_controller(folder, window)?;
        let mut area = RECT::default();
        GetClientRect(window, &mut area).ok()?;
        controller.SetBounds(area).ok()?;
        controller.SetIsVisible(true).ok()?;
        CONTROLLER.with(|c| *c.borrow_mut() = Some(controller.clone()));
        let view = controller.CoreWebView2().ok()?;
        let root = folder.root.clone();
        let pressed = play.clone();
        let (data, account) = (folder.data.clone(), folder.account.clone());
        let folder_of = Folder { root: root.clone(), data: data.clone(), account: account.clone() };
        let handler = WebMessageReceivedEventHandler::create(Box::new(move |view, args| {
            let (Some(view), Some(args)) = (view, args) else { return Ok(()) };
            let mut text = PWSTR::null();
            args.TryGetWebMessageAsString(&mut text)?;
            let message: Value = serde_json::from_str(&take_pwstr(text)).unwrap_or_default();
            match message["do"].as_str() {
                Some(action @ ("save" | "play")) => {
                    let settings = &message["settings"];
                    let result = flags(settings["fflags"].as_str().unwrap_or(""))
                        .and_then(|_| save(&folder_of, settings).map_err(|e| format!("Not saved: {e}")));
                    match result {
                        Ok(()) if action == "play" => {
                            pressed.set(true);
                            let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                        Ok(()) => view.PostWebMessageAsString(&HSTRING::from("Saved."))?,
                        Err(e) => view.PostWebMessageAsString(&HSTRING::from(e))?,
                    }
                }
                Some("logs") => open_folder(&data.join("logs")),
                Some("folder") => open_folder(&data),
                Some("signout") => {
                    let _ = std::fs::remove_dir_all(account.join("share").join("nightcap").join("secrets"));
                    view.PostWebMessageAsString(&HSTRING::from("Signed out."))?;
                }
                _ => {}
            }
            Ok(())
        }));
        let mut token = 0i64;
        view.add_WebMessageReceived(&handler, &mut token).ok()?;
        view.NavigateToString(&HSTRING::from(page(folder))).ok()?;
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        CONTROLLER.with(|c| c.borrow_mut().take());
        let _ = controller.Close();
    }
    Some(play.get())
}

fn make_controller(folder: &Folder, window: HWND) -> Option<ICoreWebView2Controller> {
    let data = folder.data.join("webview");
    let (made, environment) = std::sync::mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(data.as_os_str()), None, &handler)
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |result, environment| {
            result?;
            let _ = made.send(environment);
            Ok(())
        }),
    )
    .ok()?;
    let environment = environment.recv().ok()??;
    let (made, controller) = std::sync::mpsc::channel();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            environment.CreateCoreWebView2Controller(window, &handler).map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |result, controller| {
            result?;
            let _ = made.send(controller);
            Ok(())
        }),
    )
    .ok()?;
    controller.recv().ok()?
}

/// For the test on Windows: the panel loads and answers. Prints what it saw.
pub fn check(folder: &Folder) -> bool {
    let xml = with_cap(Some("<Properties><int name=\"FramerateCap\">-1</int></Properties>"), 144);
    let right = xml.as_deref() == Some("<Properties><int name=\"FramerateCap\">144</int></Properties>")
        && with_cap(None, 60).is_some_and(|t| t.contains(">60</int>"))
        && frame_cap("unlimited", 60) == Some(9999)
        && frame_cap("display", 165) == Some(165)
        && frame_cap("roblox", 60).is_none()
        && flags("{\"a\":\"True\"}").is_ok()
        && flags("[1]").is_err()
        && page(folder).contains("\"display\":");
    println!("settings check: {}", if right { "ok" } else { "failed" });
    right
}
