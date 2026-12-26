#!/usr/bin/env bash
# Runs on Windows, in the folder holding the test programs and TonicMac/.
set -euo pipefail

expect() { # <program> <result>
  ./tonic-load.exe --run "$1" | tee "$1.log"
  grep -qx "main returned $2" "$1.log"
}
# The runner has no graphics card: Mesa draws OpenGL on the processor.
mesa=/c/msys64/ucrt64/bin
export PATH="$PATH:$mesa" GALLIUM_DRIVER=llvmpipe
cp "$mesa/opengl32.dll" . && cp "$mesa/opengl32.dll" TonicMac/
# Saved beside the program here, not in the runner's AppData.
export TONIC_MAC_DATA="$(cygpath -w "$PWD/data")"

expect fixups 101
expect threads 7042
expect calls 7
expect objc 7
expect frameworks 100
expect system 100
expect network 100
expect window 100
# Not here: metal, which needs a graphics card with Vulkan; a runner has none.
# A cookie and a keychain item kept from one start to the next.
rm -rf data/share/nightcap
expect signin 101
expect signin 100
# A web page on roblox.com that talks back, shown by WebView2.
expect web 100

# Install the real client the way a user would, then load it again from disk.
cd TonicMac
export TONIC_MAC_DATA="$(cygpath -w "$PWD/data")"
./TonicMac.exe --check | tee ../client.log
./TonicMac.exe --check | tee ../again.log
grep -q 'is up to date' ../again.log
grep -q 'entry point: found' ../again.log
./TonicMac.exe --check-settings | grep -qx 'settings check: ok'

# Every import nothing provides yet, to choose what to build next.
echo "=== missing"
TONIC_LIST=1 ./TonicMac.exe --check >/dev/null || true
grep '^UNBOUND /usr/lib/libSystem' data/logs/last-run.log | awk '{print $3}' | sort -u | tr '\n' ' ' || true
echo

# How far Roblox gets. Reported, not required: it does not work yet. It runs
# until stopped, with a picture of the screen taken on the way.
echo "=== start"
./TonicMac.exe --debug </dev/null >../start.log 2>&1 &
sleep 40
powershell -NoProfile -ExecutionPolicy Bypass -File ../screenshot.ps1 >../shot.log 2>&1 || true
taskkill //F //IM TonicMac.exe >/dev/null 2>&1 || true
wait || true
grep -v '^\[debug ' ../start.log || true
echo "=== debug log, last 150"
grep '^\[debug ' ../start.log | tail -150 || true
echo "=== Roblox's own logs"
find data -type f \( -iname '*.log' -o -path '*ogs/*' \) ! -path 'data/logs/*' | while read -r f; do
  echo "--- $f"; tail -40 "$f"
done
echo "=== screen"
cat ../shot.log
# Names for the addresses inside Tonic itself.
for at in $(grep -oE '(tonic|TonicMac)\+0x[0-9a-f]+' ../start.log | sed 's/TonicMac/tonic/' | awk '!seen[$0]++' | head -24); do
  address=$((0x140000000 + ${at#tonic+}))
  # The nearest symbol too: hand-written assembly has no line table.
  near=$(nm -Cn --defined-only ../tonic-load.exe 2>/dev/null | awk -v t="$(printf '%016x' $address)" '$1 <= t { l = $0; next } { exit } END { print l }' | cut -c18-200)
  echo "$at [$near] $(addr2line -Cfip -e ../tonic-load.exe "$(printf '0x%x' $address)" | head -2 | tr '\n' ' ')"
done
