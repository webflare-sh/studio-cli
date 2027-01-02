#!/bin/sh
set -eu

# Give the script its own destination while keeping Cargo.toml in an ancestor.
mkdir -p target
root=$(mktemp -d "$PWD/target/test-sync.XXXXXXXX")
trap 'rm -rf "$root"' EXIT
mkdir -p "$root/scripts" "$root/embedded/conformance"
cp scripts/sync-conformance.sh "$root/scripts/"
cp -R embedded/conformance "$root/source"
cd "$root"
touch embedded/conformance/original

reject() {
    reason=$1
    shift
    if sh scripts/sync-conformance.sh source "$@" >log 2>&1; then
        cat log
        exit 1
    fi
    grep -F "$reason" log || { cat log; exit 1; }
    test -f embedded/conformance/original
    test -z "$(find embedded -name '.sync-conformance.*')"
}

mv source/schemas/block-manifest-v1.json block.json
reject "Missing block conformance file schemas/block-manifest-v1.json"
mv block.json source/schemas/block-manifest-v1.json

for file in manifest.json renderer.js; do
    ln "source/$file" alias
    reject "hardlinked"
    rm alias
done
reject "digest mismatch" "$(printf '%064d' 0)"
reject "digest mismatch" --help
cp source/renderer.js original.js
printf 'tampered' >>source/renderer.js
reject "SHA-256 mismatch for renderer.js"
mv original.js source/renderer.js

sh scripts/sync-conformance.sh source "$1" >log
grep -F "Verified conformance digest $1" log
test ! -e embedded/conformance/original
diff -r source embedded/conformance
sh scripts/sync-conformance.sh source >log
grep -F "Verified conformance digest $1" log
