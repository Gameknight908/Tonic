//! The few things the translator asks of the host that Linux and Windows
//! answer differently: thread ids, the monotonic clock, a process-wide memory
//! barrier, and pages for stacks and stubs.

#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

#[cfg(unix)]
mod unix {
    use std::ffi::c_void;

    // SAFETY: libc's own prototypes. The two `safe` ones take no arguments,
    // cannot fail and only read the calling thread's identity.
    unsafe extern "C" {
        pub safe fn pthread_self() -> u64;
        pub safe fn gettid() -> i32;
        fn syscall(nr: i64, ...) -> i64;
        fn clock_gettime(clk: i32, ts: *mut [i64; 2]) -> i32;
        fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut c_void;
        fn munmap(addr: *mut c_void, len: usize) -> i32;
        fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
    }

    const MAP_PRIVATE: i32 = 0x02;
    const MAP_ANONYMOUS: i32 = 0x20;
    const MAP_NORESERVE: i32 = 0x4000;

    /// `CLOCK_MONOTONIC` as seconds and nanoseconds.
    pub fn monotonic() -> [i64; 2] {
        let mut ts = [0i64; 2];
        // SAFETY: CLOCK_MONOTONIC into a local timespec.
        unsafe { clock_gettime(1, &mut ts) };
        ts
    }

    /// Fresh zeroed read-write pages, committed lazily by the kernel.
    pub fn pages_new(len: usize) -> Option<*mut u8> {
        // SAFETY: a fresh anonymous mapping aliases nothing.
        let p = unsafe { mmap(std::ptr::null_mut(), len, 3, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0) };
        (p as isize != -1).then_some(p.cast())
    }

    /// # Safety
    /// `ptr..ptr + len` must be pages the caller owns. `prot` is Linux's bits.
    pub unsafe fn pages_protect(ptr: *mut u8, len: usize, prot: i32) -> bool {
        // SAFETY: the caller's guarantee.
        unsafe { mprotect(ptr.cast(), len, prot) == 0 }
    }

    /// # Safety
    /// `ptr` and `len` must be a whole mapping from `pages_new`.
    pub unsafe fn pages_free(ptr: *mut u8, len: usize) {
        // SAFETY: the caller's guarantee.
        unsafe { munmap(ptr.cast(), len) };
    }

    const MEMBARRIER_CMD_GLOBAL: i64 = 1;
    const MEMBARRIER_CMD_PRIVATE_EXPEDITED: i64 = 8;
    const MEMBARRIER_CMD_REGISTER_PRIVATE_EXPEDITED: i64 = 16;
    const SYS_MEMBARRIER: i64 = 324;

    static EXPEDITED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

    pub fn membarrier_register() {
        EXPEDITED.get_or_init(|| {
            // SAFETY: plain syscall.
            unsafe { syscall(SYS_MEMBARRIER, MEMBARRIER_CMD_REGISTER_PRIVATE_EXPEDITED, 0, 0) == 0 }
        });
    }

    pub fn membarrier() -> Result<(), String> {
        let cmd =
            if *EXPEDITED.get().unwrap_or(&false) { MEMBARRIER_CMD_PRIVATE_EXPEDITED } else { MEMBARRIER_CMD_GLOBAL };
        // SAFETY: plain syscall.
        if unsafe { syscall(SYS_MEMBARRIER, cmd, 0, 0) } != 0 {
            return Err(format!("membarrier({cmd}) failed: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::System::Memory::{
        VirtualAlloc, VirtualFree, VirtualProtect, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ,
        PAGE_EXECUTE_READWRITE, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
    };
    use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    use windows_sys::Win32::System::Threading::{FlushProcessWriteBuffers, GetCurrentThreadId};

    /// Windows has one thread id for both of Linux's: it is what
    /// `pthread_create` here hands the guest.
    pub fn pthread_self() -> u64 {
        // SAFETY: no preconditions.
        u64::from(unsafe { GetCurrentThreadId() })
    }

    pub fn gettid() -> i32 {
        // SAFETY: no preconditions.
        unsafe { GetCurrentThreadId() as i32 }
    }

    /// The performance counter as seconds and nanoseconds. `GetCNTPCT` in
    /// `native/shim.cpp` does the same arithmetic.
    pub fn monotonic() -> [i64; 2] {
        let (mut count, mut freq) = (0i64, 0i64);
        // SAFETY: two local integers; neither call can fail since Windows XP.
        unsafe {
            QueryPerformanceCounter(&mut count);
            QueryPerformanceFrequency(&mut freq);
        }
        [count / freq, (count % freq) * 1_000_000_000 / freq]
    }

    /// Fresh zeroed read-write pages.
    pub fn pages_new(len: usize) -> Option<*mut u8> {
        // SAFETY: a fresh allocation aliases nothing.
        let p = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        (!p.is_null()).then_some(p.cast())
    }

    /// # Safety
    /// `ptr..ptr + len` must be pages the caller owns. `prot` is Linux's bits.
    pub unsafe fn pages_protect(ptr: *mut u8, len: usize, prot: i32) -> bool {
        let flags = match (prot & 4 != 0, prot & 2 != 0, prot & 1 != 0) {
            (true, true, _) => PAGE_EXECUTE_READWRITE,
            (true, false, _) => PAGE_EXECUTE_READ,
            (false, true, _) => PAGE_READWRITE,
            (false, false, true) => PAGE_READONLY,
            (false, false, false) => PAGE_NOACCESS,
        };
        let mut old = 0;
        // SAFETY: the caller's guarantee.
        unsafe { VirtualProtect(ptr.cast(), len, flags, &mut old) != 0 }
    }

    /// # Safety
    /// `ptr` must be a whole allocation from `pages_new`.
    pub unsafe fn pages_free(ptr: *mut u8, _len: usize) {
        // SAFETY: the caller's guarantee.
        unsafe { VirtualFree(ptr.cast(), 0, MEM_RELEASE) };
    }

    pub fn membarrier_register() {}

    pub fn membarrier() -> Result<(), String> {
        // SAFETY: no preconditions; an IPI to every processor running us.
        unsafe { FlushProcessWriteBuffers() };
        Ok(())
    }
}
