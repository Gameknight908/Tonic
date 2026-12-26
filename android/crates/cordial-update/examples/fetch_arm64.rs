//! Download the newest Roblox Android build and unpack its arm64 engine.
//!
//! ```text
//! cargo run --release -p cordial-update --example fetch_arm64 -- <directory>
//! ```
//!
//! The archive comes from APKPure, a third-party mirror, and `provider::obtain`
//! refuses it unless Roblox's own signature verifies (ADR-025). APKPure's
//! monolithic archive carries every ABI, so the arm64 engine the translated
//! route runs (spec 03) is inside the same file. Nothing is committed or
//! re-shared: it lands in the directory named and nowhere else.

use std::path::PathBuf;
use std::process::ExitCode;

use cordial_update::apk;
use cordial_update::provider::{self, Cancel, Want};

fn main() -> ExitCode {
    let Some(into) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: fetch_arm64 <empty or new directory>");
        return ExitCode::from(2);
    };
    let download = into.join("apk");
    if let Err(e) = std::fs::create_dir_all(&download) {
        eprintln!("cannot create {}: {e}", download.display());
        return ExitCode::FAILURE;
    }
    let got = match provider::obtain(Some("apkpure"), Want::Newest, &Cancel::new(), &download, &mut |_| {}) {
        Ok(got) => got,
        Err(e) => {
            eprintln!("no build obtained: {e:?}");
            return ExitCode::FAILURE;
        }
    };
    println!("version {} signed by {}", got.version.name, got.certificate_sha256);
    println!("base    {}", got.archives.base.display());
    for path in got.archives.distinct() {
        println!("archive {}", path.display());
    }
    let lib = into.join("lib").join("arm64-v8a");
    match apk::extract(&got.archives.split, "lib/arm64-v8a/libroblox.so", &lib) {
        Ok(path) => {
            println!("engine  {}", path.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("downloaded, but the arm64 engine could not be unpacked: {e}");
            ExitCode::FAILURE
        }
    }
}
