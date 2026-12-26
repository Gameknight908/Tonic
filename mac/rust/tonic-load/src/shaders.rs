// SPDX-License-Identifier: GPL-3.0-or-later
//! The optional depth shaders: the Fizz add-on (VKIntox) that Tonic installs
//! under %LOCALAPPDATA%\Tonic\fizz, loaded into the game's own process as a Vulkan
//! layer. Nothing is registered with Windows, so no other program sees it. Its
//! settings and presets are the ones the add-on already has.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

const LAYER: &str = "VK_LAYER_VKINTOX_post_processing";

/// The add-on's folder, if it is installed.
pub fn folder() -> Option<PathBuf> {
    let tonic = tonic_host::private::tonic_root()?;
    // `shaders` is where it was before, until the Android client next runs.
    ["fizz", "shaders"].iter().map(|name| tonic.join(name)).find(|folder| installed(folder))
}

fn installed(folder: &Path) -> bool {
    let layer = folder.join("layer");
    layer.join("vkintox.dll").is_file() && layer.join("VKIntox.json").is_file()
}

fn variables(folder: &Path) -> [(&'static str, OsString); 4] {
    [
        ("VK_ADD_LAYER_PATH", folder.join("layer").into()),
        ("VK_INSTANCE_LAYERS", LAYER.into()),
        ("XDG_CONFIG_HOME", folder.join("config").into()),
        // Built shaders, shared with the Android client.
        ("FIZZ_CACHE_DIR", folder.join("cache").into()),
    ]
}

/// Call before the client makes its Vulkan instance.
///
/// These reach only Windows' copy of the environment. The C++ here reads the C
/// runtime's copy, where `XDG_CONFIG_HOME` still names this program's folder;
/// the layer has a runtime of its own, which reads Windows' when it is loaded.
pub fn load_with_the_game(folder: &Path) {
    for (name, value) in variables(folder) {
        // Windows locks its environment: safe with other threads running.
        unsafe { std::env::set_var(name, value) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_add_on_counts_and_its_paths_stay_inside_it() {
        let at = std::env::temp_dir().join(format!("tonic-mac-shaders-{}", std::process::id()));
        assert!(!installed(&at));
        std::fs::create_dir_all(at.join("layer")).unwrap();
        std::fs::write(at.join("layer/vkintox.dll"), "").unwrap();
        assert!(!installed(&at));
        std::fs::write(at.join("layer/VKIntox.json"), "").unwrap();
        assert!(installed(&at));
        for (name, value) in variables(&at) {
            assert!(name == "VK_INSTANCE_LAYERS" || Path::new(&value).starts_with(&at), "{name}");
        }
        std::fs::remove_dir_all(at).unwrap();
    }
}
