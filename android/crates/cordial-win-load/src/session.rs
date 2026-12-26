//! Staying signed in: the engine's cookies, who is signed in and the Lua app's
//! stored values, kept in `%LOCALAPPDATA%\Tonic\account`, encrypted by
//! Windows (DPAPI) so that only this Windows account can read them.
//!
//! What is kept and when is upstream's (`cookies.rs`, `identity.rs` and
//! `local_storage.rs`). None of it is ever printed.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use cordial_win_java::engine::{self, Engine, Storage, User};

use crate::paths;

const SEED_HOSTS: [&str; 4] = ["roblox.com", ".roblox.com", "apis.roblox.com", "auth.roblox.com"];

static HOSTS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
type Values = BTreeMap<String, BTreeMap<String, String>>;
static VALUES: Mutex<Option<Values>> = Mutex::new(None);

fn folder() -> PathBuf {
    paths::own_dir().join("account")
}

#[cfg(windows)]
fn crypt(data: &[u8], seal: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB { cbData: data.len().try_into().ok()?, pbData: data.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let (flags, none) = (CRYPTPROTECT_UI_FORBIDDEN, std::ptr::null());
    // SAFETY: two blobs, the input only read, the output Windows' to allocate.
    unsafe {
        let ok = if seal {
            CryptProtectData(&input, std::ptr::null(), none, none.cast(), std::ptr::null(), flags, &mut output)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), none, none.cast(), std::ptr::null(), flags, &mut output)
        };
        if ok == 0 {
            return None;
        }
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Some(bytes)
    }
}

/// Elsewhere (the Linux test runs) nothing is encrypted.
#[cfg(not(windows))]
fn crypt(data: &[u8], _seal: bool) -> Option<Vec<u8>> {
    Some(data.to_vec())
}

fn load(name: &str) -> Option<String> {
    read(&folder(), name)
}

/// A saved item in `folder`, which only this Windows account can decrypt.
pub fn read(folder: &std::path::Path, name: &str) -> Option<String> {
    let sealed = fs::read(folder.join(name)).ok()?;
    String::from_utf8(crypt(&sealed, false)?).ok()
}

/// Written beside and renamed over, so a stop cannot leave half a file.
fn save(name: &str, contents: &str) -> bool {
    let folder = folder();
    let Some(sealed) = crypt(contents.as_bytes(), true) else { return false };
    let new = folder.join(format!("{name}.new"));
    fs::create_dir_all(&folder).is_ok()
        && fs::write(&new, sealed).is_ok()
        && fs::rename(&new, folder.join(name)).is_ok()
}

fn erase(name: &str) {
    let _ = fs::remove_file(folder().join(name));
}

/// Who a sign-in notification or the saved record names.
fn publish(record: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(record) else { return false };
    let (Some(id), Some(name)) = (v["userId"].as_i64(), v["username"].as_str()) else { return false };
    if id == 0 || name.is_empty() {
        return false;
    }
    engine::set_user(Some(User {
        id,
        name,
        display_name: v["displayName"].as_str().unwrap_or_default(),
        membership: v["membershipType"].as_i64().unwrap_or(0),
        under13: v["isUnder13"].as_bool().unwrap_or(false),
        subscription: v["hasRobloxSubscription"].as_bool().unwrap_or(false),
    }));
    true
}

fn signed_in(data: &str) {
    if publish(data) {
        if !save("identity", data) {
            println!("account: the sign-in could not be saved");
        }
    }
}

fn signed_out() {
    let was_signed_in = load("identity").is_some();
    engine::set_user(None);
    erase("identity");
    erase("cookies");
    if was_signed_in {
        clear_and_close();
    }
}

/// Ends the program and leaves the account to be emptied at its next start:
/// what the engine holds in memory would otherwise follow the next sign-in.
fn clear_and_close() {
    if let Err(e) = paths::wipe_later(&paths::own_dir()) {
        println!("account: could not be marked to be cleared: {e}");
        return;
    }
    println!("account: signed out, so closing; the saved data is cleared on the next start");
    std::thread::spawn(|| {
        // Long enough for the engine to tell Roblox.
        std::thread::sleep(std::time::Duration::from_secs(3));
        crate::end(0);
    });
}

fn cookie_host(host: &str) {
    if let Ok(mut hosts) = HOSTS.lock() {
        if hosts.len() < 64 {
            hosts.insert(host.to_owned());
        }
    }
}

fn values<R>(f: impl FnOnce(&mut Values) -> R) -> Option<R> {
    let mut held = VALUES.lock().ok()?;
    let values = held
        .get_or_insert_with(|| load("storage").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default());
    Some(f(values))
}

fn keep(values: &Values) -> bool {
    serde_json::to_string(values).is_ok_and(|s| save("storage", &s))
}

fn get_value(user: i64, key: &str) -> Option<String> {
    values(|v| v.get(&user.to_string())?.get(key).cloned())?
}

fn set_value(user: i64, key: &str, value: &str) -> bool {
    values(|v| {
        let old = v.entry(user.to_string()).or_default().insert(key.to_owned(), value.to_owned());
        old.as_deref() == Some(value) || keep(v)
    })
    .unwrap_or(false)
}

fn delete_value(user: i64, key: Option<&str>) -> bool {
    values(|v| {
        match key {
            Some(key) => {
                if let Some(of_user) = v.get_mut(&user.to_string()) {
                    of_user.remove(key);
                }
            }
            None => {
                v.remove(&user.to_string());
            }
        }
        keep(v)
    })
    .unwrap_or(false)
}

/// Before the engine starts: listen, and say who was signed in last time.
pub fn install() {
    engine::on_account(signed_in, signed_out, cookie_host);
    engine::set_storage(Storage { get: get_value, set: set_value, delete: delete_value });
    if let Some(record) = load("identity") {
        publish(&record);
    }
}

/// The engine answers in the Netscape form and takes back `name=value` pairs.
fn settable(jar: &str) -> String {
    jar.split("; ")
        .filter_map(|record| {
            let fields: Vec<&str> = record.split('\t').collect();
            let [.., name, value] = fields.as_slice() else { return None };
            (fields.len() >= 7 && !name.is_empty()).then(|| format!("{name}={value}"))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Hands the engine the saved cookies and user. After its app bridge is up.
pub fn restore(e: &Engine) {
    let settings = "com/roblox/engine/jni/NativeSettingsInterface";
    let saved: BTreeMap<String, String> =
        load("cookies").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    for (host, jar) in &saved {
        cookie_host(host);
        if let Err(why) = e.strings(
            "com_roblox_engine_jni_NativeSettingsInterface_nativeSetMultipleCookies",
            settings,
            &[host, jar],
        ) {
            println!("account: cookies were not restored: {why}");
        }
    }
    let user = load("identity")
        .and_then(|r| serde_json::from_str::<serde_json::Value>(&r).ok())
        .and_then(|v| v["userId"].as_i64());
    if let Some(id) = user {
        if let Err(why) = e.strings(
            "com_roblox_engine_jni_NativeSettingsInterface_nativeSetUserId",
            settings,
            &[&id.to_string()],
        ) {
            println!("account: the user was not restored: {why}");
        }
    }
}

/// Saves the engine's cookies if they changed. An empty jar saves nothing.
pub fn flush(e: &Engine, last: &mut String) {
    let mut hosts: BTreeSet<String> = SEED_HOSTS.iter().map(|h| (*h).to_owned()).collect();
    if let Ok(seen) = HOSTS.lock() {
        hosts.extend(seen.iter().cloned());
    }
    let jars: BTreeMap<String, String> = hosts
        .into_iter()
        .filter_map(|host| {
            let jar = settable(&e.cookies_for(&host).ok()?);
            (!jar.is_empty()).then_some((host, jar))
        })
        .collect();
    if jars.is_empty() {
        return;
    }
    if let Ok(body) = serde_json::to_string(&jars) {
        if body != *last && save("cookies", &body) {
            *last = body;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_in_the_engines_form_become_pairs() {
        let jar = "roblox.com\tTRUE\t/\tTRUE\t0\tA\t1; roblox.com\tTRUE\t/\tFALSE\t0\tB\ttwo";
        assert_eq!(settable(jar), "A=1; B=two");
        assert_eq!(settable("nonsense"), "");
    }
}
