#!/bin/sh
set -eu

if [ "$#" -ne 1 ] || [ -z "$1" ]; then
    echo "Usage: $0 <studio-theme-starter-checkout>" >&2
    exit 1
fi

root=$(CDPATH= cd -P "$(dirname "$0")/.." && pwd)
python3 - "$1" "$root/embedded/starter" <<'PY'
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

def git(checkout, *args):
    return subprocess.check_output(["git", "--no-replace-objects", *args], cwd=checkout)

def canonical(value):
    return (json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n").encode()

# A checkout argument may be a symlink or a subdirectory of the worktree.
root = git(sys.argv[1], "rev-parse", "--show-toplevel")
source = Path(os.fsdecode(root[:-1])).resolve(strict=True)
dest = Path(sys.argv[2])
if dest.parent.is_symlink() or dest.is_symlink():
    raise SystemExit("Refusing to replace a symlink")
dest = dest.resolve()
if source == dest or source in dest.parents or dest in source.parents:
    raise SystemExit("The source must be separate from the destination.")

# Read committed blobs directly. Ignore checkout filters, local edits and CI files.
commit = git(source, "rev-parse", "HEAD").decode().strip()
if not re.fullmatch(r"[0-9a-f]{40}", commit):
    raise SystemExit("Expected a full 40-character Starter commit SHA")
required = {
    "CHANGELOG.md", "COMPATIBILITY.md", "LICENSE", "README.md",
    "footer.liquid", "header.liquid", "shell.liquid", "theme.css", "theme.json",
}
tree = git(source, "ls-tree", "-rz", "--full-tree", commit, "--", *sorted(required), "blocks", "partials")
files = {}
for entry in tree.split(b"\0"):
    if not entry:
        continue
    info, path = entry.decode().split("\t", 1)
    mode, kind, oid = info.split()
    if path not in required and not re.fullmatch(r"(blocks|partials)/[a-zA-Z0-9_-]+\.liquid", path):
        raise SystemExit(f"Unexpected Starter path {path!r}")
    if mode not in ("100644", "100755") or kind != "blob":
        raise SystemExit(f"Expected a regular file at {path}")
    data = git(source, "cat-file", "blob", oid)
    if "\r" in data.decode() or not data.endswith(b"\n"):
        raise SystemExit(f"Expected LF-terminated UTF-8 text at {path}")
    files[path] = data

missing = required.difference(files)
if missing:
    raise SystemExit(f"Missing Starter files {sorted(missing)}")
# Pin the complete MIT text and Webflare OÜ notice, allowing whitespace changes.
normalized = " ".join(files["LICENSE"].decode().split()).encode()
mit_sha256 = "55cbce3f2d8b59bfa2a7f539a64420415c08352f234fdde25da81e8ce3f87532"
if hashlib.sha256(normalized).hexdigest() != mit_sha256:
    raise SystemExit("Unexpected MIT license text")
theme = json.loads(files["theme.json"])
if theme["key"] != "starter" or theme["license"] != "MIT":
    raise SystemExit("Expected the MIT-licensed Starter theme")
standard_blocks = {
    "hero", "columns", "richText", "image", "features", "cta", "form",
    "stats", "testimonials", "faq", "steps", "logoCloud", "pageCards",
}
if theme["templates"]["blocks"].keys() != standard_blocks:
    raise SystemExit("Expected all 13 standard blocks")
for group in ("blocks", "partials"):
    paths = {p for p in files if p.startswith(group + "/")}
    templates = theme["templates"][group]
    if not paths or len(templates) != len(paths) or set(templates.values()) != paths:
        raise SystemExit(f"Starter files do not match templates.{group}")

manifest = {
    "template": "starter",
    "sourceCommit": commit,
    "files": {p: hashlib.sha256(data).hexdigest() for p, data in files.items()},
}
manifest["digest"] = hashlib.sha256(canonical(manifest)).hexdigest()
files["manifest.json"] = canonical(manifest)

# Stage a complete replacement so deleted templates cannot linger in the snapshot.
dest.parent.mkdir(exist_ok=True)
with tempfile.TemporaryDirectory(dir=dest.parent) as stage:
    new = Path(stage) / "new"
    old = Path(stage) / "old"
    for path, data in files.items():
        target = new / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    try:
        if dest.exists():
            dest.rename(old)
        new.rename(dest)
    finally:
        if old.exists() and not dest.exists():
            old.rename(dest)

print("Starter commit", commit)
print("Starter digest", manifest["digest"])
print("Review the diff, update STARTER_DIGEST and the file list in src/scaffold/mod.rs, then run cargo test --locked.")
PY
