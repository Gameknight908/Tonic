//! The Mac client, a program of its own that sits in `mac` beside this one:
//! where it is, the settings it reads, and how it is started.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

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

/// Where the copy for `account` writes what it does, from the download on.
fn log_file(account: u32) -> PathBuf {
    let name = if account == 1 { "start.log".into() } else { format!("start-{account}.log") };
    paths::mac().join("logs").join(name)
}

/// What a download that has not finished says of itself in `log`, for the
/// loading window: what it is doing, and how far along if that is known.
pub fn progress(log: &str) -> Option<(&'static str, Option<u8>)> {
    for line in log.lines().rev() {
        // Printed once the client itself is starting.
        if line.starts_with("Tonic build ") {
            break;
        }
        if line == "unpacking Roblox" {
            return Some(("Unpacking Roblox", None));
        }
        if let Some(rest) = line.strip_prefix("downloading Roblox") {
            let percent = rest.strip_prefix(": ").and_then(|p| p.strip_suffix('%')).and_then(|p| p.parse().ok());
            return Some(("Downloading Roblox", percent));
        }
    }
    None
}

/// Starts it as `account` with no window of its own, as the Android client is
/// started: what it says goes to a file, whose path comes back with it.
pub fn launch(account: u32, shaders: Option<bool>, renderer: Option<&str>) -> Result<(Child, PathBuf), String> {
    let program = program().ok_or("The Mac client is not here. build.ps1 puts it in a mac folder beside Tonic.exe.")?;
    let log = log_file(account);
    let fail = |e: std::io::Error| format!("{}: {e}", log.display());
    std::fs::create_dir_all(log.parent().expect("the file is in a folder")).map_err(fail)?;
    let out = std::fs::File::create(&log).map_err(fail)?;
    let err = out.try_clone().map_err(fail)?;
    let mut run = Command::new(program);
    run.stdin(Stdio::null()).stdout(out).stderr(err);
    console::none_for(&mut run);
    // What the account manager chose for this account, over the Mac settings.
    if let Some(shaders) = shaders {
        run.env("TONIC_SHADERS", if shaders { "1" } else { "0" });
    }
    if let Some(renderer @ ("metal" | "opengl")) = renderer {
        run.env("NIGHTCAP_RENDERER", renderer);
    }
    if crate::settings::Settings::load().off("sandbox") {
        run.env("TONIC_SANDBOX", "0");
    }
    // So that it does not wait for a key once the game has closed.
    let child = run
        .env("TONIC_FROM_LAUNCHER", "1")
        .env("TONIC_ACCOUNT", account.to_string())
        .spawn()
        .map_err(|e| format!("could not start the Mac client: {e}"))?;
    Ok((child, log))
}

/// Stops a copy this program has just started, and the client it started.
pub fn stop(child: &mut Child) {
    let mut kill = Command::new("taskkill");
    kill.args(["/T", "/F", "/PID", &child.id().to_string()]);
    console::none_for(&mut kill);
    let _ = kill.output();
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::progress;

    #[test]
    fn a_download_is_followed_until_the_client_starts() {
        assert_eq!(progress(""), None);
        assert_eq!(progress("downloading Roblox version-ab\n"), Some(("Downloading Roblox", None)));
        assert_eq!(progress("downloading Roblox version-ab\ndownloading Roblox: 42%\n"), Some(("Downloading Roblox", Some(42))));
        assert_eq!(progress("downloading Roblox: 100%\nunpacking Roblox\n"), Some(("Unpacking Roblox", None)));
        assert_eq!(progress("unpacking Roblox\nTonic build local\nhello\n"), None);
    }
}
