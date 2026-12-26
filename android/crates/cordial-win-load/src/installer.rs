//! TonicSetup.exe is Tonic.exe with a zip of everything else behind it
//! (`build.ps1 -Setup`). Run, it offers to install: the launcher and the two
//! clients into `%LOCALAPPDATA%\Tonic\app`, Fizz beside the other parts, with
//! shortcuts and an entry in Windows' list of apps that removes it again.

use std::fs;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::settings::PROFILES;
use crate::{console, mac, paths};

/// Ends a file that has a payload, after the payload's length.
const MAGIC: &[u8; 8] = b"TONICPAY";
const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Tonic";
/// The parts of Fizz an install may write over. Its other files are the player's.
const FIZZ_OWN: [&str; 3] = ["layer/", "config/VKIntox/reshade/builtin/", "config/VKIntox/font/"];

pub fn folder() -> PathBuf {
    paths::root().join("app")
}

pub fn installed_program() -> PathBuf {
    folder().join("Tonic.exe")
}

/// Where the payload of `file` begins and how long it is.
fn find(file: &mut (impl Read + Seek)) -> Option<(u64, u64)> {
    let end = file.seek(SeekFrom::End(-16)).ok()?;
    let mut tail = [0u8; 16];
    file.read_exact(&mut tail).ok()?;
    if &tail[8..] != MAGIC {
        return None;
    }
    let length = u64::from_le_bytes(tail[..8].try_into().ok()?);
    Some((end.checked_sub(length)?, length))
}

/// Whether this program is the setup.
pub fn is_setup() -> bool {
    std::env::current_exe().ok().and_then(|p| fs::File::open(p).ok()).and_then(|mut f| find(&mut f)).is_some()
}

/// An entry's path in the payload, or `None` for a folder and for one that
/// would leave where it is put.
fn entry(name: &str) -> Option<String> {
    let name = name.replace('\\', "/");
    let ordinary = |p: &str| !p.is_empty() && p != "." && p != ".." && !p.contains(':');
    name.split('/').all(ordinary).then_some(name)
}

#[derive(Clone, Copy)]
pub struct Choices {
    pub start_menu: bool,
    pub desktop: bool,
    pub mac: bool,
    pub fizz: bool,
}

/// Whether a game is running, in either client.
pub fn in_use() -> bool {
    (1..=PROFILES).any(|n| paths::held(&paths::account_dir(n)) || mac::in_use(n))
}

/// Unpacks the zip `payload` into `app` and `fizz`, as chosen.
fn unpack(payload: &[u8], app: &Path, fizz: &Path, choices: Choices, say: &dyn Fn(&str, Option<u8>)) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(payload)).map_err(|e| format!("the setup file is damaged: {e}"))?;
    let all = zip.len();
    for i in 0..all {
        say("Installing", Some((i * 100 / all.max(1)) as u8));
        let mut file = zip.by_index(i).map_err(|e| e.to_string())?;
        let Some(name) = entry(&file.name().map_err(|e| e.to_string())?) else { continue };
        let to = if name.starts_with("android/") || name.starts_with("mac/") && choices.mac || name == "LICENSE.txt" {
            app.join(&name)
        } else if let Some(rest) = name.strip_prefix("fizz/").filter(|_| choices.fizz) {
            let to = fizz.join(rest);
            if to.exists() && !FIZZ_OWN.iter().any(|own| rest.starts_with(own)) {
                continue;
            }
            to
        } else {
            continue;
        };
        let failed = |e: std::io::Error| format!("{}: {e}", to.display());
        fs::create_dir_all(to.parent().expect("an entry is in a folder")).map_err(failed)?;
        let mut out = fs::File::create(&to).map_err(failed)?;
        std::io::copy(&mut file, &mut out).map_err(failed)?;
    }
    Ok(())
}

/// Puts a shortcut to `program` on the desktop or in the Start menu, or takes
/// the one there away. `place` is Windows' name for the folder.
fn shortcut(place: &str, program: Option<&Path>) -> Result<(), String> {
    const SCRIPT: &str = "$ErrorActionPreference = 'Stop'; \
        $p = Join-Path ([Environment]::GetFolderPath($env:TONIC_PLACE)) 'Tonic.lnk'; \
        if ($env:TONIC_TARGET) { $s = (New-Object -ComObject WScript.Shell).CreateShortcut($p); \
        $s.TargetPath = $env:TONIC_TARGET; $s.WorkingDirectory = Split-Path $env:TONIC_TARGET; $s.Save() } \
        elseif (Test-Path $p) { Remove-Item $p }";
    let mut run = Command::new("powershell");
    run.args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT]).env("TONIC_PLACE", place);
    match program {
        Some(program) => run.env("TONIC_TARGET", program),
        None => run.env_remove("TONIC_TARGET"),
    };
    console::none_for(&mut run);
    match run.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("the shortcut was not changed ({status})")),
        Err(e) => Err(format!("the shortcut was not changed: {e}")),
    }
}

/// The entry in Windows' list of installed apps.
fn register(program: &Path) {
    let program_text = program.display().to_string();
    let values = [
        ("DisplayName", "REG_SZ", "Tonic".to_owned()),
        ("DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION").to_owned()),
        ("Publisher", "REG_SZ", "Gameknight908".to_owned()),
        ("DisplayIcon", "REG_SZ", program_text.clone()),
        ("InstallLocation", "REG_SZ", folder().display().to_string()),
        ("UninstallString", "REG_SZ", format!("\"{program_text}\" --uninstall")),
        ("NoModify", "REG_DWORD", "1".to_owned()),
        ("NoRepair", "REG_DWORD", "1".to_owned()),
    ];
    for (name, kind, value) in values {
        let mut run = Command::new("reg");
        run.args(["add", KEY, "/v", name, "/t", kind, "/d", &value, "/f"]);
        console::none_for(&mut run);
        if !run.output().is_ok_and(|o| o.status.success()) {
            println!("could not write {name} to the list of apps");
        }
    }
}

/// Microsoft's installer for WebView2, which `build.ps1 -Setup` puts in the
/// payload, having checked Microsoft's signature on it.
const WEBVIEW: &str = "MicrosoftEdgeWebview2Setup.exe";

/// The entry `name` of the zip `payload`.
fn member(payload: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(payload)).map_err(|e| format!("the setup file is damaged: {e}"))?;
    let mut file = zip.by_name(name).map_err(|e| format!("{name}: {e}"))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// Installs WebView2, which the windows are drawn with and not every PC has.
/// It downloads from Microsoft, for this user only unless run as administrator.
pub fn install_webview() -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let bytes = fs::read(&me).map_err(|e| format!("{}: {e}", me.display()))?;
    let (at, length) = find(&mut Cursor::new(&bytes)).ok_or("this file has nothing to install")?;
    let setup = member(&bytes[at as usize..(at + length) as usize], WEBVIEW)?;
    let to = std::env::temp_dir().join(WEBVIEW);
    fs::write(&to, setup).map_err(|e| format!("{}: {e}", to.display()))?;
    let status = Command::new(&to).args(["/silent", "/install"]).status();
    let _ = fs::remove_file(&to);
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("WebView2 was not installed ({status})")),
        Err(e) => Err(format!("WebView2 was not installed: {e}")),
    }
}

/// Installs from this program's payload. The installed program.
pub fn install(choices: Choices, say: &dyn Fn(&str, Option<u8>)) -> Result<PathBuf, String> {
    if in_use() {
        return Err("Close Roblox first, then run the setup again.".into());
    }
    say("Installing", None);
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut bytes = fs::read(&me).map_err(|e| format!("{}: {e}", me.display()))?;
    let (at, length) = find(&mut Cursor::new(&bytes)).ok_or("this file has nothing to install")?;
    let payload = bytes[at as usize..(at + length) as usize].to_vec();
    bytes.truncate(at as usize);

    let app = folder();
    let failed = |e: std::io::Error| format!("{}: {e}", app.display());
    fs::create_dir_all(&app).map_err(failed)?;
    // The program first: if Tonic is open, this fails before anything changes.
    let program = installed_program();
    let new = app.join("Tonic.exe.new");
    fs::write(&new, &bytes).map_err(failed)?;
    fs::rename(&new, &program).map_err(|_| "Close Tonic first, then run the setup again.".to_owned())?;
    // Nothing of an older client is left among the new ones.
    for client in ["android", "mac"] {
        match fs::remove_dir_all(app.join(client)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(failed(e)),
            _ => {}
        }
    }
    unpack(&payload, &app, &paths::fizz(), choices, say)?;
    say("Making shortcuts", None);
    for (place, wanted) in [("Programs", choices.start_menu), ("Desktop", choices.desktop)] {
        // A shortcut is not worth failing the install for.
        if let Err(e) = shortcut(place, wanted.then_some(program.as_path())) {
            println!("{e}");
        }
    }
    register(&program);
    Ok(program)
}

/// Deletes `dir` a moment from now, once this program, which is in it, is gone.
fn delete_later(dir: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        let mut run = Command::new("cmd");
        run.raw_arg(format!("/c ping -n 4 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display()))
            .current_dir(std::env::temp_dir());
        console::none_for(&mut run);
        if let Err(e) = run.spawn() {
            println!("{} was not deleted: {e}", dir.display());
        }
    }
    #[cfg(not(windows))]
    let _ = dir;
}

/// Takes Tonic off this computer. With `everything`, accounts, settings, mods
/// and the downloaded Roblox go too.
pub fn remove(everything: bool) {
    for place in ["Programs", "Desktop"] {
        if let Err(e) = shortcut(place, None) {
            println!("{e}");
        }
    }
    let mut run = Command::new("reg");
    run.args(["delete", KEY, "/f"]);
    console::none_for(&mut run);
    let _ = run.output();
    if everything {
        delete_later(&paths::root());
    } else {
        // The add-on's program goes; what was set in it stays.
        let _ = fs::remove_dir_all(paths::fizz().join("layer"));
        delete_later(&folder());
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    #[test]
    fn a_payload_is_found_by_its_end() {
        let mut file = b"program".to_vec();
        file.extend_from_slice(b"zipzip");
        file.extend_from_slice(&6u64.to_le_bytes());
        file.extend_from_slice(MAGIC);
        assert_eq!(find(&mut Cursor::new(&file)), Some((7, 6)));
        assert_eq!(find(&mut Cursor::new(b"an ordinary program, with no payload")), None);
    }

    #[test]
    fn one_file_is_read_out_of_the_payload() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(WEBVIEW, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"new").unwrap();
        let payload = zip.finish().unwrap().into_inner();
        assert_eq!(member(&payload, WEBVIEW).unwrap(), b"new");
        assert!(member(&payload, "other").is_err());
    }

    #[test]
    fn nothing_leaves_its_folder() {
        assert_eq!(entry("mac\\sysroot\\a.dylib").as_deref(), Some("mac/sysroot/a.dylib"));
        for bad in ["../a", "mac/../../a", "C:/a", "/a", "mac/"] {
            assert_eq!(entry(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_what_was_chosen_is_unpacked_and_settings_stay() {
        let at = std::env::temp_dir().join(format!("tonic-setup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        let (app, fizz) = (at.join("app"), at.join("fizz"));
        fs::create_dir_all(fizz.join("config/VKIntox")).unwrap();
        fs::write(fizz.join("config/VKIntox/VKIntox.conf"), "mine").unwrap();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for name in ["android/TonicAndroid.exe", "mac/TonicMac.exe", "fizz/layer/vkintox.dll", "fizz/config/VKIntox/VKIntox.conf", "LICENSE.txt"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"new").unwrap();
        }
        let payload = zip.finish().unwrap().into_inner();
        let choices = Choices { start_menu: false, desktop: false, mac: false, fizz: true };
        unpack(&payload, &app, &fizz, choices, &|_, _| {}).unwrap();
        assert!(!app.join("mac").exists() && app.join("android/TonicAndroid.exe").is_file());
        assert!(app.join("LICENSE.txt").is_file() && fizz.join("layer/vkintox.dll").is_file());
        assert_eq!(fs::read_to_string(fizz.join("config/VKIntox/VKIntox.conf")).unwrap(), "mine");
        fs::remove_dir_all(at).unwrap();
    }
}
