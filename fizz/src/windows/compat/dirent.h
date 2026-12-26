#pragma once

// `opendir` and `readdir` over `_findfirst`: names only, which is all that is read.

#include <io.h>

#include <cstring>
#include <string>

struct dirent
{
    char d_name[260];
};

struct DIR
{
    intptr_t      handle = -1;
    _finddata_t   found{};
    bool          first = true;
    struct dirent entry{};
};

inline DIR* opendir(const char* path)
{
    DIR* dir    = new DIR;
    dir->handle = _findfirst((std::string(path) + "/*").c_str(), &dir->found);
    if (dir->handle == -1)
    {
        delete dir;
        return nullptr;
    }
    return dir;
}

inline struct dirent* readdir(DIR* dir)
{
    if (!dir->first && _findnext(dir->handle, &dir->found) != 0)
        return nullptr;
    dir->first = false;
    strncpy_s(dir->entry.d_name, dir->found.name, _TRUNCATE);
    return &dir->entry;
}

inline int closedir(DIR* dir)
{
    _findclose(dir->handle);
    delete dir;
    return 0;
}
