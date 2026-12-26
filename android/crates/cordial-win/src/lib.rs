//! The Windows side of the port (spec 06).
//!
//! Everything here also builds on Linux, so it can be tested against the
//! behaviour it has to reproduce.

// This is an ABI edge (ADR-036): it manages raw pages.
#![allow(unsafe_code)]

pub mod elf;
pub mod mem;
