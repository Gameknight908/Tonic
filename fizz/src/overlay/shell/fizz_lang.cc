#include "fizz_lang.hh"

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <string_view>
#include <unordered_map>
#include <vector>

#include "fizz_lang_tables.hh" // made by CMake from src/windows/lang

namespace
{
    // A line with values in it: the words around them, one more than there are.
    struct Pattern
    {
        std::vector<std::string> english, other;
    };

    std::unordered_map<std::string, std::string> words;
    std::vector<Pattern> patterns;
    std::unordered_map<std::string, std::string> seen; // "" for not ours
    std::string chosen;
    std::once_flag loaded;

    // Splits on %s, %d and %u.
    std::vector<std::string> pieces(std::string_view text)
    {
        std::vector<std::string> out(1);
        for (size_t i = 0; i < text.size(); ++i)
        {
            if (text[i] == '%' && i + 1 < text.size() && std::strchr("sdu", text[i + 1]))
            {
                out.emplace_back();
                ++i;
            }
            else
                out.back() += text[i];
        }
        return out;
    }

    bool fill(const Pattern& p, std::string_view text, std::string& out)
    {
        const std::string& first = p.english.front();
        const std::string& last = p.english.back();
        if (text.size() < first.size() + last.size() || text.substr(0, first.size()) != first
            || text.substr(text.size() - last.size()) != last)
            return false;
        const std::string_view middle = text.substr(0, text.size() - last.size());
        std::vector<std::string_view> values;
        size_t at = first.size();
        for (size_t i = 1; i + 1 < p.english.size(); ++i)
        {
            const size_t found = middle.find(p.english[i], at);
            if (found == std::string_view::npos || p.english[i].empty())
                return false;
            values.push_back(middle.substr(at, found - at));
            at = found + p.english[i].size();
        }
        values.push_back(middle.substr(at));
        out = p.other.front();
        for (size_t i = 0; i < values.size() && i + 1 < p.other.size(); ++i)
        {
            out += values[i];
            out += p.other[i + 1];
        }
        return true;
    }

    void load()
    {
        const char* config = std::getenv("XDG_CONFIG_HOME");
        if (!config)
            return;
        const std::string path = std::string(config) + "/VKIntox/language";
        std::FILE* file = std::fopen(path.c_str(), "rb");
        if (!file)
            return;
        char text[16] = {};
        const size_t n = std::fread(text, 1, sizeof(text) - 1, file);
        std::fclose(file);
        text[n] = '\0';
        const std::string code(text, std::strcspn(text, "\r\n \t"));
        for (const auto& table : kFizzTables)
        {
            if (code == table.code)
            {
                fizz_lang::use(reinterpret_cast<const char*>(table.text));
                chosen = code;
            }
        }
    }

    // How many bytes of an icon and the spaces after it start the text.
    size_t icon_prefix(std::string_view text)
    {
        // U+E000 to U+F8FF, where the icon fonts keep theirs.
        const auto lead = text.empty() ? 0u : static_cast<unsigned char>(text[0]);
        if (text.size() < 3 || lead < 0xEE || lead > 0xEF
            || (lead == 0xEF && static_cast<unsigned char>(text[1]) > 0xA3))
            return 0;
        size_t i = 3;
        while (i < text.size() && text[i] == ' ')
            ++i;
        return i;
    }

    std::string look_up(std::string_view text)
    {
        if (const auto found = words.find(std::string(text)); found != words.end())
            return found->second;
        std::string out;
        for (const Pattern& p : patterns)
            if (fill(p, text, out))
                return out;
        return {};
    }
} // namespace

namespace fizz_lang
{
    void use(const char* table)
    {
        words.clear();
        patterns.clear();
        seen.clear();
        std::string_view rest(table);
        while (!rest.empty())
        {
            const size_t end = rest.find('\n');
            std::string_view line = rest.substr(0, end);
            rest.remove_prefix(end == std::string_view::npos ? rest.size() : end + 1);
            if (!line.empty() && line.back() == '\r')
                line.remove_suffix(1);
            const size_t tab = line.find('\t');
            if (tab == std::string_view::npos)
                continue;
            const std::string_view english = line.substr(0, tab), other = line.substr(tab + 1);
            Pattern p{pieces(english), pieces(other)};
            if (p.english.size() == 1)
                words.emplace(english, other);
            else
                patterns.push_back(std::move(p));
        }
    }

    const std::string& code()
    {
        std::call_once(loaded, load);
        return chosen;
    }

    const char* font_file()
    {
        const std::string& c = code();
        if (c == "ja")
            return "C:\\Windows\\Fonts\\YuGothM.ttc";
        if (c == "ko")
            return "C:\\Windows\\Fonts\\malgun.ttf";
        if (c == "zh-CN")
            return "C:\\Windows\\Fonts\\msyh.ttc";
        return nullptr;
    }
} // namespace fizz_lang

void fizz_tr(const char*& begin, const char*& end)
{
    std::call_once(loaded, load);
    if (!begin || (words.empty() && patterns.empty()))
        return;
    const std::string_view text(begin, end ? static_cast<size_t>(end - begin) : std::strlen(begin));
    if (text.size() < 2 || text.size() > 512)
        return;
    const std::string key(text);
    auto at = seen.find(key);
    if (at == seen.end())
    {
        // Counters make new text every frame.
        if (seen.size() >= 4096)
            seen.clear();
        const size_t icon = icon_prefix(text);
        std::string out = look_up(text.substr(icon));
        if (!out.empty())
            out.insert(0, text.substr(0, icon));
        at = seen.emplace(key, std::move(out)).first;
    }
    if (at->second.empty())
        return;
    begin = at->second.c_str();
    end = begin + at->second.size();
}
