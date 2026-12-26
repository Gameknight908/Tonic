//! What can be read off Roblox's APK without running it.

use std::fs;
use std::path::Path;

/// The names under `assets/` in the APK.
pub fn asset_names(apk: &Path) -> Vec<String> {
    let Some(zip) = fs::File::open(apk).ok().and_then(|f| zip::ZipArchive::new(f).ok()) else { return Vec::new() };
    zip.file_names().filter_map(|n| n.ok()?.strip_prefix("assets/").map(String::from)).collect()
}
