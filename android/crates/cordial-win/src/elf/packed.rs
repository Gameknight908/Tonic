//! The two compressed relocation encodings Android uses.

use super::LoadError::{self, Format};

/// `RELR`: an even word is an address to relocate; an odd word is a bitmap of
/// the 63 words after the last one. Returns how many addresses were visited.
pub(super) fn relr(words: &[u64], mut apply: impl FnMut(u64) -> Result<(), LoadError>) -> Result<usize, LoadError> {
    let mut next = 0u64;
    let mut n = 0;
    for &w in words {
        if w & 1 == 0 {
            apply(w)?;
            n += 1;
            next = w.wrapping_add(8);
        } else {
            for bit in 0..63 {
                if w >> (bit + 1) & 1 != 0 {
                    apply(next.wrapping_add(bit * 8))?;
                    n += 1;
                }
            }
            next = next.wrapping_add(63 * 8);
        }
    }
    Ok(n)
}

struct Sleb<'a>(&'a [u8]);

impl Sleb<'_> {
    fn pop(&mut self) -> Result<u64, LoadError> {
        let mut value = 0u64;
        let mut shift = 0;
        loop {
            let (&byte, rest) = self.0.split_first().ok_or(Format("packed relocations end early"))?;
            self.0 = rest;
            if shift >= 64 {
                return Err(Format("packed relocation number too long"));
            }
            value |= u64::from(byte & 127) << shift;
            shift += 7;
            if byte & 128 == 0 {
                if shift < 64 && byte & 64 != 0 {
                    value |= u64::MAX << shift;
                }
                return Ok(value);
            }
        }
    }
}

const BY_INFO: u64 = 1;
const BY_OFFSET_DELTA: u64 = 2;
const BY_ADDEND: u64 = 4;
const HAS_ADDEND: u64 = 8;

/// `APS2`, decoded as bionic's `for_all_packed_relocs` does. `limit` bounds how
/// many relocations a hostile table can produce.
pub(super) fn aps2(data: &[u8], limit: usize, mut emit: impl FnMut(u64, u64, i64)) -> Result<(), LoadError> {
    let mut d = Sleb(data.strip_prefix(b"APS2").ok_or(Format("packed relocation signature"))?);
    let total = d.pop()?;
    if total > limit as u64 {
        return Err(Format("packed relocation count"));
    }
    let mut offset = d.pop()?;
    let (mut info, mut addend) = (0u64, 0u64);
    let mut done = 0;
    while done < total {
        let size = d.pop()?;
        let flags = d.pop()?;
        if size == 0 || size > total - done {
            return Err(Format("packed relocation group size"));
        }
        let delta = if flags & BY_OFFSET_DELTA != 0 { d.pop()? } else { 0 };
        if flags & BY_INFO != 0 {
            info = d.pop()?;
        }
        let kind = flags & (HAS_ADDEND | BY_ADDEND);
        if kind == HAS_ADDEND | BY_ADDEND {
            addend = addend.wrapping_add(d.pop()?);
        } else if kind != HAS_ADDEND {
            addend = 0;
        }
        for _ in 0..size {
            offset = offset.wrapping_add(if flags & BY_OFFSET_DELTA != 0 { delta } else { d.pop()? });
            if flags & BY_INFO == 0 {
                info = d.pop()?;
            }
            if kind == HAS_ADDEND {
                addend = addend.wrapping_add(d.pop()?);
            }
            emit(offset, info, addend as i64);
        }
        done += size;
    }
    Ok(())
}
