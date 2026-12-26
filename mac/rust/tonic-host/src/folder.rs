// SPDX-License-Identifier: GPL-3.0-or-later
//! Everything the client and its settings save lives in
//! `%LOCALAPPDATA%\Tonic\mac`, beside the other parts of Tonic. Nightcap's
//! C++ finds its folders through the XDG variables, so pointing those there
//! moves it along without changing upstream code.

use std::path::{Path, PathBuf};

/// A Windows path as Mac code must see it: from a slash, forward slashes, no
/// drive. Mac code takes anything else to be relative. Windows reads such a
/// path on the current drive, so the program keeps that drive current.
pub fn guest_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    match text.as_bytes() {
        [drive, b':', b'/', ..] if drive.is_ascii_alphabetic() => text[2..].to_string(),
        _ => text,
    }
}

pub struct Folder {
    /// The folder holding the running program.
    pub root: PathBuf,
    /// What every account shares, the client and the settings:
    /// `TONIC_MAC_DATA`, or else `%LOCALAPPDATA%\Tonic\mac`, or `data` beside
    /// the program where there is no such place.
    pub data: PathBuf,
    /// What one account keeps, its sign-in and Roblox's saved files:
    /// `%LOCALAPPDATA%\Tonic\accounts\<n>\mac`.
    pub account: PathBuf,
}

/// The highest account number, as the launcher has it.
pub const ACCOUNTS: u32 = 8;

/// The account `TONIC_ACCOUNT` asks for.
pub fn asked_account() -> Option<u32> {
    std::env::var("TONIC_ACCOUNT").ok()?.parse().ok().filter(|n| (1..=ACCOUNTS).contains(n))
}

/// Where everything is saved, going by `TONIC_MAC_DATA` and Tonic's folder
/// (`%LOCALAPPDATA%\Tonic`, or the drive letter standing for it).
struct Places {
    asked: Option<PathBuf>,
    local: Option<PathBuf>,
}

impl Places {
    fn of_environment() -> Self {
        let get = |name| std::env::var_os(name).map(PathBuf::from);
        let asked = get("TONIC_MAC_DATA").map(|p| std::path::absolute(&p).unwrap_or(p));
        Self { asked, local: crate::private::tonic_root() }
    }

    fn data(&self, root: &Path) -> PathBuf {
        match (&self.asked, &self.local) {
            (Some(asked), _) => asked.clone(),
            (None, Some(local)) => local.join("mac"),
            (None, None) => root.join("data"),
        }
    }

    fn account(&self, root: &Path, n: u32) -> PathBuf {
        match (&self.asked, &self.local) {
            (None, Some(local)) => local.join("accounts").join(n.to_string()).join("mac"),
            // Kept together with the rest, the first account at the top.
            _ if n == 1 => self.data(root),
            _ => self.data(root).join("accounts").join(n.to_string()),
        }
    }
}

/// Holds `account` for as long as the file is open, so that two copies never
/// write the same one. `None` when another copy has it.
fn claim(account: &Path) -> Option<std::fs::File> {
    std::fs::create_dir_all(account).ok()?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    options.open(account.join("running.lock")).ok()
}

/// The first of `wanted` that no other copy has, and the hold on it.
pub fn hold(wanted: &[u32]) -> Option<(u32, std::fs::File)> {
    let places = Places::of_environment();
    let root = program_folder().ok()?;
    wanted.iter().find_map(|&n| Some((n, claim(&places.account(&root, n))?)))
}

fn program_folder() -> std::io::Result<PathBuf> {
    Ok(std::env::current_exe()?.parent().map(Path::to_path_buf).unwrap_or_default())
}

/// Rename, unless there is nothing to move or something is already there.
fn move_to(from: &Path, to: &Path) {
    if !from.exists() || to.exists() {
        return;
    }
    let moved = to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::rename(from, to));
    if let Err(e) = moved {
        println!("[tonic] could not move {} to {}: {e}", from.display(), to.display());
    }
}

/// What builds before kept in `data` itself, moved to where the first account
/// keeps it now. The settings stay.
fn split_account(data: &Path, account: &Path) {
    if data == account {
        return;
    }
    for name in ["home", "share", "state", "cache"] {
        move_to(&data.join(name), &account.join(name));
    }
    // The Mac's own files, under the name they have now.
    move_to(&data.join("mac"), &account.join("system"));
    move_to(&data.join("system"), &account.join("system"));
    // Nightcap's own folders sit among the settings.
    for entry in std::fs::read_dir(data.join("config")).into_iter().flatten().flatten() {
        if entry.file_name() != "settings.json" {
            move_to(&entry.path(), &account.join("config").join(entry.file_name()));
        }
    }
}

/// Left in an account's folder when it signed out: the next start empties it.
const WIPE: &str = "wipe";

impl Folder {
    /// Marks the account to be emptied before it is next used.
    pub fn wipe_later(&self) -> std::io::Result<()> {
        std::fs::write(self.account.join(WIPE), b"signed out")
    }

    /// Removes what an account that signed out left: sign-in, cookies, web page
    /// data and the client's own files, so that whoever signs in next starts
    /// with none of it. Settings and mods are shared and stay. Call while
    /// holding the account and before anything opens its files.
    pub fn wipe_if_signed_out(&self) -> std::io::Result<bool> {
        let marker = self.account.join(WIPE);
        // Where the account is the shared folder, settings would go with it.
        if !marker.exists() || self.account == self.data {
            return Ok(false);
        }
        for name in ["home", "share", "state", "cache", "config", "system"] {
            match std::fs::remove_dir_all(self.account.join(name)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        std::fs::remove_file(marker)?;
        Ok(true)
    }

    /// For the account `TONIC_ACCOUNT` names, or the first.
    pub fn of_program() -> std::io::Result<Self> {
        let root = program_folder()?;
        let places = Places::of_environment();
        let data = places.data(&root);
        let account = places.account(&root, asked_account().unwrap_or(1));
        Ok(Self { root, data, account })
    }

    /// Takes over what builds before saved, so that the sign-in, the settings
    /// and the client come along: `data` beside the program, then what is one
    /// account's out of the shared folder. It waits while the account is running.
    pub fn adopt_old(&self) {
        let old = self.root.join("data");
        if old != self.data {
            move_to(&old, &self.data);
        }
        let first = Places::of_environment().account(&self.root, 1);
        if !first.join("running.lock").exists() || claim(&first).is_some() {
            split_account(&self.data, &first);
        }
    }

    /// Whether a copy is running as an account other than this one.
    pub fn others_running(&self) -> bool {
        let places = Places::of_environment();
        (1..=ACCOUNTS)
            .map(|n| places.account(&self.root, n))
            .filter(|other| *other != self.account)
            .any(|other| other.join("running.lock").exists() && claim(&other).is_none())
    }

    /// Downloaded Roblox clients, one folder per version.
    pub fn clients(&self) -> PathBuf {
        self.data.join("client")
    }

    /// The variables Nightcap reads, with the folder each one should name.
    pub fn variables(&self) -> [(&'static str, PathBuf); 5] {
        let data = &self.account;
        [
            ("HOME", data.join("home")),
            ("XDG_CONFIG_HOME", data.join("config")),
            ("XDG_DATA_HOME", data.join("share")),
            ("XDG_STATE_HOME", data.join("state")),
            ("XDG_CACHE_HOME", data.join("cache")),
        ]
    }

    /// Creates the folders and sets the variables. Call before other threads
    /// start.
    #[cfg(windows)]
    pub fn apply(&self) -> std::io::Result<()> {
        use std::ffi::c_int;
        use std::os::windows::ffi::OsStrExt;

        // The C runtime keeps its own copy of the environment, which is what
        // the C++ reads; setting only the Win32 one would be missed.
        unsafe extern "C" {
            fn _wputenv_s(name: *const u16, value: *const u16) -> c_int;
        }
        let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
        for (name, path) in self.variables() {
            std::fs::create_dir_all(&path)?;
            let failed = unsafe { _wputenv_s(wide(name.as_ref()).as_ptr(), wide(guest_path(&path).as_ref()).as_ptr()) };
            if failed != 0 {
                return Err(std::io::Error::other(format!("could not set {name}")));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Folder, Places, guest_path, split_account};
    use std::path::{Path, PathBuf};

    #[test]
    fn saved_things_go_to_the_local_folder() {
        let root = Path::new("/program");
        let places = Places { asked: None, local: Some(PathBuf::from("/local").join("Tonic")) };
        let tonic = PathBuf::from("/local").join("Tonic");
        assert_eq!(places.data(root), tonic.join("mac"));
        assert_eq!(places.account(root, 2), tonic.join("accounts").join("2").join("mac"));
        let places = Places { asked: Some("/asked".into()), local: Some("/local".into()) };
        assert_eq!(places.account(root, 1), PathBuf::from("/asked"));
        assert_eq!(places.account(root, 3), PathBuf::from("/asked").join("accounts").join("3"));
        let places = Places { asked: None, local: None };
        assert_eq!(places.data(root), root.join("data"));
    }

    #[test]
    fn the_first_account_takes_what_was_saved_before() {
        let at = std::env::temp_dir().join(format!("tonic-mac-split-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let (data, account) = (at.join("mac"), at.join("accounts/1/mac"));
        for file in ["home/save", "share/secret", "mac/tmp", "config/settings.json", "config/nightcap/a", "client/game"] {
            std::fs::create_dir_all(data.join(file).parent().unwrap()).unwrap();
            std::fs::write(data.join(file), file).unwrap();
        }
        split_account(&data, &account);
        split_account(&data, &account);
        for file in ["home/save", "share/secret", "system/tmp", "config/nightcap/a"] {
            assert!(account.join(file).is_file(), "{file}");
        }
        assert!(data.join("config/settings.json").is_file() && data.join("client/game").is_file());
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn an_account_that_signed_out_is_emptied_and_settings_stay() {
        let root = std::env::temp_dir().join(format!("tonic-wipe-{}", std::process::id()));
        let folder = Folder { root: root.clone(), data: root.join("mac"), account: root.join("accounts/2/mac") };
        for file in ["mac/config/settings.json", "accounts/2/mac/share/secret", "accounts/2/mac/home/id"] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), "x").unwrap();
        }
        assert!(!folder.wipe_if_signed_out().unwrap());
        assert!(folder.account.join("share/secret").exists());
        folder.wipe_later().unwrap();
        assert!(folder.wipe_if_signed_out().unwrap());
        assert!(!folder.account.join("share").exists() && !folder.account.join("home").exists());
        assert!(root.join("mac/config/settings.json").exists());
        assert!(!folder.wipe_if_signed_out().unwrap());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn mac_code_sees_paths_without_a_drive() {
        assert_eq!(guest_path(Path::new(r"D:\a\Tonic\data")), "/a/Tonic/data");
        assert_eq!(guest_path(Path::new("/tmp/x")), "/tmp/x");
        assert_eq!(guest_path(Path::new("data")), "data");
    }
}
