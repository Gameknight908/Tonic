//! Builds libjnivm and upstream's Java classes (`native-win/CMakeLists.txt`).

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(cordial_no_linker)");
    println!("cargo:rustc-cfg=cordial_no_linker");
    if std::env::var_os("CARGO_FEATURE_DYNARMIC").is_none()
        || std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("x86_64")
    {
        return;
    }
    println!("cargo:rerun-if-env-changed=CORDIAL_GUEST_NO_NATIVE");
    // For `cargo check` for Windows from Linux.
    if std::env::var_os("CORDIAL_GUEST_NO_NATIVE").is_some() {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().and_then(Path::parent).expect("workspace root");
    assert!(
        root.join("third_party/libjnivm/include/jnivm.h").exists(),
        "third_party/libjnivm is not checked out.\nRun: git submodule update --init"
    );
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let mut config = cmake::Config::new(root.join("native-win"));
    config.define("CMAKE_BUILD_TYPE", "Release").profile("Release").build_target("cordial_java");
    if windows {
        config
            .generator("Ninja")
            .define("CMAKE_C_COMPILER", "clang-cl")
            .define("CMAKE_CXX_COMPILER", "clang-cl")
            .define("CMAKE_POLICY_VERSION_MINIMUM", "3.5")
            .define("CMAKE_INTERPROCEDURAL_OPTIMIZATION", "ON")
            .define("CMAKE_POLICY_DEFAULT_CMP0069", "NEW")
            .cxxflag("/EHsc")
            .cxxflag("/utf-8")
            .cxxflag("/DWIN32")
            .cxxflag("/D_CRT_SECURE_NO_WARNINGS");
        if std::env::var("CARGO_CFG_TARGET_FEATURE").is_ok_and(|f| f.split(',').any(|f| f == "crt-static")) {
            config
                .define("CMAKE_POLICY_DEFAULT_CMP0091", "NEW")
                .define("CMAKE_MSVC_RUNTIME_LIBRARY", "MultiThreaded")
                .static_crt(true);
        }
    } else {
        config.define("CMAKE_C_COMPILER", "clang").define("CMAKE_CXX_COMPILER", "clang++");
    }
    let dst = config.build();
    // `build_target` takes one; the stand-ins are the other.
    let status = std::process::Command::new("cmake")
        .arg("--build")
        .arg(dst.join("build"))
        .args(["--target", "cordial_java_host"])
        .status()
        .expect("cmake runs");
    assert!(status.success(), "building cordial_java_host failed");

    let build = dst.join("build");
    println!("cargo:rustc-link-search=native={}", build.display());
    println!("cargo:rustc-link-search=native={}", build.join("libjnivm").display());
    for lib in ["cordial_java", "cordial_java_host", "jnivm", "logger"] {
        println!("cargo:rustc-link-lib=static={lib}");
    }
    if windows {
        // `wave_out.cpp`'s sound.
        println!("cargo:rustc-link-lib=dylib=winmm");
    } else {
        println!("cargo:rustc-link-lib=dylib=stdc++");
    }
    for dir in ["native", "native-win", "third_party/libjnivm"] {
        println!("cargo:rerun-if-changed={}", root.join(dir).display());
    }
}
