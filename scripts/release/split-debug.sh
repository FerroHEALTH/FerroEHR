#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Splits the symbols and line tables of a release binary into a debug file
# beside it, strips the binary, and links the two.
#
# The image ships the stripped binary. `<binary>.debug` holds its symbol
# table and its DWARF line tables, compressed (objcopy --only-keep-debug
# --compress-debug-sections=zlib), and the binary names that file in its
# `.gnu_debuglink` section with the file's CRC-32 (GNU gdb manual, "Debugging
# Information in Separate Files"). A process that reads its own symbols looks
# for the file under that name: the `backtrace` crate, which resolves the
# frames of /management/flamegraph, tries `<dir>/<name>`, `<dir>/.debug/<name>`
# and `/usr/lib/debug/<dir>/<name>` and checks the CRC. So an operator who
# mounts the published file at `/usr/lib/debug/usr/local/bin/ferroehr.debug`
# gets a flamegraph with function frames from the image as shipped. The
# `.dep-v0` section cargo-auditable writes is allocated and survives the strip.
# No specification governs this: our own design.
#
# Usage: scripts/release/split-debug.sh <binary>
#        writes <binary>.debug and leaves <binary> stripped and linked to it
set -euo pipefail

[[ "$#" -eq 1 && -f "$1" ]] || {
  echo "usage: scripts/release/split-debug.sh <binary>" >&2
  exit 2
}
bin="$1"
debug="${bin}.debug"

objcopy --only-keep-debug --compress-debug-sections=zlib "$bin" "$debug"
strip "$bin"
# The link names the file by its basename; objcopy reads it from the path.
(cd "$(dirname "$debug")" && objcopy --add-gnu-debuglink="$(basename "$debug")" "$(basename "$bin")")

fail() {
  echo "split-debug: $*" >&2
  exit 1
}
sections="$(readelf -S -W "$bin")"
grep -q ' \.symtab ' <<<"$sections" && fail "$bin still carries a symbol table"
# rustc's `.debug_gdb_scripts` is allocated, so strip keeps it; the DWARF itself must go.
grep -qE ' \.debug_(info|line) ' <<<"$sections" && fail "$bin still carries DWARF"
grep -q ' \.gnu_debuglink ' <<<"$sections" || fail "$bin names no debug file"
grep -q ' \.dep-v0 ' <<<"$sections" || fail "$bin lost the cargo-auditable dependency list"
link="$(readelf -p .gnu_debuglink "$bin")"
grep -qF "$(basename "$debug")" <<<"$link" \
  || fail "the debug link of $bin does not name $(basename "$debug")"
debug_sections="$(readelf -S -W "$debug")"
grep -q ' \.symtab ' <<<"$debug_sections" || fail "$debug holds no symbol table"
grep -q ' \.debug_line ' <<<"$debug_sections" || fail "$debug holds no line tables"
echo "split-debug: $bin stripped, linked to $(basename "$debug") ($(wc -c <"$debug" | tr -d ' ') bytes)"
