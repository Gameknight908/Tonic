//! The log reads as the Mac client's does: a few `[tonic]` lines about the
//! run, then what happens. What would bury that is kept for the "Detailed log"
//! setting, each such line with the seconds since the start.

use std::fmt::Display;
use std::sync::OnceLock;
use std::time::Instant;

/// Whether "Detailed log" is on.
pub fn detailed() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TONIC_DEBUG").is_some_and(|v| v != "0"))
}

/// A line for the detailed log only.
pub fn detail(line: impl Display) {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    let started = STARTED.get_or_init(Instant::now);
    if detailed() {
        println!("[debug {:8.3}] {line}", started.elapsed().as_secs_f64());
    }
}

/// A line the engine logs. Its list of flags at startup is 140 lines long.
pub fn engine(tag: &str, message: &str) {
    if message.starts_with("nativeInitializeNativeFlags:") {
        detail(format_args!("[engine] {tag}: {message}"));
    } else {
        println!("[engine] {tag}: {message}");
    }
}
