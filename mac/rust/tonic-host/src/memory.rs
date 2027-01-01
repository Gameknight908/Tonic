// SPDX-License-Identifier: GPL-3.0-or-later
//! `mmap`, `mprotect` and `munmap` over `VirtualAlloc`. File mappings are
//! copies: Mach-O segments sit on 4 KiB boundaries, finer than Windows can map.

use std::ffi::{c_int, c_void};
use std::ptr::null;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Storage::FileSystem::ReadFile;
use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::IO::OVERLAPPED;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

// These mirror include/sys/mman.h.
const PROT_READ: c_int = 1;
const PROT_WRITE: c_int = 2;
const PROT_EXEC: c_int = 4;
const MAP_FIXED: c_int = 0x10;
const MAP_ANONYMOUS: c_int = 0x20;
const MAP_FAILED: *mut c_void = usize::MAX as *mut c_void;

const ENOMEM: c_int = 12;
const EINVAL: c_int = 22;
const EIO: c_int = 5;

unsafe extern "C" {
    fn _errno() -> *mut c_int;
    fn _get_osfhandle(fd: c_int) -> isize;
}

fn set_errno(value: c_int) {
    unsafe { *_errno() = value }
}

fn protection(prot: c_int) -> PAGE_PROTECTION_FLAGS {
    match (prot & PROT_EXEC != 0, prot & PROT_WRITE != 0, prot & PROT_READ != 0) {
        (true, true, _) => PAGE_EXECUTE_READWRITE,
        (true, false, true) => PAGE_EXECUTE_READ,
        (true, false, false) => PAGE_EXECUTE,
        (false, true, _) => PAGE_READWRITE,
        (false, false, true) => PAGE_READONLY,
        (false, false, false) => PAGE_NOACCESS,
    }
}

fn read_at(fd: c_int, offset: i64, into: &mut [u8]) -> bool {
    let handle = unsafe { _get_osfhandle(fd) };
    if handle == -1 || offset < 0 {
        return false;
    }
    let mut done = 0usize;
    while done < into.len() {
        let at = offset as u64 + done as u64;
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        overlapped.Anonymous.Anonymous.Offset = at as u32;
        overlapped.Anonymous.Anonymous.OffsetHigh = (at >> 32) as u32;
        let want = (into.len() - done).min(1 << 30) as u32;
        let mut got = 0u32;
        let ok = unsafe {
            ReadFile(handle as HANDLE, into[done..].as_mut_ptr(), want, &mut got, &mut overlapped)
        };
        // Past the end of the file the mapping reads as zeros, which it already is.
        if ok == 0 || got == 0 {
            return done > 0;
        }
        done += got as usize;
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mmap(
    address: *mut c_void,
    length: usize,
    prot: c_int,
    flags: c_int,
    fd: c_int,
    offset: i64,
) -> *mut c_void {
    if length == 0 {
        set_errno(EINVAL);
        return MAP_FAILED;
    }
    let anonymous = flags & MAP_ANONYMOUS != 0;
    let fill_prot = if anonymous { protection(prot) } else { PAGE_READWRITE };
    // Mapped with no access is address space only, as on a Mac: committing it
    // makes Windows grow the page file for memory nothing will touch.
    // `mprotect` commits what is later allowed.
    let empty = anonymous && prot == 0;
    let at = unsafe {
        if flags & MAP_FIXED != 0 {
            // Inside an earlier reservation. Dropping the pages first gives the
            // fresh zeros that replacing a mapping gives on POSIX.
            let dropped = VirtualFree(address, length, MEM_DECOMMIT) != 0;
            if !empty {
                VirtualAlloc(address, length, MEM_COMMIT, fill_prot)
            } else if dropped {
                address
            } else {
                std::ptr::null_mut()
            }
        } else if empty {
            VirtualAlloc(null(), length, MEM_RESERVE, PAGE_NOACCESS)
        } else {
            VirtualAlloc(null(), length, MEM_RESERVE | MEM_COMMIT, fill_prot)
        }
    };
    if at.is_null() {
        set_errno(ENOMEM);
        return MAP_FAILED;
    }
    if !anonymous {
        let into = unsafe { std::slice::from_raw_parts_mut(at.cast::<u8>(), length) };
        if !read_at(fd, offset, into) {
            set_errno(EIO);
            return MAP_FAILED;
        }
        if unsafe { mprotect(at, length, prot) } != 0 {
            return MAP_FAILED;
        }
    }
    at
}

/// Takes away access to the pages in use, keeping what is in them. Those only
/// reserved have none to lose. False if any of the range is not mapped.
fn shut(address: *mut c_void, length: usize) -> bool {
    let end = address as usize + length;
    let mut at = address as usize;
    let mut old = 0;
    while at < end {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { VirtualQuery(at as *const c_void, &mut info, size_of_val(&info)) } == 0 || info.State == MEM_FREE {
            return false;
        }
        let next = (info.BaseAddress as usize + info.RegionSize).min(end);
        if info.State == MEM_COMMIT
            && unsafe { VirtualProtect(at as *const c_void, next - at, PAGE_NOACCESS, &mut old) } == 0
        {
            return false;
        }
        at = next;
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mprotect(address: *mut c_void, length: usize, prot: c_int) -> c_int {
    let wanted = protection(prot);
    let mut old = 0;
    let mut done = unsafe { VirtualProtect(address, length, wanted, &mut old) } != 0;
    // It fails on pages that are only reserved (see `mmap`).
    if !done && !address.is_null() {
        done = if prot == 0 {
            shut(address, length)
        } else {
            unsafe {
                !VirtualAlloc(address, length, MEM_COMMIT, wanted).is_null()
                    && VirtualProtect(address, length, wanted, &mut old) != 0
            }
        };
    }
    if !done {
        set_errno(EINVAL);
        return -1;
    }
    if prot & PROT_EXEC != 0 {
        unsafe { FlushInstructionCache(GetCurrentProcess(), address, length) };
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn munmap(address: *mut c_void, length: usize) -> c_int {
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { VirtualQuery(address, &mut info, size_of_val(&info)) } == 0 {
        set_errno(EINVAL);
        return -1;
    }
    // A whole reservation is released; part of one only gives its pages back.
    let mut end = address as usize;
    let mut next: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    while unsafe { VirtualQuery(end as *const c_void, &mut next, size_of_val(&next)) } != 0
        && next.AllocationBase == info.AllocationBase
        && next.State != MEM_FREE
    {
        end = next.BaseAddress as usize + next.RegionSize;
    }
    let whole = info.AllocationBase == address && length >= end - address as usize;
    let ok = unsafe {
        if whole {
            VirtualFree(address, 0, MEM_RELEASE)
        } else {
            VirtualFree(address, length, MEM_DECOMMIT)
        }
    };
    if ok == 0 {
        set_errno(EINVAL);
        return -1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `tlv.rs` calls into the C++, which a test of this crate alone has not got.
    #[unsafe(no_mangle)]
    extern "C" fn nightcap_tlv_resolve() {}

    const PIECE: usize = 1 << 16;
    const ALL: usize = 256 << 20;
    const RW: c_int = PROT_READ | PROT_WRITE;

    fn page(at: *mut u8) -> (u32, u32) {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        assert_ne!(unsafe { VirtualQuery(at.cast(), &mut info, size_of_val(&info)) }, 0);
        (info.State, if info.State == MEM_COMMIT { info.Protect } else { 0 })
    }

    fn map(at: *mut u8, length: usize, prot: c_int, flags: c_int) -> *mut u8 {
        let got = unsafe { mmap(at.cast(), length, prot, flags | MAP_ANONYMOUS, -1, 0) };
        assert_ne!(got, MAP_FAILED);
        got.cast()
    }

    fn protect(at: *mut u8, length: usize, prot: c_int) -> c_int {
        unsafe { mprotect(at.cast(), length, prot) }
    }

    /// A Mac gives no memory to a mapping with no access. Committing it made
    /// Windows grow the page file by tens of gigabytes as the client started.
    #[test]
    fn no_access_takes_no_memory_until_it_is_allowed() {
        let at = map(std::ptr::null_mut(), ALL, 0, 0);
        let (second, last) = unsafe { (at.add(PIECE), at.add(ALL - PIECE)) };
        assert_eq!(page(at).0, MEM_RESERVE);
        // The tail is trimmed off, as when aligning.
        assert_eq!(unsafe { munmap(last.cast(), PIECE) }, 0);

        // Only what is allowed gets memory, and it reads as zeros.
        assert_eq!(protect(at, PIECE, RW), 0);
        assert_eq!(page(at), (MEM_COMMIT, PAGE_READWRITE));
        assert_eq!(page(second).0, MEM_RESERVE);
        assert_eq!(unsafe { at.read() }, 0);
        unsafe { at.write(7) };

        // A range only partly in use keeps what was in it.
        assert_eq!(protect(at, 2 * PIECE, RW), 0);
        assert_eq!(page(second), (MEM_COMMIT, PAGE_READWRITE));
        assert_eq!(unsafe { at.read() }, 7);

        // No access over used and unused pages, then back: nothing is lost.
        assert_eq!(protect(at, 3 * PIECE, 0), 0);
        assert_eq!(page(at), (MEM_COMMIT, PAGE_NOACCESS));
        assert_eq!(page(unsafe { at.add(2 * PIECE) }).0, MEM_RESERVE);
        assert_eq!(protect(at, PIECE, PROT_READ), 0);
        assert_eq!(unsafe { at.read() }, 7);

        // Mapping nothing over it gives the memory back, and zeros after.
        assert_eq!(map(at, PIECE, 0, MAP_FIXED), at);
        assert_eq!(page(at).0, MEM_RESERVE);
        assert_eq!(protect(at, PIECE, RW), 0);
        assert_eq!(unsafe { at.read() }, 0);

        assert_eq!(unsafe { munmap(at.cast(), ALL) }, 0);
        // What is not mapped at all is still an error.
        assert_eq!(protect(at, PIECE, RW), -1);
        assert_eq!(protect(at, PIECE, 0), -1);
        assert_eq!(protect(std::ptr::null_mut(), PIECE, RW), -1);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sysconf(name: c_int) -> std::ffi::c_long {
    let mut info: SYSTEM_INFO = unsafe { std::mem::zeroed() };
    unsafe { GetSystemInfo(&mut info) };
    // The numbers are the ones in include/unistd.h.
    match name {
        30 => info.dwPageSize as std::ffi::c_long,
        84 => info.dwNumberOfProcessors as std::ffi::c_long,
        85 => {
            let mut memory: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
            memory.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            unsafe { GlobalMemoryStatusEx(&mut memory) };
            (memory.ullTotalPhys / u64::from(info.dwPageSize)) as std::ffi::c_long
        }
        _ => {
            set_errno(EINVAL);
            -1
        }
    }
}
