// SPDX-License-Identifier: GPL-3.0-or-later
//! Keeps a game process away from the rest of the PC, in case somebody takes
//! it over through a hole in Roblox.
//!
//! - The game runs in a Windows AppContainer. It reaches the folders it is
//!   handed here and the internet, and none of the person's other files,
//!   browser data or startup folder. Whatever it starts is in the box too.
//! - Before it plays, it gives up starting programs at all.
//!
//! The program outside the box stays, and does the few things the game can no
//! longer do for itself (see [`Note`] and [`effects`]). It takes nothing from
//! the game on trust.
//!
//! What this does not do: the sign-in the game is using is in its memory, so
//! code running inside the game can still read it.

#![allow(unsafe_code, clippy::undocumented_unsafe_blocks)]

use std::path::{Component, Path, PathBuf};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{block_new_programs, inside, report_walls, run, send, Outside, Sandboxed};

/// A folder or file the game may use.
pub struct Grant {
    pub path: PathBuf,
    /// Otherwise it may only be read and run.
    pub write: bool,
}

impl Grant {
    pub fn read(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), write: false }
    }

    pub fn write(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), write: true }
    }
}

/// Where a person keeps DLLs they inject, so that the game can still load them:
/// `Tonic\hooks`, and each folder named on a line of `Tonic\hooks\folders.txt`.
/// The game may read these and never change them. Other programs can inject and
/// read or write the game's memory as ever; what they put in runs in the box.
pub fn hooks(tonic: &Path) -> Vec<Grant> {
    let own = tonic.join("hooks");
    let _ = std::fs::create_dir_all(&own);
    let list = std::fs::read_to_string(own.join("folders.txt")).unwrap_or_default();
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    let mut grants = vec![Grant::read(own)];
    for line in list.lines().map(|l| l.trim().trim_matches('"')).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let folder = PathBuf::from(line);
        if too_wide(&folder, &home, tonic) {
            println!("[tonic] sandbox: not opened to hooks, as it holds too much of yours: {line}");
        } else {
            grants.push(Grant::read(folder));
        }
    }
    grants
}

/// Whether opening `folder` to the game would undo the box: a whole drive, the
/// person's folder or one above it, all of `AppData`, or Tonic's own.
fn too_wide(folder: &Path, home: &Path, tonic: &Path) -> bool {
    // As Windows compares them.
    let plain = |p: &Path| PathBuf::from(p.to_string_lossy().replace('\\', "/").to_lowercase());
    let (folder, home, tonic) = (plain(folder), plain(home), plain(tonic));
    let below = folder.components().filter(|c| matches!(c, Component::Normal(n) if !n.to_string_lossy().ends_with(':')));
    let climbs = folder.components().any(|c| c == Component::ParentDir);
    let whole = below.count() == 0 || (!home.as_os_str().is_empty() && home.starts_with(&folder));
    let app_data = ["appdata", "appdata/local", "appdata/roaming"].iter().any(|p| folder == home.join(p));
    climbs || whole || app_data || tonic.starts_with(&folder) || folder.starts_with(&tonic)
}

/// Whether games run in the box. `TONIC_SANDBOX=0`, set before Tonic starts,
/// turns it off to compare.
pub fn wanted() -> bool {
    std::env::var_os("TONIC_SANDBOX").is_none_or(|v| v != "0")
}

/// What the game asks of the program outside.
#[derive(Debug, PartialEq)]
pub enum Note {
    /// Open a web address in the person's browser.
    Browse(String),
    /// Discord's line: the place and server being played.
    Playing { place: i64, server: String },
    /// Discord's line: in the menus.
    Menus,
    /// Keep the pointer still while the camera turns, or let it go: Windows
    /// lets nothing in the box do either.
    Pointer(Hold),
}

/// Where the game wants the pointer. It names no place on the screen, so it
/// cannot put the pointer anywhere but on its own window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    Free,
    /// Where it is now.
    Here,
    /// The middle of the window, for shift lock and first person.
    Centre,
}

impl Note {
    pub fn line(&self) -> String {
        match self {
            Self::Browse(url) => format!("browse\t{url}"),
            Self::Playing { place, server } => format!("playing\t{place}\t{server}"),
            Self::Menus => "menus".to_owned(),
            Self::Pointer(Hold::Free) => "free".to_owned(),
            Self::Pointer(Hold::Here) => "hold".to_owned(),
            Self::Pointer(Hold::Centre) => "centre".to_owned(),
        }
    }

    /// `None` for anything that is not exactly one of these.
    pub fn read(line: &str) -> Option<Self> {
        let parts: Vec<&str> = line.split('\t').collect();
        match parts[..] {
            ["browse", url] if is_web_address(url) => Some(Self::Browse(url.to_owned())),
            ["playing", place, server] => {
                let fine = server.len() <= 64 && server.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
                Some(Self::Playing { place: place.parse().ok().filter(|_| fine)?, server: server.to_owned() })
            }
            ["menus"] => Some(Self::Menus),
            ["free"] => Some(Self::Pointer(Hold::Free)),
            ["hold"] => Some(Self::Pointer(Hold::Here)),
            ["centre"] => Some(Self::Pointer(Hold::Centre)),
            _ => None,
        }
    }
}

/// An `http` or `https` address with nothing in it but what an address holds.
pub fn is_web_address(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() <= 2048
        && url.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\' | b'<' | b'>'))
}

/// Whether an address is Roblox's own, which opens without asking.
pub fn is_roblox_address(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.strip_suffix(":443").unwrap_or(host).to_ascii_lowercase();
    !host.contains(['@', ':', '%']) && (host == "roblox.com" || host.ends_with(".roblox.com"))
}

/// Whether the game may ask the downloader of effect packs for this.
pub fn is_effects_request(args: &[&str]) -> bool {
    let name = |n: &&str| {
        !n.is_empty() && n.len() <= 128 && !n.contains(['"', '\\', '/']) && !n.chars().any(char::is_control) && *n != ".."
    };
    match args {
        ["list"] => true,
        ["get" | "remove", names @ ..] => !names.is_empty() && names.len() <= 200 && names.iter().all(name),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_taken_only_as_written() {
        for note in [
            Note::Browse("https://www.roblox.com/games/1".into()),
            Note::Playing { place: 1818, server: "ab-12".into() },
            Note::Menus,
            Note::Pointer(Hold::Free),
            Note::Pointer(Hold::Here),
            Note::Pointer(Hold::Centre),
        ] {
            assert_eq!(Note::read(&note.line()), Some(note));
        }
        for line in [
            "browse\tfile:///C:/Windows/System32/calc.exe",
            "browse\tC:\\x.exe",
            "browse\thttps://a.example/\" --flag",
            "browse\thttps://a.example/\tmore",
            "playing\tx\t",
            "playing\t1\t..\\..",
            "run\tcmd",
            "",
        ] {
            assert_eq!(Note::read(line), None, "{line}");
        }
    }

    #[test]
    fn only_robloxs_own_addresses_open_unasked() {
        assert!(is_roblox_address("https://roblox.com/x"));
        assert!(is_roblox_address("https://www.roblox.com:443/x?y=1"));
        for no in [
            "http://www.roblox.com/",
            "https://notroblox.com/",
            "https://roblox.com.example.org/",
            "https://roblox.com@example.org/",
            "https://example.org/?https://roblox.com",
        ] {
            assert!(!is_roblox_address(no), "{no}");
        }
    }

    #[test]
    fn a_hook_folder_may_not_be_most_of_the_pc() {
        let (home, tonic) = (Path::new("C:/Users/sam"), Path::new("C:/Users/sam/AppData/Local/Tonic"));
        for no in ["C:/", "/", "C:/Users", "C:/Users/Sam", "C:/Users/sam/AppData/Local", "C:/Users/sam/AppData/Local/Tonic/accounts", "C:/tools/../Users"] {
            assert!(too_wide(Path::new(no), home, tonic), "{no}");
        }
        for yes in ["C:/tools/hooks", "C:/Users/sam/Desktop/overlay", "D:/dlls"] {
            assert!(!too_wide(Path::new(yes), home, tonic), "{yes}");
        }
    }

    #[test]
    fn the_downloader_takes_only_pack_names() {
        assert!(is_effects_request(&["list"]));
        assert!(is_effects_request(&["get", "Standard effects", "qUINT by Marty McFly"]));
        for no in [&["get"][..], &["get", ".."], &["remove", "a\\b"], &["remove", "a/b"], &["run", "x"], &["list", "x"]] {
            assert!(!is_effects_request(no), "{no:?}");
        }
    }
}
