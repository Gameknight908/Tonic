//! The Mac client, a program of its own that sits in `mac` beside this one:
//! where it is, the settings it reads, and how it is started.

use std::path::PathBuf;
use std::process::{Child, Command};

use serde_json::{Map, Value};

use crate::{console, paths};

/// `mac\TonicMac.exe` beside this program.
pub fn program() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?.parent()?.join("mac").join("TonicMac.exe");
    program.is_file().then_some(program)
}

/// The downloaded Mac client's resources, where its `content` is.
pub fn resources() -> Option<PathBuf> {
    let versions = std::fs::read_dir(paths::mac().join("client")).into_iter().flatten().flatten();
    versions.map(|v| v.path().join("RobloxPlayer.app/Contents/Resources")).find(|r| r.join("content").is_dir())
}

fn settings_file() -> PathBuf {
    paths::mac().join("config").join("settings.json")
}

/// What the Mac program will read. A missing or broken file is every default.
pub fn settings() -> Map<String, Value> {
    std::fs::read(settings_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Changes one setting, leaving the others as the file has them.
pub fn set(key: &str, value: Value) -> Result<(), String> {
    let file = settings_file();
    let mut settings = settings();
    settings.insert(key.to_owned(), value);
    let dir = file.parent().expect("the file is in a folder");
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let text = serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?;
    std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))
}

/// Removes the account's sign-in and everything else the Mac client saved for
/// it. Settings are shared, and stay.
pub fn reset(account: u32) -> std::io::Result<()> {
    paths::wipe(&paths::mac_account_dir(account), &paths::MAC_ACCOUNT)
}

/// Whether a copy of the Mac client is running as `account`.
pub fn in_use(account: u32) -> bool {
    paths::held(&paths::mac_account_dir(account))
}

/// Starts it as `account` in a console window of its own, which shows its
/// downloads and, if it fails, why. The child ends when it does.
pub fn launch(account: u32, shaders: Option<bool>, renderer: Option<&str>) -> Result<Child, String> {
    let program = program().ok_or("The Mac client is not here. build.ps1 puts it in a mac folder beside Tonic.exe.")?;
    let mut run = Command::new("cmd");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::raw_arg(&mut run, format!("/c start /wait \"\" \"{}\"", program.display()));
    #[cfg(not(windows))]
    let _ = program;
    console::none_for(&mut run);
    // What the account manager chose for this account, over the Mac settings.
    if let Some(shaders) = shaders {
        run.env("TONIC_SHADERS", if shaders { "1" } else { "0" });
    }
    if let Some(renderer @ ("metal" | "opengl")) = renderer {
        run.env("NIGHTCAP_RENDERER", renderer);
    }
    // So that it does not wait for a key once the game has closed.
    run.env("TONIC_FROM_LAUNCHER", "1")
        .env("TONIC_ACCOUNT", account.to_string())
        .spawn().map_err(|e| format!("could not start the Mac client: {e}"))
}
