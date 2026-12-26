#!/usr/bin/env bash
# Puts the Mac libc++ Roblox needs in <dir>/usr/lib, taken from Nightcap Mac's
# latest release, which builds it from LLVM. The release's signed checksums are
# verified with the key in this repository.
# usage: fetch-libcxx.sh <dir>
set -euo pipefail
key=$(cd "$(dirname "$0")/.." && pwd)/packaging/release/nightcap-mac-release.pub
out=$1
work=$(mktemp -d)
base=https://github.com/CoderDayton/nightcap-mac/releases/latest/download
curl -fsSL -o "$work/SHA256SUMS" "$base/SHA256SUMS"
curl -fsSL -o "$work/SHA256SUMS.sig" "$base/SHA256SUMS.sig"
openssl pkeyutl -verify -pubin -inkey "$key" -rawin -in "$work/SHA256SUMS" -sigfile "$work/SHA256SUMS.sig"
name=$(awk '{print $2}' "$work/SHA256SUMS" | sed 's/^\*//' | grep '\.deb$' | head -1)
curl -fsSL -o "$work/$name" "$base/$name"
(cd "$work" && grep -F "$name" SHA256SUMS | sha256sum -c -)
dpkg-deb -x "$work/$name" "$work/root"
found=$(find "$work/root" -name 'libc++.1.dylib' | head -1)
[ -n "$found" ] || { echo "no libc++.1.dylib in $name"; find "$work/root" -name '*.dylib'; exit 1; }
mkdir -p "$out/usr/lib"
cp "$(dirname "$found")"/libc++*.dylib "$out/usr/lib/"
ls -l "$out/usr/lib"
rm -rf "$work"
