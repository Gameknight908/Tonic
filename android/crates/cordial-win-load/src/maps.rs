//! `/proc/self/maps`, from what is really mapped (spec 06 section 5): the
//! guest's mappings from the arena's records, the engine's file ranges from the
//! loader, and everything else from Windows. Nothing is left out or renamed;
//! the engine saw the server disconnect upstream (reason 304) without the file.

use std::sync::OnceLock;

/// A file-backed range of the engine: `start`, `end`, offset in the file.
type Segment = (u64, u64, u64);

static ENGINE: OnceLock<(String, Vec<Segment>)> = OnceLock::new();

/// Remember which parts of the loaded image came from which part of `path`.
pub fn record_engine(path: &str, file: &[u8], bias: u64) {
    let path = std::fs::canonicalize(path).map_or_else(|_| path.to_owned(), |p| p.display().to_string());
    let _ = ENGINE.set((unix(&path), segments(file, bias)));
}

/// The file-backed part of each `PT_LOAD` segment, in whole pages.
fn segments(file: &[u8], bias: u64) -> Vec<Segment> {
    let word = |at: usize| file.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));
    let (Some(table), Some(count)) = (word(32), file.get(56..58)) else { return Vec::new() };
    let count = u16::from_le_bytes([count[0], count[1]]);
    let down = |a: u64| a & !0xfff;
    (0..usize::from(count))
        .filter_map(|i| {
            let at = usize::try_from(table).ok()? + i * 56;
            // `PT_LOAD` is 1, in the low half of the first word.
            if word(at)? as u32 != 1 {
                return None;
            }
            let (offset, vaddr, size) = (word(at + 8)?, word(at + 16)?, word(at + 32)?);
            let start = bias.wrapping_add(vaddr);
            (size > 0).then(|| (down(start), down(start + size + 0xfff), down(offset)))
        })
        .collect()
}

/// A Windows path written as the file has them: from a root, with `/`.
fn unix(path: &str) -> String {
    let path = path.strip_prefix(r"\\?\").unwrap_or(path).replace('\\', "/");
    if path.starts_with('/') {
        path
    } else {
        format!("/{path}")
    }
}

/// What the file holds now.
#[cfg(not(windows))]
pub fn text() -> Vec<u8> {
    std::fs::read("/proc/self/maps").unwrap_or_default()
}

#[cfg(windows)]
pub fn text() -> Vec<u8> {
    let engine = ENGINE.get().map(|(path, segments)| (path.as_str(), segments.as_slice()));
    render(&windows::mappings(), engine).into_bytes()
}

/// One mapping: `perms` is Linux's four letters, `name` empty when anonymous.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Mapping {
    start: u64,
    end: u64,
    perms: [u8; 4],
    offset: u64,
    name: String,
}

#[cfg_attr(not(windows), allow(dead_code))]
fn render(mappings: &[Mapping], engine: Option<(&str, &[Segment])>) -> String {
    use std::fmt::Write as _;

    // Cut at the engine's segment edges, and name what lies inside one.
    let mut pieces: Vec<Mapping> = Vec::new();
    for m in mappings {
        let mut cuts = vec![m.start, m.end];
        for &(start, end, _) in engine.map_or(&[][..], |e| e.1) {
            cuts.extend([start, end].into_iter().filter(|&a| a > m.start && a < m.end));
        }
        cuts.sort_unstable();
        cuts.dedup();
        for edge in cuts.windows(2) {
            let mut piece = Mapping { start: edge[0], end: edge[1], ..m.clone() };
            if let Some((path, segments)) = engine {
                if let Some(&(from, _, offset)) = segments.iter().find(|s| s.0 <= edge[0] && edge[1] <= s.1) {
                    piece.name = path.to_owned();
                    piece.offset = offset + (edge[0] - from);
                }
            }
            pieces.push(piece);
        }
    }
    pieces.sort_by_key(|m| m.start);
    // Neighbours that say the same thing are one line, as on Linux.
    pieces.dedup_by(|next, last| {
        let same = last.end == next.start
            && last.perms == next.perms
            && last.name == next.name
            && (last.name.is_empty() || last.offset + (last.end - last.start) == next.offset);
        if same {
            last.end = next.end;
        }
        same
    });

    let mut text = String::new();
    for m in pieces {
        let perms = String::from_utf8_lossy(&m.perms);
        let line = format!("{:08x}-{:08x} {perms} {:08x} 00:00 0", m.start, m.end, m.offset);
        let _ = if m.name.is_empty() {
            writeln!(text, "{line}")
        } else {
            writeln!(text, "{line:<73}{}", m.name)
        };
    }
    text
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
    use windows_sys::Win32::System::Memory::*;
    use windows_sys::Win32::System::ProcessStatus::K32GetMappedFileNameW;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    use super::{unix, Mapping};

    fn letters(read: bool, write: bool, execute: bool, shared: bool) -> [u8; 4] {
        let pick = |on: bool, letter: u8| if on { letter } else { b'-' };
        [pick(read, b'r'), pick(write, b'w'), pick(execute, b'x'), if shared { b's' } else { b'p' }]
    }

    /// The file behind the region, if there is one.
    fn name(info: &MEMORY_BASIC_INFORMATION) -> String {
        let mut wide = [0u16; 1024];
        let room = wide.len() as u32;
        // SAFETY: each writes at most `room` units into `wide`.
        let n = unsafe {
            match info.Type {
                MEM_IMAGE => GetModuleFileNameW(info.AllocationBase, wide.as_mut_ptr(), room),
                MEM_MAPPED => {
                    K32GetMappedFileNameW(GetCurrentProcess(), info.BaseAddress, wide.as_mut_ptr(), room)
                }
                _ => 0,
            }
        };
        match n {
            0 => String::new(),
            n => unix(&String::from_utf16_lossy(&wide[..n as usize])),
        }
    }

    /// The whole process. Inside the guest's arena, what the guest has mapped;
    /// outside it, what Windows says.
    pub fn mappings() -> Vec<Mapping> {
        let ((low, high), guest) = cordial_guest::code::guest_mappings();
        let mut out: Vec<Mapping> = guest
            .into_iter()
            .map(|(start, end, prot)| Mapping {
                start,
                end,
                perms: letters(prot & 1 != 0, prot & 2 != 0, prot & 4 != 0, false),
                offset: 0,
                name: String::new(),
            })
            .collect();
        let mut at = 0u64;
        loop {
            // SAFETY: a plain structure for Windows to fill in.
            let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: asks about an address; nothing is read through it.
            if unsafe { VirtualQuery(at as *const _, &mut info, std::mem::size_of_val(&info)) } == 0 {
                break;
            }
            let start = info.BaseAddress as u64;
            let end = start + info.RegionSize as u64;
            at = end;
            if info.State == MEM_FREE || (start >= low && start < high) {
                continue;
            }
            let protect = if info.State == MEM_COMMIT && info.Protect & PAGE_GUARD == 0 { info.Protect } else { 0 };
            let write = PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
            let execute = PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
            let perms = letters(
                protect & (PAGE_READONLY | PAGE_EXECUTE_READ | write) != 0,
                protect & write != 0,
                protect & execute != 0,
                info.Type == MEM_MAPPED,
            );
            out.push(Mapping { start, end, perms, offset: 0, name: name(&info) });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_segments_are_named_and_cut_out() {
        let mapping = |start, end, perms: &[u8; 4]| Mapping {
            start,
            end,
            perms: *perms,
            offset: 0,
            name: String::new(),
        };
        let all = [mapping(0x1000, 0x3000, b"r-xp"), mapping(0x3000, 0x4000, b"r-xp")];
        let text = render(&all, Some(("/x/libroblox.so", &[(0x2000, 0x4000, 0x1000)])));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "00001000-00002000 r-xp 00000000 00:00 0");
        assert!(lines[1].starts_with("00002000-00004000 r-xp 00001000 00:00 0 "), "{text}");
        assert!(lines[1].ends_with("/x/libroblox.so"));
        assert_eq!(lines.len(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn the_process_and_the_guests_memory_are_listed() {
        let code = cordial_guest::code::mmap(0, 0x2000, 5, 0x22, u64::MAX, 0, 0).unwrap().unwrap();
        let text = String::from_utf8(text()).unwrap();
        assert!(text.contains(&format!("{code:08x}-{:08x} r-xp", code + 0x2000)), "guest code missing");
        let me = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        assert!(text.lines().any(|l| l.ends_with(&me)), "this program missing");
        cordial_guest::code::munmap(code, 0x2000, 0).unwrap().unwrap();
    }
}
