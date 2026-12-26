//! Loading arm64 Android shared objects for the translator (spec 06 section 1).
//!
//! The image is data to the host: it is never mapped executable. Constructors
//! are not run here; [`Image::init`] lists them for the translator. Symbol
//! versions are not checked: imports resolve by name.
//!
//! Every value from the file is bounds-checked. A malformed file is an error,
//! never a panic or a stray write.

mod packed;

use crate::mem::{Arena, Place, PAGE, PROT_EXEC, PROT_READ, PROT_WRITE};
use std::collections::BTreeMap;
use std::fmt;

const EM_AARCH64: u16 = 183;
const ET_DYN: u16 = 3;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_TLS: u32 = 7;
const PT_GNU_RELRO: u32 = 0x6474_e552;

const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_PLTRELSZ: u64 = 2;
const DT_HASH: u64 = 4;
const DT_STRTAB: u64 = 5;
const DT_SYMTAB: u64 = 6;
const DT_RELA: u64 = 7;
const DT_RELASZ: u64 = 8;
const DT_STRSZ: u64 = 10;
const DT_INIT: u64 = 12;
const DT_REL: u64 = 17;
const DT_PLTREL: u64 = 20;
const DT_TEXTREL: u64 = 22;
const DT_JMPREL: u64 = 23;
const DT_INIT_ARRAY: u64 = 25;
const DT_INIT_ARRAYSZ: u64 = 27;
const DT_RELRSZ: u64 = 35;
const DT_RELR: u64 = 36;
const DT_ANDROID_REL: u64 = 0x6000_000f;
const DT_ANDROID_RELA: u64 = 0x6000_0011;
const DT_ANDROID_RELASZ: u64 = 0x6000_0012;
const DT_ANDROID_RELR: u64 = 0x6fff_e000;
const DT_ANDROID_RELRSZ: u64 = 0x6fff_e001;
const DT_GNU_HASH: u64 = 0x6fff_fef5;

pub const R_AARCH64_NONE: u32 = 0;
pub const R_AARCH64_ABS64: u32 = 257;
pub const R_AARCH64_GLOB_DAT: u32 = 1025;
pub const R_AARCH64_JUMP_SLOT: u32 = 1026;
pub const R_AARCH64_RELATIVE: u32 = 1027;

/// Larger than any real engine; stops a hostile header reserving the machine.
const MAX_SPAN: u64 = 1 << 30;

#[derive(Debug)]
pub enum LoadError {
    Format(&'static str),
    Unsupported(String),
    Memory,
    /// Strong imports nothing provides.
    Unresolved(Vec<String>),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Format(w) => write!(f, "malformed ELF: {w}"),
            LoadError::Unsupported(w) => write!(f, "unsupported ELF: {w}"),
            LoadError::Memory => write!(f, "out of guest address space"),
            LoadError::Unresolved(n) => write!(f, "{} unresolved symbols: {}", n.len(), n.join(" ")),
        }
    }
}

impl std::error::Error for LoadError {}

use LoadError::{Format, Unsupported};

/// How many relocations of each kind were applied, to compare with
/// `llvm-readelf -r`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RelocCounts {
    pub relative: usize,
    pub abs64: usize,
    pub glob_dat: usize,
    pub jump_slot: usize,
    /// Addresses relocated through `RELR`.
    pub relr: usize,
}

/// A loaded object.
#[derive(Debug)]
pub struct Image {
    /// Add to a file virtual address to get the guest address.
    pub bias: u64,
    /// The mapped range.
    pub start: usize,
    pub len: usize,
    pub needed: Vec<String>,
    /// Constructor addresses in the order bionic calls them.
    pub init: Vec<u64>,
    /// Defined global symbols, for `dlsym`.
    pub exports: BTreeMap<String, u64>,
    pub counts: RelocCounts,
}

fn get<const N: usize>(b: &[u8], off: u64) -> Result<[u8; N], LoadError> {
    let off = usize::try_from(off).map_err(|_| Format("offset"))?;
    let s = off.checked_add(N).and_then(|end| b.get(off..end)).ok_or(Format("out of bounds"))?;
    let mut a = [0; N];
    a.copy_from_slice(s);
    Ok(a)
}
fn u16at(b: &[u8], o: u64) -> Result<u16, LoadError> {
    get(b, o).map(u16::from_le_bytes)
}
fn u32at(b: &[u8], o: u64) -> Result<u32, LoadError> {
    get(b, o).map(u32::from_le_bytes)
}
fn u64at(b: &[u8], o: u64) -> Result<u64, LoadError> {
    get(b, o).map(u64::from_le_bytes)
}
fn add(a: u64, b: u64) -> Result<u64, LoadError> {
    a.checked_add(b).ok_or(Format("address overflow"))
}
fn index(base: u64, i: u64, size: u64) -> Result<u64, LoadError> {
    i.checked_mul(size).and_then(|o| base.checked_add(o)).ok_or(Format("address overflow"))
}

struct Segment {
    offset: u64,
    vaddr: u64,
    filesz: u64,
    memsz: u64,
    flags: u32,
}

struct Headers {
    loads: Vec<Segment>,
    dynamic: (u64, u64),
    relro: Option<(u64, u64)>,
}

fn headers(file: &[u8]) -> Result<Headers, LoadError> {
    if get::<4>(file, 0)? != *b"\x7fELF" {
        return Err(Format("magic"));
    }
    if get::<2>(file, 4)? != [2, 1] {
        return Err(Unsupported("not 64-bit little-endian".into()));
    }
    if u16at(file, 16)? != ET_DYN {
        return Err(Unsupported("not a shared object".into()));
    }
    let machine = u16at(file, 18)?;
    if machine != EM_AARCH64 {
        return Err(Unsupported(format!("machine {machine}, expected arm64")));
    }
    let phoff = u64at(file, 32)?;
    let phentsize = u64::from(u16at(file, 54)?);
    let phnum = u64::from(u16at(file, 56)?);
    if phentsize != 56 {
        return Err(Format("program header size"));
    }
    let mut h = Headers { loads: Vec::new(), dynamic: (0, 0), relro: None };
    for i in 0..phnum {
        let p = index(phoff, i, phentsize)?;
        let kind = u32at(file, p)?;
        let flags = u32at(file, add(p, 4)?)?;
        let offset = u64at(file, add(p, 8)?)?;
        let vaddr = u64at(file, add(p, 16)?)?;
        let filesz = u64at(file, add(p, 32)?)?;
        let memsz = u64at(file, add(p, 40)?)?;
        match kind {
            PT_LOAD => {
                if filesz > memsz {
                    return Err(Format("segment file size"));
                }
                h.loads.push(Segment { offset, vaddr, filesz, memsz, flags });
            }
            PT_DYNAMIC => h.dynamic = (vaddr, memsz),
            PT_GNU_RELRO => h.relro = Some((vaddr, memsz)),
            PT_TLS => return Err(Unsupported("PT_TLS".into())),
            _ => {}
        }
    }
    if h.loads.is_empty() || h.dynamic.1 == 0 {
        return Err(Format("no loadable or dynamic segment"));
    }
    Ok(h)
}

/// The mapped image, addressed by file virtual address.
struct Mapped<'a> {
    mem: &'a mut [u8],
    low: u64,
}

impl Mapped<'_> {
    fn off(&self, vaddr: u64) -> Result<u64, LoadError> {
        vaddr.checked_sub(self.low).ok_or(Format("address below image"))
    }
    fn u32(&self, vaddr: u64) -> Result<u32, LoadError> {
        u32at(self.mem, self.off(vaddr)?)
    }
    fn u64(&self, vaddr: u64) -> Result<u64, LoadError> {
        u64at(self.mem, self.off(vaddr)?)
    }
    fn bytes(&self, vaddr: u64, len: u64) -> Result<&[u8], LoadError> {
        let start = usize::try_from(self.off(vaddr)?).map_err(|_| Format("offset"))?;
        let len = usize::try_from(len).map_err(|_| Format("length"))?;
        start.checked_add(len).and_then(|end| self.mem.get(start..end)).ok_or(Format("out of bounds"))
    }
    fn put(&mut self, vaddr: u64, value: u64) -> Result<(), LoadError> {
        let off = usize::try_from(self.off(vaddr)?).map_err(|_| Format("offset"))?;
        let slot = off.checked_add(8).and_then(|end| self.mem.get_mut(off..end)).ok_or(Format("relocation target"))?;
        slot.copy_from_slice(&value.to_le_bytes());
        Ok(())
    }
}

#[derive(Default)]
struct Dynamic {
    tags: BTreeMap<u64, u64>,
    needed: Vec<u64>,
}

fn dynamic(m: &Mapped<'_>, (vaddr, size): (u64, u64)) -> Result<Dynamic, LoadError> {
    let mut d = Dynamic::default();
    for i in 0..size / 16 {
        let e = index(vaddr, i, 16)?;
        let tag = m.u64(e)?;
        let value = m.u64(add(e, 8)?)?;
        match tag {
            DT_NULL => break,
            DT_NEEDED => d.needed.push(value),
            _ => {
                d.tags.insert(tag, value);
            }
        }
    }
    Ok(d)
}

struct Symbols {
    symtab: u64,
    strtab: u64,
    strsz: u64,
    count: u64,
}

impl Symbols {
    fn string(&self, m: &Mapped<'_>, at: u64) -> Result<String, LoadError> {
        let len = self.strsz.checked_sub(at).ok_or(Format("string offset"))?;
        let s = m.bytes(add(self.strtab, at)?, len)?;
        let end = s.iter().position(|&c| c == 0).ok_or(Format("unterminated string"))?;
        Ok(String::from_utf8_lossy(&s[..end]).into_owned())
    }

    /// `(name, binding, section, value)`.
    fn get(&self, m: &Mapped<'_>, i: u64) -> Result<(String, u8, u16, u64), LoadError> {
        if i >= self.count {
            return Err(Format("symbol index"));
        }
        let e = index(self.symtab, i, 24)?;
        let name = self.string(m, u64::from(m.u32(e)?))?;
        let info = m.u32(add(e, 4)?)?;
        let binding = (info as u8) >> 4;
        let shndx = (info >> 16) as u16;
        Ok((name, binding, shndx, m.u64(add(e, 8)?)?))
    }
}

/// Neither table says how long `.dynsym` is directly in the GNU case: take the
/// highest bucket and walk its chain to the end marker.
fn symbol_count(m: &Mapped<'_>, d: &Dynamic) -> Result<u64, LoadError> {
    if let Some(&h) = d.tags.get(&DT_HASH) {
        return Ok(u64::from(m.u32(add(h, 4)?)?));
    }
    let &h = d.tags.get(&DT_GNU_HASH).ok_or(Format("no hash table"))?;
    let nbuckets = u64::from(m.u32(h)?);
    let symoffset = u64::from(m.u32(add(h, 4)?)?);
    let bloom = u64::from(m.u32(add(h, 8)?)?);
    let buckets = index(add(h, 16)?, bloom, 8)?;
    let chains = index(buckets, nbuckets, 4)?;
    let mut last = 0;
    for i in 0..nbuckets {
        last = last.max(u64::from(m.u32(index(buckets, i, 4)?)?));
    }
    if last < symoffset {
        return Ok(symoffset);
    }
    while m.u32(index(chains, last - symoffset, 4)?)? & 1 == 0 {
        last += 1;
    }
    Ok(last + 1)
}

const STB_GLOBAL: u8 = 1;
const STB_WEAK: u8 = 2;

/// Map `file` into `arena` and relocate it.
///
/// `resolve` answers imports by name. A definition inside the object wins over
/// it. An unresolved weak import is left as zero, as on Android.
pub fn load(file: &[u8], arena: &mut Arena, resolve: &mut dyn FnMut(&str) -> Option<u64>) -> Result<Image, LoadError> {
    let h = headers(file)?;
    let page = PAGE as u64;
    let low = h.loads.iter().map(|s| s.vaddr).min().unwrap_or(0) & !(page - 1);
    let mut high = 0;
    for s in &h.loads {
        high = high.max(add(s.vaddr, s.memsz)?);
    }
    let span = add(high, page - 1)? & !(page - 1);
    let span = span.checked_sub(low).filter(|&s| s > 0 && s <= MAX_SPAN).ok_or(Format("image size"))?;
    let len = span as usize;

    let start = arena.mmap(Place::Any, len, PROT_READ | PROT_WRITE).map_err(|_| LoadError::Memory)?;
    match relocate(file, &h, start, len, low, resolve) {
        Ok(image) => match protect(arena, &h, start, len, low) {
            Ok(()) => Ok(image),
            Err(e) => {
                let _ = arena.munmap(start, len);
                Err(e)
            }
        },
        Err(e) => {
            let _ = arena.munmap(start, len);
            Err(e)
        }
    }
}

fn relocate(
    file: &[u8],
    h: &Headers,
    start: usize,
    len: usize,
    low: u64,
    resolve: &mut dyn FnMut(&str) -> Option<u64>,
) -> Result<Image, LoadError> {
    // SAFETY: `arena.mmap` just returned `len` readable, writable, zeroed
    // bytes at `start`, and nothing else has a reference to them.
    let mem = unsafe { std::slice::from_raw_parts_mut(start as *mut u8, len) };
    let mut m = Mapped { mem, low };
    for s in &h.loads {
        let from = usize::try_from(s.offset).map_err(|_| Format("offset"))?;
        let n = usize::try_from(s.filesz).map_err(|_| Format("size"))?;
        let src = from.checked_add(n).and_then(|end| file.get(from..end)).ok_or(Format("segment past end of file"))?;
        let to = usize::try_from(m.off(s.vaddr)?).map_err(|_| Format("offset"))?;
        let dst = to.checked_add(n).and_then(|end| m.mem.get_mut(to..end)).ok_or(Format("segment placement"))?;
        dst.copy_from_slice(src);
    }

    let bias = (start as u64).wrapping_sub(low);
    let d = dynamic(&m, h.dynamic)?;
    let tag = |t: u64| d.tags.get(&t).copied();
    for (t, what) in [(DT_REL, "DT_REL"), (DT_ANDROID_REL, "DT_ANDROID_REL"), (DT_TEXTREL, "text relocations")] {
        if d.tags.contains_key(&t) {
            return Err(Unsupported(what.into()));
        }
    }
    let syms = Symbols {
        symtab: tag(DT_SYMTAB).ok_or(Format("no symbol table"))?,
        strtab: tag(DT_STRTAB).ok_or(Format("no string table"))?,
        strsz: tag(DT_STRSZ).ok_or(Format("no string table size"))?,
        count: symbol_count(&m, &d)?,
    };
    // A count no file could hold means the hash table is junk.
    if syms.count > len as u64 / 24 {
        return Err(Format("symbol count"));
    }

    let needed = d.needed.iter().map(|&n| syms.string(&m, n)).collect::<Result<Vec<_>, _>>()?;

    let mut counts = RelocCounts::default();

    for (at, size) in [(tag(DT_RELR), tag(DT_RELRSZ)), (tag(DT_ANDROID_RELR), tag(DT_ANDROID_RELRSZ))] {
        let Some(at) = at else { continue };
        let size = size.ok_or(Format("RELR size"))?;
        let words = m.bytes(at, size)?.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap()));
        let words: Vec<u64> = words.collect();
        counts.relr += packed::relr(&words, |vaddr| {
            let old = m.u64(vaddr)?;
            m.put(vaddr, old.wrapping_add(bias))
        })?;
    }

    // `(offset, info, addend)` from all three encodings.
    let mut relocs: Vec<(u64, u64, i64)> = Vec::new();
    if tag(DT_JMPREL).is_some() && tag(DT_PLTREL) != Some(DT_RELA) {
        return Err(Unsupported("PLT relocations without addends".into()));
    }
    for (at, size) in [(tag(DT_RELA), tag(DT_RELASZ)), (tag(DT_JMPREL), tag(DT_PLTRELSZ))] {
        let Some(at) = at else { continue };
        let table = m.bytes(at, size.ok_or(Format("relocation table size"))?)?;
        for e in table.chunks_exact(24) {
            let w = |i: usize| u64::from_le_bytes(e[i * 8..i * 8 + 8].try_into().unwrap());
            relocs.push((w(0), w(1), w(2) as i64));
        }
    }
    if let Some(at) = tag(DT_ANDROID_RELA) {
        let size = tag(DT_ANDROID_RELASZ).ok_or(Format("packed relocation size"))?;
        let limit = len / 8;
        packed::aps2(m.bytes(at, size)?, limit, |offset, info, addend| relocs.push((offset, info, addend)))?;
    }

    let mut unresolved = Vec::new();
    let mut values: BTreeMap<u64, Option<u64>> = BTreeMap::new();
    for (offset, info, addend) in relocs {
        let kind = info as u32;
        let sym = info >> 32;
        let mut symbol = |m: &Mapped<'_>| -> Result<u64, LoadError> {
            if sym == 0 {
                return Ok(0);
            }
            if let Some(v) = values.get(&sym) {
                return Ok(v.unwrap_or(0));
            }
            let (name, binding, shndx, value) = syms.get(m, sym)?;
            let v = if shndx != 0 {
                Some(bias.wrapping_add(value))
            } else {
                resolve(&name).or_else(|| (binding == STB_WEAK).then_some(0))
            };
            if v.is_none() {
                unresolved.push(name);
            }
            values.insert(sym, v);
            Ok(v.unwrap_or(0))
        };
        let value = match kind {
            R_AARCH64_NONE => continue,
            R_AARCH64_RELATIVE => {
                counts.relative += 1;
                bias.wrapping_add(addend as u64)
            }
            R_AARCH64_ABS64 => {
                counts.abs64 += 1;
                symbol(&m)?.wrapping_add(addend as u64)
            }
            R_AARCH64_GLOB_DAT => {
                counts.glob_dat += 1;
                symbol(&m)?.wrapping_add(addend as u64)
            }
            R_AARCH64_JUMP_SLOT => {
                counts.jump_slot += 1;
                symbol(&m)?.wrapping_add(addend as u64)
            }
            other => return Err(Unsupported(format!("relocation type {other}"))),
        };
        m.put(offset, value)?;
    }
    if !unresolved.is_empty() {
        unresolved.sort();
        return Err(LoadError::Unresolved(unresolved));
    }

    let mut exports = BTreeMap::new();
    for i in 1..syms.count {
        let (name, binding, shndx, value) = syms.get(&m, i)?;
        if shndx != 0 && (binding == STB_GLOBAL || binding == STB_WEAK) && !name.is_empty() {
            exports.insert(name, bias.wrapping_add(value));
        }
    }

    let mut init = Vec::new();
    if let Some(f) = tag(DT_INIT) {
        init.push(bias.wrapping_add(f));
    }
    if let Some(at) = tag(DT_INIT_ARRAY) {
        let size = tag(DT_INIT_ARRAYSZ).ok_or(Format("init array size"))?;
        for c in m.bytes(at, size)?.chunks_exact(8) {
            let f = u64::from_le_bytes(c.try_into().unwrap());
            if f != 0 && f != u64::MAX {
                init.push(f);
            }
        }
    }

    Ok(Image { bias, start, len, needed, init, exports, counts })
}

/// Apply segment protections and RELRO. Execute permission is recorded by the
/// arena but never granted to the host.
fn protect(arena: &mut Arena, h: &Headers, start: usize, len: usize, low: u64) -> Result<(), LoadError> {
    let page = PAGE as u64;
    let host = |vaddr: u64| start + (vaddr - low) as usize;
    for s in &h.loads {
        let mut prot = 0;
        if s.flags & 4 != 0 {
            prot |= PROT_READ;
        }
        if s.flags & 2 != 0 {
            prot |= PROT_WRITE;
        }
        if s.flags & 1 != 0 {
            prot |= PROT_EXEC;
        }
        let from = s.vaddr & !(page - 1);
        let size = (s.vaddr + s.memsz - from) as usize;
        if size != 0 {
            arena.mprotect(host(from), size, prot).map_err(|_| LoadError::Memory)?;
        }
    }
    if let Some((vaddr, size)) = h.relro {
        // Whole pages only, rounding the end down, so writable data that
        // shares the last page stays writable.
        let from = vaddr & !(page - 1);
        let to = add(vaddr, size)? & !(page - 1);
        // Never re-protect anything outside this image.
        if from < low || to > low + len as u64 {
            return Err(Format("RELRO outside the image"));
        }
        if to > from {
            arena.mprotect(host(from), (to - from) as usize, PROT_READ).map_err(|_| LoadError::Memory)?;
        }
    }
    Ok(())
}
