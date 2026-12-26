//! The player's own sounds, cursors, font and textures, put over the extracted
//! `assets/`. The APK and the engine are left as Roblox signed them, and only
//! pictures, sounds and fonts under `content/` are taken: nothing that runs.
//! The file names are Nightcap's (`sound_slots.cc`, `cursor_slots.cc`).
//!
//! The mods folder is the Mac client's too, which reads the files in place of
//! its own (`mac/rust/tonic-load/src/mods.rs`, with the same rules).

use std::path::{Path, PathBuf};

use crate::paths;
use crate::settings::Settings;

/// A file to use in place of an asset, by the asset's name under `assets/`.
pub type Overlay = Vec<(String, PathBuf)>;

/// The setting, and the sounds it replaces.
pub const SOUNDS: [(&str, &[&str]); 8] = [
    ("sound_death", &["uuhhh.mp3", "ouch.ogg", "oof.ogg"]),
    ("sound_jump", &["action_jump.mp3"]),
    ("sound_land", &["action_jump_land.mp3"]),
    ("sound_steps", &["action_footsteps_plastic.mp3"]),
    ("sound_fall", &["action_falling.ogg", "action_falling.mp3"]),
    ("sound_swim", &["action_swim.mp3"]),
    ("sound_get_up", &["action_get_up.mp3"]),
    ("sound_splash", &["impact_water.mp3"]),
];

/// The setting, and the cursor picture it replaces.
pub const CURSORS: [(&str, &str); 3] =
    [("cursor_arrow", "ArrowCursor.png"), ("cursor_far", "ArrowFarCursor.png"), ("cursor_text", "IBeamCursor.png")];

pub const FONT: &str = "custom_font";

/// Where the launcher puts the files the player picked, for both clients.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn picked() -> PathBuf {
    paths::launcher().join("custom")
}

/// The player's own folder, for both clients: `content` in it is laid out as
/// Roblox's is.
pub fn folder() -> PathBuf {
    paths::root().join("mods")
}

/// The files in `folder` that a client will not use, each with why. `android`
/// holds the names of the APK's assets and `mac` is the Mac client's resources
/// folder, for whichever is downloaded.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn unused(folder: &Path, android: Option<&[String]>, mac: Option<&Path>) -> Vec<String> {
    let android: Option<std::collections::HashSet<&str>> = android.map(|names| names.iter().map(String::as_str).collect());
    let mut found = Vec::new();
    for (name, _) in files(folder) {
        let why = if !allowed(&name) {
            "not a picture, sound or font under content, so neither uses it"
        } else {
            let on_android = android.as_ref().map(|names| names.contains(name.as_str()));
            let on_mac = mac.map(|resources| resources.join(&name).is_file());
            match (on_android, on_mac) {
                (Some(false), Some(false)) => "neither Roblox has a file of this name",
                (Some(false), _) => "Roblox on Android has no file of this name",
                (_, Some(false)) => "Roblox on Mac has no file of this name",
                _ => continue,
            }
        };
        found.push(format!("{name}: {why}"));
    }
    found.sort();
    found
}

fn allowed(name: &str) -> bool {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    name.starts_with("content/")
        && ["png", "jpg", "jpeg", "dds", "tex", "ktx", "ogg", "mp3", "wav", "ttf", "otf"].contains(&extension.as_str())
}

/// Text faces only: an emoji or icon font replaced by a text one shows nothing.
pub fn replaceable_font(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("content/fonts/")
        && (lower.ends_with(".ttf") || lower.ends_with(".otf"))
        && !["noto", "emoji", "icon"].iter().any(|w| lower.contains(w))
}

/// Every file under `root`, by its path from there with forward slashes.
fn files(root: &Path) -> Overlay {
    fn walk(root: &Path, at: &Path, found: &mut Overlay) {
        let Ok(entries) = std::fs::read_dir(at) else { return };
        for path in entries.flatten().map(|e| e.path()) {
            if path.is_dir() {
                walk(root, &path, found);
            } else if let Ok(rel) = path.strip_prefix(root) {
                let name = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
                found.push((name, path));
            }
        }
    }
    let mut found = Overlay::new();
    walk(root, root, &mut found);
    found
}

/// Everything to be put over the assets, given the names the APK has. A file
/// picked in the settings wins over the folder's.
pub fn overlay(settings: &Settings, assets: &[String], folder: &Path) -> Overlay {
    let mut found = Overlay::new();
    if !settings.off("custom_assets") {
        found = files(folder);
        found.retain(|(name, _)| allowed(name));
    }
    let mut put = |name: String, file: &str| {
        let file = PathBuf::from(file);
        if file.is_file() {
            found.retain(|(n, _)| *n != name);
            found.push((name, file));
        }
    };
    let font = settings.word(FONT);
    if !font.is_empty() {
        for name in assets.iter().filter(|n| replaceable_font(n)) {
            put(name.clone(), font);
        }
    }
    for (key, names) in SOUNDS {
        for name in names {
            put(format!("content/sounds/{name}"), settings.word(key));
        }
    }
    for (key, name) in CURSORS {
        for dir in ["content/textures/Cursors/KeyboardMouse", "content/textures"] {
            put(format!("{dir}/{name}"), settings.word(key));
        }
    }
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_a_client_cannot_use_are_listed() {
        let at = std::env::temp_dir().join(format!("tonic-unused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let write = |name: &str| {
            let file = at.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"x").unwrap();
        };
        for name in ["both.png", "phone.png", "desk.png", "none.png", "x.lua"] {
            write(&format!("mods/content/{name}"));
        }
        write("mac/content/both.png");
        write("mac/content/desk.png");
        let android = ["content/both.png", "content/phone.png"].map(String::from);
        let found = unused(&at.join("mods"), Some(&android), Some(&at.join("mac")));
        assert_eq!(
            found,
            [
                "content/desk.png: Roblox on Android has no file of this name",
                "content/none.png: neither Roblox has a file of this name",
                "content/phone.png: Roblox on Mac has no file of this name",
                "content/x.lua: not a picture, sound or font under content, so neither uses it",
            ]
        );
        assert_eq!(unused(&at.join("mods"), None, None).len(), 1);
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn only_pictures_sounds_and_fonts_go_over() {
        let at = std::env::temp_dir().join(format!("tonic-mods-{}", std::process::id()));
        for name in ["content/sounds/oof.ogg", "content/x.lua", "ssl/cacert.pem", "content/textures/a.PNG"] {
            let file = at.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"x").unwrap();
        }
        let none = Settings::default();
        let names: Vec<String> = overlay(&none, &[], &at).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["content/sounds/oof.ogg", "content/textures/a.PNG"]);
        let mut font = Settings::default();
        let file = at.join("content/sounds/oof.ogg").display().to_string();
        font.0.insert(FONT.into(), file.into());
        font.0.insert("custom_assets".into(), false.into());
        let assets = ["content/fonts/SourceSans.ttf", "content/fonts/NotoEmoji.ttf", "content/fonts/a.json"]
            .map(String::from);
        let names: Vec<String> = overlay(&font, &assets, &at).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["content/fonts/SourceSans.ttf"]);
        std::fs::remove_dir_all(at).unwrap();
    }
}
