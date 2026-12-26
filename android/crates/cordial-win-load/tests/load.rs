//! The runner loads an arm64 library that checks its imports from the inside.
#![cfg(all(feature = "dynarmic", target_arch = "x86_64"))]

#[test]
fn the_fixture_engine_loads_and_answers_jni_onload() {
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/engine.so");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_cordialwin-load")).arg(fixture).output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{text}");
    assert!(text.contains("JNI_OnLoad returned 0x10006"), "{text}");
}
