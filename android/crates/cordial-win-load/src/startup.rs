//! Upstream's startup for `ActivityNativeMain` (`cordial-run --app-bridge`,
//! `bin/load/activity.rs` and what it calls), in the same order. Every step is
//! named before it runs, so a run that stops says where.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use cordial_guest::Runtime;
use cordial_win_java::engine::{self, Engine};

use crate::{android, paths, session};

const SETTINGS: &str = "com/roblox/engine/jni/NativeSettingsInterface";
const GL: &str = "com/roblox/engine/jni/NativeGLInterface";
const MAIN: &str = "com/roblox/client/startup/MainGameActivity";
const FLAG_NAMES: &str = include_str!("../../cordial-runtime/src/native-flag-names.txt");
const ENGINE_SETTINGS_URL: &str =
    "https://clientsettingscdn.roblox.com/v2/settings-compressed/application/GoogleAndroidApp.zst";

/// What has to be in place before the Java side starts.
pub struct Prepared {
    /// The APK, as the host names it.
    apk: std::path::PathBuf,
    settings: String,
    engine_version: String,
}

/// Where the engine is told things are.
fn guest(path: &str) -> String {
    format!("{}/{path}", paths::ROOT)
}

fn fetch_settings() -> Result<String, String> {
    let raw = cordial_update::http::get_bytes(ENGINE_SETTINGS_URL).map_err(|e| e.to_string())?;
    let mut decoder = ruzstd::StreamingDecoder::new(raw.as_slice()).map_err(|e| format!("zstd: {e}"))?;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut decoder, &mut text).map_err(|e| format!("zstd: {e}"))?;
    // An error answer is well-formed JSON too.
    if !text.contains("\"applicationSettings\"") {
        return Err("the answer is not a settings document".into());
    }
    Ok(text)
}

pub fn prepare(library: &Path, apk: &Path) -> Result<Prepared, String> {
    // The identity that says "the Roblox app" and no more.
    if std::env::var_os("CORDIAL_DEVICE_PROFILE").is_none() {
        engine::set_env("CORDIAL_DEVICE_PROFILE", "roblox-app");
    }
    // Relative paths must be made absolute before changing the working directory.
    let library = std::path::absolute(library).map_err(|e| format!("{}: {e}", library.display()))?;
    let apk = std::path::absolute(apk).map_err(|e| format!("{}: {e}", apk.display()))?;
    let data = paths::data();
    for dir in [
        "files/exe",
        "files/appData/LocalStorage",
        "files/appData/rbx-storage",
        "files/appData/OTAPatchBackups",
        "cache/cache",
        "cache/ContentProvider_2",
        "cache/rbx-storage",
        "cache/sounds",
        "exe",
        "external",
        "appData/LocalStorage",
        "appData/ClientSettings",
        "appData/rbx-storage",
        "rbx-storage",
        "shared_prefs",
    ] {
        std::fs::create_dir_all(data.join(dir)).map_err(|e| format!("{dir}: {e}"))?;
    }
    // Native code writes preferences relative to the working directory.
    std::env::set_current_dir(data).map_err(|e| format!("{}: {e}", data.display()))?;
    let own = crate::mods::overlay(
        &crate::settings::Settings::load(),
        &crate::apk::asset_names(&apk),
        &crate::mods::folder(),
    );
    if !own.is_empty() {
        println!("{} of your own files in place of Roblox's", own.len());
    }
    android::extract_assets(&apk, &data.join("assets"), &own)?;
    // The engine's HTTPS looks for the certificates here.
    let ca = data.join("assets/ssl/cacert.pem");
    for to in ["exe/cacert.pem", "files/exe/cacert.pem"] {
        std::fs::copy(&ca, data.join(to)).map_err(|e| format!("{}: {e}", ca.display()))?;
    }
    let engine_version =
        library.parent().and_then(cordial_update::engine::installed_version).unwrap_or_default();
    if !engine_version.is_empty() {
        engine::set_env("CORDIAL_ENGINE_VERSION", &engine_version);
    }
    engine::set_files_dir(&guest("files"));
    session::install();
    let mut settings = fetch_settings()?;
    let fps = std::env::var("TONIC_FPS").ok().and_then(|v| v.parse::<u32>().ok());
    let mode = std::env::var("TONIC_PERFORMANCE").unwrap_or_default();
    // Windows counts two threads to a core on most desktop processors.
    let cores = std::thread::available_parallelism().map_or(4, |n| (n.get() as u32 / 2).max(1));
    let ours = crate::settings::engine_flags(fps, &mode, cores);
    if !ours.is_empty() {
        match crate::settings::with_flags(&settings, &serde_json::Value::Object(ours).to_string()) {
            Ok(merged) => settings = merged,
            Err(e) => println!("the frame cap and performance mode were left out: {e}"),
        }
    }
    if let Err(e) = crate::settings::save_framerate_cap(data, fps) {
        println!("the frame cap was not saved: {e}");
    }
    raise_priority();
    if let Ok(flags) = std::env::var("CORDIAL_WIN_FFLAGS") {
        match crate::settings::with_flags(&settings, &flags) {
            Ok(merged) => settings = merged,
            Err(e) => println!("your fast flags were left out: {e}"),
        }
    }
    println!("engine {engine_version}, settings {} bytes", settings.len());
    Ok(Prepared { apk, settings, engine_version })
}

/// What the player chose in the settings for this process among the others.
fn raise_priority() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, SetPriorityClass, ABOVE_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS,
        };
        let class = match std::env::var("TONIC_PRIORITY").as_deref() {
            Ok("above") => ABOVE_NORMAL_PRIORITY_CLASS,
            Ok("high") => HIGH_PRIORITY_CLASS,
            _ => return,
        };
        // SAFETY: this process.
        unsafe { SetPriorityClass(GetCurrentProcess(), class) };
    }
}

/// The main screen's refresh rate now, and every rate it can be set to.
#[cfg(windows)]
fn refresh_rates() -> (Option<f32>, Vec<f32>) {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
    let rate = |mode: u32| {
        // SAFETY: all zeros is a valid `DEVMODEW`, and its size is filled in.
        let mut m: DEVMODEW = unsafe { std::mem::zeroed() };
        m.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        // SAFETY: a null name is the main screen; `m` is ours to write.
        (unsafe { EnumDisplaySettingsW(std::ptr::null(), mode, &mut m) } != 0).then_some(m.dmDisplayFrequency)
    };
    // 0 and 1 mean the hardware's default, not a rate.
    let now = rate(ENUM_CURRENT_SETTINGS).filter(|hz| *hz > 1);
    // A custom rate in force can be missing from the list.
    let mut all: Vec<u32> = (0..).map_while(rate).filter(|hz| *hz > 1).chain(now).collect();
    all.sort_unstable();
    all.dedup();
    (now.map(|hz| hz as f32), all.into_iter().map(|hz| hz as f32).collect())
}

#[cfg(not(windows))]
fn refresh_rates() -> (Option<f32>, Vec<f32>) {
    (None, Vec::new())
}

/// The engine asked for Roblox's security check. What it asked with names the
/// account, so none of it is printed.
fn security_check(description: &str) {
    match crate::webpage::check_address(description) {
        Ok(address) => {
            println!("security check: opening Roblox's page");
            crate::webpage::set_engine_window(false);
            show(address, true);
        }
        Err(e) => println!("security check: {e}"),
    }
}

/// Shows a page, as an Android app's web view or as the engine's own client.
fn show(address: String, as_app: bool) {
    let engine_agent = engine::user_agent();
    let agent = as_app.then(|| crate::webpage::page_user_agent(&engine_agent)).flatten().unwrap_or(engine_agent);
    #[cfg(windows)]
    crate::webpage::open(address, agent);
    #[cfg(not(windows))]
    let _ = (address, agent);
}

static URL_KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The engine asked for a web window. The message is not printed.
fn open_window(message: &str) {
    let Some(key) = URL_KEY.get() else { return };
    match crate::webpage::window_address(message, key) {
        Ok(address) => {
            let screen = engine::screen();
            println!("web window: opening, on screen {screen}");
            crate::webpage::set_engine_window(true);
            // Challenges only report back to a page that believes it is in an app.
            show(address, screen == "ChallengeHybridWebView");
        }
        Err(e) => println!("web window: {e}"),
    }
}

fn close_window() {
    println!("web window: closing");
    #[cfg(windows)]
    crate::webpage::close();
}

fn step(name: &str, run: impl FnOnce() -> Result<(), String>) {
    crate::logs::detail(format_args!("STEP {name}"));
    let _ = std::io::stdout().flush();
    if let Err(e) = run() {
        println!("STEP {name} FAILED: {e}");
    }
}

pub fn run(rt: &Arc<Runtime>, exports: &BTreeMap<String, u64>, p: &Prepared) -> Result<(), String> {
    let e = Arc::new(Engine::new(rt, exports, &p.apk)?);
    let (w, h) = android::size();
    let assets = guest("assets/content");
    let (files, cache, external) = (guest("files"), guest("cache"), guest("external"));
    let s = |name: &str| format!("com_roblox_engine_jni_NativeSettingsInterface_{name}");
    let gl = |name: &str| format!("com_roblox_engine_jni_NativeGLInterface_{name}");
    let settings = |name: &str, args: &[&str]| step(name, || e.strings(&s(name), SETTINGS, args));
    let directories = || {
        settings("nativeSetFilesDirectory", &[&files]);
        settings("nativeSetCacheDirectory", &[&cache]);
        settings("nativeSetExternalDirectory", &[&external]);
        settings("nativeSetBaseDataDirectories", &[&files, &cache]);
    };

    settings("nativeSetBaseUrl", &["https://www.roblox.com/", "https://api.roblox.com/"]);
    directories();

    step("nativeInitClientSettings", || {
        let code = e.client_settings(&gl("nativeInitClientSettings"), &p.settings)?;
        println!("nativeInitClientSettings returned {code}");
        Ok(())
    });
    step("nativeInitializeNativeFlags", || {
        e.flags("com_roblox_client_flags_FlagJniInterface_nativeInitializeNativeFlags", FLAG_NAMES)
    });

    engine::set_display(w, h);
    step("nativeSetDeviceInfo", || e.device_info(&s("nativeSetDeviceInfo"), w, h));
    step("initStorageManagerNativeV3", || {
        e.storage_manager("com_roblox_client_LocalStorageManager_initStorageManagerNativeV3", &files, &cache)
    });
    settings("nativeSetDefaultAppPolicyFile", &["content/guac/defaultConfigs/GuacDefaultPolicy-GlobalDist.json"]);
    settings("nativeSetPreferencesFile", &[&guest("files/appData/GlobalBasicSettings_13.xml")]);
    step("nativeSetAssetPath", || {
        e.strings("com_roblox_client_startup_MainGameActivity_nativeSetAssetPath", MAIN, &[&assets])
    });
    settings("nativeSetRobloxVersion", &[&p.engine_version]);
    settings("nativeOverrideChannelPlatformName", &["GoogleAndroidApp"]);
    settings("nativeSetRobloxChannel", &["production"]);
    directories();
    step("updateOnSetCookieHandler", || e.cookie_handler());
    step("JNIAAssetManagerSetup.initNative", || {
        e.asset_manager("com_roblox_client_JNIAAssetManagerSetup_initNative")
    });
    step("LocalStorageManager", || {
        e.storage("com_roblox_client_LocalStorageManager_initStorageManagerNativeV3", &files, &cache)
    });
    step("LocalStorageHandler.setPlatformImpl", || e.local_storage_handler());
    step("nativeAppBridgeSetInitParams", || {
        e.init_params("com_roblox_client_startup_MainGameActivity_nativeAppBridgeSetInitParams", &assets, w, h)
    });
    step("nativeUpdateScreenOrientation", || {
        e.orientation("com_roblox_engine_jni_NativeInputInterface_nativeUpdateScreenOrientation", w, h)
    });
    step("readLocalFlags", || e.local_flags(&gl("readLocalFlags")));
    step("nativeRetryInit", || e.bare("com_roblox_client_startup_MainGameActivity_nativeRetryInit"));
    for stage in [
        "PreCreated",
        "Created",
        "PostCreated",
        "PreStarted",
        "Started",
        "PostStarted",
        "PreResumed",
        "Resumed",
        "PostResumed",
    ] {
        step(&format!("nativeOn{stage}"), || {
            e.lifecycle(
                &format!(
                    "com_roblox_universalapp_activitylifecyclecallbacks_JNIActivityLifecycleCallbacks_nativeOn{stage}"
                ),
                "com.roblox.client.ActivityNativeMain",
            )
        });
    }
    let (now, all) = refresh_rates();
    if let Some(hz) = now {
        println!("screen: {hz} Hz of {all:?}");
        step("nativePassCurrentDisplayRefreshRate", || {
            e.current_refresh_rate(&gl("nativePassCurrentDisplayRefreshRate"), hz)
        });
        step("nativePassSupportedRefreshRates", || {
            e.supported_refresh_rates(&gl("nativePassSupportedRefreshRates"), &all)
        });
    }
    engine::on_security_check(security_check);
    for name in ["nativeGameGlobalInit", "nativeUpdateAdapterInit"] {
        step(name, || e.bridge_bare(&gl(name)));
    }
    step("nativeAppBridgeV2InitWithParams", || {
        e.bridge_init(&gl("nativeAppBridgeV2InitWithParams"), &assets, w, h)
    });
    session::restore(&e);
    step("nativeAppBridgeStartLuaAppDM", || e.bridge_bare(&gl("nativeAppBridgeStartLuaAppDM")));
    step("setTaskSchedulerBackgroundMode", || {
        e.bool_string(&gl("setTaskSchedulerBackgroundMode"), GL, false, "ASMA.start")
    });
    let mut closed = String::new();
    step("web windows", || {
        let names = e.watch_windows(open_window, close_window)?;
        let _ = URL_KEY.set(names.url_key);
        closed = names.closed;
        Ok(())
    });
    step("nativeAppBridgeV2StartAppWithParams", || {
        e.start_app(&gl("nativeAppBridgeV2StartAppWithParams"), &assets, w, h)
    });
    let maquettes = e.clone();
    let name = gl("initMaquettesSDK");
    std::thread::spawn(move || step("initMaquettesSDK", || maquettes.with_activity(&name, GL)));
    step("nativeAppBridgeV2UpdateSurfaceApp", || {
        e.update_surface(&gl("nativeAppBridgeV2UpdateSurfaceAppWithPlatformParams"), &assets, w, h)
    });

    step("nativeAppBridgeV2UpdateSurfaceGame", || {
        e.update_game_surface(&gl("nativeAppBridgeV2UpdateSurfaceGameWithPlatformParams"), &assets, w, h)
    });
    step("game joining", || crate::game::watch(&e, &assets));

    // On Windows it runs until the window is closed.
    let seconds = std::env::var("CORDIAL_WIN_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(if cfg!(windows) { u64::MAX } else { 30 });
    println!("RUNNING");
    let _ = std::io::stdout().flush();
    crate::input::run(&e, Duration::from_secs(seconds), &closed);
    Ok(())
}
