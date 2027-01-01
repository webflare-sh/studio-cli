#!/bin/sh
set -eu

# All Git objects and refresh destinations belong to this disposable fixture.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_OBJECT_DIRECTORY
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
mkdir -p "$root/scripts" "$root/embedded/starter"
cp scripts/sync-starter.sh "$root/scripts/"
cp -R embedded/starter "$root/source"
cd "$root"
touch embedded/starter/original

reject() {
    if sh "$1" "$2" >log 2>&1; then
        cat log
        exit 1
    fi
    grep -F "$3" log || { cat log; exit 1; }
    test -f embedded/starter/original
}

# Equality, source inside destination, then destination inside the real
# worktree even though the argument names a sibling via a symlink.
script=scripts/sync-starter.sh
overlap="The source must be separate from the destination"
git init -q embedded/starter
reject "$script" embedded/starter "$overlap"
git init -q embedded/starter/nested
reject "$script" embedded/starter/nested "$overlap"
git init -q source
mkdir -p source/cli/scripts
cp "$script" source/cli/scripts/
ln -s source/blocks alias
reject source/cli/scripts/sync-starter.sh alias "$overlap"
test ! -e source/cli/embedded

# Build synthetic revisions in the fixture without relying on a configured
# Git identity, hooks, or a separate Starter checkout.
export GIT_AUTHOR_NAME=Test GIT_AUTHOR_EMAIL=test@example.org
export GIT_COMMITTER_NAME=Test GIT_COMMITTER_EMAIL=test@example.org
revision() {
    git -C source -c core.autocrlf=false add -A
    tree=$(git -C source write-tree)
    git -C source update-ref HEAD "$(git -C source commit-tree "$tree" -m fixture)"
}

cp source/LICENSE license
sed '$d' license > source/LICENSE
revision
reject "$script" source "Unexpected MIT license text"
sed 's/2027/2026/' license > source/LICENSE
revision
reject "$script" source "Unexpected MIT license text"
sed 's/MIT License/MIT   License/' license > source/LICENSE

cp source/theme.json theme
# A smaller set with matching files and declarations must still be rejected.
mv source/blocks/hero.liquid hero
sed '/"hero":/d' theme > source/theme.json
revision
reject "$script" source "Expected all 13 standard blocks"
sed 's@blocks/hero.liquid@blocks/cta.liquid@' theme > source/theme.json
revision
reject "$script" source "Starter files do not match templates.blocks"
mv hero source/blocks/hero.liquid
sed 's/"hero":/"unknown":/' theme > source/theme.json
revision
reject "$script" source "Expected all 13 standard blocks"
bad=$(git -C source rev-parse HEAD)

# The committed snapshot wins over local edits and both commit and blob replacements.
cp theme source/theme.json
revision
good=$(git -C source rev-parse HEAD)
git -C source replace "$good" "$bad"
git -C source replace "$(git -C source rev-parse "$good:LICENSE")" "$(git -C source rev-parse "$good:README.md")"
echo edited > source/theme.json
sh "$script" source >log
test ! -e embedded/starter/original
cmp theme embedded/starter/theme.json
cmp source/LICENSE embedded/starter/LICENSE
grep -Fq "\"sourceCommit\":\"$good\"" embedded/starter/manifest.json
