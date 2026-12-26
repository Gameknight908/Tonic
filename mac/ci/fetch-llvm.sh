#!/usr/bin/env bash
# Puts libLLVM.dll, which Metal's shader translator loads, in <dir>, from
# Microsoft's NuGet package of LLVM's C library (LLVMSharp's runtime).
# The version must match the headers in third_party/llvm.
# usage: fetch-llvm.sh <dir>
set -euo pipefail
version=18.1.3
sum=50bbd597185ac5f428b30c413d0bc44e98990dcdb8f78ca664dba0a054507ce1
out=$1
root=$(cd "$(dirname "$0")/.." && pwd)
kept=$root/rust/target/llvm-$version.nupkg
if ! echo "$sum  $kept" | sha256sum -c --status 2>/dev/null; then
  mkdir -p "$(dirname "$kept")"
  curl -fsSL -o "$kept" "https://api.nuget.org/v3-flatcontainer/libllvm.runtime.win-x64/$version/libllvm.runtime.win-x64.$version.nupkg"
  echo "$sum  $kept" | sha256sum -c -
fi
mkdir -p "$out"
unzip -p "$kept" runtimes/win-x64/native/libLLVM.dll >"$out/libLLVM.dll"
