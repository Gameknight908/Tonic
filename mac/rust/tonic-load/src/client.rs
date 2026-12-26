// SPDX-License-Identifier: GPL-3.0-or-later
//! Keeps the newest Mac client installed, downloaded from Roblox itself.

use std::error::Error;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const LATEST: &str = "https://clientsettingscdn.roblox.com/v2/client-version/MacPlayer";
const DOWNLOADS: &str = "https://setup.rbxcdn.com/mac/";
const MAX_DOWNLOAD: u64 = 2 << 30;
const PROGRAM: &str = "RobloxPlayer.app/Contents/MacOS/RobloxPlayer";

/// The upload name in Roblox's answer, such as `version-0123abcd`. It becomes a
/// folder name and part of an address, so nothing else is accepted.
pub fn upload_name(answer: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(answer).ok()?;
    let name = value.get("clientVersionUpload")?.as_str()?;
    let hex = name.strip_prefix("version-")?;
    (!hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| name.to_owned())
}

/// An installed version's program.
fn installed(clients: &Path) -> Option<PathBuf> {
    let versions = fs::read_dir(clients).into_iter().flatten().flatten();
    versions.map(|entry| entry.path().join(PROGRAM)).find(|program| program.is_file())
}

/// Returns the client's program, downloading the newest version if needed.
/// Without a connection, an installed version is used, and so it is when `keep`
/// says to leave it: automatic updates are off, or another copy is running on it.
pub fn ensure(clients: &Path, keep: bool) -> Result<PathBuf, Box<dyn Error>> {
    if let Some(program) = keep.then(|| installed(clients)).flatten() {
        println!("using the installed Roblox without updating it");
        return Ok(program);
    }
    match latest() {
        Ok(version) => {
            let program = clients.join(&version).join(PROGRAM);
            if program.is_file() {
                println!("Roblox {version} is up to date");
            } else {
                println!("downloading Roblox {version}");
                install(clients, &version)?;
                remove_other_versions(clients, &version);
            }
            Ok(program)
        }
        Err(error) => {
            let program =
                installed(clients).ok_or_else(|| format!("cannot reach Roblox and no client is installed: {error}"))?;
            println!("cannot check for updates ({error}); using the installed client");
            Ok(program)
        }
    }
}

fn latest() -> Result<String, Box<dyn Error>> {
    let answer = ureq::get(LATEST).call()?.body_mut().read_to_string()?;
    upload_name(&answer).ok_or_else(|| "unexpected answer about the latest version".into())
}

fn install(clients: &Path, version: &str) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(clients)?;
    let archive = clients.join(format!("{version}.zip"));
    let partial = clients.join(format!("{version}.partial"));
    let mut response = ureq::get(format!("{DOWNLOADS}{version}-RobloxPlayer.zip")).call()?;
    let total = response.body().content_length().filter(|n| *n > 0);
    let mut body = response.body_mut().with_config().limit(MAX_DOWNLOAD).reader();
    // The launcher reads these lines for its loading window.
    let told = std::env::var_os("TONIC_FROM_LAUNCHER").is_some();
    copy_telling(&mut body, &mut fs::File::create(&archive)?, total.filter(|_| told), |percent| {
        println!("downloading Roblox: {percent}%");
    })?;
    println!("unpacking Roblox");

    let _ = fs::remove_dir_all(&partial);
    unpack(&archive, &partial)?;
    // Renamed only once complete, so a half-unpacked client is never used.
    let target = clients.join(version);
    let _ = fs::remove_dir_all(&target);
    fs::rename(&partial, &target)?;
    fs::remove_file(&archive)?;
    Ok(())
}

/// Copies `from` into `to`, telling each new percent of `total` as it goes.
fn copy_telling(
    from: &mut impl Read,
    to: &mut impl Write,
    total: Option<u64>,
    mut tell: impl FnMut(u64),
) -> std::io::Result<()> {
    let mut chunk = vec![0u8; 256 * 1024];
    let (mut done, mut shown) = (0u64, None);
    loop {
        let n = match from.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        to.write_all(&chunk[..n])?;
        done += n as u64;
        if let Some(total) = total {
            let percent = (done.saturating_mul(100) / total).min(100);
            if shown != Some(percent) {
                shown = Some(percent);
                tell(percent);
            }
        }
    }
}

fn unpack(archive: &Path, into: &Path) -> Result<(), Box<dyn Error>> {
    let mut zip = zip::ZipArchive::new(fs::File::open(archive)?)?;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        // Refuses names that would land outside the folder.
        let Some(name) = entry.enclosed_name() else {
            return Err(format!("unsafe path in the archive: {}", entry.name()).into());
        };
        let path = into.join(name);
        if entry.is_symlink() {
            // Windows needs special rights for links, and nothing loaded so far
            // is reached through one.
            continue;
        }
        if entry.is_dir() {
            fs::create_dir_all(&path)?;
        } else {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            std::io::copy(&mut entry, &mut fs::File::create(&path)?)?;
        }
    }
    Ok(())
}

fn remove_other_versions(clients: &Path, keep: &str) {
    for entry in fs::read_dir(clients).into_iter().flatten().flatten() {
        if entry.file_name() != keep {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{copy_telling, upload_name};

    #[test]
    fn a_copy_tells_each_percent_once() {
        let mut told = Vec::new();
        let mut to = Vec::new();
        copy_telling(&mut &[7u8; 1000][..], &mut to, Some(1000), |p| told.push(p)).unwrap();
        assert_eq!((to.len(), told), (1000, vec![100]));
    }

    #[test]
    fn accepts_only_a_plain_version_name() {
        let answer = r#"{"version":"0.700.1","clientVersionUpload":"version-946bb971ab374656"}"#;
        assert_eq!(upload_name(answer).as_deref(), Some("version-946bb971ab374656"));
        for bad in [r#"{"clientVersionUpload":"version-../x"}"#, r#"{"clientVersionUpload":"version-"}"#, "{}", "no"] {
            assert_eq!(upload_name(bad), None, "{bad}");
        }
    }
}
