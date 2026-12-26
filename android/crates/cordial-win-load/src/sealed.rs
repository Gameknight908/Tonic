//! Files only this Windows account can read (DPAPI): the Android client's
//! sign-in.

use std::fs;

#[cfg(windows)]
pub fn crypt(data: &[u8], seal: bool) -> Option<Vec<u8>> {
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
pub fn crypt(data: &[u8], _seal: bool) -> Option<Vec<u8>> {
    Some(data.to_vec())
}

/// A saved item in `folder`, which only this Windows account can decrypt.
pub fn read(folder: &std::path::Path, name: &str) -> Option<String> {
    let sealed = fs::read(folder.join(name)).ok()?;
    String::from_utf8(crypt(&sealed, false)?).ok()
}
