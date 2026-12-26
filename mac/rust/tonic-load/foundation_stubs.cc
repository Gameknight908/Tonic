// SPDX-License-Identifier: GPL-3.0-or-later
// Stand-ins for the parts of Foundation's surroundings not ported yet. Each
// does nothing; the ones that would lose work say so once.
#include <cstdio>
#include <fstream>

#include "nightcap/auth/keyring.h"
#include "nightcap/auth/private_file.h"
#include "nightcap/darwin/coreservices.h"
#include "nightcap/darwin/core_pinning.h"
#include "nightcap/darwin/dispatch.h"
#include "nightcap/darwin/foundation.h"
#include "nightcap/darwin/libsystem.h"
#include "foundation/fnd.h"
#include "libsystem/file_overlay.h"
#include "appkit/ak.h"
#include "registry.h"

extern "C" void tonic_enter_thread();

namespace nightcap {

namespace {
void not_ported(const char* what) {
    static const char* last = nullptr;
    if (last != what) std::fprintf(stderr, "[tonic] not ported yet: %s\n", what);
    last = what;
}
}  // namespace

// The player's mods (src/mods.rs).
extern "C" bool tonic_mod_file(const char* path, char* out, std::size_t room);

namespace auth {
Result<void> write_private_file(const std::filesystem::path& path, std::string_view bytes) {
    std::ofstream(path, std::ios::binary) << bytes;
    return {};
}
}  // namespace auth

namespace darwin {

void attach_thread() { tonic_enter_thread(); }
bool network_denied() { return false; }
void register_fsevents(loader::HostLibrary&) {}
int ReportedCpus(int host) { return host; }
const char* overlay_read_path(const char* path, std::string& storage) {
    char found[1024];
    if (path == nullptr || !tonic_mod_file(path, found, sizeof found)) return path;
    storage = found;
    return storage.c_str();
}
int spawn_process(const SpawnRequest&, pid_t*) {
    not_ported("starting another program");
    return 1;
}




}  // namespace darwin
}  // namespace nightcap
