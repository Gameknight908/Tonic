//! Load `libroblox.so` (arm64), run its constructors and call `JNI_OnLoad`
//! through the translator, with every import answered here in portable Rust.
//!
//! Built as `android\TonicAndroid.exe`, which the launcher starts.
//!
//! This is the Windows counterpart of upstream's
//! `cordial-run --guest-arm64 --jni-onload`, which leans on glibc and the
//! bionic linker. It builds on Linux too, which is how it is tested without
//! Windows. It is a milestone, not the client: the Java side is upstream's
//! (`cordial-win-java`), and an import nobody wrote stops the run by name.

// Guest memory is host memory and every guest argument is a raw word: nearly
// every unsafe block reads or writes where the engine said to, which a comment
// on each would only repeat.
#![allow(unsafe_code, clippy::undocumented_unsafe_blocks)]

mod android;
#[cfg(windows)]
mod boxed;
mod maps;
mod data;
mod discord;
mod fd;
mod files;
mod futex;
mod game;
#[cfg_attr(not(windows), allow(dead_code))]
mod gamepad;
mod graphics;
mod input;
mod guest;
mod libc;
mod logs;
mod net;
mod packs;
mod perf;
mod pthread;
mod rest;
mod scan;
mod session;
mod startup;
mod stdio;
mod system;
mod time;
#[path = "../../../../shared/timer.rs"]
mod timer;
mod webpage;

use cordial_win_load::{apk, mods, paths, sealed, settings, shaders};

use std::process::ExitCode;
use std::time::Instant;

use cordial_guest::{guest_call, MonitorMode, Options, Runtime, Ty, UNSAFE_FP_INACCURATE_NAN};

/// Names the engine imports weakly and tests for null (its own optional
/// sections, and gcov).
fn is_weak_hook(name: &str) -> bool {
    ["__gcov_", "__start_", "__stop_"].iter().any(|p| name.starts_with(p))
}

/// Ends the program without unloading DLLs. `std::process::exit` runs their
/// cleanup after Windows has stopped the other threads, and the shader layer
/// crashes there.
pub(crate) fn end(code: i32) -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        TerminateProcess(GetCurrentProcess(), code as u32);
    }
    std::process::exit(code)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    // The launcher names the engine and the APK.
    let Some(path) = args.next() else {
        eprintln!("This is Tonic's Android client: open Tonic.exe, which starts it.");
        return ExitCode::FAILURE;
    };
    // Beside a running game, so before the account is claimed.
    if path == packs::COMMAND {
        return packs::run(&args.collect::<Vec<_>>());
    }
    // The game runs in a box, with this process left outside to serve it.
    #[cfg(windows)]
    if tonic_guard::inside() {
        boxed::enter();
    } else if tonic_guard::wanted() {
        let apk = args.next();
        return boxed::start(&path, apk.as_deref());
    }
    #[cfg(windows)]
    if path == boxed::CHECK {
        boxed::lock(true);
        return ExitCode::SUCCESS;
    }
    // Held until the process ends.
    let _account = match paths::claim(&paths::own_dir()) {
        Some(lock) => lock,
        None => {
            eprintln!("FAILED: another copy of Tonic is already using this account");
            return ExitCode::FAILURE;
        }
    };
    match paths::wipe_if_signed_out(&paths::own_dir()) {
        Ok(true) => println!("this account had signed out, so its saved data was cleared"),
        Ok(false) => {}
        Err(e) => {
            eprintln!("FAILED: cannot clear the signed-out account's data: {e}");
            return ExitCode::FAILURE;
        }
    }
    // Before any of Roblox's code runs.
    #[cfg(windows)]
    if tonic_guard::inside() {
        boxed::lock(false);
    }
    // With the APK, go on from `JNI_OnLoad` into the engine's startup.
    match run(&path, args.next().as_deref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("FAILED: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(path: &str, apk: Option<&str>) -> Result<(), String> {
    let debug = if logs::detailed() { ", debug log on" } else { "" };
    println!("Tonic build {}{debug}", env!("CARGO_PKG_VERSION"));
    logs::detail("started");
    let file = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let mut canary = [0u8; 8];
    getrandom::getrandom(&mut canary).map_err(|e| e.to_string())?;
    // bionic keeps the canary's low byte zero so a string read cannot leak it.
    let canary = u64::from_le_bytes(canary) & !0xff;
    let detailed = logs::detailed();
    if detailed {
        cordial_guest::timing::turn_on();
    }
    let rt = Runtime::new(Options {
        stack_guard: canary,
        monitor: MonitorMode::Ignore,
        profile: detailed,
        // NaNs as x86 makes them, as console emulators run ARM games: saves a
        // check after every floating-point instruction.
        unsafe_fp: UNSAFE_FP_INACCURATE_NAN,
        ..Options::default()
    });
    timer::fine();
    if detailed {
        perf::start(rt.clone());
    }
    perf::watch();
    rt.set_syscall_handler(libc::raw_syscall());

    let mut table = guest::Table::new(&rt, canary);
    let started = Instant::now();
    let image = guest::load(&file, &mut |name| if is_weak_hook(name) { None } else { Some(table.resolve(name)) })
        .map_err(|e| format!("loading {path}: {e}"))?;
    // Looked up by name only, never imported.
    for name in android::BY_NAME {
        table.resolve(name);
    }
    table.set_exports(&image.exports);
    maps::record_engine(path, &file, image.bias);
    // Where the program headers are, for the engine's unwinder: the first
    // segment starts at the file's first byte, mapped at the load bias.
    if let (Some(off), Some(count)) = (file.get(32..40), file.get(56..58)) {
        let off = u64::from_le_bytes(off.try_into().map_err(|_| "header")?);
        let count = u16::from_le_bytes(count.try_into().map_err(|_| "header")?);
        let _ = system::ENGINE.set((image.bias, image.bias + off, count));
    }
    println!(
        "LOADED {path} in {:.1?}: base {:#x}, {} bytes, {:?}, {} constructors",
        started.elapsed(),
        image.bias,
        image.len,
        image.counts,
        image.init.len()
    );

    let empty: Box<[u64; 2]> = Box::new([0, 0]);
    let argv = empty.as_ptr() as u64;
    let started = Instant::now();
    for (i, &ctor) in image.init.iter().enumerate() {
        guest_call(&rt, ctor, &[0, argv, argv], &[])
            .map_err(|f| format!("constructor {i} of {} at {ctor:#x} stopped: {f:?}", image.init.len()))?;
    }
    println!("RAN {} constructors in {:.2?}", image.init.len(), started.elapsed());

    let onload = *image.exports.get("JNI_OnLoad").ok_or("no JNI_OnLoad export")?;
    let prepared = match apk {
        Some(apk) => Some(startup::prepare(path.as_ref(), apk.as_ref())?),
        None => None,
    };
    let vm = cordial_win_java::start(&rt)?;
    let started = Instant::now();
    let r = guest_call(&rt, onload, &[vm, 0], &[]).map_err(|f| format!("JNI_OnLoad stopped: {f:?}"))?;
    let version = Ty::I32.extend(r.x0) as i64;
    println!("JNI_OnLoad returned {version:#x} in {:.2?}", started.elapsed());
    if let Some(p) = &prepared {
        discord::start(&settings::Settings::load());
        startup::run(&rt, &image.exports, p)?;
    }

    let mut calls = rt.call_counts();
    calls.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let all: Vec<String> = calls.iter().filter(|(_, n)| *n > 0).map(|(n, k)| format!("{n}={k}")).collect();
    println!("called {} functions: {}", all.len(), all.join(" "));
    if version < 0x1_0000 {
        return Err("JNI_OnLoad did not return a JNI version".into());
    }
    println!("PASS");
    // The engine's threads are still running.
    std::process::exit(0)
}
