#!/bin/sh
# Rebuild engine.so. Needs clang with the aarch64 target, and lld.
cd "$(dirname "$0")" || exit 1
clang --target=aarch64-linux-gnu -fPIC -shared -nostdlib -fuse-ld=lld -O1 -fno-builtin \
    -fno-stack-protector -Wall -Wextra -Wno-unused-parameter \
    -Wl,--hash-style=both -Wl,-soname,libroblox.so engine.c -o engine.so
