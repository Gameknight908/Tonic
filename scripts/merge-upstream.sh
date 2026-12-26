#!/usr/bin/env bash
# Bring an upstream's new commits into our copy of it (android for Cordial,
# fizz for VKIntox, mac for Nightcap Mac), keeping the Windows changes: upstream's own diff since the
# pinned commit, applied three ways. Leaves the result staged. Fails, naming the
# files, where the two clash.
#
#   scripts/merge-upstream.sh [cordial|VKIntox|nightcap] [upstream commit or ref]
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
name=cordial
case "${1:-}" in cordial | VKIntox | nightcap) name=$1; shift ;; esac
# Where our copy is, and how the commit it is up to is written down: Cordial and
# VKIntox as submodules in upstream/, Nightcap Mac as a line in mac/ci.
left_out=()
case $name in
cordial) dir=android ;;
VKIntox) dir=fizz ;;
# Its workflows stay out, and its README is rebuilt below.
nightcap) dir=mac left_out=(-- . ':(exclude).github' ':(exclude)README.md') ;;
esac
if [ "$name" = nightcap ]; then
    url=${UPSTREAM_URL:-https://github.com/CoderDayton/nightcap-mac}
    old=$(cat mac/ci/upstream-commit)
else
    url=$(git config -f .gitmodules "submodule.upstream/$name.url")
    old=$(git rev-parse "HEAD:upstream/$name")
fi
git fetch -q --no-tags --no-recurse-submodules "$url" "${1:-HEAD}"
new=$(git rev-parse 'FETCH_HEAD^{commit}')
if [ "$old" = "$new" ]; then
    echo "already at upstream's $new"
    exit 0
fi
git fetch -q --no-tags --no-recurse-submodules "$url" "$old"

# Vendored code upstream moved to a new commit: our copy has it as submodules of
# its own, so move those too.
git diff --raw --no-abbrev "$old" "$new" | awk '$2 == "160000" { print $4 "\t" $6 }' |
    while IFS=$'\t' read -r commit path; do
        git update-index --cacheinfo "160000,$commit,$dir/$path"
    done

# The two kinds of clash that need no one to decide are settled here. Upstream's
# pages take upstream's wording where ours differs (notes about the port live in
# android/docs/tonic-notes.md), and the lock file is upstream's with our
# crates added back by cargo.
patch=$(mktemp)
git diff --binary --full-index --ignore-submodules=all "$old" "$new" "${left_out[@]}" > "$patch"
if [ -s "$patch" ]; then
    git apply --3way --index --directory="$dir" --whitespace=nowarn "$patch" || applied=failed
fi
rm -f "$patch"
# A patch can fail with nothing marked, such as a file that is gone: then
# nothing was applied.
if [ "${applied:-}" = failed ] && [ -z "$(git diff --name-only --diff-filter=U)" ]; then
    echo "upstream $old..$new did not apply" >&2
    exit 1
fi

git diff --name-only --diff-filter=U | { grep -E '\.md$' || true; } | while IFS= read -r page; do
    tmp=$(mktemp -d)
    git show ":1:$page" > "$tmp/base" && git show ":2:$page" > "$tmp/ours" && git show ":3:$page" > "$tmp/theirs"
    git merge-file -q --theirs "$tmp/ours" "$tmp/base" "$tmp/theirs"
    cp "$tmp/ours" "$page"
    git add "$page"
    rm -rf "$tmp"
    echo "took upstream's wording in $page"
done
if git diff --name-only --diff-filter=U | grep -qx android/Cargo.lock && command -v cargo > /dev/null; then
    git checkout -q --theirs android/Cargo.lock
    cargo metadata --format-version 1 --manifest-path android/Cargo.toml > /dev/null
    git add android/Cargo.lock
    echo "rebuilt android/Cargo.lock"
fi

# Recorded before any clash is reported, so settling one by hand is all that is left.
if [ "$name" = nightcap ]; then
    { cat mac/ci/readme-header.md; git show "$new:README.md"; } > mac/README.md
    echo "$new" > mac/ci/upstream-commit
    git add mac/README.md mac/ci/upstream-commit
else
    git update-index --cacheinfo "160000,$new,upstream/$name"
fi
left=$(git diff --name-only --diff-filter=U)
if [ -n "$left" ]; then
    echo "upstream $old..$new clashes with our changes in:" >&2
    echo "$left" >&2
    exit 1
fi

# VKIntox's own shaders are committed compiled for Windows. An old copy would
# still build, and be wrong, so compile them again when their sources moved.
if [ "$name" = VKIntox ] && ! git diff --quiet "$old" "$new" -- src/shaders; then
    command -v glslangValidator > /dev/null || {
        echo "install glslang to rebuild fizz/src/windows/spv" >&2
        exit 1
    }
    for source in fizz/src/shaders/glsl/*.glsl; do
        glslangValidator -V -x "$source" -o "fizz/src/windows/spv/$(basename "$source" .glsl).h" > /dev/null
    done
    git add fizz/src/windows/spv
    echo "rebuilt fizz/src/windows/spv"
fi
# Their submodules are listed in our root .gitmodules, which no merge touches.
if [ "$name" != cordial ] && ! git diff --quiet "$old" "$new" -- .gitmodules; then
    echo "upstream $old..$new changes its submodules: update .gitmodules by hand" >&2
    exit 1
fi
echo "merged upstream $old..$new"
