#!/bin/sh
# Rebuild the arm64 test objects (needs clang and lld).
set -eu
cd "$(dirname "$0")"
build() {
    clang --target=aarch64-linux-gnu -O1 -fPIC -shared -nostdlib -fuse-ld=lld \
        -Wl,-z,relro,--hash-style=gnu,--build-id=none "$2" lib.c -o "$1"
}
build plain.so -Wl,--pack-dyn-relocs=none
build relr.so -Wl,--pack-dyn-relocs=relr
build android.so -Wl,--pack-dyn-relocs=android
build android-relr.so -Wl,--pack-dyn-relocs=android+relr
