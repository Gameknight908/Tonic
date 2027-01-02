// Builds the parts of Nightcap that run on Windows so far, unchanged from
// src/ apart from their `_WIN32` branches.
fn main() {
    println!("cargo:rerun-if-changed=../../src");
    println!("cargo:rerun-if-changed=../../include");
    println!("cargo:rerun-if-changed=../tonic-host/include");
    println!("cargo:rerun-if-changed=glue.cc");
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    let darwin = out.join("darwin");
    adapt(std::path::Path::new("../../src/darwin"), &darwin);
    // Headers that are Linux through and through have Windows stand-ins.
    for name in ["libsystem/clock.h", "libsystem/futex.h"] {
        std::fs::copy(std::path::Path::new("replace").join(name), darwin.join(name)).expect("copying a stand-in");
        println!("cargo:rerun-if-changed=replace/{name}");
    }
    let sdl = std::path::PathBuf::from(std::env::var("DEP_SDL3_ROOT").expect("sdl3-sys reports where it built"));
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++23")
        .define("_FILE_OFFSET_BITS", "64")
        // cc does not set this for release builds, so assertions would stay in.
        .define("NDEBUG", None)
        .flag("-include")
        .flag("tonic_posix.h")
        // Every caller keeps the stack 16-byte aligned; assuming less makes GCC
        // crash on some System V functions.
        .flag("-mincoming-stack-boundary=4")
        .include("../tonic-host/include")
        .include("../../include")
        .include("../../src")
        .include("../../src/loader")
        .include(&darwin)
        .include(darwin.join("objc"))
        .include("replace/include")
        .include(window_icon(&out))
        .include(sdl.join("include"))
        .define("NIGHTCAP_HAVE_SDL3", "1")
        .define("NIGHTCAP_PROJECT_VERSION", "\"0\"");
    // What the link-time optimiser cannot take: files written partly in
    // assembly, which it cannot see into, and those with Mac variadic functions
    // (MAC_VARIADIC), as GCC 16.2 crashes reading two of them together.
    let mut plain = build.clone();
    build.file("glue.cc");
    // Every source in these folders, so files added upstream are picked up.
    for folder in [
        "../../src/macho",
        "../../src/loader",
        "../../src/audio",
        "../../src/platform",
        "../../src/platform/sdl",
    ] {
        for entry in std::fs::read_dir(folder).expect("reading the source folder") {
            let path = entry.expect("reading the source folder").path();
            if path.extension().is_some_and(|e| e == "cc") {
                let adapted = path.file_name().is_some_and(|n| n == "thread_locals.cc");
                if adapted {
                    plain.file(edited(&path, &TLV_CACHE));
                } else {
                    build.file(path);
                }
            }
        }
    }
    // Parts of Nightcap's Darwin layer that already build for Windows.
    for name in [
        "libsystem/blocks",
        "libsystem/ctype",
        "libsystem/dispatch",
        "libsystem/identity",
        "libsystem/malloc_zone",
        "libsystem/sort",
        "objc/libobjc",
        "objc/objc_class",
        "objc/objc_forward",
        "objc/objc_object",
    ] {
        build.file(darwin.join(format!("{name}.cc")));
    }
    for name in ["objc/objc_call", "objc/objc_msgsend"] {
        plain.file(darwin.join(format!("{name}.cc")));
    }
    // Nightcap's Foundation and CoreFoundation. The files left out need
    // sockets or file watching, which `foundation_stubs.cc` stands in for.
    const NOT_YET: [&str; 2] = ["fsevents.cc", "network.cc"];
    for entry in std::fs::read_dir("../../src/darwin/foundation").expect("reading the Foundation sources") {
        let name = entry.expect("reading the Foundation sources").file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".cc") && !NOT_YET.contains(&&*name) {
            let file = darwin.join("foundation").join(&*name);
            if MAC_VARIADIC.contains(&&*name) {
                plain.file(file);
            } else {
                build.file(file);
            }
        }
    }
    // Nightcap's networking is written for curl, built from its sources.
    build.define("CURL_STATICLIB", None);
    for include in std::env::var("DEP_CURL_INCLUDE").expect("curl-sys reports its headers").split(';') {
        build.include(include);
    }
    // Web pages: upstream's WebKit classes, with WebView2 (src/web.rs) behind.
    build.file(darwin.join("webkit").join("webkit.cc")).file("replace/web_page.cc");
    // What keeps the person signed in.
    build.file("replace/saved_sign_in.cc");
    println!("cargo:rerun-if-changed=replace/saved_sign_in.cc");
    println!("cargo:rerun-if-changed=replace/web_page.cc");
    // Nightcap's Metal on Vulkan.
    let vulkan_headers = headers();
    metal(&mut build, &vulkan_headers);
    // The window, graphics, input and media frameworks.
    for name in [
        "appkit/ak_app",
        "appkit/ak_core",
        "appkit/ak_gl",
        "appkit/ak_headless",
        "appkit/ak_misc",
        "appkit/ak_nib",
        "appkit/ak_window",
        "appkit/appkit",
        "appkit/carbon",
        "graphics/coregraphics",
        "graphics/coretext",
        "graphics/corevideo",
        "graphics/metal",
        "graphics/metal_command",
        "graphics/metal_encoder",
        "graphics/metal_layer",
        "graphics/metal_pipeline",
        "graphics/metal_shader",
        "graphics/opengl",
        "graphics/opengl_textures",
        "graphics/quartzcore",
        "input/forcefeedback",
        "input/iokit",
        "media/audioconverter",
        "media/audiounit",
        "media/coreaudio",
        "media/coremedia",
        "media/videotoolbox",
    ] {
        build.file(darwin.join(format!("{name}.cc")));
    }
    // Small helpers the window code calls.
    for source in [
        "graphics/present_mode_policy",
        "perf/trace_json",
        "perf/trace_writer",
        "webview/protocol",
        "webview/roblox_url",
    ] {
        build.file(format!("../../src/{source}.cc"));
    }
    // Nightcap's SDL window host, which AppKit's real backend draws into.
    build.define("NIGHTCAP_HAVE_WINDOW", "1").include(&vulkan_headers);
    for name in [
        "gl_overlay", "ime", "pan_jump_log", "sdl_mouse", "stock_cursors", "window_flags",
    ] {
        build.file(format!("../../src/window/{name}.cc"));
    }
    // SDL cannot hold the pointer from the sandbox: each time the camera takes,
    // centres or gives back the mouse, the program outside is told
    // (src/boxed.rs: 0 free, 1 where it is, 2 the middle).
    build.file(edited(
        std::path::Path::new("../../src/window/mouse_grab.cc"),
        &[
            // A right drag takes the mouse only in a game, which upstream
            // learns from its Linux runner, not built here. Roblox must still
            // ask for the lock.
            ("in_game_.load(std::memory_order_relaxed),\n", "true,\n"),
            ("void MouseGrab::Pin() {\n", "extern \"C\" void tonic_hold_pointer(int how);\n\nvoid MouseGrab::Pin() {\n"),
            (
                "if (policy_.Settle(lost, false).grab_ended)",
                "tonic_hold_pointer(0);\n    if (policy_.Settle(lost, false).grab_ended)",
            ),
            (
                "if (!applied) device_.Apply(plan.fallback);\n",
                "if (!applied) device_.Apply(plan.fallback);\n    tonic_hold_pointer(!applied || !plan.order->relative ? 0 : plan.order->center ? 2 : 1);\n",
            ),
        ],
    ));
    // Every frame shown is counted for the log (src/fps.rs).
    build.file(edited(
        std::path::Path::new("../../src/window/window.cc"),
        &[(
            "bool NoteFramePresented(bool game) {\n",
            "extern \"C\" void tonic_frame(bool game);\nbool NoteFramePresented(bool game) {\n    tonic_frame(game);\n",
        )],
    ));
    build.file("replace/steam_overlay.cc").file("replace/x11_pointer.cc");
    build.file("replace/text_file.cc");
    for source in ["runtime/env", "graphics/overlay_source", "perf/memory_watch", "perf/frame_cpu_sampler"] {
        build.file(format!("../../src/{source}.cc"));
    }
    build.file(edited(
        std::path::Path::new("../../src/window/state_store.cc"),
        &[
            ("::lstat(path.c_str(), &info)", "lstat(path.string().c_str(), &info)"),
            // Newer MinGW's `struct stat` is no longer another name for this.
            ("struct stat info{};", "struct _stat64 info{};"),
        ],
    ));
    build.file("foundation_stubs.cc");
    println!("cargo:rerun-if-changed=foundation_stubs.cc");
    // Link-time optimisation for all of it but `plain`. Those objects hold no
    // machine code, so a link that skipped it would fail rather than quietly go
    // without.
    for object in plain.compile_intermediates() {
        build.object(object);
    }
    build.flag("-flto");
    // Only gcc's own ar can index link-time objects.
    // Named as the compiler is, which differs when this is built from Linux.
    let compiler = build.get_compiler();
    let name = compiler.path().file_name().unwrap_or_default().to_string_lossy();
    build.archiver(compiler.path().with_file_name(name.replace("g++", "gcc-ar")));
    // rustc turns gcc's plugin off on Windows; without it those objects are
    // not read out of an archive.
    println!("cargo:rustc-link-arg=-fuse-linker-plugin");
    // The stack assumption the C++ is compiled with, said again for the code
    // made at the link.
    println!("cargo:rustc-link-arg=-mincoming-stack-boundary=4");
    // On Windows ld then counts the same template code, made on both sides of
    // the optimiser, as defined twice. The copies are alike; it keeps one. This
    // covers the whole link, so it would also hide a real clash between a
    // stand-in in replace/ and upstream's own after a merge.
    println!("cargo:rustc-link-arg=-Wl,--allow-multiple-definition");
    build.compile("nightcap_loader");
    program_icon(&build, &out);
    vulkan_import_library(&build, &vulkan_headers, &out);
    // WaitOnAddress and WakeByAddress.
    println!("cargo:rustc-link-lib=synchronization");
    // Threads made by SDL and the C++ library run Mac code too (audio
    // callbacks), which does not probe its stack: commit it whole.
    // -Xlinker, as -Wl would split "reserve,commit" at its comma.
    for arg in ["-Xlinker", "--stack", "-Xlinker", "2097152,2097152"] {
        println!("cargo:rustc-link-arg-bins={arg}");
    }
    println!("cargo:rustc-link-lib=static=stdc++");
    println!("cargo:rustc-link-lib=static=winpthread");
    let gcc = std::process::Command::new(build.get_compiler().path())
        .arg("-print-file-name=libstdc++.a")
        .output()
        .expect("running the C++ compiler");
    let path = String::from_utf8_lossy(&gcc.stdout);
    if let Some(dir) = std::path::Path::new(path.trim()).parent() {
        println!("cargo:rustc-link-search=native={}", dir.display());
    }
}

/// The icon the game's window takes, in place of the one upstream embeds from
/// its packaging folder. Returns the folder to include it from.
fn window_icon(out: &std::path::Path) -> std::path::PathBuf {
    println!("cargo:rerun-if-changed=assets");
    let png = std::fs::read("assets/tonic-light-256.png").expect("reading the icon");
    let bytes: String = png.iter().map(|b| format!("{b},")).collect();
    let folder = out.join("icon");
    std::fs::create_dir_all(&folder).expect("making the icon folder");
    std::fs::write(folder.join("window_icon_png.h"), format!("inline constexpr unsigned char kWindowIconPng[] = {{{bytes}}};\n"))
        .expect("writing the icon header");
    folder
}

/// The same icon on the program itself, as resource 1. A build without
/// `windres` still works and only looks plainer.
fn program_icon(build: &cc::Build, out: &std::path::Path) {
    let icon = std::env::current_dir().expect("the crate's folder").join("assets/tonic-light.ico");
    let (script, object) = (out.join("icon.rc"), out.join("icon.o"));
    std::fs::write(&script, format!("1 ICON \"{}\"\n", icon.display().to_string().replace('\\', "/")))
        .expect("writing the resource script");
    // MinGW names windres as it names its compiler: beside g++, with the same prefix.
    let compiler = build.get_compiler();
    let name = compiler.path().file_name().unwrap_or_default().to_string_lossy();
    let windres = compiler.path().with_file_name(name.replace("g++", "windres").replace("gcc", "windres"));
    let made = std::process::Command::new(windres).args(["-O", "coff", "-i"]).arg(&script).arg("-o").arg(&object).status();
    if made.is_ok_and(|status| status.success()) {
        println!("cargo:rustc-link-arg-bins={}", object.display());
    } else {
        println!("cargo:warning=windres could not add the program's icon");
    }
}

/// The shader translator, Metal's objects and the upscalers, as upstream's
/// CMake lists them, with the parts of its Vulkan code they stand on.
fn metal(build: &mut cc::Build, headers: &std::path::Path) {
    build
        .define("NIGHTCAP_HAVE_METAL", "1")
        .define("NIGHTCAP_HAVE_AIR_TRANSLATOR", "1")
        // The translator loads LLVM's C library at run time, from beside the program.
        .define("NIGHTCAP_LLVM_SONAME", "\"libLLVM.dll\"")
        .define("NIGHTCAP_LLVM_PATH", "\"libLLVM.dll\"")
        .include("../../third_party/llvm/include")
        .include("../../third_party/vma")
        .include("../../third_party/spirv/include")
        .include("../../src/upscale")
        // For the edited copies, which are built from elsewhere.
        .include("../../src/metal")
        .include("../../src/window")
        .include(headers);
    for folder in ["../../src/air", "../../src/metal", "../../src/upscale"] {
        for entry in std::fs::read_dir(folder).expect("reading the source folder") {
            let path = entry.expect("reading the source folder").path();
            if path.extension().is_some_and(|e| e == "cc") {
                // Windows paths are wide; this one is handed to open().
                let pack = path.file_name().is_some_and(|n| n == "bloom_scale.cc");
                build.file(if pack { edited(&path, &[("open(path.c_str()", "open(path.string().c_str()")]) } else { path });
            }
        }
    }
    for name in [
        "overlay_compositor",
        "present_scaler",
        "vulkan_allocator",
        "vulkan_gpus",
        "vulkan_present_mode",
    ] {
        build.file(format!("../../src/graphics/{name}.cc"));
    }
    // Left to itself the NVIDIA driver takes a window the size of the screen
    // over exclusively, and the Windows pointer is lost with it.
    let flag = ("#include <SDL3/SDL_error.h>\n", "#include <SDL3/SDL_error.h>\ninline bool tonic_no_exclusive = false;\n");
    build.file(edited(
        std::path::Path::new("../../src/graphics/vulkan_device.cc"),
        &[
            flag,
            (
                "    instance_info.ppEnabledExtensionNames = extensions;\n",
                r#"    std::vector<const char*> instance_extensions(extensions, extensions + extension_count);
    std::uint32_t offered_count = 0;
    vkEnumerateInstanceExtensionProperties(nullptr, &offered_count, nullptr);
    std::vector<VkExtensionProperties> offered(offered_count);
    vkEnumerateInstanceExtensionProperties(nullptr, &offered_count, offered.data());
    bool capabilities2 = false;
    for (const VkExtensionProperties& e : offered) {
        if (std::strcmp(e.extensionName, "VK_KHR_get_surface_capabilities2") == 0) capabilities2 = true;
    }
    if (capabilities2) instance_extensions.push_back("VK_KHR_get_surface_capabilities2");
    instance_info.enabledExtensionCount = static_cast<std::uint32_t>(instance_extensions.size());
    instance_info.ppEnabledExtensionNames = instance_extensions.data();
"#,
            ),
            (
                "    if (host_import) device_extensions.push_back(VK_EXT_EXTERNAL_MEMORY_HOST_EXTENSION_NAME);\n",
                r#"    if (host_import) device_extensions.push_back(VK_EXT_EXTERNAL_MEMORY_HOST_EXTENSION_NAME);
    tonic_no_exclusive = capabilities2 && HasExtension(out->physical_device_, "VK_EXT_full_screen_exclusive");
    if (tonic_no_exclusive) device_extensions.push_back("VK_EXT_full_screen_exclusive");
    std::fprintf(stderr, "  [fullscreen] driver exclusive mode %s\n", tonic_no_exclusive ? "disallowed" : "cannot be ruled out here");
"#,
            ),
        ],
    ));
    build.file(edited(
        std::path::Path::new("../../src/graphics/vulkan_swapchain.cc"),
        &[
            flag,
            (
                "    info.oldSwapchain = swapchain_;\n",
                // VkSurfaceFullScreenExclusiveInfoEXT without windows.h; 2 is DISALLOWED.
                r#"    info.oldSwapchain = swapchain_;
    struct {
        VkStructureType sType;
        const void* pNext;
        int exclusive;
    } never{VK_STRUCTURE_TYPE_SURFACE_FULL_SCREEN_EXCLUSIVE_INFO_EXT, info.pNext, 2};
    if (tonic_no_exclusive) info.pNext = &never;
"#,
            ),
        ],
    ));
    build.file("replace/host_vulkan_drivers.cc").file("replace/pacing.cc");
    println!("cargo:rerun-if-changed=replace/host_vulkan_drivers.cc");
    println!("cargo:rerun-if-changed=replace/pacing.cc");
}

/// An import library for vulkan-1.dll that loads it at the first call, so the
/// program still starts, and uses OpenGL, where there is no Vulkan.
fn vulkan_import_library(build: &cc::Build, headers: &std::path::Path, out: &std::path::Path) {
    let mut names = String::from("LIBRARY vulkan-1.dll\nEXPORTS\n");
    for header in ["vulkan/vulkan_core.h", "vulkan/vulkan_win32.h"] {
        let source = std::fs::read_to_string(headers.join(header)).expect("reading a Vulkan header");
        for line in source.lines() {
            if let Some((_, rest)) = line.split_once("VKAPI_CALL vk") {
                let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                names += &format!("vk{name}\n");
            }
        }
    }
    let list = out.join("vulkan-1.def");
    std::fs::write(&list, names).expect("writing the list of Vulkan functions");
    let compiler = build.get_compiler();
    let dlltool = std::process::Command::new(compiler.path())
        .arg("-print-prog-name=dlltool")
        .output()
        .expect("asking the C++ compiler for dlltool");
    let dlltool = String::from_utf8_lossy(&dlltool.stdout).trim().to_owned();
    let made = std::process::Command::new(dlltool)
        .args(["-d".as_ref(), list.as_os_str(), "-y".as_ref(), out.join("libtonic_vulkan.a").as_os_str()])
        .status()
        .expect("running dlltool");
    assert!(made.success(), "dlltool could not make the Vulkan import library");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=tonic_vulkan");
    println!("cargo:rustc-link-lib=delayimp");
}

/// Copies the Darwin layer with the two differences Windows needs, so that
/// upstream's files stay as they are.
fn adapt(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).expect("making the source copy");
    for entry in std::fs::read_dir(from).expect("reading the Darwin layer") {
        let path = entry.expect("reading the Darwin layer").path();
        let file_name = path.file_name().expect("a file name").to_string_lossy().into_owned();
        let target = to.join(&file_name);
        if path.is_dir() {
            adapt(&path, &target);
        } else if path.extension().is_some_and(|e| e == "cc" || e == "h" || e == "inc") {
            let source = std::fs::read_to_string(&path).expect("reading a source");
            let source = if file_name == "webkit.cc" { without_watcher(&source) } else { source };
            std::fs::write(target, wide_long(&conventions(&file_name, &coff(&source)))).expect("writing the copy");
        }
    }
}

/// Upstream watches each web view helper's socket with a thread of its own.
/// Here the web thread wakes the main queue itself, so there is nothing to watch.
fn without_watcher(source: &str) -> String {
    let source = source.replace("\r\n", "\n");
    let start = source.find("class Watcher {").expect("webkit.cc changed upstream: its watcher moved");
    let end = source.find("Watcher& watcher() {").expect("webkit.cc changed upstream: its watcher moved");
    let stub = "class Watcher {\npublic:\n    void watch(std::uint64_t, int) {}\n    void unwatch(std::uint64_t) {}\n    void pumped() {}\n};\n\n";
    format!("{}{stub}{}", &source[..start], &source[end..])
        .replace("#include <poll.h>\n", "")
        .replace("#include <sys/eventfd.h>\n", "")
}

/// Drops the assembler directives only ELF has.
fn coff(source: &str) -> String {
    source
        .lines()
        .filter(|line| {
            let line = line.trim_start();
            !(line.starts_with(".type ")
                || line.starts_with(".size ")
                || line.starts_with(".hidden ")
                || line.starts_with(".cfi_"))
        })
        .map(|line| line.replace("@PLT", "") + "\n")
        .collect()
}

/// Edits one file only needs on Windows: the run loop's wake descriptor is not
/// a CRT one, `struct tm` has no zone fields, paths are wide, and pointers to
/// Mac callbacks have to say so.
const PER_FILE: &[(&str, &str, &str)] = &[
    // Audio calls back into Mac code.
    ("coreaudio.cc", "(*)(", "(NIGHTCAP_DARWIN_ABI*)("),
    ("audiounit.cc", "(*)(", "(NIGHTCAP_DARWIN_ABI*)("),
    ("audioconverter.cc", "(*)(", "(NIGHTCAP_DARWIN_ABI*)("),
    // Windows reports "format changed" when a stream opens. Passed on as a new
    // device list, Roblox reopens its stream, and so on many times a second
    // until it crashes. Only a list that differs is news.
    ("coreaudio.cc", "std::vector<std::uint32_t> removed;", "std::vector<std::uint32_t> removed;\n    bool changed = false;"),
    (
        "coreaudio.cc",
        "g_devices = std::move(fresh);",
        "changed = !std::equal(g_devices.begin(), g_devices.end(), fresh.begin(), fresh.end(),\n            [](const Device& a, const Device& b) { return a.id == b.id; });\n        g_devices = std::move(fresh);",
    ),
    (
        "coreaudio.cc",
        "notify(kSystemObject, {{fourcc(\"dev#\"), kScopeGlobal, 0}});",
        "if (changed) notify(kSystemObject, {{fourcc(\"dev#\"), kScopeGlobal, 0}});",
    ),
    ("fnd_runloop.cc", "write(fd, &one, sizeof one)", "eventfd_write(fd, one)"),
    ("fnd_runloop.cc", "read(l.wake, &woken, sizeof woken)", "eventfd_read(l.wake, &woken)"),
    ("fnd_runloop.cc", "read(l.wake, &drained, sizeof drained)", "eventfd_read(l.wake, &drained)"),
    ("fnd_runloop.cc", "close(l->wake)", "eventfd_close(l->wake)"),
    ("fnd_runloop.cc", "(*retain)(", "(NIGHTCAP_DARWIN_ABI* retain)("),
    ("fnd_runloop.cc", "(*release)(", "(NIGHTCAP_DARWIN_ABI* release)("),
    ("fnd_runloop.cc", "(*schedule)(", "(NIGHTCAP_DARWIN_ABI* schedule)("),
    ("fnd_runloop.cc", "(*cancel)(", "(NIGHTCAP_DARWIN_ABI* cancel)("),
    ("fnd_runloop.cc", "(*perform)(", "(NIGHTCAP_DARWIN_ABI* perform)("),
    ("systemconfiguration.cc", "(*retain)(", "(NIGHTCAP_DARWIN_ABI* retain)("),
    ("systemconfiguration.cc", "(*release)(", "(NIGHTCAP_DARWIN_ABI* release)("),
    ("systemconfiguration.cc", "using Callout = void (*)(", "using Callout = void (NIGHTCAP_DARWIN_ABI*)("),
    ("corefoundation.cc", "(*function)(const void*, void*)", "(NIGHTCAP_DARWIN_ABI* function)(const void*, void*)"),
    ("corefoundation.cc", "(*allocate)(", "(NIGHTCAP_DARWIN_ABI* allocate)("),
    ("corefoundation.cc", "(*deallocate)(", "(NIGHTCAP_DARWIN_ABI* deallocate)("),
    ("fnd_misc.cc", "local.tm_gmtoff", "tonic_gmtoff(when)"),
    ("fnd_misc.cc", "local.tm_zone", "tonic_zone(when)"),
    ("fnd_string.cc", r#"va_arg(args, long), "l""#, r#"va_arg(args, long), "ll""#),
    ("fnd_string.cc", r#"va_arg(args, unsigned long), "l""#, r#"va_arg(args, unsigned long), "ll""#),
    ("security.cc", "path.c_str()", "path.string().c_str()"),
    // OpenGL drivers on Windows are not System V: give each function a converter.
    ("opengl.cc", "namespace nightcap::darwin {\nnamespace {\n", "#include \"gl_thunks.h\"\n\nnamespace nightcap::darwin {\nvoid** g_slots = nullptr;\nnamespace {\n"),
    ("opengl.cc", "void** g_slots = nullptr;\n\nstd::uint64_t unready()", "std::uint64_t unready()"),
    (
        "opengl.cc",
        "}  // namespace\n\nloader::HostLibrary make_opengl() {",
        "enum GlIndex : std::size_t {\n#define GL(name) k_##name,\n#include \"opengl_functions.inc\"\n#undef GL\n};\nconst void* const kThunks[] = {\n#define GL(name) reinterpret_cast<const void*>(&GlThunk<decltype(&::name), &g_slots, k_##name>::call),\n#include \"opengl_functions.inc\"\n#undef GL\n};\n\n}  // namespace\n\nloader::HostLibrary make_opengl() {",
    ),
    ("opengl.cc", "g_stubs + i * kStubSize);\n    return library;", "kThunks[i]);\n    return library;"),
    // A Mac debug callback cannot be handed to a Windows driver.
    (
        "opengl.cc",
        "if (address != nullptr && std::strcmp(kNames[i], \"glShaderSource\") == 0) {",
        "if (std::strncmp(kNames[i], \"glDebugMessageCallback\", 22) == 0) address = nullptr;\n        if (address != nullptr && std::strcmp(kNames[i], \"glShaderSource\") == 0) {",
    ),
    // Calls that ignore their arguments need no variadic entry, and keep their results.
    ("iokit.cc", "void hid_manager_void(Id, ...)", "void hid_manager_void(Id)"),
    ("iokit.cc", "Id hid_null(Id, ...)", "Id hid_null(Id)"),
    ("iokit.cc", "std::uint32_t hid_error(Id, ...)", "std::uint32_t hid_error(Id)"),
    ("iokit.cc", "std::int64_t hid_zero(Id, ...)", "std::int64_t hid_zero(Id)"),
    // Every unknown message (the in-app browser sends one to its cursor) asks
    // NSObject for a signature first. Unmarked, that call reads garbage.
    (
        "ak_core.cc",
        "reinterpret_cast<Id (*)(Id, Sel, Sel)>(base)",
        "reinterpret_cast<Id (NIGHTCAP_DARWIN_ABI*)(Id, Sel, Sel)>(base)",
    ),
    // A view that could not be made (Roblox's web view, with no WebKit) is nil.
    // Upstream's positioned insert then dropped another view and kept the nil,
    // which crashed at the next layout.
    (
        "ak_core.cc",
        "    view_add_subview(self, nullptr, sub);\n    auto& list = S(self).subviews;",
        "    if (sub == nullptr || sub == self) return;\n    view_add_subview(self, nullptr, sub);\n    auto& list = S(self).subviews;",
    ),
    ("ak_window.cc", "overlay_read_path(guest_png.c_str(), storage)", "overlay_read_path(guest_png.string().c_str(), storage)"),
    ("coremedia.cc", "std::max(1L,", "std::max(1LL,"),
    ("corevideo.cc", "std::aligned_alloc(kAlign, aligned(state->size))", "_aligned_malloc(aligned(state->size), kAlign)"),
    ("corevideo.cc", "std::free(state->memory);", "_aligned_free(state->memory);"),
    // GCC cannot unwind a System V function that holds a lock: split it off.
    (
        "malloc_zone.cc",
        "void host_destroy_created(Zone* zone);\n",
        "[[gnu::noinline]] void retire_zone(Zone* zone);\nvoid host_destroy_created(Zone* zone) { retire_zone(zone); }\n",
    ),
    ("malloc_zone.cc", "void host_destroy_created(Zone* zone) {\n    const", "void retire_zone(Zone* zone) {\n    const"),
    // A diagnostic printer: the message without its arguments is enough.
    (
        "malloc_zone.cc",
        "void darwin_malloc_printf(const char* format, ...) {\n    va_list args;\n    va_start(args, format);\n    vreport(format, args);\n    va_end(args);\n}",
        "void darwin_malloc_printf(const char* format) { report(\"%s\", format); }",
    ),
    ("webkit.cc", "::gettid() == ::getpid()", "gettid() == getpid()"),
    // Upstream hands two ordinary functions to a block Mac code calls. Wrapped,
    // as GCC cannot unwind a System V function that owns something.
    (
        "webkit.cc",
        "make_host_block(reinterpret_cast<void*>(&policy_answered), answer, policy_dropped);",
        "make_host_block(const_cast<void*>(nightcap::darwin_callable(&policy_answered)), answer,\n            reinterpret_cast<void(NIGHTCAP_DARWIN_ABI*)(void*)>(const_cast<void*>(nightcap::darwin_callable(&policy_dropped))));",
    ),
    ("webkit.cc", "using Dealloc = void (*)(Id, Sel);", "using Dealloc = void (NIGHTCAP_DARWIN_ABI*)(Id, Sel);"),
    // MinGW has no strptime; the standard library reads the same two forms.
    (
        "fnd_net.cc",
        "    if (strptime(text.c_str(), \"%a, %d %b %Y %H:%M:%S\", &tm) == nullptr &&\n        strptime(text.c_str(), \"%a, %d-%b-%Y %H:%M:%S\", &tm) == nullptr) {\n        return 0;\n    }",
        "    const auto read = [&](const char* form) {\n        std::tm found{};\n        std::istringstream in(text);\n        in.imbue(std::locale::classic());\n        in >> std::get_time(&found, form);\n        if (!in.fail()) tm = found;\n        return !in.fail();\n    };\n    if (!read(\"%a, %d %b %Y %H:%M:%S\") && !read(\"%a, %d-%b-%Y %H:%M:%S\")) return 0;",
    ),
    ("fnd_net.cc", "#include <mutex>\n", "#include <iomanip>\n#include <mutex>\n#include <sstream>\n"),
    // Mac code runs on a thread of our own, not on the process's first.
    ("fnd_runloop.cc", "std::this_thread::get_id() == g_main_thread", "gettid() == getpid()"),
    // Host code queues ordinary functions, so this one wraps what it is given.
    (
        "dispatch.cc",
        "void queue_async_f(const void* queue, void* context, void (*function)(void*)) {\n    async_f(static_cast<Queue*>(const_cast<void*>(queue)), context, function);",
        "void queue_async_f(const void* queue, void* context, void (*host)(void*)) {\n    async_f(static_cast<Queue*>(const_cast<void*>(queue)), context,\n            reinterpret_cast<void(NIGHTCAP_DARWIN_ABI*)(void*)>(const_cast<void*>(nightcap::darwin_callable(host))));",
    ),
    ("dispatch.cc", "(*finalizer)(void*)", "(NIGHTCAP_DARWIN_ABI* finalizer)(void*)"),
    ("dispatch.cc", "(*function)(void*)", "(NIGHTCAP_DARWIN_ABI* function)(void*)"),
    ("dispatch.cc", "(*invoke)(void*)", "(NIGHTCAP_DARWIN_ABI* invoke)(void*)"),
    ("dispatch.cc", "void invoke_block(void* block)", "NIGHTCAP_DARWIN_ABI void invoke_block(void* block)"),
    ("fnd_bundle.cc", r#"std::filesystem::read_symlink("/proc/self/exe", ec)"#, "std::filesystem::path(tonic_guest_program())"),
    ("fnd_system.cc", r#"std::filesystem::read_symlink("/proc/self/exe", ec)"#, "std::filesystem::path(tonic_guest_program())"),
    // With TONIC_STOP_AT set, every message is looked up and noted, uncached.
    (
        "objc_class.cc",
        "extern \"C\" {\nClassRec* nc_objc_tagged_table",
        "extern \"C\" {\nbool tonic_note_send(const char* cls, const char* sel);\nClassRec* nc_objc_tagged_table",
    ),
    (
        "objc_class.cc",
        "Imp lookup_imp(Class cls, Sel sel, Id receiver, bool stret) {\n",
        "Imp lookup_imp(Class cls, Sel sel, Id receiver, bool stret) {\n    const bool noted = tonic_note_send(class_name_of(cls), sel);\n",
    ),
    (
        "objc_class.cc",
        "if (owner->initialize_state.load(std::memory_order_acquire) != 1) {",
        "if (!noted && owner->initialize_state.load(std::memory_order_acquire) != 1) {",
    ),
    // There is no /tmp on Windows: the program's own home has one.
    ("foundation.cc", r#"string_utf8("/tmp/")"#, r#"string_utf8(std::string(std::getenv("HOME")) + "/tmp/")"#),
];

/// The header-only libraries the window host and Metal need. Vulkan's come from
/// the submodule, as a distribution's may be too old for the newest upstream
/// code; nlohmann's from the include folder TONIC_JSON_INCLUDE names, or the
/// copy in third_party, or the build machine's.
fn headers() -> std::path::PathBuf {
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("headers");
    println!("cargo:rerun-if-env-changed=TONIC_JSON_INCLUDE");
    let json = std::env::var("TONIC_JSON_INCLUDE").ok();
    let submodule = "../../third_party/Vulkan-Headers/include";
    for name in ["vulkan", "vk_video", "nlohmann"] {
        let roots = match name {
            "nlohmann" => [json.as_deref().unwrap_or("../../third_party/nlohmann"), "/usr/include"],
            _ => [submodule, "/usr/include"],
        };
        let mut from = roots.map(|root| std::path::Path::new(root).join(name)).into_iter();
        let from = from.find(|f| f.is_dir()).unwrap_or_else(|| std::path::Path::new(submodule).join(name));
        assert!(from.is_dir(), "{} is missing: run git submodule update --init", from.display());
        copy_folder(&from, &out.join(name));
    }
    out
}

fn copy_folder(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).expect("making a header folder");
    for entry in std::fs::read_dir(from).expect("reading headers") {
        let entry = entry.expect("reading headers");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("copying a header");
        }
    }
}

/// Nightcap caches each thread's variables for a fast path written for Linux.
/// Windows has no use for the cache, and mingw frees the memory it lives in
/// before the thread's last destructors run, which then read freed memory.
const TLV_CACHE: [(&str, &str); 2] = [
    (
        "        if (owner->slot < kCachedSlots && nightcap_tlv_cache[owner->slot].tag == owner->tag) {\n            nightcap_tlv_cache[owner->slot] = {};\n        }\n",
        "",
    ),
    ("    if (image->slot < kCachedSlots) nightcap_tlv_cache[image->slot] = {image->tag, block};\n", ""),
];

/// A copy of an upstream file with small changes, which must all still apply.
fn edited(path: &std::path::Path, edits: &[(&str, &str)]) -> std::path::PathBuf {
    println!("cargo:rerun-if-changed={}", path.display());
    let mut source = std::fs::read_to_string(path).expect("reading a source file").replace("\r\n", "\n");
    for (from, to) in edits {
        assert!(source.contains(from), "{} changed upstream: update its edits", path.display());
        source = source.replace(from, to);
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"))
        .join(path.file_name().expect("a file name"));
    std::fs::write(&out, source).expect("writing an edited source");
    out
}

/// Files whose variadic functions Mac code calls, or which read their arguments.
const MAC_VARIADIC: [&str; 8] = [
    "fnd.h",
    "fnd_array.cc",
    "fnd_dictionary.cc",
    "fnd_extra.cc",
    "fnd_string.cc",
    "fnd_string.h",
    "fnd_string_methods.cc",
    "foundation.cc",
];

/// Mechanical changes for Windows' calling convention: methods registered by
/// address are wrapped, and pointers to Mac blocks and variadic functions are
/// marked. `long` and `long long` are one type on Mac but two here, so one
/// encoding each is dropped.
fn conventions(file: &str, source: &str) -> String {
    let mut source = source.to_owned();
    for (name, from, to) in PER_FILE {
        if *name == file {
            source = source.replace(from, to);
        }
    }
    if file == "malloc_zone.cc" {
        source = mac_zones(&source);
    }
    if MAC_VARIADIC.contains(&file) {
        source = source
            .replace("std::va_list", "__builtin_sysv_va_list")
            .replace("va_start(", "__builtin_sysv_va_start(")
            .replace("va_end(", "__builtin_sysv_va_end(");
        source = split_variadics(&source);
    }
    // Assembly written for Mac callers must not be wrapped again.
    wrap_methods(&source.replace("void nc_objc_msg", "NIGHTCAP_DARWIN_ABI void nc_objc_msg"))
        .replace("NC_ENC(long, \"q\");", "")
        .replace("NC_ENC(unsigned long, \"Q\");", "")
        .replace("using Fn = R (*)(const void*, A...);", "using Fn = R(NIGHTCAP_DARWIN_ABI*)(const void*, A...);")
}

/// A malloc zone is a table of functions Mac code both fills and calls, so
/// every pointer type in upstream's zone file, and each function of ours that
/// goes in the table, takes Mac's convention.
fn mac_zones(source: &str) -> String {
    source
        .lines()
        .map(|line| {
            let mut line = line.replace("(*)(", "(NIGHTCAP_DARWIN_ABI*)(");
            // A declared pointer, `type (*name)(...)`.
            let mut from = 0;
            while let Some(at) = line[from..].find(" (*").map(|i| i + from) {
                let name = &line[at + 3..];
                let end = name.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
                if end.is_some_and(|e| e > 0 && name[e..].starts_with(")(")) {
                    line.replace_range(at..at + 3, " (NIGHTCAP_DARWIN_ABI* ");
                }
                from = at + 1;
            }
            let ours = !line.starts_with([' ', '/', '}'])
                && line.contains(" host_")
                && line.contains('(')
                && !line.contains(" = ")
                && !line.starts_with("constexpr");
            format!("{}{line}\n", if ours { "NIGHTCAP_DARWIN_ABI " } else { "" })
        })
        .collect()
}

/// Splits each variadic function into a body that takes the argument list and
/// a System V entry that only collects it: GCC cannot emit Windows unwind data
/// for a System V function that has destructors to run.
fn split_variadics(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut entry: Option<String> = None;
    for line in source.lines() {
        // A function's definition starts at the margin.
        let header = (!line.starts_with(' ')).then(|| line.strip_suffix(", ...) {")).flatten();
        if let Some((start, params)) = header.and_then(|h| h.split_once('(')) {
            let (result, name) = start.rsplit_once(' ').expect("a result type and a name");
            let mut names = Vec::new();
            let params: Vec<String> = params
                .split(',')
                .enumerate()
                .map(|(i, p)| match p.trim().rsplit_once(' ') {
                    Some((_, given)) => {
                        names.push(given.to_owned());
                        p.trim().to_owned()
                    }
                    None => {
                        names.push(format!("a{i}"));
                        format!("{} a{i}", p.trim())
                    }
                })
                .collect();
            let params = params.join(", ");
            let last = names.last().expect("a named argument").clone();
            out.push_str(&format!(
                "[[gnu::noinline]] {result} {name}_body({params}, __builtin_sysv_va_list args) {{\n"
            ));
            entry = Some(format!(
                "NIGHTCAP_DARWIN_ABI {result} {name}({params}, ...) {{\n    __builtin_sysv_va_list args;\n    \
                 __builtin_sysv_va_start(args, {last});\n    return {name}_body({}, args);\n}}\n",
                names.join(", ")
            ));
            continue;
        }
        let trimmed = line.trim();
        let collects = entry.is_some()
            && (trimmed == "__builtin_sysv_va_list args;"
                || trimmed.starts_with("__builtin_sysv_va_start(")
                || trimmed.starts_with("__builtin_sysv_va_end("));
        if !collects {
            out.push_str(line);
            out.push('\n');
        }
        if line == "}" {
            if let Some(entry) = entry.take() {
                out.push_str(&entry);
            }
        }
    }
    out
}

/// Turns `reinterpret_cast<Imp>(name)` into a cast of the name's Mac entry.
fn wrap_methods(source: &str) -> String {
    const CAST: &str = "reinterpret_cast<Imp>(";
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find(CAST) {
        let after = &rest[at + CAST.len()..];
        out.push_str(&rest[..at]);
        out.push_str(CAST);
        let name: String = after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        if !name.is_empty() && after[name.len()..].starts_with(')') {
            out.push_str(&format!("const_cast<void*>(nightcap::darwin_callable({name})))"));
            rest = &after[name.len() + 1..];
        } else {
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// `long` is 64 bits on Mac and Linux but 32 on Windows. Every lone `long`
/// becomes `long long`; `long long` and `long double` are left alone.
fn wide_long(source: &str) -> String {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find("long") {
        let (before, after) = (&rest[..at], &rest[at + 4..]);
        out.push_str(before);
        out.push_str("long");
        let whole = !out[..out.len() - 4].ends_with(word) && !after.starts_with(word);
        let next = after.trim_start();
        let previous = out[..out.len() - 4].trim_end();
        let paired = next.starts_with("long") || next.starts_with("double") || previous.ends_with("long");
        if whole && !paired {
            out.push_str(" long");
        }
        rest = after;
    }
    out.push_str(rest);
    out
}
