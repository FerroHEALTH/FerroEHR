#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Makes cargo judge a shared target directory by the content of the tree it
# builds, not by the tree's mtimes (#7617).
#
# The from-source image build keeps `target/` in a cache mount that every
# build on the host shares. Cargo counts a path crate as fresh when no source
# file is newer than the crate's last dep-info (Cargo reference, "Build
# cache"), and `COPY . .` keeps the context's mtimes, so a file older than
# another checkout's last build would read as fresh and that checkout's
# compiled crate would be linked. This script keeps the content each build
# was asked for in `<target>/.source-manifest`, one sha256 per file, and
# touches every file whose content differs from it or that it does not list.
# A touched file is newer than every artifact in the cache, so its crates
# rebuild; an unchanged file was compiled from exactly this content by the
# build that wrote the manifest, or found fresh by it, so its artifacts hold.
# The manifest is written before the build, so a build that fails halfway
# leaves artifacts of the content the manifest names.
# No specification governs this: our own design.
#
# Usage: scripts/release/fresh-by-content.sh <tree> <target>
#        run in the build, before cargo, with the cache mounted at <target>
set -euo pipefail

[[ "$#" -eq 2 && -d "$1" && -d "$2" ]] || {
  echo "usage: scripts/release/fresh-by-content.sh <tree> <target>" >&2
  exit 2
}
tree="$1"
manifest="$2/.source-manifest"
target_rel="$(realpath --relative-to="$tree" "$2")"

now="$(mktemp)"
trap 'rm -f "$now"' EXIT
(cd "$tree" && find . -path "./$target_rel" -prune -o -type f -print0 | sort -z | xargs -0 -r sha256sum) >"$now"

changed=0
if [[ -f "$manifest" ]]; then
  # A line of `now` that the manifest lacks names a new or changed file.
  while IFS= read -r line; do
    (cd "$tree" && touch -- "${line:66}")
    changed=$((changed + 1))
  done < <(LC_ALL=C comm -23 <(LC_ALL=C sort "$now") <(LC_ALL=C sort "$manifest"))
else
  (cd "$tree" && find . -path "./$target_rel" -prune -o -type f -exec touch -- {} +)
  changed=all
fi
cp "$now" "$manifest"
echo "fresh-by-content: $changed file(s) differ from the cached build's content"
