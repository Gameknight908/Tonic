// SPDX-License-Identifier: GPL-3.0-or-later
// Keeps the client signed in between starts. Nightcap on Linux does this in
// its runner (tools/run/cookie_storage.cc) with a desktop keyring; here both
// the cookies and the keychain items go to src/vault.rs, which encrypts them
// for the Windows account. Values are never printed.

#include <cstdio>
#include <memory>
#include <nlohmann/json.hpp>
#include <optional>
#include <string>
#include <vector>

#include "nightcap/auth/keyring.h"
#include "nightcap/darwin/foundation.h"

extern "C" {
char* tonic_secret_get(const char* name);
void tonic_secret_free(char* value);
int tonic_secret_put(const char* name, const char* value);
int tonic_secret_remove(const char* name);
}

namespace nightcap {
namespace {

std::optional<std::string> read_secret(const std::string& name) {
    char* found = tonic_secret_get(name.c_str());
    if (found == nullptr) return std::nullopt;
    std::string value = found;
    tonic_secret_free(found);
    return value;
}

// The client's keychain, kept item by item.
class SavedKeyring final : public auth::Keyring {
public:
    Result<std::optional<std::string>> lookup(const auth::KeyringSchema& schema, const std::string& key) override {
        return read_secret(schema.name + '\n' + key);
    }
    Result<bool> locked(const auth::KeyringSchema&, const std::string&) override { return false; }
    Result<void> store(const auth::KeyringSchema& schema, const std::string& key, const std::string&,
                       const std::string& secret) override {
        if (tonic_secret_put((schema.name + '\n' + key).c_str(), secret.c_str()) == 0)
            return fail("the keychain item was not saved");
        std::fprintf(stderr, "[tonic] sign-in: kept a keychain item\n");
        return {};
    }
    Result<bool> clear(const auth::KeyringSchema& schema, const std::string& key) override {
        return tonic_secret_remove((schema.name + '\n' + key).c_str()) != 0;
    }
};

constexpr const char* kCookies = "cookies";

std::string names_of(const std::vector<darwin::HttpCookie>& cookies) {
    std::string names;
    for (const darwin::HttpCookie& cookie : cookies) names += ' ' + cookie.name;
    return names;
}

std::vector<darwin::HttpCookie> load_cookies() {
    std::vector<darwin::HttpCookie> cookies;
    const std::optional<std::string> saved = read_secret(kCookies);
    const auto list = saved ? nlohmann::json::parse(*saved, nullptr, false) : nlohmann::json();
    if (list.is_array()) {
        for (const auto& entry : list) {
            if (!entry.is_array() || entry.size() != 6 || !entry[0].is_string() || !entry[1].is_string() ||
                !entry[2].is_string() || !entry[3].is_string() || !entry[4].is_boolean() || !entry[5].is_number())
                continue;
            cookies.push_back({entry[0].get<std::string>(), entry[1].get<std::string>(), entry[2].get<std::string>(),
                               entry[3].get<std::string>(), entry[4].get<bool>(), entry[5].get<double>()});
        }
    }
    std::fprintf(stderr, "[tonic] sign-in: restored %zu cookies:%s\n", cookies.size(), names_of(cookies).c_str());
    return cookies;
}

void save_cookies(const std::vector<darwin::HttpCookie>& cookies) {
    auto list = nlohmann::json::array();
    for (const darwin::HttpCookie& cookie : cookies)
        list.push_back({cookie.name, cookie.value, cookie.domain, cookie.path, cookie.secure, cookie.expires});
    const std::string text = list.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace);
    if (tonic_secret_put(kCookies, text.c_str()) != 0)
        std::fprintf(stderr, "[tonic] sign-in: kept %zu cookies:%s\n", cookies.size(), names_of(cookies).c_str());
}

}  // namespace

namespace auth {
std::shared_ptr<Keyring> desktop_keyring() {
    static const std::shared_ptr<Keyring> keyring = std::make_shared<SavedKeyring>();
    return keyring;
}
bool use_keyring(const char*) { return true; }
}  // namespace auth

namespace darwin {
void install_saved_sign_in() { set_cookie_store({load_cookies, save_cookies}); }
}  // namespace darwin

}  // namespace nightcap
