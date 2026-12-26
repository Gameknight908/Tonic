// SPDX-License-Identifier: GPL-3.0-or-later
//! `dlopen` for Nightcap's graphics code (include/dlfcn.h), which loads LLVM
//! this way. A bare name is only ever loaded from the program's own folder, so
//! a file of that name elsewhere is never picked up.

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    LoadLibraryExW,
};

/// RTLD_NOLOAD: only answer if the library is already in.
const NO_LOAD: c_int = 0x4;

thread_local! {
    static ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
    static SHOWN: RefCell<CString> = RefCell::new(CString::default());
}

fn failed(what: String) {
    ERROR.set(CString::new(what).ok());
}

/// Where a library named `name` is loaded from.
pub fn beside_program(name: &str) -> PathBuf {
    let folder = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from));
    folder.unwrap_or_default().join(name)
}

#[unsafe(no_mangle)]
pub extern "C" fn tonic_dlopen(name: *const c_char, flags: c_int) -> *mut c_void {
    if name.is_null() {
        return std::ptr::null_mut();
    }
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
    let path = if name.contains(['/', '\\']) { PathBuf::from(&*name) } else { beside_program(&name) };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let library = unsafe {
        if flags & NO_LOAD != 0 {
            GetModuleHandleW(wide.as_ptr())
        } else {
            let search = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
            LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), search)
        }
    };
    if library.is_null() {
        failed(format!("cannot load {} (Windows error {})", path.display(), unsafe { GetLastError() }));
    }
    library.cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn tonic_dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void {
    let found = unsafe { GetProcAddress(library.cast(), name.cast()) };
    match found {
        Some(function) => function as *mut c_void,
        None => {
            let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
            failed(format!("no function named {name}"));
            std::ptr::null_mut()
        }
    }
}

/// The last failure on this thread, once, as `dlerror` gives it.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_dlerror() -> *const c_char {
    match ERROR.take() {
        Some(error) => SHOWN.with(|shown| {
            *shown.borrow_mut() = error;
            shown.borrow().as_ptr()
        }),
        None => std::ptr::null(),
    }
}
