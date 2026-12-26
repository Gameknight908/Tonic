#!/bin/sh
# Builds the Mac test programs with clang and ld64.lld. No Apple SDK is needed.
# usage: build.sh OUTPUT_DIR
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
out=$1
mkdir -p "$out"
ld=$(command -v ld64.lld || command -v ld64.lld-18)
cc="clang --target=x86_64-apple-macos10.13 -O1 -fno-stack-protector -fno-builtin"
link="$ld -arch x86_64 -platform_version macos 10.13 10.13 -undefined dynamic_lookup"

$cc -c "$root/tests/macho/fixtures/libfixture.c" -o "$out/libfixture.o"
$link -dylib -install_name @executable_path/libfixture.dylib "$out/libfixture.o" -o "$out/libfixture.dylib"
$cc -c "$root/tests/macho/fixtures/main.c" -o "$out/fixups.o"
$link -e _main "$out/fixups.o" "$out/libfixture.dylib" -o "$out/fixups"
$cc -c "$root/rust/tonic-load/fixtures/threads.c" -o "$out/threads.o"
$link -e _main "$out/threads.o" "$root/rust/tonic-load/fixtures/libSystem.tbd" -o "$out/threads"
$cc -c "$root/rust/tonic-load/fixtures/calls.c" -o "$out/calls.o"
$link -e _main "$out/calls.o" "$root/rust/tonic-load/fixtures/libSystem.tbd" -o "$out/calls"
$cc -c "$root/rust/tonic-load/fixtures/objc.c" -o "$out/objc.o"
$link -e _main "$out/objc.o" "$root/rust/tonic-load/fixtures/libobjc.tbd" "$root/rust/tonic-load/fixtures/libSystem.tbd" -o "$out/objc"
$cc -fblocks -c "$root/rust/tonic-load/fixtures/frameworks.c" -o "$out/frameworks.o"
$link -e _main "$out/frameworks.o" "$root/rust/tonic-load/fixtures/CoreFoundation.tbd" "$root/rust/tonic-load/fixtures/Foundation.tbd" "$root/rust/tonic-load/fixtures/libobjc.tbd" "$root/rust/tonic-load/fixtures/libSystem.tbd" -o "$out/frameworks"
$cc -c "$root/rust/tonic-load/fixtures/system.c" -o "$out/system.o"
$link -e _main "$out/system.o" "$root/rust/tonic-load/fixtures/libSystem.tbd" -o "$out/system"
$cc -c "$root/rust/tonic-load/fixtures/network.c" -o "$out/network.o"
$link -e _main "$out/network.o" "$root/rust/tonic-load/fixtures/libSystem.tbd" -o "$out/network"

$cc -c "$root/rust/tonic-load/fixtures/window.c" -o "$out/window.o"
$link -e _main "$out/window.o" "$root/rust/tonic-load/fixtures/OpenGL.tbd" "$root/rust/tonic-load/fixtures/libobjc.tbd" "$root/rust/tonic-load/fixtures/libSystem.tbd" -o "$out/window"
$cc -c "$root/rust/tonic-load/fixtures/web.c" -o "$out/web.o"
$link -e _main "$out/web.o" "$root/rust/tonic-load/fixtures/CoreFoundation.tbd" "$root/rust/tonic-load/fixtures/libobjc.tbd" "$root/rust/tonic-load/fixtures/libSystem.tbd" -o "$out/web"
$cc -c "$root/rust/tonic-load/fixtures/signin.c" -o "$out/signin.o"
$link -e _main "$out/signin.o" "$root/rust/tonic-load/fixtures/Security.tbd" "$root/rust/tonic-load/fixtures/libobjc.tbd" "$root/rust/tonic-load/fixtures/libSystem.tbd" -o "$out/signin"
f="$root/rust/tonic-load/fixtures"
$cc -fblocks -c "$f/metal.c" -o "$out/metal.o"
$link -e _main "$out/metal.o" "$f/Metal.tbd" "$f/libobjc.tbd" "$f/libSystem.tbd" -o "$out/metal"
rm "$out"/*.o
