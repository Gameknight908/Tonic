#!/usr/bin/env bash
# Everything that can be checked on Linux, leaving what Windows must run in out/.
# Needs g++-mingw-w64-x86-64, clang, lld, libgtest-dev, libvulkan-dev,
# nlohmann-json3-dev and the Rust Windows target.
# BUILD_ONLY=true skips the Linux tests, when they have already passed elsewhere
# and only the Windows run is wanted.
set -euo pipefail
cd "$(dirname "$0")/.."
rm -rf out && mkdir -p out/linux

if [ "${BUILD_ONLY:-false}" != true ]; then
cargo test --quiet --manifest-path rust/Cargo.toml

# Upstream's own Mach-O and loader tests, so the _WIN32 branches break nothing.
rust/tonic-load/fixtures/build.sh out/linux >/dev/null
ld=$(command -v ld64.lld || command -v ld64.lld-18)
cc="clang --target=x86_64-apple-macos10.13 -O1 -fno-stack-protector -fno-builtin"
link="$ld -arch x86_64 -platform_version macos 10.13 10.13 -undefined dynamic_lookup"
t=out/linux
$cc -c tests/macho/fixtures/libfixture.c -o $t/l.o
$cc -c tests/macho/fixtures/main.c -o $t/m.o
$link -dylib -install_name @rpath/libfixture.dylib $t/l.o -o $t/libfixture.dylib
$link -e _main -rpath @executable_path -rpath @loader_path/../lib $t/m.o $t/libfixture.dylib -o $t/fixture
$link -dylib -install_name /usr/lib/libfixture_absolute.dylib $t/l.o -o $t/libfixture_absolute.dylib
$link -e _main $t/m.o $t/libfixture_absolute.dylib -o $t/fixture_absolute
g++ -std=c++23 -Iinclude -Isrc -Itests \
  -DNIGHTCAP_MACHO_FIXTURE_DIR="\"$PWD/$t\"" -DNIGHTCAP_REQUIRE_FIXTURES=1 \
  src/macho/*.cc src/loader/*.cc tests/macho/*_test.cc tests/loader/*_test.cc \
  -lgtest_main -lgtest -lpthread -o $t/loader_tests
$t/loader_tests --gtest_brief=1
fi

# The Vulkan headers Nightcap's newest code needs.
git submodule update --init --depth 1 third_party/Vulkan-Headers
cargo build --manifest-path rust/Cargo.toml --release --target x86_64-pc-windows-gnu -p tonic-load
rust/tonic-load/fixtures/build.sh out/windows
cp rust/target/x86_64-pc-windows-gnu/release/tonic-load.exe out/windows/
# Microsoft's loader for WebView2, which the program links to.
# (Where build outputs sit differs between cargo versions.)
loader=$(find rust/target/x86_64-pc-windows-gnu/release -path '*x64/WebView2Loader.dll' | head -1)
cp "$loader" out/windows/
# LLVM, which the Metal shader translator loads.
ci/fetch-llvm.sh out/windows
