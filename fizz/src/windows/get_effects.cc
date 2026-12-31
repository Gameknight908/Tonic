// SPDX-License-Identifier: GPL-3.0-or-later

#include "windows/get_effects.hh"

#include <windows.h>

#include <cstdio>
#include <cstdlib>
#include <mutex>
#include <set>
#include <string>
#include <thread>
#include <utility>
#include <vector>

#include "vendor/imgui/imgui.h"
#include "vendor/imgui/imgui_internal.h"
#include "vendor/imgui/imgui_m3.h"
#include "overlay/shell/ui_menu.hh"
#include "overlay/theme/ui_icons.hh"
#include "overlay/theme/ui_theme.hh"

namespace VKIntox::GetEffects
{
    namespace
    {
        struct Pack
        {
            std::string group;
            std::string name;
            std::string about;
            bool installed = false;
        };

        struct State
        {
            std::mutex mutex;
            std::vector<Pack> packs;
            std::string note;
            std::vector<std::string> failed;
            bool busy = false;
            bool changed = false;
        };

        // Never freed: the thread that reads may outlive everything else here.
        State& state()
        {
            static State* s = new State;
            return *s;
        }

        std::vector<std::string> split(const std::string& line)
        {
            std::vector<std::string> parts(1);
            for (char c : line)
            {
                if (c == '\t')
                    parts.emplace_back();
                else if (c != '\r')
                    parts.back().push_back(c);
            }
            return parts;
        }

        void heard(const std::string& line)
        {
            const std::vector<std::string> parts = split(line);
            State& s = state();
            std::lock_guard<std::mutex> lock(s.mutex);
            if (parts[0] == "pack" && parts.size() >= 5)
            {
                s.packs.push_back({parts[1], parts[2], parts[4], parts[3] == "1"});
            }
            else if (parts.size() < 2)
            {
                return;
            }
            else if (parts[0] == "note")
            {
                s.note = parts[1];
            }
            else if (parts[0] == "failed")
            {
                s.failed.push_back(parts[1]);
            }
            else if (parts[0] == "installed" || parts[0] == "removed")
            {
                for (Pack& pack : s.packs)
                    if (pack.name == parts[1])
                        pack.installed = parts[0] == "installed";
                s.changed = true;
            }
        }

        // In Tonic's sandbox this process starts no programs. The one outside
        // runs the downloader, over the pipes named in TONIC_EFFECTS: one tab
        // separated request a line, answered up to a line "end<tab>code".
        bool askOutside(const char* pipes, const std::vector<std::string>& args)
        {
            unsigned long long to = 0, from = 0;
            if (sscanf(pipes, "%llu,%llu", &to, &from) != 2)
                return false;
            std::string request;
            for (const std::string& arg : args)
                request += (request.empty() ? "" : "\t") + arg;
            request += '\n';
            DWORD done = 0;
            if (!WriteFile(reinterpret_cast<HANDLE>(to), request.data(), static_cast<DWORD>(request.size()), &done, nullptr))
                return false;
            std::string line;
            char c = 0;
            // A byte at a time: nothing past the last line is taken.
            while (ReadFile(reinterpret_cast<HANDLE>(from), &c, 1, &done, nullptr) && done == 1)
            {
                if (c != '\n')
                {
                    line.push_back(c);
                    continue;
                }
                const std::vector<std::string> parts = split(line);
                if (parts.size() == 2 && parts[0] == "end")
                    return parts[1] == "0";
                heard(line);
                line.clear();
            }
            return false;
        }

        // Runs Tonic, which this process is a copy of, and tells heard() each
        // line. Pack names hold no quotes or backslashes: Tonic sees to that.
        bool runTonic(const std::vector<std::string>& args)
        {
            if (const char* pipes = std::getenv("TONIC_EFFECTS"))
                return askOutside(pipes, args);

            wchar_t exe[1024];
            const DWORD length = GetModuleFileNameW(nullptr, exe, 1024);
            if (length == 0 || length == 1024)
                return false;
            std::wstring command = L"\"" + std::wstring(exe) + L"\" --effects";
            for (const std::string& arg : args)
            {
                std::wstring wide(arg.size(), L'\0');
                wide.resize(MultiByteToWideChar(CP_UTF8, 0, arg.data(), static_cast<int>(arg.size()),
                                                wide.data(), static_cast<int>(wide.size())));
                command += L" \"" + wide + L"\"";
            }

            SECURITY_ATTRIBUTES inherited{sizeof(inherited), nullptr, TRUE};
            HANDLE read = nullptr, write = nullptr;
            if (!CreatePipe(&read, &write, &inherited, 0))
                return false;
            SetHandleInformation(read, HANDLE_FLAG_INHERIT, 0);
            // Only the pipe goes along, not whatever else the game has open.
            SIZE_T size = 0;
            InitializeProcThreadAttributeList(nullptr, 1, 0, &size);
            std::vector<char> room(size);
            STARTUPINFOEXW start{};
            start.StartupInfo.cb = sizeof(start);
            start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            start.StartupInfo.hStdOutput = write;
            start.StartupInfo.hStdError = write;
            start.lpAttributeList = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(room.data());
            PROCESS_INFORMATION process{};
            bool started = false;
            if (InitializeProcThreadAttributeList(start.lpAttributeList, 1, 0, &size))
            {
                started = UpdateProcThreadAttribute(start.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                                                    &write, sizeof(write), nullptr, nullptr)
                    && CreateProcessW(exe, command.data(), nullptr, nullptr, TRUE,
                                      CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT, nullptr, nullptr,
                                      &start.StartupInfo, &process);
                DeleteProcThreadAttributeList(start.lpAttributeList);
            }
            CloseHandle(write);
            if (!started)
            {
                CloseHandle(read);
                return false;
            }

            std::string line;
            char buffer[4096];
            DWORD got = 0;
            while (ReadFile(read, buffer, sizeof(buffer), &got, nullptr) && got > 0)
            {
                for (DWORD i = 0; i < got; i++)
                {
                    if (buffer[i] != '\n')
                    {
                        line.push_back(buffer[i]);
                        continue;
                    }
                    heard(line);
                    line.clear();
                }
            }
            CloseHandle(read);
            WaitForSingleObject(process.hProcess, INFINITE);
            DWORD code = 1;
            GetExitCodeProcess(process.hProcess, &code);
            CloseHandle(process.hThread);
            CloseHandle(process.hProcess);
            return code == 0;
        }

        void start(std::vector<std::string> args, const char* note)
        {
            State& s = state();
            {
                std::lock_guard<std::mutex> lock(s.mutex);
                if (s.busy)
                    return;
                s.busy = true;
                s.note = note;
                s.failed.clear();
                if (args[0] == "list")
                    s.packs.clear();
            }
            std::thread([args = std::move(args)] {
                const bool fine = runTonic(args);
                State& s = state();
                std::lock_guard<std::mutex> lock(s.mutex);
                if (!fine && s.failed.empty())
                    s.failed.push_back("Tonic's downloader did not run. Update Tonic and try again.");
                s.note.clear();
                s.busy = false;
            }).detach();
        }

        // One pack: a tick, its name over what it is, and what can be done to
        // it once it is here. True when its bin was clicked.
        bool packRow(const Pack& pack, bool* ticked, bool busy)
        {
            const float d = ImGuiM3GetMetrics().density;
            const float rowH = 44.0f * d;
            const ImVec2 min = ImGui::GetCursorScreenPos();
            const float width = ImMax(ImGui::GetContentRegionAvail().x, 1.0f);
            const ImRect row(min, ImVec2(min.x + width, min.y + rowH));
            ImDrawList* dl = ImGui::GetWindowDrawList();

            ImGui::PushID(pack.name.c_str());
            ImGui::BeginDisabled(busy);
            ImGui::SetNextItemAllowOverlap();
            if (ImGui::InvisibleButton("##pack", row.GetSize()))
                *ticked = !*ticked;
            const bool hovered = ImGui::IsItemHovered();
            const float radius = ImGuiM3Radius(ImGuiM3Shape_Large);
            const ImGuiM3ShapeRounding round{radius, radius, radius, radius};
            ImGuiM3PathRoundedRect(dl, row, round, ImGuiM3ColorU32(*ticked ? ImGuiM3Role_SecondaryContainer
                                                                          : ImGuiM3Role_SurfaceContainer));
            if (hovered)
                ImGuiM3DrawStateLayer(dl, row, round, ImGuiM3Role_OnSurface, ImGuiM3State_Hovered);

            const float box = ImGui::GetFrameHeight();
            ImGui::SetCursorScreenPos(ImVec2(min.x + 8.0f * d, min.y + (rowH - box) * 0.5f));
            ImGui::SetNextItemAllowOverlap();
            ImGui::Checkbox("##tick", ticked);

            float right = row.Max.x - 10.0f * d;
            bool removed = false;
            if (pack.installed)
            {
                const float bin = ImGuiM3GetMetrics().icon_button_size * d;
                right -= bin;
                ImGui::SetCursorScreenPos(ImVec2(right, min.y + (rowH - bin) * 0.5f));
                ImGui::SetNextItemAllowOverlap();
                removed = ImGui::M3IconButton(Icon::DeleteUtf8, "Remove this pack", ImGuiM3Button_Text);
                UI::PushSupport();
                const ImVec2 size = ImGui::CalcTextSize("Installed");
                right -= size.x + 6.0f * d;
                dl->AddText(ImVec2(right, min.y + (rowH - size.y) * 0.5f), ImGui::GetColorU32(ImGuiCol_Text), "Installed");
                UI::PopSupport();
                right -= 12.0f * d;
            }
            ImGui::EndDisabled();

            const float textX = min.x + 16.0f * d + box;
            const float textW = ImMax(1.0f, right - textX);
            auto text = [&](ImFont* font, ImGuiM3TypeStyle style, ImGuiM3Role role, const std::string& what, float y) {
                const float px = ImGuiM3GetTypeStyle(style).size * d;
                ImGui::PushFont(font, px);
                const bool cut = ImGui::CalcTextSize(what.c_str()).x > textW;
                dl->AddText(font, px, ImVec2(textX, y), ImGuiM3ColorU32(role), UI::TruncateLabel(what.c_str(), textW));
                ImGui::PopFont();
                if (cut && hovered)
                    ImGui::SetTooltip("%s", what.c_str());
            };
            text(ImGuiM3FontMedium(), ImGuiM3Type_BodyLarge, ImGuiM3Role_OnSurface, pack.name, min.y + 5.0f * d);
            text(ImGuiM3FontBodyBold(), ImGuiM3Type_BodySmall, ImGuiM3Role_OnSurfaceVariant, pack.about, min.y + 24.0f * d);
            ImGui::PopID();

            ImGui::SetCursorScreenPos(ImVec2(min.x, row.Max.y));
            ImGui::Dummy(ImVec2(0.0f, 0.0f));
            return removed;
        }
    }

    bool takeChanged()
    {
        State& s = state();
        std::lock_guard<std::mutex> lock(s.mutex);
        return std::exchange(s.changed, false);
    }

    bool draw()
    {
        static std::set<std::string> ticked;
        static bool asked = false;
        if (!asked)
        {
            asked = true;
            start({"list"}, "Getting the list...");
        }

        std::vector<Pack> packs;
        std::vector<std::string> failed;
        std::string note;
        bool busy = false;
        {
            State& s = state();
            std::lock_guard<std::mutex> lock(s.mutex);
            packs = s.packs;
            failed = s.failed;
            note = s.note;
            busy = s.busy;
        }

        const ImGuiM3Metrics& m = ImGuiM3GetMetrics();
        const float d = m.density;
        if (UI::BreadcrumbBar("Go back", Icon::ChevronLeftUtf8))
            return true;
        ImGui::Spacing();
        ImGui::M3HeroHeader(Icon::AutoAwesomeUtf8, "Get effects",
                            "Tick packs to download them from GitHub. Each has its own licence.");
        ImGui::Spacing();

        const float footerH = m.button_height_default * d + ImGui::GetStyle().ItemSpacing.y;
        ImGui::BeginChild("##packs", ImVec2(0, -footerH), false);
        ImGui::PushStyleColor(ImGuiCol_Text, UI::Error());
        for (const std::string& what : failed)
            ImGui::TextWrapped("%s", what.c_str());
        ImGui::PopStyleColor();
        std::string group;
        for (const Pack& pack : packs)
        {
            if (pack.group != group)
            {
                group = pack.group;
                ImGui::M3SectionHeader(group.c_str());
            }
            bool on = ticked.count(pack.name) != 0;
            if (packRow(pack, &on, busy))
                start({"remove", pack.name}, "Removing...");
            if (on)
                ticked.insert(pack.name);
            else
                ticked.erase(pack.name);
        }
        ImGui::EndChild();

        const float right = ImGui::GetCursorPosX() + ImGui::GetContentRegionAvail().x;
        ImGui::AlignTextToFramePadding();
        UI::TextSupport(note.c_str());
        const std::string label = packs.empty() && !busy ? "Try again"
            : ticked.empty() ? "Download" : "Download " + std::to_string(ticked.size());
        ImGui::SameLine(right - ImGui::M3ButtonWidth(label.c_str()));
        ImGui::BeginDisabled(busy || (!packs.empty() && ticked.empty()));
        if (ImGui::M3Button(label.c_str(), ImGuiM3Button_Filled))
        {
            if (packs.empty())
            {
                start({"list"}, "Getting the list...");
            }
            else
            {
                std::vector<std::string> args{"get"};
                args.insert(args.end(), ticked.begin(), ticked.end());
                start(std::move(args), "Starting...");
                ticked.clear();
            }
        }
        ImGui::EndDisabled();
        return false;
    }
}
