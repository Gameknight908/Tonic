//! The Android client's two halves: the one that runs the game inside the box
//! (`shared/guard`), and the one left outside for what the game cannot do.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cordial_win_load::{paths, settings};
use tonic_guard::{Grant, Note, Outside};

/// Try the box and end, without a game: `TonicAndroid.exe --sandbox-check`.
pub const CHECK: &str = "--sandbox-check";

/// Where `%LOCALAPPDATA%` really is, which Windows hides from the box.
const LOCAL: &str = "TONIC_LOCALAPPDATA";

/// The folders the game may use: its own account's to change, the rest to read.
fn grants(program: &Path, library: &str, apk: Option<&str>) -> Vec<Grant> {
    let root = paths::root();
    let fizz = paths::fizz();
    let mut grants = vec![
        Grant::read(program),
        Grant::read(paths::base().join("config")),
        Grant::read(paths::base().join("custom")),
        Grant::read(paths::launcher().join("settings.json")),
        Grant::read(paths::launcher().join("custom")),
        Grant::read(root.join("mods")),
        Grant::write(paths::own_dir()),
    ];
    // The downloaded Roblox. Only the two files if they are somewhere else, so
    // that no folder of the person's own is opened up.
    for file in [Some(library), apk].into_iter().flatten().map(PathBuf::from) {
        match file.parent() {
            Some(folder) if folder.starts_with(&root) => grants.push(Grant::read(folder)),
            _ if file.is_file() => grants.push(Grant::read(file)),
            _ => {}
        }
    }
    if fizz.is_dir() {
        grants.push(Grant::read(&fizz));
        grants.extend(["config", "data", "cache"].map(|name| Grant::write(fizz.join(name))));
    }
    grants.extend(tonic_guard::hooks(&root));
    grants
}

pub fn start(library: &str, apk: Option<&str>) -> ExitCode {
    let failed = |e: String| {
        eprintln!("FAILED: the sandbox could not be set up, so Roblox was not started: {e}");
        ExitCode::FAILURE
    };
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(e) => return failed(e.to_string()),
    };
    let Some(folder) = program.parent() else { return failed("no program folder".into()) };
    let account = paths::own_dir();
    // ...\accounts\<n>\android
    let number: u32 = account.parent().and_then(|p| p.file_name()?.to_str()?.parse().ok()).unwrap_or(0);

    // Discord's pipe cannot be reached from the box.
    crate::discord::start(&settings::Settings::load());
    let outside = Outside {
        playing: Box::new(|game| {
            crate::discord::playing(game.map(|(place, server)| crate::discord::Game { place, server }));
        }),
        fizz: paths::fizz(),
    };
    let args: Vec<OsString> = [Some(library), apk].into_iter().flatten().map(OsString::from).collect();
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let started = tonic_guard::run(
        &format!("Tonic.Android.{number}"),
        &program,
        &args,
        &[(LOCAL, local)],
        &grants(folder, library, apk),
        None,
        outside,
    );
    match started {
        Ok(game) => {
            let code = game.wait();
            crate::discord::playing(None);
            crate::end(code as i32)
        }
        Err(e) => failed(e),
    }
}

/// First thing in the box, before any other thread starts.
pub fn enter() {
    if let Some(local) = std::env::var_os(LOCAL) {
        std::env::set_var("LOCALAPPDATA", local);
    }
    tonic_discord::forward(|game| {
        let note = match game {
            Some(game) => Note::Playing { place: game.place, server: game.server.clone() },
            None => Note::Menus,
        };
        tonic_guard::send(&note);
    });
    tonic_guard::report_walls();
}

/// Starts what web pages need, then gives up starting anything else. `check`
/// also says what was possible before.
pub fn lock(check: bool) {
    if crate::webpage::warm() {
        println!("[tonic] sandbox check: web pages: ready");
    } else {
        println!("[tonic] sandbox check: web pages: CANNOT OPEN");
    }
    tonic_guard::block_new_programs(check);
}
