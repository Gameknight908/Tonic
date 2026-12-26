//! Put Tonic's icon on the Windows program: resource 1, which Explorer shows and
//! the windows load. `rc.exe` comes with the Visual C++ tools the build already
//! needs.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/tonic.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("set by cargo"));
    let (script, compiled) = (out.join("tonic.rc"), out.join("tonic.res"));
    let icon = here.join("assets/tonic.ico").display().to_string().replace('\\', "/");
    std::fs::write(&script, format!("1 ICON \"{icon}\"\n")).expect("write the resource script");
    let built = Command::new("rc.exe").arg("/nologo").arg("/fo").arg(&compiled).arg(&script).status();
    if !built.is_ok_and(|s| s.success()) {
        panic!("rc.exe could not compile the icon: run the build from a Visual C++ prompt");
    }
    println!("cargo:rustc-link-arg-bins={}", compiled.display());
}
