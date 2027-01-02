// SPDX-License-Identifier: GPL-3.0-or-later
//! `mmap`, `mprotect` and `munmap` over `VirtualAlloc`. File mappings are
//! copies: Mach-O segments sit on 4 KiB boundaries, finer than Windows can map.

use std::collections::BTreeMap;
use std::ffi::{c_int, c_void};
use std::ptr::null;
use std::sync::{Once, PoisonError, RwLock};

use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, GetLastError, HANDLE, SetLastError};
use windows_sys::Win32::Storage::FileSystem::ReadFile;
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    FlushInstructionCache,
};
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

// Read-write `MAP_NORESERVE` mappings, by start and end. Their pages are
// committed when first used, as a Mac gives them: the renderer's shared buffers
// come by the hundred on joining a game, and most of each is not yet written.
static LAZY: RwLock<BTreeMap<usize, usize>> = RwLock::new(BTreeMap::new());
const PIECE: usize = 1 << 20;

/// The lazy mapping that holds any of `at .. end`.
fn lazy_at(at: usize, end: usize) -> Option<(usize, usize)> {
    let lazy = LAZY.read().unwrap_or_else(PoisonError::into_inner);
    let (&start, &stop) = lazy.range(..end).next_back()?;
    (stop > at).then_some((start, stop))
}

/// Commits what of `length` bytes at `at` is in a lazy mapping. A program's own
/// reads and writes fault and are seen to; a system call given such memory only
/// fails, so this goes before one.
pub fn touch(at: *const u8, length: usize) {
    let (at, end) = (at as usize, (at as usize).saturating_add(length));
    if length == 0 {
        return;
    }
    if let Some((start, stop)) = lazy_at(at, end) {
        let from = at.max(start);
        unsafe { VirtualAlloc(from as *const c_void, end.min(stop) - from, MEM_COMMIT, PAGE_READWRITE) };
    }
}

/// Gives the piece around `at` its memory. False if it is not ours to give.
fn commit_around(at: usize) -> bool {
    let Some((start, stop)) = lazy_at(at, at.saturating_add(1)) else {
        return false;
    };
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { VirtualQuery(at as *const c_void, &mut info, size_of_val(&info)) } == 0 {
        return false;
    }
    // Already there: another thread faulted on it first.
    if info.State == MEM_COMMIT {
        return info.Protect == PAGE_READWRITE;
    }
    let piece = start + (at - start) / PIECE * PIECE;
    info.State == MEM_RESERVE
        && !unsafe { VirtualAlloc(piece as *const c_void, PIECE.min(stop - piece), MEM_COMMIT, PAGE_READWRITE) }
            .is_null()
}

unsafe extern "system" fn commit_on_use(fault: *mut EXCEPTION_POINTERS) -> i32 {
    let record = unsafe { &*(*fault).ExceptionRecord };
    // 0 is a read and 1 a write.
    if record.ExceptionCode != EXCEPTION_ACCESS_VIOLATION || record.ExceptionInformation[0] > 1 {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    let error = unsafe { GetLastError() };
    let done = commit_around(record.ExceptionInformation[1]);
    unsafe { SetLastError(error) };
    if done { EXCEPTION_CONTINUE_EXECUTION } else { EXCEPTION_CONTINUE_SEARCH }
}

fn map_lazy(length: usize) -> *mut c_void {
    static HANDLER: Once = Once::new();
    // First in line, ahead of the handler that reports crashes.
    HANDLER.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(commit_on_use));
    });
    let at = unsafe { VirtualAlloc(null(), length, MEM_RESERVE, PAGE_NOACCESS) };
    if !at.is_null() {
        let end = at as usize + length.next_multiple_of(4096);
        LAZY.write().unwrap_or_else(PoisonError::into_inner).insert(at as usize, end);
    }
    at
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
        } else if anonymous && flags & MAP_NORESERVE != 0 && prot == PROT_READ | PROT_WRITE {
            map_lazy(length)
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
    if wanted == PAGE_READWRITE {
        touch(address.cast(), length);
    }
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
    // As on POSIX, a length ending inside a page takes the whole of it.
    let whole = info.AllocationBase == address && length.next_multiple_of(4096) >= end - address as usize;
    if whole {
        LAZY.write().unwrap_or_else(PoisonError::into_inner).remove(&(address as usize));
    }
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

    /// The renderer's shared buffers: memory comes as they are used.
    #[test]
    fn a_no_reserve_mapping_takes_memory_as_it_is_used() {
        const SIZE: usize = (12 << 20) + 16;
        let at = map(std::ptr::null_mut(), SIZE, RW, MAP_NORESERVE);
        let (middle, last) = unsafe { (at.add(5 << 20), at.add(SIZE - 1)) };
        assert_eq!(page(at).0, MEM_RESERVE);
        assert_eq!(page(last).0, MEM_RESERVE);
        // A write commits its piece alone, and a read of an untouched one is zero.
        unsafe { middle.write_volatile(7) };
        assert_eq!(page(middle), (MEM_COMMIT, PAGE_READWRITE));
        assert_eq!(page(at).0, MEM_RESERVE);
        assert_eq!(unsafe { last.read_volatile() }, 0);
        // A system call cannot fault its way in: `touch` first.
        let path = std::env::temp_dir().join(format!("tonic-lazy-{}", std::process::id()));
        std::fs::write(&path, b"hello").unwrap();
        let mut file = std::fs::File::open(&path).unwrap();
        let into = unsafe { std::slice::from_raw_parts_mut(at.add(9 << 20), 5) };
        assert!(std::io::Read::read(&mut file, into).is_err());
        touch(into.as_ptr(), into.len());
        assert_eq!(std::io::Read::read(&mut file, into).unwrap(), 5);
        assert_eq!(into, b"hello");
        let _ = std::fs::remove_file(path);
        // Allowing the whole of it, as before the GPU takes it, keeps the data.
        assert_eq!(protect(at, SIZE, RW), 0);
        assert_eq!(page(at), (MEM_COMMIT, PAGE_READWRITE));
        assert_eq!(unsafe { (middle.read(), into[0]) }, (7, b'h'));
        assert_eq!(unsafe { munmap(at.cast(), SIZE) }, 0);
        assert!(lazy_at(at as usize, at as usize + 1).is_none());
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
