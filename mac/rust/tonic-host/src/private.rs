// SPDX-License-Identifier: GPL-3.0-or-later
//! What the Mac client is told about this PC and the person using it: the same
//! names for everybody, in place of the Windows ones.
//!
//! Its paths are the other half. They come from where Tonic saves, which is
//! under the user's own Windows folder, so while it runs that folder is given a
//! drive letter of its own and everything is reached through that.

use std::path::PathBuf;

/// The user name the Mac client sees.
pub const USER: &str = "Tonic-user";
/// The computer name it sees.
pub const COMPUTER: &str = "Tonic-Mac";

/// The variables that hold the user's or the computer's name.
const NAMES: [(&str, &str); 5] = [
    ("USER", USER),
    ("USERNAME", USER),
    ("LOGNAME", USER),
    ("COMPUTERNAME", COMPUTER),
    ("USERDOMAIN", COMPUTER),
];

/// Variables that are about the Windows account and nothing the client needs.
const ACCOUNT_ONLY: [&str; 8] = [
    "USERPROFILE",
    "HOMEPATH",
    "HOMEDRIVE",
    "APPDATA",
    "LOCALAPPDATA",
    "USERDOMAIN_ROAMINGPROFILE",
    "USERDNSDOMAIN",
    "LOGONSERVER",
];

/// What must not reach the client, lower case with forward slashes: the user's
/// folder, and the user's and the computer's names.
#[derive(Default, Clone)]
pub struct Secrets {
    pub folder: String,
    pub user: String,
    pub computer: String,
}

fn plain(text: &str) -> String {
    text.replace('\\', "/").to_lowercase()
}

impl Secrets {
    pub fn of_environment() -> Self {
        let get = |name| plain(&std::env::var(name).unwrap_or_default());
        Self { folder: get("USERPROFILE"), user: get("USERNAME"), computer: get("COMPUTERNAME") }
    }

    /// Whether the client is not to see this variable.
    pub fn hides(&self, name: &str, value: &str) -> bool {
        let name = name.to_ascii_uppercase();
        // Set by Tonic itself.
        // HOME and the XDG folders are what the client saves to, and already go
        // through the drive letter; hidden, it could save nothing.
        if NAMES.iter().any(|(n, v)| *n == name && *v == value)
            || name == "HOME"
            || name.starts_with("XDG_")
            || name.starts_with("TONIC_")
        {
            return false;
        }
        if ACCOUNT_ONLY.contains(&name.as_str()) || name.starts_with("ONEDRIVE") {
            return true;
        }
        let value = plain(value);
        let has_folder = self.folder.len() > 3
            && (value.contains(&self.folder)
                // The same without its drive, as the client writes paths.
                || self.folder.get(2..).is_some_and(|rooted| rooted.len() > 1 && value.contains(rooted)));
        let is_name = [&self.user, &self.computer].iter().any(|secret| !secret.is_empty() && value == **secret);
        has_folder || is_name
    }
}

#[cfg(windows)]
mod windows {
    use std::ffi::{OsStr, c_int};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    use windows_sys::Win32::Storage::FileSystem::{
        DDD_EXACT_MATCH_ON_REMOVE, DDD_REMOVE_DEFINITION, DefineDosDeviceW, GetLogicalDrives, QueryDosDeviceW,
    };

    use super::{NAMES, Secrets};

    unsafe extern "C" {
        fn _wputenv_s(name: *const u16, value: *const u16) -> c_int;
    }

    fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
        text.as_ref().encode_wide().chain([0]).collect()
    }

    static SECRETS: OnceLock<Secrets> = OnceLock::new();

    pub fn secrets() -> Secrets {
        SECRETS.get().cloned().unwrap_or_default()
    }

    /// Gives this process the shared names, and takes what says who the user is
    /// out of the C runtime's environment, which is what Mac code reads. Windows'
    /// own copy keeps it, for the libraries that need their folders. Call before
    /// other threads start.
    pub fn scrub() {
        let secrets = SECRETS.get_or_init(Secrets::of_environment);
        for (name, value) in NAMES {
            // SAFETY: no other thread yet, and NUL-terminated strings.
            unsafe {
                std::env::set_var(name, value);
                _wputenv_s(wide(name).as_ptr(), wide(value).as_ptr());
            }
        }
        for (name, value) in std::env::vars_os() {
            let (Some(name), Some(value)) = (name.to_str(), value.to_str()) else { continue };
            if !name.is_empty() && !name.starts_with('=') && secrets.hides(name, value) {
                // SAFETY: NUL-terminated strings; an empty value removes it.
                unsafe { _wputenv_s(wide(name).as_ptr(), wide("").as_ptr()) };
            }
        }
    }

    /// What `drive` ("T:") stands for now, if anything.
    fn target(drive: &str) -> Option<String> {
        let mut out = vec![0u16; 4096];
        // SAFETY: a NUL-terminated name and a buffer of the length given.
        let n = unsafe { QueryDosDeviceW(wide(drive).as_ptr(), out.as_mut_ptr(), out.len() as u32) };
        let end = out.iter().take(n as usize).position(|&c| c == 0)?;
        Some(String::from_utf16_lossy(&out[..end]))
    }

    /// A drive letter that stands for `folder`: the one another copy made, or a
    /// free one. It is this Windows sign-in's alone, and gone after it.
    pub fn map(folder: &Path) -> Option<String> {
        let wanted = format!(r"\??\{}", folder.display());
        let letters = "TUVWXYZRSQPONM".chars();
        if let Some(drive) = letters.clone().map(|l| format!("{l}:")).find(|d| {
            target(d).is_some_and(|t| t.eq_ignore_ascii_case(&wanted))
        }) {
            return Some(drive);
        }
        // SAFETY: takes nothing.
        let used = unsafe { GetLogicalDrives() };
        let free = letters.map(|l| (l, format!("{l}:"))).find(|(l, d)| used & (1 << (*l as u32 - 'A' as u32)) == 0 && target(d).is_none())?.1;
        std::fs::create_dir_all(folder).ok()?;
        // SAFETY: NUL-terminated strings.
        let made = unsafe { DefineDosDeviceW(0, wide(&free).as_ptr(), wide(folder).as_ptr()) };
        (made != 0 && PathBuf::from(format!("{free}\\")).is_dir()).then_some(free)
    }

    /// Takes away a letter `map` gave for `folder`.
    pub fn unmap(drive: &str, folder: &Path) {
        // SAFETY: NUL-terminated strings.
        unsafe {
            DefineDosDeviceW(
                DDD_REMOVE_DEFINITION | DDD_EXACT_MATCH_ON_REMOVE,
                wide(drive).as_ptr(),
                wide(folder).as_ptr(),
            )
        };
    }
}

#[cfg(windows)]
pub use windows::{map, scrub, secrets, unmap};

/// `%LOCALAPPDATA%\Tonic`, or the drive letter standing for it in this run.
pub fn tonic_root() -> Option<PathBuf> {
    if let Some(mapped) = std::env::var_os("TONIC_ROOT") {
        return Some(PathBuf::from(mapped));
    }
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Tonic"))
}

#[cfg(test)]
mod tests {
    use super::{Secrets, USER};

    #[test]
    fn what_says_who_the_user_is_is_hidden() {
        let s = Secrets { folder: "c:/users/sam".into(), user: "sam".into(), computer: "desk".into() };
        assert!(s.hides("USERPROFILE", r"C:\Users\Sam"));
        assert!(s.hides("TEMP", r"C:\Users\Sam\AppData\Local\Temp"));
        assert!(s.hides("SOMETHING", "/Users/Sam/x"));
        assert!(s.hides("OTHER", "DESK"));
        assert!(s.hides("LOCALAPPDATA", r"D:\elsewhere"));
        assert!(!s.hides("USERNAME", USER));
        assert!(!s.hides("HOME", "/accounts/1/mac/home"));
        assert!(!s.hides("NUMBER_OF_PROCESSORS", "32"));
        assert!(!s.hides("WINDIR", r"C:\Windows"));
    }
}
