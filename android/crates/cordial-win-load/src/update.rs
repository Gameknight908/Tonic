//! Keeping things current: this program and the shader add-on, from the
//! releases of its own repository, and Roblox, from the same mirror as the first
//! download. Any one failing leaves what is here already.

use std::io::Read as _;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use cordial_update::url_policy::{self, Allowed};
use cordial_update::Sha256Hash;

/// Where the newest build is. It answers nothing while the repository is
/// private, which reads as "no update".
const RELEASE: &str = "https://github.com/Gameknight908/Tonic/releases/download/test-build";

/// Which build this is: the time it was made, set by the build machine. A
/// build made by hand has none and never replaces itself.
pub const BUILD: Option<&str> = option_env!("CORDIAL_WIN_BUILD");

/// Set on the copy started after an update, so that it cannot loop.
const UPDATED: &str = "CORDIAL_WIN_UPDATED";

fn fetch(name: &str, limit: u64, transfer: Duration) -> Result<Vec<u8>, String> {
    let agent = url_policy::agent(Duration::from_secs(5), transfer);
    let allowed = Allowed::any_of(["github.com".to_owned(), "githubusercontent.com".to_owned()]);
    let (_, mut response) =
        url_policy::walk(&agent, &format!("{RELEASE}/{name}"), &allowed, &[]).map_err(|e| e.to_string())?;
    if response.status().as_u16() != 200 {
        return Err(format!("{name}: the answer was {}", response.status()));
    }
    let mut bytes = Vec::new();
    response.body_mut().with_config().limit(limit).reader().read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// A build and the SHA-256 of each of its files. `version.txt` names the
/// launcher's and the Android client's, `shaders.txt` the add-on's.
fn published(text: &str) -> Option<(u64, Vec<Sha256Hash>)> {
    let mut words = text.split_whitespace();
    let build = words.next()?.parse().ok()?;
    let hashes: Vec<Sha256Hash> = words.map(|w| Sha256Hash::parse(w).ok()).collect::<Option<_>>()?;
    (!hashes.is_empty()).then_some((build, hashes))
}

/// The program `name` as published, if it is the one `version.txt` meant.
fn download(name: &str, hash: &Sha256Hash) -> Result<Vec<u8>, String> {
    let bytes = fetch(name, 300 * 1024 * 1024, Duration::from_secs(600))?;
    if Sha256Hash::of(&bytes) != *hash {
        return Err(format!("{name} does not match what was published"));
    }
    Ok(bytes)
}

/// Put `bytes` where the running program is. Windows lets a running program be
/// renamed, not overwritten.
fn replace(program: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let (new, old) = (program.with_extension("new"), program.with_extension("old"));
    std::fs::write(&new, bytes)?;
    std::fs::rename(program, &old)?;
    if let Err(e) = std::fs::rename(&new, program) {
        std::fs::rename(&old, program)?;
        return Err(e);
    }
    Ok(())
}

/// [`replace`] for a program that may not be there yet.
fn put(program: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if program.is_file() {
        let _ = std::fs::remove_file(program.with_extension("old"));
        return replace(program, bytes);
    }
    std::fs::create_dir_all(program.parent().expect("a program is in a folder"))?;
    std::fs::write(program, bytes)
}

/// Start a newer Tonic in this one's place. True if it was started, and
/// this one should end.
pub fn this_program() -> bool {
    let Ok(program) = std::env::current_exe() else { return false };
    // What the last update left behind.
    let _ = std::fs::remove_file(program.with_extension("old"));
    let Some(build) = BUILD.and_then(|b| b.parse::<u64>().ok()) else { return false };
    if std::env::var_os(UPDATED).is_some() {
        return false;
    }
    let newer = fetch("version.txt", 4096, Duration::from_secs(5))
        .ok()
        .and_then(|b| published(&String::from_utf8_lossy(&b)))
        .filter(|(there, _)| *there > build);
    let Some((_, hashes)) = newer else { return false };
    let [launcher, android] = hashes.as_slice() else { return false };
    println!("Updating Tonic.");
    // Both are here and right before either is touched.
    let updated = download("Tonic.exe", launcher).and_then(|launcher| {
        let android = download("TonicAndroid.exe", android)?;
        let client = program.with_file_name("android").join("TonicAndroid.exe");
        put(&client, &android).and_then(|()| replace(&program, &launcher)).map_err(|e| e.to_string())
    });
    if let Err(e) = updated {
        println!("not updated: {e}");
        return false;
    }
    let mut next = Command::new(&program);
    crate::console::none_for(&mut next);
    match next.args(std::env::args_os().skip(1)).env(UPDATED, "1").spawn() {
        Ok(_) => true,
        Err(e) => {
            println!("updated; open Tonic again ({e})");
            true
        }
    }
}

/// What an update of the shader add-on may write. The user's settings, theme,
/// presets and downloaded effects sit beside these.
const ADD_ON: [&str; 3] = ["layer", "config/VKIntox/reshade/builtin", "config/VKIntox/font"];

/// Bring an installed shader add-on up to the published one. `shaders.txt` is
/// its build and the SHA-256 of `TonicShaders.zip`. One that is not installed
/// stays that way: it is optional.
pub fn shader_add_on() {
    if !crate::shaders::installed() {
        return;
    }
    let folder = crate::shaders::folder();
    let record = folder.join("build.txt");
    // None is written by copies from before this: any published one is newer.
    let here = std::fs::read_to_string(&record).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0u64);
    let newer = fetch("shaders.txt", 4096, Duration::from_secs(5))
        .ok()
        .and_then(|b| published(&String::from_utf8_lossy(&b)))
        .filter(|(there, _)| *there > here);
    let Some((there, hashes)) = newer else { return };
    println!("Updating the shader add-on.");
    let updated = fetch("TonicShaders.zip", 100 * 1024 * 1024, Duration::from_secs(600)).and_then(|bytes| {
        if Some(&Sha256Hash::of(&bytes)) != hashes.first() {
            return Err("the download does not match what was published".into());
        }
        unpack(&bytes, &folder)?;
        std::fs::write(&record, there.to_string()).map_err(|e| e.to_string())
    });
    if let Err(e) = updated {
        println!("shaders not updated: {e}");
    }
}

fn unpack(bytes: &[u8], into: &Path) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let ours = |p: &std::path::PathBuf| ADD_ON.iter().any(|part| p.starts_with(part));
        // No name at all for a path that climbs out.
        let Some(path) = entry.enclosed_name().filter(ours) else { continue };
        if entry.is_dir() {
            continue;
        }
        let file = into.join(path);
        let mut contents = Vec::new();
        entry.read_to_end(&mut contents).map_err(|e| e.to_string())?;
        let write = || {
            std::fs::create_dir_all(file.parent().unwrap_or(into))?;
            // Whole or not at all.
            let new = file.with_extension("new");
            std::fs::write(&new, &contents)?;
            std::fs::rename(&new, &file)
        };
        write().map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(())
}

/// The version of Roblox the mirror has, if it is newer than `installed`.
pub fn newer_roblox(installed: &str) -> Option<String> {
    let source = cordial_update::provider::named("apkpure")?;
    let there = source.newest(&mut |_| {}).ok()?.name;
    cordial_update::version::is_newer(&there, installed).then_some(there)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_published_line() {
        let hash = Sha256Hash::of(b"x");
        let (build, got) = published(&format!("1766530000 {hash}\n")).unwrap();
        assert_eq!((build, got), (1_766_530_000, vec![hash]));
        assert_eq!(published(&format!("1 {hash} {hash}")).unwrap().1.len(), 2);
        assert!(published("").is_none());
        assert!(published("soon ab").is_none());
    }

    #[test]
    fn an_add_on_update_leaves_the_users_files() {
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for name in ["layer/vkintox.dll", "config/VKIntox/font/a.ttf", "config/VKIntox/VKIntox.conf", "../out"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"new").unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let dir = std::env::temp_dir().join(format!("tonic-addon-{}", std::process::id()));
        let at = dir.join("shaders");
        std::fs::create_dir_all(at.join("layer")).unwrap();
        std::fs::create_dir_all(at.join("config/VKIntox")).unwrap();
        std::fs::write(at.join("layer/vkintox.dll"), "old").unwrap();
        std::fs::write(at.join("config/VKIntox/VKIntox.conf"), "mine").unwrap();
        unpack(&bytes, &at).unwrap();
        assert_eq!(std::fs::read(at.join("layer/vkintox.dll")).unwrap(), b"new");
        assert_eq!(std::fs::read(at.join("config/VKIntox/font/a.ttf")).unwrap(), b"new");
        assert_eq!(std::fs::read(at.join("config/VKIntox/VKIntox.conf")).unwrap(), b"mine");
        assert!(!dir.join("out").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_program_is_swapped() {
        let dir = std::env::temp_dir().join(format!("cordialwin-swap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("Tonic.exe");
        std::fs::write(&program, "old").unwrap();
        replace(&program, b"new").unwrap();
        assert_eq!(std::fs::read(&program).unwrap(), b"new");
        assert_eq!(std::fs::read(program.with_extension("old")).unwrap(), b"old");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
