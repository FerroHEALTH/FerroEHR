#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Claude Code PreToolUse hook (matcher: Edit|Write), from FerroUI's agent
# kit. Refuses a hand edit of a Laravel for Rust skill: `.agents/skills/`
# and its symlinks under `.claude/skills/` are the starter kit's files at
# the pinned `laravel-rust` version, verbatim (`.agents/skills/PROVENANCE.md`).
# Exit 2 refuses and says why; exit 0 allows.

set -uo pipefail

payload="$(cat)" || exit 0
command -v jq >/dev/null 2>&1 || exit 0
file="$(jq -r '.tool_input.file_path // empty' <<<"$payload" 2>/dev/null)" || exit 0
[[ -n "$file" ]] || exit 0

dir="$(dirname -- "$file")"
while [[ ! -d "$dir" ]]; do dir="$(dirname -- "$dir")"; done
root="$(git -C "$dir" rev-parse --show-toplevel 2>/dev/null)" || exit 0
rel="${file#"$root"/}"

skills=(writing-laravel-rust-apps database-and-models validation-and-input auth-and-authorization
  queues-and-workflows testing-laravel-rust-apps inertia-frontend upgrading-laravel-rust)

refuse() {
  echo "BLOCKED: $rel is a Laravel for Rust skill, copied verbatim from the starter kit at the pinned laravel-rust version (.agents/skills/PROVENANCE.md)." >&2
  echo "A disagreement with the bundled docs is an upstream-report issue; family guidance belongs in a skill of its own under .claude/skills/." >&2
  exit 2
}

case "$rel" in
.agents/skills/*) refuse ;;
.claude/skills/*)
  name="${rel#.claude/skills/}"
  name="${name%%/*}"
  for skill in "${skills[@]}"; do
    [[ "$name" == "$skill" ]] && refuse
  done
  ;;
*) ;;
esac
exit 0
