//! Windows ends a timed wait on its next timer tick, 15.6 ms apart unless a
//! program asks for better: most of a frame. Both clients call [`fine`] before
//! Roblox runs. Without it the Mac client's 16.7 ms frame timer often waited
//! two ticks, and played at 31 frames a second.

/// Asks for a 1 ms timer for this process, and says in the log what a 1 ms
/// wait then takes, so a log from a slow PC shows whether it was given.
pub fn fine() {
    #[cfg(windows)]
    {
        use std::ffi::c_void;

        #[repr(C)]
        struct Throttling {
            version: u32,
            control: u32,
            state: u32,
        }
        /// Running slower to save power, and ignoring the timer asked for.
        const SPEED: u32 = 0x1;
        const TIMER: u32 = 0x4;
        const POWER_THROTTLING: i32 = 4;

        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeBeginPeriod(ms: u32) -> u32;
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> *mut c_void;
            fn SetProcessInformation(process: *mut c_void, class: i32, info: *const c_void, size: u32) -> i32;
            fn Sleep(ms: u32);
        }

        // SAFETY: a number of milliseconds; this process and a structure of
        // our own, with its size.
        unsafe {
            timeBeginPeriod(1);
            // Windows 11 can take the 1 ms back from a process it decides is in
            // the background, or slow it down. Both are refused here. Windows 10
            // does not know the second and refuses the whole call for it.
            for control in [SPEED | TIMER, SPEED] {
                let off = Throttling { version: 1, control, state: 0 };
                let size = std::mem::size_of::<Throttling>() as u32;
                if SetProcessInformation(GetCurrentProcess(), POWER_THROTTLING, (&raw const off).cast(), size) != 0 {
                    break;
                }
            }
            // `Sleep`, not Rust's own sleep, which has a fine timer of its own.
            let started = std::time::Instant::now();
            Sleep(1);
            println!("timer: a 1 ms wait took {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
        }
    }
}
