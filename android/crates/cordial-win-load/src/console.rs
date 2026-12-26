//! A double click opens a console beside the launcher, with nothing in it worth
//! reading. It is closed, and opened again only for a download's progress.

use std::process::Command;

#[cfg(windows)]
static CLOSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Close the console if it was opened for this program alone. One that someone
/// typed the program's name into stays.
pub fn close_if_ours() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{
            FreeConsole, GetConsoleMode, GetConsoleProcessList, GetStdHandle, SetStdHandle, STD_ERROR_HANDLE,
            STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        };
        let mut attached = [0u32; 2];
        // SAFETY: a list of the length given.
        unsafe {
            if GetConsoleProcessList(attached.as_mut_ptr(), 2) != 1 {
                return;
            }
            let mut mode = 0;
            let console = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
                .map(|id| (id, GetConsoleMode(GetStdHandle(id), &mut mode) != 0));
            if FreeConsole() != 0 {
                CLOSED.store(true, std::sync::atomic::Ordering::Relaxed);
                // The handles died with the console, and a program started
                // while they are still named fails with invalid handle.
                for (id, _) in console.iter().filter(|(_, ours)| *ours) {
                    SetStdHandle(*id, std::ptr::null_mut());
                }
            }
        }
    }
}

/// Bring a closed console back, for something worth watching.
pub fn reopen() {
    #[cfg(windows)]
    if CLOSED.swap(false, std::sync::atomic::Ordering::Relaxed) {
        // SAFETY: this process has none.
        unsafe { windows_sys::Win32::System::Console::AllocConsole() };
    }
}

/// Keep a console program started from here from opening a console of its own.
pub fn none_for(run: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // CREATE_NO_WINDOW
        run.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = run;
}
