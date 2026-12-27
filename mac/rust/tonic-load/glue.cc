// SPDX-License-Identifier: GPL-3.0-or-later
// The C++ edge of tonic-load: loads a Mac program, and on request runs it.
// Imports nothing provides yet stop the run with their name.

#include <cstdio>
#include <cstdlib>
#include <exception>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <string>
#include <vector>

#include "nightcap/audio/host_audio.h"
#include "nightcap/base/darwin_abi.h"
#include "nightcap/darwin/appkit.h"
#include "nightcap/graphics/present_mode_policy.h"
#include "nightcap/darwin/carbon.h"
#include "nightcap/darwin/coreaudio.h"
#include "nightcap/darwin/coregraphics.h"
#include "nightcap/darwin/coreservices.h"
#include "nightcap/darwin/forcefeedback.h"
#include "nightcap/darwin/iokit.h"
#include "nightcap/darwin/media.h"
#include "nightcap/darwin/opengl.h"
#include "nightcap/darwin/dispatch.h"
#include "nightcap/darwin/foundation.h"
#include "nightcap/darwin/security.h"
#include "nightcap/darwin/systemconfiguration.h"
#include "libsystem/images.h"
#include "nightcap/darwin/libobjc.h"
#include "nightcap/loader/linker.h"
#include "tonic_host.h"

namespace nightcap::darwin {
void register_blocks(loader::HostLibrary& library);
void register_ctype(loader::HostLibrary& library);
void register_sort(loader::HostLibrary& library);
void register_dispatch(loader::HostLibrary& library);
void register_malloc_zone(loader::HostLibrary& library);
void install_web_pages();
void install_saved_sign_in();
}  // namespace nightcap::darwin

extern "C" void tonic_mac_symbols(void (*define)(void*, const char*, const void*), void* to);
extern "C" void tonic_enter_thread();
extern "C" void tonic_report_stop(const char* what);
extern "C" void tonic_define_dyld(void* library);
extern "C" void tonic_set_lookup(std::size_t (*lookup)(const char*));

namespace {

// Ordinary Windows functions for fixtures/calls.c, registered the way
// Nightcap's libraries register theirs.
long long mix(long long a, double b, long long c, double d, long long e, long long f, long long g, double h, long long i,
              long long j, float k) {
    return a + 2 * static_cast<long long>(b) + 3 * c + 4 * static_cast<long long>(d) + 5 * e + 6 * f + 7 * g +
           8 * static_cast<long long>(h) + 9 * i + 10 * j + 11 * static_cast<long long>(k);
}
struct Rect {
    double x, y, width, height;
};
// Mac's `long` is 64 bits; Windows' is 32.
struct Range {
    long long location, length;
};
// Structures by value, as CoreGraphics and CoreFoundation pass them.
Rect grow(Rect r, Range by) {
    return {r.x, r.y, r.width + static_cast<double>(by.location), r.height + static_cast<double>(by.length)};
}
double sum(double a, double b, double c, double d, double e, double f, double g, double h, double i) {
    return a + 2 * b + 3 * c + 4 * d + 5 * e + 6 * f + 7 * g + 8 * h + 9 * i;
}

nightcap::loader::HostLibrary system_library() {
    nightcap::loader::HostLibrary library("/usr/lib/libSystem.B.dylib");
    nightcap::darwin::register_ctype(library);
    nightcap::darwin::register_sort(library);
    nightcap::darwin::register_blocks(library);
    nightcap::darwin::register_dispatch(library);
    nightcap::darwin::register_malloc_zone(library);
    tonic_define_dyld(&library);
    tonic_mac_symbols(
        [](void* to, const char* name, const void* address) {
            static_cast<nightcap::loader::HostLibrary*>(to)->define(name, address);
        },
        &library);
    library.define("_test_mix", nightcap::darwin_callable(&mix));
    library.define("_test_sum", nightcap::darwin_callable(&sum));
    library.define("_test_grow", nightcap::darwin_callable(&grow));
    library.define("_test_length", nightcap::darwin_callable(&std::strlen));
    return library;
}

// What dlsym searches: everything loaded, under the Mach-O spelling.
const nightcap::loader::Linker* g_linker = nullptr;
std::vector<const nightcap::loader::HostLibrary*> g_hosts;

std::size_t look_up(const char* name) {
    const std::string symbol = std::string("_") + name;
    for (const auto* host : g_hosts) {
        if (const auto found = host->find(symbol)) return *found;
    }
    for (const auto& image : g_linker->images()) {
        if (const auto found = g_linker->find_symbol_in(image.path, symbol)) return *found;
    }
    return 0;
}

// The Mac program being run, as an absolute path with forward slashes.
std::string g_program;

// A program inside an .app has that as its bundle, and any other its folder.
std::string bundle_of_program(const std::filesystem::path& program) {
    const auto folder = program.parent_path();
    const bool app = folder.filename() == "MacOS" && folder.parent_path().filename() == "Contents";
    return (app ? folder.parent_path().parent_path() : folder).generic_string();
}

// dyld's image list and unwind tables, which C++ exceptions in Mac code need.
struct DyldUnwindSections {
    std::uintptr_t mach_header;
    std::uintptr_t dwarf_section;
    std::uintptr_t dwarf_section_length;
    std::uintptr_t compact_unwind_section;
    std::uintptr_t compact_unwind_section_length;
};

// Never freed: callers keep the name pointers _dyld_get_image_name returns.
const std::vector<std::string>& image_paths() {
    static const auto* paths = [] {
        auto* found = new std::vector<std::string>;
        for (const auto& image : g_linker->images()) found->push_back(image.path);
        return found;
    }();
    return *paths;
}
std::uint32_t dyld_image_count() { return static_cast<std::uint32_t>(image_paths().size()); }
const char* dyld_get_image_name(std::uint32_t index) {
    return index < image_paths().size() ? image_paths()[index].c_str() : nullptr;
}
bool dyld_find_unwind_sections(std::uintptr_t address, DyldUnwindSections* info) {
    const auto found = g_linker->find_unwind_sections(address);
    if (!found || info == nullptr) return false;
    *info = {found->header_address, found->eh_frame, found->eh_frame_size, found->unwind_info,
             found->unwind_info_size};
    return true;
}
void dyld_register_remove_image(void*) {}

}  // namespace

extern "C" void tonic_define_dyld(void* to) {
    auto& library = *static_cast<nightcap::loader::HostLibrary*>(to);
    library.define("__dyld_image_count", nightcap::darwin_callable(&dyld_image_count));
    library.define("__dyld_get_image_name", nightcap::darwin_callable(&dyld_get_image_name));
    library.define("__dyld_find_unwind_sections", nightcap::darwin_callable(&dyld_find_unwind_sections));
    library.define("__dyld_register_func_for_remove_image", nightcap::darwin_callable(&dyld_register_remove_image));
}

namespace nightcap::darwin {
std::string executable_path() { return g_program; }
// malloc_zone.cc asks this to find libmimalloc's functions once it is loaded.
std::optional<std::uintptr_t> find_loaded_symbol(std::string_view name, bool* known) {
    *known = g_linker != nullptr && !g_linker->images().empty();
    if (*known) {
        for (const auto& image : g_linker->images()) {
            if (const auto found = g_linker->find_symbol_in(image.path, std::string(name))) return *found;
        }
    }
    return std::nullopt;
}
}  // namespace nightcap::darwin

extern "C" const char* tonic_guest_program() { return g_program.c_str(); }

// The import an address answers, for a trace.
extern "C" const char* tonic_import_name(std::uintptr_t address) {
    for (const auto* library : g_hosts) {
        for (const auto& [name, at] : library->symbols()) {
            if (at == address) return name.c_str();
        }
    }
    return nullptr;
}

namespace {

std::string g_audio_output = "default";

// The launcher lists Windows' names for outputs, cut at 31 characters; SDL has
// them whole. Audio must already be asked for on this thread.
std::string whole_device_name(const std::string& wanted) {
    if (wanted == "default" || !nightcap::audio::start()) return wanted;
    const auto devices = nightcap::audio::list_devices(nightcap::audio::Direction::kPlayback);
    if (!devices) return wanted;
    for (const auto& device : *devices) {
        if (device.name == wanted) return wanted;
    }
    for (const auto& device : *devices) {
        if (device.name.starts_with(wanted)) return device.name;
    }
    return wanted;
}

}  // namespace

// What Nightcap's runner does from its own settings file (tools/run/main.cc).
extern "C" void tonic_apply_picture(int anti_aliasing, int sharpness, int bloom, int bloom_threshold,
                                    const char* gpu, const char* shader_pack) {
    namespace darwin = nightcap::darwin;
    using nightcap::upscale::UpscalerKind;
    if (std::strcmp(gpu, "auto") != 0) darwin::set_metal_gpu(gpu);
    const bool bloom_changed = bloom < 100 || bloom_threshold > 0;
    if (anti_aliasing == 0 && sharpness == 0 && !bloom_changed) return;
    if (!darwin::metal_offered()) {
        std::fputs("[tonic] settings: anti-aliasing, sharpening and bloom need Metal\n", stderr);
        return;
    }
    const std::filesystem::path pack(shader_pack);
    darwin::set_metal_scene_sharpness(sharpness);
    if (anti_aliasing == 2) {
        darwin::set_metal_scene_smaa();
    } else if (anti_aliasing == 1) {
        darwin::set_metal_scene_anti_aliasing(UpscalerKind::kTaa);
    }
    if (bloom_changed) darwin::set_metal_bloom(bloom, bloom_threshold, pack);
}

// The sound output is picked when audio starts, further down.
extern "C" void tonic_apply_devices(const char* audio_output, int deadzone) {
    g_audio_output = audio_output;
    if (deadzone > 0) nightcap::darwin::set_stick_deadzone(deadzone / 100.0);
}

// The settings a running client reads from memory rather than from disk.
extern "C" void tonic_apply_settings(int vsync, int system_cursor, int quiet) {
    using nightcap::graphics::PresentModePolicy;
    nightcap::graphics::SetPresentModePolicy(vsync != 0 ? PresentModePolicy::kVsync : PresentModePolicy::kUnthrottled);
    nightcap::darwin::appkit::set_system_cursors(system_cursor != 0);
    nightcap::darwin::set_inert_ads(quiet != 0);
}

extern "C" int tonic_load(const char* executable, const char* system_root, bool run) {
    // An error no C++ code catches would otherwise end the run without a word.
    std::set_terminate([] {
        try {
            if (const auto error = std::current_exception()) std::rethrow_exception(error);
            tonic_report_stop("std::terminate in Tonic");
        } catch (const std::exception& error) {
            std::fprintf(stderr, "[tonic] uncaught: %s\n", error.what());
            tonic_report_stop("std::terminate in Tonic");
        } catch (...) {
            tonic_report_stop("std::terminate in Tonic: not a std::exception");
        }
        std::_Exit(3);
    });
    nightcap::loader::LoadOptions options;
    options.unresolved = nightcap::loader::UnresolvedPolicy::kStub;
    if (system_root != nullptr) options.system_root = system_root;
    // A class from a framework not ported gets a stand-in that answers
    // nil, as in Nightcap's own runner. Without it a message to one crashes.
    options.unbound_data = [](std::string_view symbol) { return nightcap::darwin::missing_class_address(symbol); };
    // Lets one test run name many missing functions instead of the first.
    options.unbound_calls_return_zero = std::getenv("TONIC_KEEP_GOING") != nullptr;
    nightcap::loader::Linker linker(options);
    static const nightcap::loader::HostLibrary system = system_library();
    g_hosts = {&system};
    g_linker = &linker;
    tonic_set_lookup(look_up);
    auto program = std::filesystem::absolute(executable).lexically_normal();
    // Mac code takes a path to be absolute only if it starts with a slash.
    // Windows reads "\dir" on the current drive, so drop the drive if it is that.
    if (program.root_name() == std::filesystem::current_path().root_name())
        program = program.root_directory() / program.relative_path();
    g_program = program.generic_string();
    nightcap::darwin::set_main_bundle_path(bundle_of_program(program));
    std::error_code ignored;
    if (const char* home = std::getenv("HOME")) std::filesystem::create_directories(std::string(home) + "/tmp", ignored);
    static const nightcap::loader::HostLibrary objc = nightcap::darwin::make_libobjc();
    g_hosts.push_back(&objc);
    linker.add_host_library(system);
    linker.add_host_library(objc);
    static const nightcap::loader::HostLibrary frameworks[] = {
        nightcap::darwin::make_corefoundation(),
        nightcap::darwin::make_foundation(),
        nightcap::darwin::make_coreservices(),
        nightcap::darwin::make_security(),
        nightcap::darwin::make_systemconfiguration(),
        nightcap::darwin::make_appkit(),
        nightcap::darwin::make_quartzcore(),
        nightcap::darwin::make_carbon(),
        nightcap::darwin::make_coregraphics(),
        nightcap::darwin::make_coretext(),
        nightcap::darwin::make_corevideo(),
        nightcap::darwin::make_iosurface(),
        nightcap::darwin::make_imageio(),
        nightcap::darwin::make_opengl(),
        nightcap::darwin::make_metal(),
        nightcap::darwin::make_iokit(),
        nightcap::darwin::make_forcefeedback(),
        nightcap::darwin::make_corehaptics(),
        nightcap::darwin::make_gamecontroller(),
        nightcap::darwin::make_coreaudio(),
        nightcap::darwin::make_audiotoolbox(),
        nightcap::darwin::make_coremedia(),
        nightcap::darwin::make_videotoolbox(),
        nightcap::darwin::make_avfoundation(),
        nightcap::darwin::make_contacts(),
        nightcap::darwin::make_coreml(),
        nightcap::darwin::make_usernotifications(),
        nightcap::darwin::make_uniformtypeidentifiers(),
        nightcap::darwin::make_webkit(),
    };
    nightcap::darwin::install_web_pages();
    nightcap::darwin::install_saved_sign_in();
    for (const auto& framework : frameworks) {
        g_hosts.push_back(&framework);
        linker.add_host_library(framework);
    }
    const auto loaded = linker.load_executable(g_program);
    if (!loaded) {
        std::fprintf(stderr, "load failed: %s\n", loaded.error().message.c_str());
        return 1;
    }
    for (const auto& image : linker.images()) {
        std::printf("loaded %s at %#llx\n", image.path.c_str(),
                    static_cast<unsigned long long>(image.header_address));
    }
    // Named in every log: the first call to one of these stops the program.
    std::printf("imports still to implement: %zu:", linker.unbound_imports().size());
    for (const auto& import : linker.unbound_imports()) std::printf(" %s", import.symbol.c_str());
    std::printf("\n");
    if (std::getenv("TONIC_LIST") != nullptr) {  // ci/check-windows.sh reads these
        for (const auto& import : linker.unbound_imports()) {
            std::printf("UNBOUND %s %s\n", import.library.c_str(), import.symbol.c_str());
        }
    }
    const auto entry = linker.entry_address();
    std::printf("entry point: %s\n", entry ? "found" : "missing");
    if (!entry) return 1;
    if (!run) return 0;

    std::fflush(stdout);
    tonic_enter_thread();
    nightcap::darwin::attach_objc(linker);
    // Nightcap's real window, unless asked for none. Without it AppKit keeps
    // its stand-in, which shows nothing.
    if (std::getenv("TONIC_HEADLESS") == nullptr) {
        const char* state = std::getenv("XDG_STATE_HOME");
        // With its drive, which the window host wants of a path it writes to.
        const auto saved = std::filesystem::absolute(state != nullptr ? state : ".") / "nightcap" / "window-state.json";
        if (auto window = nightcap::darwin::appkit::make_sdl_backend(saved)) {
            nightcap::darwin::set_appkit_backend(std::move(window));
        } else {
            std::fprintf(stderr, "[tonic] no window could be made: running without one\n");
        }
    }
    // Devices exist only after this, which SDL wants on the window's thread.
    nightcap::darwin::AudioDevices audio;
    audio.output = whole_device_name(g_audio_output);
    nightcap::darwin::start_audio(audio);
    std::string name = g_program;
    char* argv[] = {name.data(), nullptr};
    char* envp[] = {nullptr};
    const auto started = linker.run_initializers(1, argv, envp);
    if (!started) {
        std::fprintf(stderr, "initializers failed: %s\n", started.error().message.c_str());
        return 1;
    }
    std::printf("all initializers ran; entering the program\n");
    std::fflush(stdout);
    tonic_progress("main", 1, 1);
    using Main = int (NIGHTCAP_DARWIN_ABI*)(int, char**, char**);
    std::printf("main returned %d\n", reinterpret_cast<Main>(*entry)(1, argv, envp));
    std::fflush(stdout);
    // The window belongs to this thread, so close it here: left to the end of
    // the process, Windows tears it down from another and Nightcap stops it.
    nightcap::darwin::set_appkit_backend(nullptr);
    return 0;
}
