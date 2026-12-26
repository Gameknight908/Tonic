// SPDX-License-Identifier: GPL-3.0-or-later
//! The player's own pictures, sounds and fonts, read in place of the client's.
//! Tonic keeps them in `%LOCALAPPDATA%\Tonic\mods` for both its clients, with
//! `content` laid out as Roblox's is. The client's own files are left as Roblox
//! made them. The font, cursors and sounds picked in the launcher go over both,
//! also shared. The rules are those of the Android client's `mods.rs`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::{Map, Value};

/// Pictures, sounds and fonts: nothing that runs.
const TAKEN: [&str; 11] = ["png", "jpg", "jpeg", "dds", "tex", "ktx", "ogg", "mp3", "wav", "ttf", "otf"];

/// The setting, and the sounds it replaces.
const SOUNDS: [(&str, &[&str]); 8] = [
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
const CURSORS: [(&str, &str); 3] =
    [("cursor_arrow", "ArrowCursor.png"), ("cursor_far", "ArrowFarCursor.png"), ("cursor_text", "IBeamCursor.png")];

struct Mods {
    /// The client's own `content`, as [`plain`] writes it, in small letters.
    theirs: String,
    /// The player's folder, where it is used.
    own: Option<PathBuf>,
    /// The files picked in the launcher, by name under `content` in small
    /// letters. They win over the folder's.
    picked: HashMap<String, PathBuf>,
}

/// A path with forward slashes, no drive and no `.` or `..` left in it.
fn plain(path: &str) -> String {
    let path = path.replace('\\', "/");
    let path = match path.as_bytes() {
        [drive, b':', ..] if drive.is_ascii_alphabetic() => &path[2..],
        _ => &path,
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            part => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}

/// What the launcher saved for both clients.
pub fn launchers(tonic: &Path) -> Map<String, Value> {
    let saved = std::fs::read(tonic.join("launcher").join("settings.json")).ok();
    saved.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The launcher saves a copy of a picked file with its whole path. Read it by
/// way of `tonic`, which may be a drive letter standing for Tonic's folder.
fn saved_at(tonic: &Path, path: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    let file = match parts[..] {
        [.., of @ ("launcher" | "android"), "custom", name] => tonic.join(of).join("custom").join(name),
        _ => PathBuf::from(path),
    };
    (!path.is_empty() && file.is_file()).then_some(file)
}

/// Text faces only: an emoji or icon font replaced by a text one shows nothing.
fn replaceable_font(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (lower.ends_with(".ttf") || lower.ends_with(".otf")) && !["noto", "emoji", "icon"].iter().any(|w| lower.contains(w))
}

fn picked(settings: &Map<String, Value>, tonic: &Path, content: &Path) -> HashMap<String, PathBuf> {
    let file = |key: &str| saved_at(tonic, settings.get(key).and_then(Value::as_str).unwrap_or(""));
    let mut found = HashMap::new();
    let mut put = |name: String, file: &Path| drop(found.insert(name.to_ascii_lowercase(), file.to_path_buf()));
    if let Some(font) = file("custom_font") {
        for entry in std::fs::read_dir(content.join("fonts")).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if replaceable_font(&name) {
                put(format!("fonts/{name}"), &font);
            }
        }
    }
    for (key, names) in SOUNDS {
        if let Some(sound) = file(key) {
            for name in names {
                put(format!("sounds/{name}"), &sound);
            }
        }
    }
    for (key, name) in CURSORS {
        if let Some(cursor) = file(key) {
            for dir in ["textures/Cursors/KeyboardMouse", "textures"] {
                put(format!("{dir}/{name}"), &cursor);
            }
        }
    }
    found
}

impl Mods {
    /// For the client whose program is `program`, going by what is in Tonic's
    /// folder `tonic`.
    fn new(program: &Path, tonic: &Path) -> Option<Self> {
        let settings = launchers(tonic);
        let folder = settings.get("custom_assets").and_then(Value::as_bool) != Some(false);
        let own = Some(tonic.join("mods").join("content")).filter(|own| folder && own.is_dir());
        let resources = program.parent()?.parent()?.join("Resources").join("content");
        let picked = picked(&settings, tonic, &resources);
        if own.is_none() && picked.is_empty() {
            return None;
        }
        let theirs = plain(&resources.to_string_lossy()).to_ascii_lowercase() + "/";
        Some(Self { theirs, own, picked })
    }

    /// The player's file to read instead of `path`, if there is one.
    fn file_for(&self, path: &str) -> Option<PathBuf> {
        let path = plain(path);
        // Windows does not tell capitals apart, and neither does this.
        path.get(..self.theirs.len()).filter(|start| start.eq_ignore_ascii_case(&self.theirs))?;
        let name = &path[self.theirs.len()..];
        let (_, extension) = name.rsplit_once('.')?;
        if let Some(file) = self.picked.get(&name.to_ascii_lowercase()) {
            return Some(file.clone());
        }
        if !TAKEN.iter().any(|taken| extension.eq_ignore_ascii_case(taken)) || name.contains(':') {
            return None;
        }
        let file = self.own.as_ref()?.join(name);
        file.is_file().then_some(file)
    }

    /// How many of the player's files the client has a file of that name for,
    /// and how many there are.
    fn count(&self, program: &Path) -> (usize, usize) {
        let Some(resources) = program.parent().and_then(Path::parent).map(|c| c.join("Resources").join("content"))
        else {
            return (0, 0);
        };
        let Some(own) = &self.own else { return (0, 0) };
        let mut folders = vec![own.clone()];
        let (mut used, mut all) = (0, 0);
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if let Ok(name) = path.strip_prefix(own) {
                    all += 1;
                    used += usize::from(resources.join(name).is_file());
                }
            }
        }
        (used, all)
    }
}

static MODS: OnceLock<Mods> = OnceLock::new();

/// Before the client at `program` starts.
pub fn use_for(program: &Path) {
    let Some(tonic) = tonic_host::private::tonic_root() else { return };
    let Some(mods) = Mods::new(program, &tonic) else { return };
    let (used, all) = mods.count(program);
    if all > 0 {
        println!("[tonic] mods: {used} of {all} files are in place of Roblox's");
    }
    if !mods.picked.is_empty() {
        println!("[tonic] mods: picked font, cursors or sounds are in place");
    }
    if all > 0 || !mods.picked.is_empty() {
        let _ = MODS.set(mods);
    }
}

/// The player's file to read instead of `path`, if there is one.
pub fn in_place_of(path: &str) -> Option<PathBuf> {
    MODS.get()?.file_for(path)
}

/// The same for the C++ that reads files itself: writes the path to read into
/// `out`, or says there is no other.
///
/// # Safety
/// `path` is a C string, and `out` has `room` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tonic_mod_file(path: *const std::ffi::c_char, out: *mut u8, room: usize) -> bool {
    let path = unsafe { std::ffi::CStr::from_ptr(path) }.to_string_lossy();
    let Some(found) = in_place_of(&path) else { return false };
    // Without its drive, as the client has every path.
    let found = tonic_host::folder::guest_path(&found);
    if found.len() >= room {
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(found.as_ptr(), out, found.len());
        *out.add(found.len()) = 0;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_players_pictures_sounds_and_fonts_stand_in() {
        let at = std::env::temp_dir().join(format!("tonic-mac-mods-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let write = |name: &str, text: &str| {
            let file = at.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        for name in ["sounds/oof.ogg", "sounds/new.ogg", "x.lua"] {
            write(&format!("Tonic/mods/content/{name}"), "mine");
        }
        write("app/Contents/Resources/content/sounds/oof.ogg", "theirs");
        let program = at.join("app/Contents/MacOS/RobloxPlayer");
        let mods = Mods::new(&program, &at.join("Tonic")).unwrap();
        let mine = at.join("Tonic/mods/content/sounds/oof.ogg");
        let macos = at.join("app/Contents/MacOS").to_string_lossy().into_owned();
        assert_eq!(mods.file_for(&format!("{macos}/../Resources/content/sounds/oof.ogg")), Some(mine.clone()));
        let resources = at.join("app/Contents/Resources").to_string_lossy().to_uppercase();
        assert_eq!(mods.file_for(&format!("{resources}/CONTENT/sounds/oof.ogg")), Some(mine));
        assert_eq!(mods.file_for(&format!("{macos}/../Resources/content/x.lua")), None);
        assert_eq!(mods.file_for(&format!("{macos}/../Resources/content/sounds/other.ogg")), None);
        assert_eq!(mods.file_for(&format!("{macos}/sounds/oof.ogg")), None);
        assert_eq!(mods.count(&program), (1, 3));
        assert_eq!(plain(r"C:\a\b\..\c"), "/a/c");
        write("Tonic/launcher/settings.json", r#"{"custom_assets":false}"#);
        assert!(Mods::new(&program, &at.join("Tonic")).is_none());
        // A picked sound and font stand in even with the folder off. The path
        // saved is followed into the folder given.
        write("Tonic/launcher/custom/sound_death.ogg", "picked");
        write("app/Contents/Resources/content/fonts/SourceSans.ttf", "theirs");
        write(
            "Tonic/launcher/settings.json",
            r#"{"custom_assets":false,"sound_death":"Z:\\gone\\launcher\\custom\\sound_death.ogg",
                "custom_font":"Z:\\gone\\launcher\\custom\\sound_death.ogg"}"#,
        );
        let mods = Mods::new(&program, &at.join("Tonic")).unwrap();
        let picked = at.join("Tonic/launcher/custom/sound_death.ogg");
        let resources = at.join("app/Contents/Resources").to_string_lossy().into_owned();
        for name in ["sounds/oof.ogg", "sounds/OUCH.ogg", "fonts/SourceSans.ttf"] {
            assert_eq!(mods.file_for(&format!("{resources}/content/{name}")), Some(picked.clone()), "{name}");
        }
        assert_eq!(mods.file_for(&format!("{resources}/content/sounds/new.ogg")), None);
        std::fs::remove_dir_all(at).unwrap();
    }
}
