// SPDX-License-Identifier: GPL-3.0-or-later
//! The Mac system functions Roblox needs while starting, written for Windows.
//! Nightcap's own libSystem (src/darwin/libsystem) takes these over as each of
//! its files is ported; until then they live here.

use std::ffi::{c_char, c_void};

mod basics;
mod files;
mod format;
mod kernel;
mod kqueue;
mod machine;
mod math;
mod more;
mod net;
mod posix;
mod runtime;
mod small;
mod stdio;
mod threads;
mod wide;

/// Calls `define` with every function and variable provided here.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_mac_symbols(define: extern "C" fn(*mut c_void, *const c_char, *const c_void), to: *mut c_void) {
    let groups = [
        basics::symbols(),
        files::symbols(),
        format::symbols(),
        kernel::symbols(),
        kqueue::symbols(),
        machine::symbols(),
        math::symbols(),
        more::symbols(),
        net::symbols(),
        posix::symbols(),
        runtime::symbols(),
        small::symbols(),
        stdio::symbols(),
        threads::symbols(),
        wide::symbols(),
    ];
    for (name, address) in groups.into_iter().flatten() {
        define(to, name.as_ptr(), address);
    }
}

/// `name => function` pairs in the form `symbols` returns.
macro_rules! table {
    ($($name:literal => $item:expr),* $(,)?) => {
        vec![$(($name, $item as *const std::ffi::c_void)),*]
    };
}
pub(crate) use table;
