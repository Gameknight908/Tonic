//! `Tonic.exe`: the launcher, the installer and the updater. The clients are
//! programs of their own, in the `android` and `mac` folders beside it.

#![allow(unsafe_code, clippy::undocumented_unsafe_blocks)]

mod app;
#[cfg_attr(not(windows), allow(dead_code))]
mod installer;
mod launcher;
mod mac;
mod update;
#[cfg_attr(not(windows), allow(dead_code))]
mod who;

use cordial_win_load::{apk, console, i18n, mods, paths, sealed, settings, shaders};

use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--uninstall") {
        return app::uninstall();
    }
    app::run()
}
