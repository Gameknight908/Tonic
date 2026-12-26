//! What keeps the person signed in between starts: the client's cookies and
//! keychain items, each in a file only their Windows account can decrypt
//! (DPAPI), under data/share/nightcap/secrets.

use std::ffi::{CStr, CString, c_char, c_int};
use std::path::PathBuf;

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

/// Encrypts (`protect`) or decrypts for the current Windows account.
fn crypt(input: &[u8], protect: bool) -> Option<Vec<u8>> {
    let given = CRYPT_INTEGER_BLOB { cbData: u32::try_from(input.len()).ok()?, pbData: input.as_ptr().cast_mut() };
    let mut made = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let null = std::ptr::null();
    let done = unsafe {
        if protect {
            let flags = CRYPTPROTECT_UI_FORBIDDEN;
            CryptProtectData(&given, std::ptr::null(), null, std::ptr::null(), std::ptr::null(), flags, &mut made)
        } else {
            let flags = CRYPTPROTECT_UI_FORBIDDEN;
            CryptUnprotectData(&given, std::ptr::null_mut(), null, std::ptr::null(), std::ptr::null(), flags, &mut made)
        }
    };
    if done == 0 || made.pbData.is_null() {
        return None;
    }
    let out = unsafe { std::slice::from_raw_parts(made.pbData, made.cbData as usize) }.to_vec();
    unsafe { LocalFree(made.pbData.cast()) };
    Some(out)
}

/// One file for each name; names can hold anything, so the file is named by a
/// hash of it (FNV-1a).
fn file_of(name: &str) -> PathBuf {
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let data = std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(data).join("nightcap").join("secrets").join(format!("{hash:016x}.bin"))
}

fn get(name: &str) -> Option<Vec<u8>> {
    let stored = std::fs::read(file_of(name)).ok()?;
    let plain = crypt(&stored, false);
    if plain.is_none() {
        eprintln!("[tonic] sign-in: a saved item could not be decrypted (another Windows account or PC made it)");
    }
    plain
}

/// Whether these are the client's cookies and they sign somebody in.
fn signs_in(cookies: &[u8]) -> bool {
    String::from_utf8_lossy(cookies).contains("\".ROBLOSECURITY\"")
}

/// The client signed out. The account is marked to be emptied, and the program
/// ends: what it holds in memory would otherwise follow the next sign-in.
fn signed_out() {
    let marked = tonic_host::folder::Folder::of_program().and_then(|folder| folder.wipe_later());
    if let Err(e) = marked {
        eprintln!("[tonic] sign-in: the account could not be marked to be cleared: {e}");
        return;
    }
    println!("[tonic] signed out: closing, and this account's saved data is cleared on the next start");
    std::thread::spawn(|| {
        // Long enough for the client to tell Roblox.
        std::thread::sleep(std::time::Duration::from_secs(3));
        let _ = std::io::Write::flush(&mut std::io::stdout());
        // SAFETY: ends this process, without the cleanup the Mac code cannot take.
        unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    });
}

fn put(name: &str, value: &[u8]) -> std::io::Result<()> {
    if name == "cookies" && !signs_in(value) && get(name).is_some_and(|old| signs_in(&old)) {
        signed_out();
    }
    let sealed = crypt(value, true).ok_or_else(|| std::io::Error::other("Windows would not encrypt it"))?;
    let path = file_of(name);
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // Written beside and then renamed, so a crash leaves the old one whole.
    let beside = path.with_extension("new");
    std::fs::write(&beside, sealed)?;
    std::fs::rename(beside, path)
}

unsafe fn text<'a>(from: *const c_char) -> Option<&'a str> {
    if from.is_null() { None } else { unsafe { CStr::from_ptr(from) }.to_str().ok() }
}

/// The saved text of `name`, to give back to `tonic_secret_free`; null if none.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_secret_get(name: *const c_char) -> *mut c_char {
    let value = unsafe { text(name) }.and_then(get);
    value.and_then(|v| CString::new(v).ok()).map_or(std::ptr::null_mut(), CString::into_raw)
}

#[unsafe(no_mangle)]
pub extern "C" fn tonic_secret_free(value: *mut c_char) {
    if !value.is_null() {
        drop(unsafe { CString::from_raw(value) });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn tonic_secret_put(name: *const c_char, value: *const c_char) -> c_int {
    let (Some(name), Some(value)) = (unsafe { text(name) }, unsafe { text(value) }) else { return 0 };
    match put(name, value.as_bytes()) {
        Ok(()) => 1,
        Err(e) => {
            eprintln!("[tonic] sign-in: not saved: {e}");
            0
        }
    }
}

/// 1 if it was there and is gone.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_secret_remove(name: *const c_char) -> c_int {
    let Some(name) = (unsafe { text(name) }) else { return 0 };
    c_int::from(std::fs::remove_file(file_of(name)).is_ok())
}
