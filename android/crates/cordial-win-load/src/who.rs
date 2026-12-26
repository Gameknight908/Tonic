//! Who is signed in to each account, for the launcher's account bar: the names
//! each client keeps on this PC, and Roblox's public picture of the account.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::{paths, session};

#[derive(Debug, PartialEq)]
pub struct Who {
    /// Zero and empty names where a client is signed in but has not saved them.
    pub id: i64,
    pub name: String,
    pub display: String,
}

impl Who {
    fn from_record(record: &Value, keys: [&str; 3]) -> Option<Who> {
        let [id, name, display] = keys;
        let id = record[id].as_i64().or_else(|| record[id].as_str()?.parse().ok()).filter(|&id| id > 0)?;
        let name = record[name].as_str().unwrap_or_default().to_owned();
        (!name.is_empty()).then(|| Who { id, name, display: record[display].as_str().unwrap_or_default().to_owned() })
    }
}

/// Signed in to the Android client, which saves who it is.
pub fn android(account: u32) -> Option<Who> {
    let record = session::read(&paths::account_dir(account).join("account"), "identity")?;
    Who::from_record(&serde_json::from_str(&record).ok()?, ["userId", "username", "displayName"])
}

/// The file the Mac client keeps a saved item in: an FNV-1a hash of its name,
/// as the Mac program names them.
fn secret(name: &str) -> String {
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("{hash:016x}.bin")
}

/// Roblox's own record of who is signed in, wherever under `dir` it keeps it.
fn app_storage(dir: &Path, depth: u32) -> Option<PathBuf> {
    let here = dir.join("appStorage.json");
    if here.is_file() {
        return Some(here);
    }
    let below = depth.checked_sub(1)?;
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .find_map(|entry| app_storage(&entry.path(), below))
}

fn mac_in(account: &Path) -> Option<Who> {
    let cookies = session::read(&account.join("share").join("nightcap").join("secrets"), &secret("cookies"))?;
    if !cookies.contains("\".ROBLOSECURITY\"") {
        return None;
    }
    let named = ["home", "system"]
        .iter()
        .find_map(|name| app_storage(&account.join(name), 6))
        .and_then(|file| serde_json::from_slice::<Value>(&std::fs::read(file).ok()?).ok())
        .and_then(|record| Who::from_record(&record, ["UserId", "Username", "DisplayName"]));
    Some(named.unwrap_or(Who { id: 0, name: String::new(), display: String::new() }))
}

/// Signed in to the Mac client.
pub fn mac(account: u32) -> Option<Who> {
    mac_in(&paths::mac_account_dir(account))
}

/// The body of `url`, giving up soon: somebody is waiting for the window.
fn fetch(url: &str) -> Option<Vec<u8>> {
    let answer = cordial_update::http::get_within(url, Duration::from_secs(3)).ok()?;
    (answer.status == 200).then_some(answer.body)
}

fn download(id: i64) -> Option<Vec<u8>> {
    let about = format!(
        "https://thumbnails.roblox.com/v1/users/avatar-headshot?userIds={id}&size=150x150&format=Png&isCircular=false"
    );
    let answer: Value = serde_json::from_slice(&fetch(&about)?).ok()?;
    let picture = fetch(answer["data"][0]["imageUrl"].as_str()?)?;
    picture.starts_with(b"\x89PNG").then_some(picture)
}

/// The account's picture, kept in `folder` once fetched, so that it goes when
/// the account is cleared. `ask` whether Roblox may be asked for it now: only
/// the account being looked at is, so that they are not all asked about at once.
pub fn picture(who: &Who, folder: &Path, ask: bool) -> Option<Vec<u8>> {
    if who.id == 0 {
        return None;
    }
    let kept = folder.join(format!("avatar-{}.png", who.id));
    if let Ok(picture) = std::fs::read(&kept) {
        return Some(picture);
    }
    if !ask {
        return None;
    }
    let picture = download(who.id)?;
    let _ = std::fs::write(&kept, &picture);
    Some(picture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_come_from_each_clients_own_record() {
        let android = serde_json::json!({"userId": 7, "username": "sam_1", "displayName": "Sam"});
        let who = Who::from_record(&android, ["userId", "username", "displayName"]);
        assert_eq!(who, Some(Who { id: 7, name: "sam_1".into(), display: "Sam".into() }));
        let mac = serde_json::json!({"UserId": "9", "Username": "alex", "DisplayName": "Alex"});
        assert_eq!(Who::from_record(&mac, ["UserId", "Username", "DisplayName"]).map(|w| w.id), Some(9));
        assert_eq!(Who::from_record(&serde_json::json!({"UserId": "-1"}), ["UserId", "Username", "DisplayName"]), None);
    }

    #[test]
    fn a_mac_account_is_signed_in_only_with_the_sign_in_cookie() {
        let dir = std::env::temp_dir().join(format!("tonic-who-{}", std::process::id()));
        let secrets = dir.join("share/nightcap/secrets");
        let storage = dir.join("home/Library/Roblox/LocalStorage");
        std::fs::create_dir_all(&secrets).unwrap();
        std::fs::create_dir_all(&storage).unwrap();
        // Tests run off Windows, where nothing is encrypted.
        if cfg!(windows) {
            return;
        }
        std::fs::write(secrets.join(secret("cookies")), r#"[["GuestData","x"]]"#).unwrap();
        assert_eq!(mac_in(&dir), None);
        std::fs::write(secrets.join(secret("cookies")), r#"[[".ROBLOSECURITY","x"]]"#).unwrap();
        assert_eq!(mac_in(&dir).map(|w| w.id), Some(0));
        std::fs::write(storage.join("appStorage.json"), r#"{"UserId":"5","Username":"kit","DisplayName":"Kit"}"#).unwrap();
        assert_eq!(mac_in(&dir).map(|w| w.display), Some("Kit".into()));
        let _ = std::fs::remove_dir_all(dir);
    }
}
