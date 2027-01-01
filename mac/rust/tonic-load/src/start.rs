// SPDX-License-Identifier: GPL-3.0-or-later
use std::ffi::{CString, c_char, c_int};
use std::fs::File;
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tonic_host::folder::{ACCOUNTS, Folder, asked_account, guest_path, hold};

use crate::{activity, client, effects, gate, mods, packs, renderer, settings, shaders};

unsafe extern "C" {
    fn tonic_import_name(address: u64) -> *const c_char;
    fn tonic_load(executable: *const c_char, system_root: *const c_char, run: bool) -> c_int;
    fn tonic_apply_settings(vsync: c_int, system_cursor: c_int, quiet: c_int);
    fn tonic_apply_picture(
        anti_aliasing: c_int,
        sharpness: c_int,
        bloom: c_int,
        bloom_threshold: c_int,
        gpu: *const c_char,
        shader_pack: *const c_char,
    );
    fn tonic_apply_devices(audio_output: *const c_char, deadzone: c_int);
    fn _wputenv_s(name: *const u16, value: *const u16) -> c_int;
}

fn fail(message: String) -> ! {
    eprintln!("{message}");
    std::process::exit(1);
}

fn set_up<T>(error: std::io::Error) -> T {
    fail(format!("cannot set up the program's folder: {error}"))
}

pub fn main() {
    // The shader menu asks for this, and reads what it prints.
    let mut asked = std::env::args().skip(1);
    if asked.next().as_deref() == Some(packs::COMMAND) {
        let code = packs::run(&asked.collect::<Vec<_>>());
        std::process::exit(if code == std::process::ExitCode::SUCCESS { 0 } else { 1 });
    }
    drive::map();
    let mut folder = Folder::of_program().unwrap_or_else(set_up);
    // In the box there is nothing of the old layout to reach.
    let boxed = tonic_guard::inside();
    if !boxed {
        folder.adopt_old();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut debug = args.contains(&"--debug");
    args.retain(|a| *a != "--debug");
    if args == ["--settings"] {
        match settings::show(&folder) {
            // "Save and play" goes on to the game.
            Some(true) => args.clear(),
            Some(false) => {
                drive::unmap(&folder);
                return;
            }
            None => fail("the settings window could not be opened (is Microsoft's WebView2 runtime installed?)".into()),
        }
    }
    // A second process runs under the first one's hold on the account.
    let second = args.first().is_some_and(|a| a.starts_with("--child-"));
    let _held = (!second && args != ["--check-settings"]).then(|| hold_account(&mut folder));
    if _held.is_some() {
        match folder.wipe_if_signed_out() {
            Ok(true) => println!("[tonic] this account had signed out, so its saved data was cleared"),
            Ok(false) => {}
            Err(e) => fail(format!("cannot clear the signed-out account's data: {e}")),
        }
    }
    folder.apply().unwrap_or_else(set_up);
    if args == ["--check-settings"] {
        std::process::exit(if settings::check(&folder) { 0 } else { 1 });
    }
    debug |= settings::load(&folder)["debug"].as_bool().unwrap_or(false);
    if debug {
        // Before any other thread starts; the second process inherits it.
        unsafe { std::env::set_var("TONIC_DEBUG", "1") };
    }
    match args.as_slice() {
        [] => supervise(&folder, true),
        ["--check"] => supervise(&folder, false),
        ["--run", program] => load(&folder, program, true),
        [program] if !program.starts_with("--") => load(&folder, program, false),
        ["--child-run", program] => load(&folder, program, true),
        ["--child-check", program] => load(&folder, program, false),
        _ => fail("usage: [--debug] [--check] [--settings] | [--run] <Mac program>".into()),
    }
}

fn load(folder: &Folder, program: &str, run: bool) -> ! {
    // Before the names are taken away, which the walls are tried with.
    if tonic_guard::inside() {
        tonic_guard::report_walls();
    }
    // The names and folders Mac code may see, before it or any thread starts.
    tonic_host::private::scrub();
    // Before the renderer check below loads Vulkan's driver and LLVM.
    tonic_host::slots::reserve();
    tonic_host::report::watch_for_faults();
    crate::timer::fine();
    tonic_host::report::name_imports_with(|address| unsafe { tonic_import_name(address) });
    let c = |s: &str| CString::new(s).expect("path holds a NUL byte");
    // Mac libraries shipped beside this program, such as libc++.
    let root = system_root(folder).map(|root| c(&guest_path(&root)));
    let root_pointer = root.as_ref().map_or(std::ptr::null(), |r| r.as_ptr());
    let program = std::path::absolute(program).unwrap_or_else(|e| fail(format!("cannot find the program: {e}")));
    // Mac code sees paths without a drive, so the drive it saves to must be
    // current.
    let _ = std::env::set_current_dir(&folder.data);
    apply_settings(folder, &program);
    let program = c(&program.to_string_lossy());
    // Before any of Roblox's code runs.
    if tonic_guard::inside() {
        crate::boxed::lock(!run);
    }
    let code = on_committed_stack(&mut || unsafe { tonic_load(program.as_ptr(), root_pointer, run) });
    let _ = std::io::stdout().flush();
    std::process::exit(code);
}

/// Takes the account `TONIC_ACCOUNT` names, or else the first that is free,
/// and leaves `folder` and the second process set to it.
fn hold_account(folder: &mut Folder) -> File {
    let asked = asked_account();
    let wanted: Vec<u32> = asked.map_or_else(|| (1..=ACCOUNTS).collect(), |n| vec![n]);
    let Some((n, held)) = hold(&wanted) else {
        let message = match asked {
            Some(n) => format!("Account {n} is already running."),
            None => "Every account is already running.".into(),
        };
        println!("{message}");
        if std::io::stdin().is_terminal() {
            println!("Press Enter to close.");
            let _ = std::io::stdin().read(&mut [0]);
        }
        std::process::exit(1);
    };
    // Before any other thread starts.
    unsafe { std::env::set_var("TONIC_ACCOUNT", n.to_string()) };
    *folder = Folder::of_program().unwrap_or_else(set_up);
    if n > 1 {
        println!("[tonic] account {n}");
    }
    held
}

/// `sysroot` beside this program, copied to the data folder's drive when the
/// program is on another one: the path handed to Mac code has no drive.
fn system_root(folder: &Folder) -> Option<PathBuf> {
    let beside = folder.root.join("sysroot");
    if !beside.is_dir() {
        return None;
    }
    let drive = |path: &Path| path.components().next().map(|c| c.as_os_str().to_ascii_lowercase());
    if drive(&beside) == drive(&folder.data) {
        return Some(beside);
    }
    let copy = folder.data.join("sysroot");
    copy_over(&beside, &copy).unwrap_or_else(|e| fail(format!("cannot copy {}: {e}", beside.display())));
    Some(copy)
}

/// Copies what `from` holds into `to`, leaving files already as new.
fn copy_over(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let source = entry.metadata()?;
        if source.is_dir() {
            copy_over(&entry.path(), &target)?;
            continue;
        }
        let same = std::fs::metadata(&target)
            .is_ok_and(|t| t.len() == source.len() && t.modified().ok() >= source.modified().ok());
        if !same {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// What the settings panel saved, put where the client will find it.
fn apply_settings(folder: &Folder, program: &Path) {
    let settings = settings::load(folder);
    // The C runtime's copy of the environment is what the C++ reads.
    let put = |name: &str, value: &str| {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        unsafe { _wputenv_s(wide(name).as_ptr(), wide(value).as_ptr()) };
    };
    let asked = std::env::var("NIGHTCAP_RENDERER").ok();
    let asked = asked.as_deref().or_else(|| settings["graphics.renderer"].as_str()).unwrap_or("auto");
    let metal = renderer::choose(asked);
    if !metal {
        // Nightcap offers no Metal device, and Roblox draws with OpenGL.
        put("NIGHTCAP_METAL", "0");
    }
    // Only the real client has settings of its own.
    if !program.ends_with("Contents/MacOS/RobloxPlayer") {
        return;
    }
    // The client's own folder is read only in the box: done from outside.
    if !tonic_guard::inside() {
        settings::apply_files(folder, &settings, program);
    }
    mods::use_for(program);
    // The launcher's account manager may say otherwise for this account.
    let wanted = match std::env::var("TONIC_SHADERS").ok().as_deref() {
        Some("1") => true,
        Some("0") => false,
        _ => settings["depth_shaders"].as_bool() == Some(true),
    };
    if wanted {
        match shaders::folder() {
            Some(add_on) if metal => {
                shaders::load_with_the_game(&add_on);
                gate::enable(folder.account.join("home").join("Library").join("Logs").join("Roblox"));
                println!("[tonic] shaders: on, from {}", add_on.display());
            }
            Some(_) => println!("[tonic] shaders: off, as they need the Metal renderer"),
            None => println!("[tonic] shaders: off, as the add-on is not installed"),
        }
    }
    for (name, value) in environment(&settings) {
        put(name, &value);
    }
    set_priority(settings["priority"].as_str().unwrap_or(""));
    let on = |key: &str| c_int::from(settings[key].as_bool().unwrap_or(false));
    unsafe { tonic_apply_settings(on("vsync"), on("system_cursor"), on("quiet")) };
    let text = |value: &str| CString::new(value).unwrap_or_default();
    // <bundle>/Contents/MacOS/RobloxPlayer
    let bundle = program.ancestors().nth(3).unwrap_or(Path::new("."));
    let pack = text(&bundle.join("Contents/Resources/shaders/shaders_metal_osx.pack").to_string_lossy());
    let gpu = text(settings["graphics.gpu"].as_str().unwrap_or("auto"));
    let audio = text(settings["audio.output_device"].as_str().unwrap_or("default"));
    let p = effects::picture(&settings);
    unsafe {
        tonic_apply_picture(
            p.anti_aliasing,
            p.sharpness,
            p.bloom,
            p.bloom_threshold,
            gpu.as_ptr(),
            pack.as_ptr(),
        );
        tonic_apply_devices(audio.as_ptr(), effects::deadzone(&settings));
    }
}

/// The settings Nightcap's code and SDL read from their environment.
fn environment(settings: &serde_json::Value) -> Vec<(&'static str, String)> {
    let mut found = Vec::new();
    let window = settings["window"].as_str().unwrap_or("");
    if window == "fullscreen" {
        found.push(("TONIC_FULLSCREEN", "1".to_owned()));
    } else if let Some((width, height)) = window.split_once('x') {
        let fits = |v: &str| v.parse::<u32>().ok().filter(|v| (360..=8000).contains(v));
        if let (Some(width), Some(height)) = (fits(width), fits(height)) {
            found.push(("NIGHTCAP_WIN_WIDTH", width.to_string()));
            found.push(("NIGHTCAP_WIN_HEIGHT", height.to_string()));
        }
    }
    if settings["high_dpi"].as_bool() == Some(true) {
        found.push(("NIGHTCAP_WIN_HIGH_DPI", "1".to_owned()));
    }
    for (key, name) in [("sensitivity", "TONIC_SENSITIVITY"), ("volume", "TONIC_VOLUME")] {
        if let Some(number) = settings[key].as_f64() {
            found.push((name, number.to_string()));
        }
    }
    if settings["raw_mouse"].as_bool() == Some(false) {
        // Windows' own pointer speed and acceleration.
        found.push(("SDL_MOUSE_RELATIVE_SYSTEM_SCALE", "1".to_owned()));
    }
    if settings["gamepad"].as_bool() == Some(false) {
        // Leaves every controller alone: none has this number.
        found.push(("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "0x0000/0x0000".to_owned()));
    }
    found
}

/// How this process stands among the others for the processor.
fn set_priority(chosen: &str) {
    use windows_sys::Win32::System::Threading::{
        ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, HIGH_PRIORITY_CLASS, SetPriorityClass,
    };
    let class = match chosen {
        "above" => ABOVE_NORMAL_PRIORITY_CLASS,
        "high" => HIGH_PRIORITY_CLASS,
        _ => return,
    };
    // SAFETY: this process.
    unsafe { SetPriorityClass(GetCurrentProcess(), class) };
}

/// Runs `work` on a thread whose stack is committed whole. Mac code makes
/// frames larger than a page without the probes Windows needs, which crashes a
/// stack that grows on demand.
fn on_committed_stack(work: &mut dyn FnMut() -> c_int) -> c_int {
    use windows_sys::Win32::System::Threading::{CreateThread, GetExitCodeThread, INFINITE, WaitForSingleObject};

    unsafe extern "system" fn run(work: *mut std::ffi::c_void) -> u32 {
        let work = unsafe { &mut *work.cast::<&mut dyn FnMut() -> c_int>() };
        work() as u32
    }
    let mut work: &mut dyn FnMut() -> c_int = work;
    unsafe {
        let thread = CreateThread(std::ptr::null(), 16 << 20, Some(run), (&raw mut work).cast(), 0, std::ptr::null_mut());
        if thread.is_null() {
            fail("cannot start the thread that runs the program".into());
        }
        WaitForSingleObject(thread, INFINITE);
        let mut code = 1;
        GetExitCodeThread(thread, &mut code);
        code as c_int
    }
}

/// Installs the client, then runs it in a second process so that whatever
/// happens to it, its output is kept and explained.
/// The drive letter that stands for Tonic's folder while the client runs, so
/// that the paths it sees do not hold the Windows user name.
mod drive {
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    use tonic_host::folder::Folder;

    /// The letter, and the folder it stands for, where this process asked.
    static MAPPED: OnceLock<(String, PathBuf)> = OnceLock::new();

    /// Call before any path is worked out and before other threads start. A
    /// second process inherits the first one's letter.
    pub fn map() {
        let unset = |name| std::env::var_os(name).is_none();
        if !unset("TONIC_ROOT") || !unset("TONIC_MAC_DATA") || !unset("TONIC_REAL_PATHS") {
            return;
        }
        let Some(folder) = tonic_host::private::tonic_root() else { return };
        match tonic_host::private::map(&folder) {
            Some(letter) => {
                // SAFETY: before any other thread starts.
                unsafe { std::env::set_var("TONIC_ROOT", format!(r"{letter}\")) };
                let _ = MAPPED.set((letter, folder));
            }
            None => println!("[tonic] no free drive letter, so the client can see your Windows user name in paths"),
        }
    }

    /// Gives the letter back, unless another copy still runs through it.
    pub fn unmap(folder: &Folder) {
        if let Some((letter, real)) = MAPPED.get().filter(|_| !folder.others_running()) {
            tonic_host::private::unmap(letter, real);
        }
    }

    /// `path` as Explorer has it, to tell the user.
    pub fn real(path: &Path) -> PathBuf {
        MAPPED
            .get()
            .and_then(|(letter, folder)| Some(folder.join(path.strip_prefix(format!(r"{letter}\")).ok()?)))
            .unwrap_or_else(|| path.to_path_buf())
    }
}

fn supervise(folder: &Folder, run: bool) -> ! {
    let settings = settings::load(folder);
    let keep = folder.others_running() || settings["update_roblox"].as_bool() == Some(false);
    let code = match client::ensure(&folder.clients(), keep) {
        Err(e) => {
            println!("{e}");
            1
        }
        Ok(program) => {
            let logs = folder.data.join("logs");
            std::fs::create_dir_all(&logs).unwrap_or_else(|e| fail(format!("cannot make the log folder: {e}")));
            // Each account its own, so that copies do not write over each other.
            let number = asked_account().filter(|n| *n > 1).map_or_else(String::new, |n| format!("-{n}"));
            let path = logs.join(format!("last-run{number}.log"));
            // The run before this one is kept, to compare with.
            let _ = std::fs::rename(&path, logs.join(format!("previous-run{number}.log")));
            let mut log = File::create(&path).unwrap_or_else(|e| fail(format!("cannot write the log: {e}")));
            let debug = if std::env::var_os("TONIC_DEBUG").is_some() { ", debug log on" } else { "" };
            let about = format!("Tonic build {}{debug}\n", option_env!("GITHUB_SHA").unwrap_or("local"));
            print!("{about}");
            let _ = log.write_all(about.as_bytes());
            let follow = run.then(|| {
                let logs = folder.account.join("home").join("Library").join("Logs").join("Roblox");
                (logs, settings["close_on_leave"].as_bool() == Some(true))
            });
            if tonic_guard::wanted() {
                // Done out here, while these folders can still be written.
                let _ = system_root(folder);
                if program.ends_with("Contents/MacOS/RobloxPlayer") {
                    settings::apply_files(folder, &settings, &program);
                }
            }
            let code = child(folder, &program.to_string_lossy(), run, log, follow);
            tonic_discord::playing(None);
            println!("\nfinished with code {code}. The log is in {}", drive::real(&path).display());
            code
        }
    };
    // Keeps the window open when started by double-clicking. Started by the
    // Tonic launcher, only a run that failed has something left to say.
    if run && std::io::stdin().is_terminal() && (code != 0 || std::env::var_os("TONIC_FROM_LAUNCHER").is_none()) {
        println!("Press Enter to close.");
        let _ = std::io::stdin().read(&mut [0]);
    }
    drive::unmap(folder);
    std::process::exit(code);
}

/// The second process: in the box, or as it is.
enum Running {
    Boxed(tonic_guard::Sandboxed),
    Open(std::process::Child),
}

fn child(folder: &Folder, program: &str, run: bool, mut log: File, follow: Option<(PathBuf, bool)>) -> i32 {
    let mode = if run { "--child-run" } else { "--child-check" };
    let me = std::env::current_exe().unwrap_or_else(|e| fail(format!("cannot find this program: {e}")));
    let (mut reader, writer) = std::io::pipe().unwrap_or_else(|e| fail(format!("cannot make a pipe: {e}")));
    let running = if tonic_guard::wanted() {
        match crate::boxed::start(folder, &me, mode, program, &writer) {
            Ok(boxed) => Running::Boxed(boxed),
            Err(e) => {
                let said = format!("the sandbox could not be set up, so Roblox was not started: {e}\n");
                print!("{said}");
                let _ = log.write_all(said.as_bytes());
                return 1;
            }
        }
    } else {
        let errors = writer.try_clone().unwrap_or_else(|e| fail(format!("cannot make a pipe: {e}")));
        let mut command = Command::new(me);
        command.args([mode, program]).stdout(Stdio::from(writer.try_clone().unwrap_or_else(|e| fail(format!("cannot make a pipe: {e}"))))).stderr(Stdio::from(errors));
        Running::Open(command.spawn().unwrap_or_else(|e| fail(format!("cannot start: {e}"))))
    };
    drop(writer); // closes this process's end of the pipe
    if let Some((logs, close_on_leave)) = follow {
        let id = match &running {
            Running::Boxed(boxed) => boxed.id(),
            Running::Open(child) => child.id(),
        };
        activity::watch(logs, tonic_host::private::tonic_root(), id, close_on_leave);
    }
    let mut chunk = [0u8; 4096];
    while let Ok(n @ 1..) = reader.read(&mut chunk) {
        let _ = std::io::stdout().write_all(&chunk[..n]);
        let _ = log.write_all(&chunk[..n]);
    }
    match running {
        Running::Boxed(boxed) => boxed.wait() as i32,
        Running::Open(mut child) => child.wait().ok().and_then(|s| s.code()).unwrap_or(-1),
    }
}
