// What upstream's Java classes call that is not part of them. Each answers
// honestly for a client that has no such thing: no microphone or device list,
// and log lines on stderr.
#include <cstddef>
#include <cstdio>
#include <cstring>
#include <cstdlib>

#include "pipewire_backend.h"

extern "C" void cordial_log(int level, const char* target, const char* message) {
    std::fprintf(stderr, "[%d %s] %s\n", level, target ? target : "?", message ? message : "");
}

// The levels are `cordial_log.h`'s: 3 is info and 4 debug. The engine's
// notifications to the app are debug lines that carry names and sizes but no
// account, and they say which screen it is on.
extern "C" bool cordial_log_enabled(int level, const char* target) {
    static const bool all = std::getenv("CORDIAL_JNI_TRACE") != nullptr;
    return all || level <= 3 || (level == 4 && target && std::strcmp(target, "roblox") == 0);
}

extern "C" void cordial_unimplemented_record(unsigned int, const char* detail) {
    std::fprintf(stderr, "[unimplemented] %s\n", detail ? detail : "?");
}

// The C++ side reads its settings with `getenv`, which on Windows does not see
// what Rust's `set_var` sets.
#ifdef _WIN32
// Windows' C runtime ends the process on an argument it rejects, such as a
// Linux `fopen` mode. Say so and let the call fail instead.
namespace {
void rejected(const wchar_t*, const wchar_t*, const wchar_t*, unsigned int, uintptr_t) {
    std::fprintf(stderr, "the C runtime rejected an argument\n");
}
const auto installed = _set_invalid_parameter_handler(rejected);
}  // namespace
#endif

extern "C" void cordial_win_setenv(const char* name, const char* value) {
#ifdef _WIN32
    _putenv_s(name, value);
#else
    setenv(name, value, 1);
#endif
}

extern "C" int cordial_audio_backend_is_aaudio(void) { return 0; }

extern "C" const unsigned char* cordial_legacy_sf_base(void) { return nullptr; }
extern "C" size_t cordial_legacy_sf_stride(void) { return 0; }

// The Lua app's stored values are kept by Rust, which hands over its functions
// before the engine starts. Without them, negative is "cannot say": the engine
// is not told a value was saved when nothing keeps it.
using storage_get = int (*)(long long, const char*, char*, size_t, int*, size_t*);
using storage_set = int (*)(long long, const char*, const char*, size_t);
using storage_delete = int (*)(long long, const char*);
static storage_get g_get;
static storage_set g_set;
static storage_delete g_delete;

extern "C" void cordial_win_set_storage(storage_get get, storage_set set, storage_delete remove) {
    g_get = get;
    g_set = set;
    g_delete = remove;
}
extern "C" int cordial_local_storage_get(long long user, const char* key, char* out, size_t cap, int* found,
                                         size_t* length) {
    return g_get ? g_get(user, key, out, cap, found, length) : -1;
}
extern "C" int cordial_local_storage_set(long long user, const char* key, const char* value, size_t length) {
    return g_set ? g_set(user, key, value, length) : -1;
}
extern "C" int cordial_local_storage_delete(long long user, const char* key) {
    return g_delete ? g_delete(user, key) : -1;
}
// A null key is every value of the user.
extern "C" int cordial_local_storage_delete_user(long long user) {
    return g_delete ? g_delete(user, nullptr) : -1;
}

namespace cordial::audio {

bool pipewire_available() { return false; }
bool host_backend_available() { return false; }
std::vector<DeviceInfo> enumerate_devices() { return {}; }
std::string configured_output_device() { return {}; }
std::string configured_input_device() { return {}; }
OutputSwitch set_output_device(const std::string&) { return {0, "no choice of device on this host yet"}; }
OutputSwitch set_input_device(const std::string&) { return {0, "no choice of device on this host yet"}; }
std::string resolve_input_target(const std::string&) { return {}; }
std::string resolve_output_target(const std::string&) { return {}; }
uint32_t active_capture_streams() { return 0; }

#ifndef _WIN32
// Sound is `wave_out.cpp` on Windows; the Linux test runs have none.
struct PlaybackStream::Impl {};
PlaybackStream::PlaybackStream() : impl_(nullptr) {}
PlaybackStream::~PlaybackStream() = default;
bool PlaybackStream::open(uint32_t, uint32_t, uint32_t, uint32_t, bool, uint32_t, const std::string&) { return false; }
void PlaybackStream::close() {}
bool PlaybackStream::enqueue(const void*, uint32_t, void*) { return false; }
void PlaybackStream::clear() {}
void PlaybackStream::set_drain_callback(DrainCallback, void*) {}
void PlaybackStream::set_active(bool) {}
void PlaybackStream::set_volume_linear(float) {}
void PlaybackStream::set_mute(bool) {}
PlaybackStream::QueueState PlaybackStream::state() const { return {0, 0}; }
#endif

struct CaptureStream::Impl {};
CaptureStream::CaptureStream() : impl_(nullptr) {}
CaptureStream::~CaptureStream() = default;
bool CaptureStream::open(uint32_t, uint32_t, const std::string&) { return false; }
void CaptureStream::close() {}
bool CaptureStream::is_open() const { return false; }
bool CaptureStream::failed() const { return false; }
uint32_t CaptureStream::read(void*, uint32_t) { return 0; }
uint64_t CaptureStream::dropped_bytes() const { return 0; }

}  // namespace cordial::audio
