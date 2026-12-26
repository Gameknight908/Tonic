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
const MAP_NORESERVE: c_int = 0x4000;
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
    let at = unsafe {
        if flags & MAP_FIXED != 0 {
            // Inside an earlier reservation. Dropping the pages first gives the
            // fresh zeros that replacing a mapping gives on POSIX.
            VirtualFree(address, length, MEM_DECOMMIT);
            VirtualAlloc(address, length, MEM_COMMIT, fill_prot)
        } else if flags & MAP_NORESERVE != 0 && prot == 0 {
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

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mprotect(address: *mut c_void, length: usize, prot: c_int) -> c_int {
    let mut old = 0;
    if unsafe { VirtualProtect(address, length, protection(prot), &mut old) } == 0 {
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
