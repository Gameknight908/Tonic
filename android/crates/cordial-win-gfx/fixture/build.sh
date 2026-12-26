#!/bin/sh
# Rebuild gfx.so. Needs clang with the aarch64 target, lld, and the Vulkan
# headers (libvulkan-dev).
cd "$(dirname "$0")" || exit 1
inc=$(mktemp -d)
cp -r /usr/include/vulkan /usr/include/vk_video "$inc"/
clang --target=aarch64-linux-gnu -ffreestanding -fPIC -shared -nostdlib -fuse-ld=lld -O1 \
    -fno-builtin -fno-stack-protector -Wall -Wextra -Wno-unused-parameter -Wno-missing-field-initializers \
    -I "$inc" -Wl,--hash-style=both -Wl,-soname,libgfx.so gfx.c -o gfx.so
rm -rf "$inc"
