// SPDX-License-Identifier: GPL-3.0-or-later
//! Running the Mac client inside the box (`shared/guard`), with this program
//! left outside for what the client cannot do there.

use std::ffi::OsString;
use std::io::PipeWriter;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use tonic_guard::{Grant, Hold, Outside, Sandboxed};
use tonic_host::folder::{Folder, asked_account};

/// The folders the client may use: its own account's to change, the rest to
/// read.
fn grants(folder: &Folder, program: &Path) -> Vec<Grant> {
    // The program's folder, and what every account shares (client, settings).
    let mut grants = vec![Grant::read(program), Grant::read(&folder.data)];
    grants.push(Grant::write(&folder.account));
    let Some(tonic) = tonic_host::private::tonic_root() else { return grants };
    for name in ["mods", r"launcher\settings.json", r"launcher\custom", r"android\custom"] {
        grants.push(Grant::read(tonic.join(name)));
    }
    let fizz = tonic.join("fizz");
    if fizz.is_dir() {
        grants.push(Grant::read(&fizz));
        grants.extend(["config", "data", "cache"].map(|name| Grant::write(fizz.join(name))));
    }
    grants.extend(tonic_guard::hooks(&tonic));
    grants
}

/// Starts `me mode program` in the box, printing to `output`.
pub fn start(folder: &Folder, me: &Path, mode: &str, program: &str, output: &PipeWriter) -> Result<Sandboxed, String> {
    let beside = me.parent().ok_or("no program folder")?;
    let number = asked_account().unwrap_or(1);
    // Where Tonic saves: the box is not told where `%LOCALAPPDATA%` really is.
    let tonic = tonic_host::private::tonic_root();
    let more: Vec<(&str, String)> =
        tonic.iter().map(|t| ("TONIC_ROOT", t.to_string_lossy().into_owned())).collect();
    // Discord is followed from out here already (`activity.rs`).
    let outside = Outside {
        playing: Box::new(|_| {}),
        fizz: tonic.map_or_else(|| folder.data.join("fizz"), |t| t.join("fizz")),
    };
    let args: Vec<OsString> = [mode, program].map(OsString::from).into();
    tonic_guard::run(
        &format!("Tonic.Mac.{number}"),
        me,
        &args,
        &more,
        &grants(folder, beside),
        Some(output.as_raw_handle()),
        outside,
    )
}

/// Called by the mouse code (`build.rs`). Outside the sandbox this does
/// nothing.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_hold_pointer(how: i32) {
    let how = match how {
        1 => Hold::Here,
        2 => Hold::Centre,
        _ => Hold::Free,
    };
    tonic_guard::send(&tonic_guard::Note::Pointer(how));
}

/// Starts what web pages need, then gives up starting anything else. `check`
/// also says what was possible before.
pub fn lock(check: bool) {
    if crate::web::warm() {
        println!("[tonic] sandbox check: web pages: ready");
    } else {
        println!("[tonic] sandbox check: web pages: CANNOT OPEN");
    }
    tonic_guard::block_new_programs(check);
}
