// SPDX-License-Identifier: GPL-3.0-or-later
//! With no arguments: installs or updates the Mac client beside this program,
//! runs it as far as it gets, and keeps the output in data/logs/last-run.log.
//! `--check` stops after loading. `[--run] <program>` loads a given Mac program.

#[cfg_attr(not(windows), allow(dead_code))]
mod activity;
#[cfg(windows)]
mod boxed;
#[cfg_attr(not(windows), allow(dead_code))]
mod client;
#[cfg(windows)]
mod dl;
#[cfg_attr(not(windows), allow(dead_code))]
mod effects;
#[cfg(windows)]
mod fps;
#[cfg_attr(not(windows), allow(dead_code))]
mod gate;
#[cfg(windows)]
mod renderer;
#[cfg(windows)]
mod mac;
#[cfg_attr(not(windows), allow(dead_code))]
mod mods;
#[cfg_attr(not(windows), allow(dead_code))]
mod packs;
#[cfg(windows)]
mod vault;
#[cfg(windows)]
mod settings;
#[cfg_attr(not(windows), allow(dead_code))]
mod shaders;
#[cfg(windows)]
mod start;
#[cfg(windows)]
#[path = "../../../../shared/timer.rs"]
mod timer;
#[cfg(windows)]
mod web;
// Linked for the C++ that uses SDL.
#[cfg(windows)]
use sdl3_sys as _;

#[cfg(windows)]
fn main() {
    start::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("tonic-load runs on Windows");
    std::process::exit(2);
}
