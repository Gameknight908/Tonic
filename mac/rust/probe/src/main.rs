// SPDX-License-Identifier: GPL-3.0-or-later
//! Can macOS x86-64 machine code run natively inside a Windows process?
//! Each test runs code written the way macOS compiles it.

#[cfg(not(windows))]
fn main() {
    eprintln!("probe only runs on Windows (or Wine)");
    std::process::exit(2);
}

#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    win::run();
}
