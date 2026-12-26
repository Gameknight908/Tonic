#!/usr/bin/env bash
# Puts the build a person runs in out/TonicMac, after ci/check.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
rm -rf out/TonicMac && mkdir -p out/TonicMac
cp out/windows/tonic-load.exe out/TonicMac/TonicMac.exe
x86_64-w64-mingw32-strip out/TonicMac/TonicMac.exe
cp out/windows/WebView2Loader.dll out/TonicMac/
cp out/windows/libLLVM.dll out/TonicMac/
cp third_party/licenses/LLVM.txt out/TonicMac/LICENSE-LLVM.txt
printf '@start "" "%%~dp0TonicMac.exe" --settings\r\n' > out/TonicMac/Settings.cmd
cp ci/BUILD-README.txt out/TonicMac/README.txt
cp LICENSE out/TonicMac/LICENSE.txt
ci/fetch-libcxx.sh out/TonicMac/sysroot
