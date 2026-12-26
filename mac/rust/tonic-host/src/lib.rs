// SPDX-License-Identifier: GPL-3.0-or-later
//! What Nightcap's C++ needs from its host, provided on Windows. The functions
//! keep their POSIX names and behaviour so upstream sources stay as they are.

pub mod eventfd;
pub mod folder;
pub mod strftime;
#[cfg_attr(not(windows), allow(dead_code))]
mod thunk_code;

#[cfg(windows)]
pub mod memory;
#[cfg(windows)]
pub mod posix;
/// The names and paths the client sees in place of the Windows ones.
pub mod private;
#[cfg(windows)]
pub mod report;
#[cfg(windows)]
pub mod slots;
#[cfg(windows)]
pub mod thunk;
#[cfg(windows)]
mod tlv;
