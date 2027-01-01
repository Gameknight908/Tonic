// SPDX-License-Identifier: GPL-3.0-or-later
// Nightcap's web view asks a `webkit::Page` for everything. On Linux that is a
// WebKitGTK helper program; here it is WebView2, run by src/web.rs, and the two
// talk in JSON.

#include <atomic>
#include <cstdint>
#include <memory>
#include <nlohmann/json.hpp>
#include <string>
#include <utility>
#include <vector>

#include "nightcap/darwin/dispatch.h"
#include "nightcap/darwin/foundation.h"
#include "webkit/webkit.h"

extern "C" {
std::uint64_t tonic_web_open(const char* start);
void tonic_web_send(std::uint64_t page, const char* control);
char* tonic_web_next(std::uint64_t page);
void tonic_web_free(char* event);
int tonic_web_running(std::uint64_t page);
void tonic_web_close(std::uint64_t page);
int tonic_web_browse(const char* url);
}

namespace nightcap::darwin {
namespace {

using nlohmann::json;
using webview::Control;
using webview::ControlOp;
using webview::Event;
using webview::EventKind;

// A page's text need not be good UTF-8; dumping must not throw over it.
std::string dumped(const json& value) { return value.dump(-1, ' ', false, json::error_handler_t::replace); }

json cookie_json(const webview::Cookie& cookie) {
    return {{"name", cookie.name}, {"value", cookie.value}, {"domain", cookie.domain}, {"path", cookie.path},
            {"secure", cookie.secure}};
}

const char* name_of(ControlOp op) {
    switch (op) {
    case ControlOp::kLoadUrl: return "load";
    case ControlOp::kEvaluateJavaScript: return "evaluate";
    case ControlOp::kClose: return "close";
    case ControlOp::kSignInSet: return "sign_in_set";
    case ControlOp::kSignInRetain: return "sign_in_keep";
    case ControlOp::kSignInClear: return "sign_in_clear";
    case ControlOp::kGoBack: return "back";
    case ControlOp::kGoForward: return "forward";
    case ControlOp::kSetCookie: return "set_cookie";
    case ControlOp::kDeleteCookie: return "delete_cookie";
    case ControlOp::kDecideNavigation: return "decide";
    case ControlOp::kSetNavigationPolicy: return "policy";
    case ControlOp::kShowWindow: return "show";
    case ControlOp::kStopLoading: return "stop";
    case ControlOp::kSetParent: return "parent";
    }
    return "";
}

std::string text_in(const json& value, const char* key) {
    const auto found = value.find(key);
    return found != value.end() && found->is_string() ? found->get<std::string>() : std::string();
}

bool flag_in(const json& value, const char* key) {
    const auto found = value.find(key);
    return found != value.end() && found->is_boolean() && found->get<bool>();
}

Event event_of(const json& in) {
    using Stage = webview::NavigationStage;
    const std::string kind = text_in(in, "kind");
    Event event;
    event.text = text_in(in, "text");
    if (kind == "hybrid") event.kind = EventKind::kHybridCommand;
    if (kind == "ad") event.kind = EventKind::kAdMessage;
    if (kind == "signin") event.kind = EventKind::kSignIn;
    if (kind == "signedout") event.kind = EventKind::kSignedOut;
    if (kind == "terminated") event.kind = EventKind::kWebProcessTerminated;
    if (kind == "launch") event.kind = EventKind::kLaunchLink;
    if (kind == "state") {
        event.kind = EventKind::kNavigationState;
        const std::string stage = text_in(in, "stage");
        event.state.stage = stage == "finished" ? Stage::kFinished
                            : stage == "failed" ? Stage::kFailedProvisional
                                                : Stage::kCommitted;
        event.state.can_go_back = flag_in(in, "back");
        event.state.can_go_forward = flag_in(in, "forward");
        event.state.url = text_in(in, "url");
    }
    if (kind == "request") {
        event.kind = EventKind::kNavigationRequest;
        event.request.type = webview::NavigationType::kLinkClicked;
        event.request.url = text_in(in, "url");
        event.request.new_window = flag_in(in, "new_window");
        const auto id = in.find("id");
        if (id != in.end() && id->is_number_unsigned()) event.request.id = id->get<std::uint32_t>();
    }
    return event;
}

class WebPage final : public webkit::Page {
public:
    explicit WebPage(std::uint64_t id) : id_(id) {}
    ~WebPage() override { tonic_web_close(id_); }

    bool send(const Control& control) override {
        if (!running()) return false;
        json out{{"op", name_of(control.op)}, {"text", control.text}, {"flag", control.flag}};
        if (control.op == ControlOp::kSetCookie || control.op == ControlOp::kDeleteCookie)
            out["cookie"] = cookie_json(control.cookie);
        if (control.op == ControlOp::kDecideNavigation) {
            out["id"] = control.decision.id;
            out["allow"] = control.decision.allow;
        }
        tonic_web_send(id_, dumped(out).c_str());
        return true;
    }

    std::vector<Event> drain() override {
        std::vector<Event> events;
        while (char* text = tonic_web_next(id_)) {
            const json in = json::parse(text, nullptr, false);
            tonic_web_free(text);
            if (in.is_object()) events.push_back(event_of(in));
        }
        return events;
    }

    // No descriptor to watch: the web thread wakes the main queue itself.
    int wake_fd() const override { return -1; }
    bool running() const override { return tonic_web_running(id_) != 0; }
    void close() override { tonic_web_close(id_); }

private:
    std::uint64_t id_;
};

Result<std::unique_ptr<webkit::Page>> open_page(webview::Start start) {
    if (const auto allowed = webview::validate_host_url(start.url); !allowed)
        return std::unexpected(allowed.error());
    json cookies = json::array();
    for (const webview::Cookie& cookie : start.page_cookies) cookies.push_back(cookie_json(cookie));
    const char* sign_in = start.sign_in == webview::SignIn::kSet     ? "set"
                          : start.sign_in == webview::SignIn::kClear ? "clear"
                                                                     : "keep";
    const json out{{"url", start.url},
                   {"sign_in", sign_in},
                   {"sign_in_value", start.sign_in_value},
                   {"cookies", cookies},
                   {"host_decides", start.host_decides_navigation},
                   // Untouched, as WKWebView takes it: reshaped for WebKitGTK it loses the
                   // "RobloxApp/" that makes Roblox draw a page without its website around it.
                   {"app_name", start.application_name},
                   {"private", start.private_data},
                   {"hidden", start.hidden},
                   {"ad_messages", start.ad_messages}};
    const std::uint64_t id = tonic_web_open(dumped(out).c_str());
    if (id == 0) return fail("WebView2 is not available");
    return std::make_unique<WebPage>(id);
}

std::atomic<bool> g_woken{false};

}  // namespace
}  // namespace nightcap::darwin

// The web thread has something for the game: collect it on the main queue.
extern "C" void tonic_web_wake() {
    using namespace nightcap::darwin;
    if (g_woken.exchange(true)) return;
    queue_async_f(main_queue_object(), nullptr, [](void*) {
        g_woken.store(false);
        webkit::pump();
    });
}

namespace nightcap::darwin {
void install_web_pages() {
    webkit::set_opener(open_page);
    set_browser_handler([](const std::string& url) { return tonic_web_browse(url.c_str()) != 0; });
}
}  // namespace nightcap::darwin
