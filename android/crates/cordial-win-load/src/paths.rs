//! What a guest path names. The engine is given directories under [`ROOT`],
//! and only paths there reach the host's disk, inside the data directory. A
//! few files Linux would have are made up. Everything else does not exist.

use std::path::PathBuf;
use std::sync::OnceLock;

/// The guest's name for the data directory.
pub const ROOT: &str = "/cordialwin";

/// Where Tonic keeps everything: `%LOCALAPPDATA%\Tonic`, or a temporary
/// folder where there is no such place. Each part has a folder of its own in
/// it: `android`, `mac`, `fizz` and `launcher`; `accounts` has what each
/// account keeps in either client, and `mods` the player's files for both.
pub fn root() -> PathBuf {
    local().join("Tonic")
}

/// The Android client's folder.
pub fn base() -> PathBuf {
    root().join("android")
}

/// The shader add-on's folder.
pub fn fizz() -> PathBuf {
    root().join("fizz")
}

/// The Mac client's folder, which the Mac program looks after.
pub fn mac() -> PathBuf {
    root().join("mac")
}

/// The launcher's own settings and web view.
pub fn launcher() -> PathBuf {
    root().join("launcher")
}

fn local() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from)
}

/// Where account `n` keeps its own things in the Android client: its sign-in,
/// web view and Roblox's saved files.
pub fn account_dir(n: u32) -> PathBuf {
    account(&root(), n).join("android")
}

/// The same for the Mac client, which the Mac program looks after.
pub fn mac_account_dir(n: u32) -> PathBuf {
    account(&root(), n).join("mac")
}

fn account(root: &std::path::Path, n: u32) -> PathBuf {
    root.join("accounts").join(n.max(1).to_string())
}

/// The account folder of this process: what [`account_dir`] it was started for.
pub fn own_dir() -> PathBuf {
    let dir = std::env::var_os("CORDIAL_WIN_DATA").map_or_else(|| account_dir(1), PathBuf::from);
    std::path::absolute(&dir).unwrap_or(dir)
}

/// Holds an account for as long as the file is open, so that two copies never
/// write the same one. `None` when another copy has it.
pub fn claim(dir: &std::path::Path) -> Option<std::fs::File> {
    std::fs::create_dir_all(dir).ok()?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    options.open(dir.join("running.lock")).ok()
}

/// Left in an account's folder when it signed out: the next start empties it.
const WIPE: &str = "wipe";

/// Marks `dir` to be emptied before it is next used.
pub fn wipe_later(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::write(dir.join(WIPE), b"signed out")
}

/// Removes what one account's client saved in `dir`: sign-in, cookies, web page
/// data and the client's own files. Settings and mods are shared and stay.
pub fn wipe(dir: &std::path::Path, folders: &[&str]) -> std::io::Result<()> {
    for name in folders {
        match std::fs::remove_dir_all(dir.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    match std::fs::remove_file(dir.join(WIPE)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// What [`wipe`] takes from an Android account.
pub const ANDROID_ACCOUNT: [&str; 3] = ["data", "account", "webview"];
/// And from a Mac one, as the Mac program lays it out.
pub const MAC_ACCOUNT: [&str; 6] = ["home", "share", "state", "cache", "config", "system"];

/// Empties the Android account in `dir` if it signed out. Call while holding
/// it and before anything opens its files.
pub fn wipe_if_signed_out(dir: &std::path::Path) -> std::io::Result<bool> {
    let marked = dir.join(WIPE).exists();
    if marked {
        wipe(dir, &ANDROID_ACCOUNT)?;
    }
    Ok(marked)
}

/// Whether a running copy holds `dir`. Asking makes no folder.
pub fn held(dir: &std::path::Path) -> bool {
    dir.join("running.lock").exists() && claim(dir).is_none()
}

/// Take over the folder of the name before, so that the sign-in, the settings
/// and the downloaded Roblox come along.
pub fn adopt_old() {
    adopt(&local().join("CordialWin"), &root());
    sort(&root());
    split_accounts(&root());
}

/// What the Android client kept in [`root`] before each part had its own folder.
const UNSORTED: [&str; 8] = ["config", "roblox", "data", "profiles", "logs", "custom", "webview", "account"];

/// Move an unsorted [`root`] into the folders of today. It waits while a copy
/// from before is still running.
fn sort(root: &std::path::Path) {
    let accounts = std::fs::read_dir(root.join("profiles")).into_iter().flatten().flatten().map(|e| e.path());
    let held: Option<Vec<_>> = std::iter::once(root.to_path_buf())
        .chain(accounts)
        .filter(|dir| dir.join("running.lock").exists())
        .map(|dir| claim(&dir))
        .collect();
    if held.is_none() {
        return;
    }
    drop(held);
    let android = root.join("android");
    let moves = UNSORTED
        .iter()
        .map(|name| (root.join(name), android.join(name)))
        .chain([(root.join("shaders"), root.join("fizz")), (root.join("launcher-view"), root.join("launcher/view"))]);
    for (from, to) in moves {
        if !move_to(&from, &to) {
            continue;
        }
        // Saved files name one another by their full path.
        if to.is_dir() {
            let under = if to.ends_with("roblox") {
                vec![to.join("installed.txt"), to.join("previous.txt")]
            } else if to.ends_with("config") {
                vec![to.join("settings.json")]
            } else if to.ends_with("fizz") {
                files(&to.join("config"))
            } else {
                Vec::new()
            };
            // The settings name picked files, and those live in `custom`.
            let (old, new) = if to.ends_with("config") {
                (root.join("custom"), android.join("custom"))
            } else {
                (from.clone(), to.clone())
            };
            for file in under {
                rename_in(&file, &old, &new);
            }
        }
    }
    let _ = std::fs::remove_file(root.join("running.lock"));
}

/// Move what each account keeps out of the Android client's folder, where the
/// first had its things at the top and the others in `profiles`, into
/// `accounts`. It waits while a copy from before is still running.
fn split_accounts(root: &std::path::Path) {
    let android = root.join("android");
    let profiles = android.join("profiles");
    let old: Vec<(u32, PathBuf)> = std::fs::read_dir(&profiles)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().to_str()?.parse().ok().filter(|n| *n > 1)?, e.path())))
        .collect();
    if held(&android) || old.iter().any(|(_, dir)| held(dir)) {
        return;
    }
    // Both clients' mods are in one folder.
    move_to(&android.join("mods"), &root.join("mods"));
    let first = account(root, 1).join("android");
    for name in ["data", "account", "webview"] {
        move_to(&android.join(name), &first.join(name));
    }
    let _ = std::fs::remove_file(android.join("running.lock"));
    for (n, dir) in old {
        let to = account(root, n).join("android");
        // All of the old folder was Roblox's saved files, but for these.
        if !move_to(&dir, &to.join("data")) {
            continue;
        }
        for name in ["account", "webview"] {
            move_to(&to.join("data").join(name), &to.join(name));
        }
        let _ = std::fs::remove_file(to.join("data").join("running.lock"));
    }
    let _ = std::fs::remove_dir(profiles);
}

/// Rename, unless there is nothing to move or something is already there.
fn move_to(from: &std::path::Path, to: &std::path::Path) -> bool {
    if !from.exists() || to.exists() {
        return false;
    }
    let moved = to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::rename(from, to));
    if let Err(e) = &moved {
        println!("could not move {} to {}: {e}", from.display(), to.display());
    }
    moved.is_ok()
}

/// Every file at any depth under `dir`.
fn files(dir: &std::path::Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    entries.flat_map(|p| if p.is_dir() { files(&p) } else { vec![p] }).collect()
}

/// Write `new` wherever the text of `file` names the folder `old`, however its
/// slashes are written: plain, forward, or escaped as in JSON.
fn rename_in(file: &std::path::Path, old: &std::path::Path, new: &std::path::Path) {
    let Ok(mut text) = std::fs::read_to_string(file) else { return };
    let (old, new) = (old.display().to_string(), new.display().to_string());
    let styles: [fn(&str) -> String; 3] =
        [|p| p.to_owned(), |p| p.replace('\\', "/"), |p| p.replace('\\', "\\\\")];
    let before = text.clone();
    // `old` is never part of `new`, so a second look finds nothing done twice.
    for style in styles {
        text = text.replace(&style(&old), &style(&new));
    }
    if text != before {
        let _ = std::fs::write(file, text);
    }
}

fn adopt(old: &std::path::Path, new: &std::path::Path) {
    if new.exists() || !old.is_dir() || std::fs::rename(old, new).is_err() {
        return;
    }
    // The records of what was downloaded name files by their full path.
    let (from, to) = (old.display().to_string(), new.display().to_string());
    for record in ["installed.txt", "previous.txt"] {
        let file = new.join("roblox").join(record);
        if let Ok(text) = std::fs::read_to_string(&file) {
            let _ = std::fs::write(&file, text.replace(&from, &to));
        }
    }
}

/// Where [`ROOT`] is on the host: `data` in [`own_dir`].
pub fn data() -> &'static PathBuf {
    static DATA: OnceLock<PathBuf> = OnceLock::new();
    DATA.get_or_init(|| {
        // Absolute already, so it stays put when the working directory changes.
        let data = own_dir().join("data");
        // The guest's root exists before it looks; a failure shows at its first use.
        let _ = std::fs::create_dir_all(&data);
        data
    })
}

/// The host path behind a guest path, or `None` for one outside [`ROOT`].
/// Relative paths start at [`ROOT`], and `..` cannot climb out of it.
pub fn host(guest: &str) -> Option<PathBuf> {
    let absolute = if guest.starts_with('/') { guest.to_owned() } else { format!("{ROOT}/{guest}") };
    let mut parts: Vec<&str> = Vec::new();
    for p in absolute.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            // A backslash or a colon would mean something to Windows that it
            // did not mean to the guest.
            p if p.contains(['\\', ':']) => return None,
            p => parts.push(p),
        }
    }
    let mut parts = parts.into_iter();
    if parts.next() != Some(ROOT.trim_start_matches('/')) {
        return None;
    }
    Some(parts.fold(data().clone(), |d, p| d.join(p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signed_out_account_is_emptied_once() {
        let dir = std::env::temp_dir().join(format!("tonic-out-{}", std::process::id()));
        for name in ["data/appData", "account", "webview"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        assert!(!wipe_if_signed_out(&dir).unwrap());
        wipe_later(&dir).unwrap();
        assert!(wipe_if_signed_out(&dir).unwrap());
        assert!(ANDROID_ACCOUNT.iter().all(|name| !dir.join(name).exists()));
        assert!(!wipe_if_signed_out(&dir).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_old_folder_comes_along() {
        let at = std::env::temp_dir().join(format!("tonic-adopt-{}", std::process::id()));
        let (old, new) = (at.join("CordialWin"), at.join("Tonic"));
        std::fs::create_dir_all(old.join("roblox")).unwrap();
        std::fs::write(old.join("roblox/installed.txt"), format!("{}/roblox/lib\n", old.display())).unwrap();
        adopt(&old, &new);
        let record = std::fs::read_to_string(new.join("roblox/installed.txt")).unwrap();
        assert_eq!(record, format!("{}/roblox/lib\n", new.display()));
        assert!(!old.exists());
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn an_unsorted_folder_is_sorted_once() {
        let root = std::env::temp_dir().join(format!("tonic-sort-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: String| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
        let old = |name: &str| root.join(name).display().to_string();
        write("roblox/installed.txt", format!("{}/lib", old("roblox")));
        write("config/settings.json", format!("{{\"background\":\"{}/background.png\"}}", old("custom")));
        write("shaders/config/VKIntox/VKIntox.conf", format!("path = {}/layer", old("shaders")));
        write("profiles/2/account", "two".into());
        write("account", "one".into());
        sort(&root);
        sort(&root);
        let android = root.join("android");
        assert_eq!(read("android/roblox/installed.txt"), format!("{}/lib", android.join("roblox").display()));
        assert!(read("android/config/settings.json").contains(&format!("{}/background.png", android.join("custom").display())));
        assert_eq!(read("fizz/config/VKIntox/VKIntox.conf"), format!("path = {}/layer", old("fizz")));
        assert_eq!(read("android/profiles/2/account"), "two");
        assert_eq!(read("android/account"), "one");
        assert!(!root.join("roblox").exists() && !root.join("shaders").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn each_account_gets_its_own_folder() {
        let root = std::env::temp_dir().join(format!("tonic-accounts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
        write("android/data/files/save", "one's");
        write("android/account/identity", "one");
        write("android/mods/content/a.png", "mine");
        write("android/profiles/3/files/save", "three's");
        write("android/profiles/3/account/identity", "three");
        split_accounts(&root);
        split_accounts(&root);
        assert_eq!(read("accounts/1/android/data/files/save"), "one's");
        assert_eq!(read("accounts/1/android/account/identity"), "one");
        assert_eq!(read("accounts/3/android/data/files/save"), "three's");
        assert_eq!(read("accounts/3/android/account/identity"), "three");
        // Mods are every account's, and both clients'.
        assert_eq!(read("mods/content/a.png"), "mine");
        assert!(!root.join("android/profiles").exists() && !root.join("android/data").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn nothing_outside_the_root_is_reached() {
        assert!(host("/etc/passwd").is_none());
        assert!(host("/cordialwin/../etc/passwd").is_none());
        assert!(host("/cordialwin/a\\..\\..\\b").is_none());
        assert!(host("/cordialwin/C:/windows").is_none());
        assert_eq!(host("/cordialwin/a/./b/../c"), Some(data().join("a").join("c")));
        assert_eq!(host("files/x"), Some(data().join("files").join("x")));
    }
}
