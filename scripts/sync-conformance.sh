#!/bin/sh
set -eu

fail() {
    printf '%s\n' "$1" >&2
    exit 1
}

[ "$#" -ge 1 ] && [ "$#" -le 2 ] && [ -n "$1" ] ||
    fail "Usage: $0 <source-conformance-dir> [expected-digest]"
case $1 in
    /*) src=$1 ;;
    *) src=./$1 ;;
esac
shift
while [ "$src" != / ] && [ "${src%/}" != "$src" ]; do src=${src%/}; done
[ ! -L "$src" ] && [ -d "$src" ] && [ -f "$src/manifest.json" ] ||
    fail "Expected a conformance directory containing manifest.json."

src=$(CDPATH= cd -P "$src" && pwd)
root=$(CDPATH= cd -P "$(dirname "$0")/.." && pwd)
dest=$root/embedded/conformance
case "$dest/" in
    "$src/"*) fail "The source must be separate from the destination." ;;
esac
case "$src/" in
    "$dest/"*) fail "The source must be separate from the destination." ;;
esac
[ ! -L "$root/embedded" ] && [ ! -L "$dest" ] || fail "Refusing to replace a symlink."
special=$(find "$src" ! -type d ! -type f -print)
[ -z "$special" ] || fail "The conformance export contains links or special files."

# Copying can turn a hardlink into an ordinary file, hiding it from the verifier.
hardlinks=$(find "$src" -type f -links +1 -print)
[ -z "$hardlinks" ] || fail "The conformance export contains hardlinked files."

# Replacing these compile-time inputs with an older export would prevent
# even the verifier from building on the next sync.
for file in schemas/block-manifest-v1.json fixtures/content-v4/custom.json; do
    [ -f "$src/$file" ] || fail "Missing block conformance file $file"
done

# Stage a complete replacement on the same filesystem to avoid merging stale files.
mkdir -p "$root/embedded"
stage=$root/embedded/.sync-conformance.$$
mkdir "$stage"
cleanup() {
    if [ -d "$stage/old" ] && [ ! -e "$dest" ]; then
        mv "$stage/old" "$dest" || return 1
    fi
    rm -rf "$stage"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
cp -RP "$src" "$stage/new"
cd "$root"
# Pass the optional pin literally, even if it looks like a helper flag.
digest=$(cargo run --locked --quiet --example verify-conformance -- "$stage/new" -- "$@")
if [ -e "$dest" ]; then mv "$dest" "$stage/old"; fi
mv "$stage/new" "$dest"

printf 'Verified conformance digest %s\n' "$digest"
printf '%s\n' 'Check this digest against the trusted release, update CONFORMANCE_DIGEST in src/renderer/artifact.rs, and run cargo test --locked.'
