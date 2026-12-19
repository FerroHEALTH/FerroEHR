#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Claude Code PostToolUse hook (matcher: Edit|Write), from FerroUI's agent
# kit. An edited frontend file of a console (`app/<product>-console/`, a
# .ts, .tsx, .mts, .js, .mjs, .css or .json file) meets `vp check --fix`
# from that console's folder: Vite Plus formats it, applies the lint fixes
# and runs the type-aware lint. A diagnostic it cannot fix exits 2, which
# feeds it back as a correction. A console without its `node_modules` is
# skipped: the hook never installs anything. The whole-program gates
# (`npm run types:check`, `cargo clippy`) run per change, never per edit.

set -uo pipefail

payload="$(cat)" || exit 0
command -v jq >/dev/null 2>&1 || exit 0
file="$(jq -r '.tool_input.file_path // empty' <<<"$payload" 2>/dev/null)" || exit 0
[[ -n "$file" && -f "$file" ]] || exit 0

case "$file" in
*/node_modules/* | */public/build/* | */bootstrap/ssr/* | */target/*) exit 0 ;;
*/app/*-console/*) ;;
*) exit 0 ;;
esac
case "$file" in
*.ts | *.tsx | *.mts | *.cts | *.js | *.jsx | *.mjs | *.cjs | *.css | *.json) ;;
*) exit 0 ;;
esac
[[ "$(basename -- "$file")" == package-lock.json ]] && exit 0

console="${file%%-console/*}-console"
vp="$console/node_modules/.bin/vp"
[[ -x "$vp" ]] || exit 0

if ! out="$(cd "$console" && "$vp" check --fix "$file" 2>&1)"; then
  printf '%s\n' "$out" | head -n 80 >&2
  echo "format_edit: fix the diagnostics above in $file (.claude/rules/console-laravel.md); a suppression needs a written reason." >&2
  exit 2
fi
exit 0
