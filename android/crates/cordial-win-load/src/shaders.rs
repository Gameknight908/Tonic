//! The optional depth shaders: VKIntox, a Vulkan layer built apart from Tonic
//! (`fizz/src/windows`). It is loaded into the game's own process and
//! nowhere else, through that process's environment; nothing is registered
//! with Windows, so no other program ever sees it.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::paths;

const LAYER: &str = "VK_LAYER_VKINTOX_post_processing";

/// Where the add-on lives: `layer` holds it, `config` what it saves.
pub fn folder() -> PathBuf {
    paths::fizz()
}

pub fn installed() -> bool {
    has(&folder())
}

fn has(folder: &Path) -> bool {
    let layer = folder.join("layer");
    layer.join("vkintox.dll").is_file() && layer.join("VKIntox.json").is_file()
}

/// `menu_key` is what was picked in the launcher, or "" to leave VKIntox's own.
pub fn apply(run: &mut Command, menu_key: &str, language: &str) {
    env(run, &folder());
    choose(menu_key, language);
}

/// Saves the menu's key and language for both clients, which read the add-on's
/// one config folder. `language` is the setting: "" follows Windows.
pub fn choose(menu_key: &str, language: &str) {
    if !installed() {
        return;
    }
    if !menu_key.is_empty() {
        if let Err(e) = set_menu_key(&folder(), menu_key) {
            println!("the shader menu key was not saved: {e}");
        }
    }
    if let Err(e) = set_language(&folder(), crate::i18n::of(language)) {
        println!("the shader menu language was not saved: {e}");
    }
}

/// A file of its own: VKIntox rewrites its settings with only what it knows.
fn set_language(folder: &Path, code: &str) -> std::io::Result<()> {
    let dir = folder.join("config").join("VKIntox");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("language"), code)
}

/// VKIntox reads the key from its own settings file, and takes its defaults for
/// whatever that file leaves out.
fn set_menu_key(folder: &Path, key: &str) -> std::io::Result<()> {
    let dir = folder.join("config").join("VKIntox");
    let file = dir.join("VKIntox.conf");
    let old = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let mut lines: Vec<&str> =
        old.lines().filter(|l| l.split_once('=').is_none_or(|(k, _)| k.trim() != "overlayKey")).collect();
    let line = format!("overlayKey = {key}");
    lines.push(&line);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(file, lines.join("\n") + "\n")
}

fn env(run: &mut Command, folder: &Path) {
    let (config, data) = (folder.join("config"), folder.join("data"));
    // VKIntox makes its own folder in these, not these themselves.
    for dir in [&config, &data] {
        if let Err(e) = std::fs::create_dir_all(dir) {
            println!("{}: {e}", dir.display());
        }
    }
    run.env("VK_ADD_LAYER_PATH", folder.join("layer"))
        .env("VK_INSTANCE_LAYERS", LAYER)
        // VKIntox looks for its files where Linux keeps them.
        .env("HOME", folder)
        .env("XDG_CONFIG_HOME", config)
        .env("XDG_DATA_HOME", data)
        // Built shaders, shared with the Mac client.
        .env("FIZZ_CACHE_DIR", folder.join("cache"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_add_on_counts_and_it_stays_in_its_folder() {
        let at = std::env::temp_dir().join(format!("tonic-shaders-{}", std::process::id()));
        assert!(!has(&at));
        std::fs::create_dir_all(at.join("layer")).unwrap();
        std::fs::write(at.join("layer/vkintox.dll"), "").unwrap();
        assert!(!has(&at));
        std::fs::write(at.join("layer/VKIntox.json"), "").unwrap();
        assert!(has(&at));
        let mut run = Command::new("x");
        env(&mut run, &at);
        let set: Vec<_> = run.get_envs().filter_map(|(k, v)| Some((k.to_str()?, v?))).collect();
        assert!(set.iter().any(|(k, v)| *k == "VK_INSTANCE_LAYERS" && *v == LAYER));
        assert!(set.iter().filter(|(k, _)| *k != "VK_INSTANCE_LAYERS").all(|(_, v)| Path::new(v).starts_with(&at)));
        assert!(at.join("config").is_dir() && at.join("data").is_dir());
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn the_menu_key_replaces_only_its_own_line() {
        let at = std::env::temp_dir().join(format!("tonic-shader-key-{}", std::process::id()));
        let file = at.join("config/VKIntox/VKIntox.conf");
        set_menu_key(&at, "F8").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "overlayKey = F8\n");
        std::fs::write(&file, "toggleKey = Scroll_Lock\noverlayKey = F8\nshowFps = true\n").unwrap();
        set_menu_key(&at, "Home").unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text, "toggleKey = Scroll_Lock\nshowFps = true\noverlayKey = Home\n");
        std::fs::remove_dir_all(at).unwrap();
    }
}
