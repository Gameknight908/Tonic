//! Linux `mmap` behaviour on top of one large reservation (spec 06 section 3).
//!
//! Windows cannot free part of an allocation, so the guest never gets its own
//! `VirtualAlloc`s. One arena is reserved up front; `mmap` commits pages inside
//! it, `munmap` decommits them, and this file keeps the record of what is
//! mapped. Pages are 4 KiB on both systems. Guest address equals host address.
//!
//! Not done yet: lazy commit for `MAP_NORESERVE`, and file mappings.
//! `PROT_EXEC` is remembered but never granted: the translator only reads code.

use std::collections::BTreeMap;

pub const PAGE: usize = 4096;
pub const PROT_READ: u32 = 1;
pub const PROT_WRITE: u32 = 2;
pub const PROT_EXEC: u32 = 4;

/// Linux errno values, which is what the guest must see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Errno {
    NoMem = 12,
    Inval = 22,
}

/// Where a new mapping should go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Any,
    /// Use this address if it is free, else anywhere.
    Hint(usize),
    /// `MAP_FIXED`: exactly here, replacing whatever is there.
    Fixed(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Region {
    end: usize,
    prot: u32,
}

/// The guest's address space.
pub struct Arena {
    base: usize,
    len: usize,
    /// Mapped ranges, `start -> Region`, never overlapping.
    regions: BTreeMap<usize, Region>,
}

fn round_up(len: usize) -> Option<usize> {
    len.checked_add(PAGE - 1).map(|v| v & !(PAGE - 1))
}

impl Arena {
    /// Reserve `len` bytes of address space. Nothing is committed.
    pub fn new(len: usize) -> Result<Arena, Errno> {
        let len = round_up(len).filter(|&l| l > 0).ok_or(Errno::Inval)?;
        let base = sys::reserve(len).ok_or(Errno::NoMem)?;
        Ok(Arena { base, len, regions: BTreeMap::new() })
    }

    pub fn base(&self) -> usize {
        self.base
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    /// Every mapped range as `(start, end, prot)`, in address order.
    pub fn regions(&self) -> impl Iterator<Item = (usize, usize, u32)> + '_ {
        self.regions.iter().map(|(&start, r)| (start, r.end, r.prot))
    }

    fn range(&self, addr: usize, len: usize) -> Result<(usize, usize), Errno> {
        if addr % PAGE != 0 || len == 0 {
            return Err(Errno::Inval);
        }
        let end = round_up(len).and_then(|l| addr.checked_add(l)).ok_or(Errno::Inval)?;
        if addr < self.base || end > self.base + self.len {
            return Err(Errno::NoMem);
        }
        Ok((addr, end))
    }

    /// Protection of the page at `addr`, or `None` if it is not mapped.
    pub fn prot_at(&self, addr: usize) -> Option<u32> {
        let (_, r) = self.regions.range(..=addr).next_back()?;
        (addr < r.end).then_some(r.prot)
    }

    fn covered(&self, start: usize, end: usize) -> bool {
        let mut at = start;
        while at < end {
            match self.regions.range(..=at).next_back() {
                Some((_, r)) if at < r.end => at = r.end,
                _ => return false,
            }
        }
        true
    }

    fn is_free(&self, start: usize, end: usize) -> bool {
        self.regions.range(..end).next_back().map_or(true, |(_, r)| r.end <= start)
    }

    fn find_free(&self, len: usize) -> Option<usize> {
        let mut at = self.base;
        for (&start, r) in &self.regions {
            if start - at >= len {
                return Some(at);
            }
            at = r.end;
        }
        (self.base + self.len - at >= len).then_some(at)
    }

    /// Make `addr` a region boundary.
    fn split(&mut self, addr: usize) {
        if let Some((&start, &r)) = self.regions.range(..addr).next_back() {
            if addr < r.end {
                self.regions.insert(start, Region { end: addr, prot: r.prot });
                self.regions.insert(addr, r);
            }
        }
    }

    /// The mapped sub-ranges of `[start, end)`, after splitting at both ends.
    fn pieces(&mut self, start: usize, end: usize) -> Vec<(usize, Region)> {
        self.split(start);
        self.split(end);
        self.regions.range(start..end).map(|(&s, &r)| (s, r)).collect()
    }

    /// Anonymous private mapping. New pages read as zero.
    pub fn mmap(&mut self, place: Place, len: usize, prot: u32) -> Result<usize, Errno> {
        let size = round_up(len).filter(|&l| l > 0).ok_or(Errno::Inval)?;
        let start = match place {
            Place::Fixed(a) => {
                let (s, e) = self.range(a, size)?;
                self.munmap(s, e - s)?;
                s
            }
            Place::Hint(a) => match self.range(a, size) {
                Ok((s, e)) if self.is_free(s, e) => s,
                _ => self.find_free(size).ok_or(Errno::NoMem)?,
            },
            Place::Any => self.find_free(size).ok_or(Errno::NoMem)?,
        };
        if !sys::commit(start, size, prot) {
            return Err(Errno::NoMem);
        }
        self.regions.insert(start, Region { end: start + size, prot });
        Ok(start)
    }

    /// Unmap any page range; unmapped holes inside it are fine.
    pub fn munmap(&mut self, addr: usize, len: usize) -> Result<(), Errno> {
        let (start, end) = self.range(addr, len)?;
        for (s, r) in self.pieces(start, end) {
            if !sys::decommit(s, r.end - s) {
                return Err(Errno::NoMem);
            }
            self.regions.remove(&s);
        }
        Ok(())
    }

    /// Fails with `ENOMEM`, changing nothing, if any page is unmapped.
    pub fn mprotect(&mut self, addr: usize, len: usize, prot: u32) -> Result<(), Errno> {
        let (start, end) = self.range(addr, len)?;
        if !self.covered(start, end) {
            return Err(Errno::NoMem);
        }
        for (s, r) in self.pieces(start, end) {
            if !sys::protect(s, r.end - s, prot) {
                return Err(Errno::NoMem);
            }
            self.regions.insert(s, Region { end: r.end, prot });
        }
        Ok(())
    }

    /// `madvise(MADV_DONTNEED)`: mapped pages read as zero again.
    pub fn dont_need(&mut self, addr: usize, len: usize) -> Result<(), Errno> {
        let (start, end) = self.range(addr, len)?;
        let whole = self.covered(start, end);
        for (s, r) in self.pieces(start, end) {
            if !(sys::decommit(s, r.end - s) && sys::commit(s, r.end - s, r.prot)) {
                return Err(Errno::NoMem);
            }
        }
        if whole {
            Ok(())
        } else {
            Err(Errno::NoMem)
        }
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        sys::release(self.base, self.len);
    }
}

#[cfg(windows)]
mod sys {
    use super::{PROT_READ, PROT_WRITE};
    use windows_sys::Win32::System::Memory::*;

    fn flags(prot: u32) -> PAGE_PROTECTION_FLAGS {
        if prot & PROT_WRITE != 0 {
            PAGE_READWRITE
        } else if prot & (PROT_READ | super::PROT_EXEC) != 0 {
            PAGE_READONLY
        } else {
            PAGE_NOACCESS
        }
    }

    pub fn reserve(len: usize) -> Option<usize> {
        // SAFETY: a fresh reservation at an address of the system's choosing.
        let p = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE, PAGE_NOACCESS) };
        (!p.is_null()).then_some(p as usize)
    }

    pub fn commit(addr: usize, len: usize, prot: u32) -> bool {
        // SAFETY: `addr..addr+len` lies inside our own reservation.
        unsafe { !VirtualAlloc(addr as _, len, MEM_COMMIT, flags(prot)).is_null() }
    }

    pub fn decommit(addr: usize, len: usize) -> bool {
        // SAFETY: as above.
        unsafe { VirtualFree(addr as _, len, MEM_DECOMMIT) != 0 }
    }

    pub fn protect(addr: usize, len: usize, prot: u32) -> bool {
        let mut old = 0;
        // SAFETY: as above; the pages are committed.
        unsafe { VirtualProtect(addr as _, len, flags(prot), &mut old) != 0 }
    }

    pub fn release(addr: usize, _len: usize) {
        // SAFETY: `addr` is the base of our reservation.
        unsafe { VirtualFree(addr as _, 0, MEM_RELEASE) };
    }
}

#[cfg(unix)]
mod sys {
    use super::{PROT_EXEC, PROT_READ, PROT_WRITE};

    fn flags(prot: u32) -> i32 {
        let mut f = libc::PROT_NONE;
        if prot & (PROT_READ | PROT_EXEC) != 0 {
            f |= libc::PROT_READ;
        }
        if prot & PROT_WRITE != 0 {
            f |= libc::PROT_READ | libc::PROT_WRITE;
        }
        f
    }

    const ANON: i32 = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;

    pub fn reserve(len: usize) -> Option<usize> {
        // SAFETY: a fresh mapping at an address of the kernel's choosing.
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_NONE, ANON | libc::MAP_NORESERVE, -1, 0) };
        (p != libc::MAP_FAILED).then_some(p as usize)
    }

    fn replace(addr: usize, len: usize, prot: i32, extra: i32) -> bool {
        // SAFETY: `MAP_FIXED` only ever targets pages inside our own reservation.
        unsafe { libc::mmap(addr as _, len, prot, ANON | libc::MAP_FIXED | extra, -1, 0) != libc::MAP_FAILED }
    }

    pub fn commit(addr: usize, len: usize, prot: u32) -> bool {
        replace(addr, len, flags(prot), 0)
    }

    pub fn decommit(addr: usize, len: usize) -> bool {
        replace(addr, len, libc::PROT_NONE, libc::MAP_NORESERVE)
    }

    pub fn protect(addr: usize, len: usize, prot: u32) -> bool {
        // SAFETY: as above.
        unsafe { libc::mprotect(addr as _, len, flags(prot)) == 0 }
    }

    pub fn release(addr: usize, len: usize) {
        // SAFETY: the whole reservation, once.
        unsafe { libc::munmap(addr as _, len) };
    }
}
