// SPDX-License-Identifier: GPL-3.0-or-later
// The parts of Nightcap's text_file.cc the window uses. The original is built on
// POSIX permissions; on Windows the folder's own access rules apply.
#include "nightcap/runtime/text_file.h"

#include <cstring>
#include <fstream>
#include <iterator>
#include <system_error>

namespace nightcap::runtime {

std::string ErrnoMessage(std::string_view action, int error_number) {
    return std::string(action) + ": " + std::strerror(error_number);
}

TextRead ReadTextFile(const std::filesystem::path& path, bool missing_ok, std::size_t limit) {
    TextRead read;
    std::error_code ignored;
    if (!std::filesystem::exists(path, ignored)) {
        read.missing = true;
        if (!missing_ok) read.error = "cannot read " + path.string() + ": it does not exist";
        return read;
    }
    std::ifstream file(path, std::ios::binary);
    read.text.assign(std::istreambuf_iterator<char>(file), std::istreambuf_iterator<char>());
    if (!file.good() && !file.eof()) read.error = "cannot read " + path.string();
    if (read.text.size() > limit) read.error = "file is too large: " + path.string();
    return read;
}

Result<void> AtomicWritePrivate(const std::filesystem::path& target, std::string_view contents) {
    std::filesystem::path temporary = target;
    temporary += ".new";
    {
        std::ofstream file(temporary, std::ios::binary | std::ios::trunc);
        file.write(contents.data(), static_cast<std::streamsize>(contents.size()));
        if (!file.flush()) return fail("cannot write " + temporary.string());
    }
    std::error_code error;
    std::filesystem::rename(temporary, target, error);
    if (error) return fail("cannot replace " + target.string() + ": " + error.message());
    return {};
}

Result<void> EnsurePrivateDirectory(const std::filesystem::path& path, ExistingDirectory) {
    std::error_code error;
    std::filesystem::create_directories(path, error);
    if (error) return fail("cannot make " + path.string() + ": " + error.message());
    return {};
}

}
