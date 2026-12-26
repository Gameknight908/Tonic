// SPDX-License-Identifier: GPL-3.0-or-later
//! Reports what the x86-64 code of Mach-O files does that Windows cannot run
//! as it stands: `%gs` accesses and direct system calls.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use goblin::mach::{Mach, MachO, SingleArch, constants::cputype::CPU_TYPE_X86_64};
use gs_patch::{Form, scan};

const S_ATTR_PURE_INSTRUCTIONS: u32 = 0x8000_0000;
const S_ATTR_SOME_INSTRUCTIONS: u32 = 0x0000_0400;

#[derive(Default)]
struct Totals {
    files: usize,
    bytes: usize,
    instructions: usize,
    invalid: usize,
    syscalls: usize,
    base_writes: usize,
    forms: BTreeMap<Form, usize>,
    in_place: usize,
    slots: BTreeMap<(Form, u64), usize>,
}

fn walk(path: &Path, out: &mut Vec<PathBuf>) {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return };
    if meta.is_dir() {
        let Ok(entries) = std::fs::read_dir(path) else { return };
        for entry in entries.flatten() {
            walk(&entry.path(), out);
        }
    } else if meta.is_file() {
        out.push(path.to_path_buf());
    }
}

fn scan_image(name: &str, data: &[u8], image: &MachO, totals: &mut Totals) {
    if image.header.cputype != CPU_TYPE_X86_64 {
        return;
    }
    let (mut gs, mut syscalls) = (0, 0);
    let mut stubs = 0;
    for segment in &image.segments {
        let Ok(sections) = segment.sections() else { continue };
        for (section, _) in sections {
            if section.flags & (S_ATTR_PURE_INSTRUCTIONS | S_ATTR_SOME_INSTRUCTIONS) == 0 {
                continue;
            }
            let start = section.offset as usize;
            let Some(code) = data.get(start..start + section.size as usize) else { continue };
            let found = scan(code);
            totals.bytes += code.len();
            totals.instructions += found.instructions;
            totals.invalid += found.invalid;
            totals.base_writes += found.segment_base_writes;
            syscalls += found.syscalls.len();
            gs += found.accesses.len();
            for access in &found.accesses {
                *totals.forms.entry(access.form).or_default() += 1;
                *totals.slots.entry((access.form, access.displacement)).or_default() += 1;
                if access.form != Form::Based && access.disp32_at.is_some() {
                    totals.in_place += 1;
                } else if stubs < 2 {
                    stubs += 1;
                    let at = access.offset;
                    // Neighbouring bytes show whether this is code or a table kept in a code section.
                    println!(
                        "  not in place: {name} {}+{at:#x} {:02x?}\n    around: {:02x?}",
                        section.name().unwrap_or("?"),
                        &code[at..at + access.length],
                        &code[at.saturating_sub(32)..(at + 32).min(code.len())]
                    );
                }
            }
        }
    }
    totals.files += 1;
    totals.syscalls += syscalls;
    if gs != 0 || syscalls != 0 {
        println!("{name}: gs={gs} syscall={syscalls}");
    }
}

fn scan_file(path: &Path, totals: &mut Totals) {
    let Ok(data) = std::fs::read(path) else { return };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // Object::parse would also accept formats we don't care about.
    match Mach::parse(&data) {
        Ok(Mach::Binary(image)) => scan_image(&name, &data, &image, totals),
        Ok(Mach::Fat(fat)) => {
            let Ok(arches) = fat.arches() else { return };
            for (index, arch) in arches.iter().enumerate() {
                if arch.cputype != CPU_TYPE_X86_64 {
                    continue;
                }
                if let Ok(SingleArch::MachO(image)) = fat.get(index) {
                    scan_image(&name, arch.slice(&data), &image, totals);
                }
            }
        }
        Err(_) => {}
    }
}

/// Every function and symbol the main program takes from system libraries.
fn list_imports(path: &Path) {
    let Ok(data) = std::fs::read(path) else { return };
    let data = match Mach::parse(&data) {
        Ok(Mach::Fat(fat)) => fat
            .arches()
            .ok()
            .and_then(|arches| arches.iter().find(|a| a.cputype == CPU_TYPE_X86_64).map(|a| a.slice(&data).to_vec()))
            .unwrap_or_default(),
        _ => data,
    };
    let Ok(image) = MachO::parse(&data, 0) else { return };
    let Ok(imports) = image.imports() else { return };
    let names: std::collections::BTreeSet<(&str, &str)> = imports.iter().map(|i| (i.dylib, i.name)).collect();
    for (library, name) in names {
        println!("IMPORT {} {name}", library.rsplit('/').next().unwrap_or(library));
    }
}

fn main() {
    let mut args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let imports = args.first().is_some_and(|a| a.as_os_str() == "--imports");
    if imports {
        args.remove(0);
    }
    if args.is_empty() {
        eprintln!("usage: macscan <file or directory>...");
        std::process::exit(2);
    }
    let mut files = Vec::new();
    for arg in &args {
        walk(arg, &mut files);
    }
    if imports {
        for file in files.iter().filter(|f| f.ends_with("Contents/MacOS/RobloxPlayer")) {
            list_imports(file);
        }
        return;
    }
    let mut totals = Totals::default();
    for file in &files {
        scan_file(file, &mut totals);
    }
    println!("\nx86-64 Mach-O images: {}", totals.files);
    println!("code bytes: {}", totals.bytes);
    println!("instructions: {}  undecodable bytes: {}", totals.instructions, totals.invalid);
    println!("direct syscalls: {}", totals.syscalls);
    println!("segment base writes: {}", totals.base_writes);
    println!("gs accesses by form: {:?}", totals.forms);
    println!("rewritable in place: {}", totals.in_place);
    println!("distinct (form, displacement): {}", totals.slots.len());
    let mut slots: Vec<_> = totals.slots.into_iter().collect();
    slots.sort_by(|a, b| b.1.cmp(&a.1));
    for ((form, disp), count) in slots.into_iter().take(40) {
        println!("  {form:?} {disp:#x} (slot {}): {count}", disp / 8);
    }
    if totals.files == 0 {
        std::process::exit(1);
    }
}
