#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The console pin guard of FerroUI's agent kit, for every console of a
# product repository. A console is an `app/<name>/` folder that holds a
# `package.json` and a `Cargo.toml` requiring `laravel-rust`, whatever the
# folder is called. For each one:
#   - every dependency, devDependency, optionalDependency and override of
#     the console's package.json is an exact version (`1.2.3`, `1.2.3-rc.1`
#     or an `npm:` alias to one), `@ferrohealth/ui` included;
#   - the console's Cargo.toml requires `laravel-rust` as `=X.Y.Z`, written
#     there or inherited (`laravel-rust.workspace = true`) from
#     `[workspace.dependencies]` of the root Cargo.toml, and X.Y.Z is the
#     version `.agents/skills/PROVENANCE.md` records, so the framework
#     skills move with the framework.
#
#   console_pins_guard.sh              Claude Code PostToolUse hook (Edit|Write):
#                                      checks the console an edited package.json,
#                                      Cargo.toml or skills PROVENANCE.md belongs
#                                      to, or every console for the root Cargo.toml
#   console_pins_guard.sh --all        checks every console; CI runs this form
#   console_pins_guard.sh --self-test
#
# A product copies this file verbatim and keeps its own guards in their own
# files: it registers this one as a hook of its own, or calls it from its own
# hook with the hook's payload on stdin and passes its exit on.
#
# Exit 2 (hook) or 1 (--all) names each finding. No specification governs
# the pins: our own design, after FerroUI's npm-publishing rule.

set -uo pipefail

findings=""

# Prints the laravel-rust requirement a Cargo.toml declares: the version
# string, `workspace` when it is inherited, `unreadable` for any other form
# (a git or path source), and nothing when it declares none. `scope` is
# `member` (every dependency table of a package) or `workspace` (the
# `[workspace.dependencies]` table of a root).
laravel_requirement() {
  local file="$1" scope="$2"
  awk -v scope="$scope" '
    function in_scope(table) {
      if (scope == "workspace") return table == "workspace.dependencies"
      return table !~ /^workspace\./ && table ~ /(^|\.)(dev-|build-)?dependencies$/
    }
    function quoted(text) {
      if (match(text, /"[^"]*"/)) return substr(text, RSTART + 1, RLENGTH - 2)
      return ""
    }
    function answer(value) { print value; found = 1; exit }
    /^[[:space:]]*\[/ {
      table = $0
      sub(/^[[:space:]]*\[+[[:space:]]*/, "", table)
      sub(/[[:space:]]*\].*$/, "", table)
      gsub(/"/, "", table)
      sub(/[[:space:]]*\.[[:space:]]*/, ".", table)
      next
    }
    {
      line = $0
      sub(/[[:space:]]*#.*$/, "", line)
      if (line !~ /=/) next
      key = line; sub(/[[:space:]]*=.*$/, "", key); gsub(/[[:space:]"]/, "", key)
      value = line; sub(/^[^=]*=[[:space:]]*/, "", value)
    }
    in_scope(table) && key == "laravel-rust" {
      if (value ~ /^"/) answer(quoted(value))
      if (value ~ /workspace[[:space:]]*=[[:space:]]*true/) answer("workspace")
      if (match(value, /version[[:space:]]*=[[:space:]]*"[^"]*"/)) answer(quoted(substr(value, RSTART, RLENGTH)))
      answer("unreadable")
    }
    in_scope(table) && key == "laravel-rust.workspace" && value ~ /^true/ { answer("workspace") }
    in_scope(table) && key == "laravel-rust.version" { answer(quoted(value)) }
    in_scope(substr(table, 1, length(table) - length(".laravel-rust"))) && table ~ /\.laravel-rust$/ {
      seen_table = 1
      if (key == "workspace" && value ~ /^true/) answer("workspace")
      if (key == "version") answer(quoted(value))
    }
    END {
      if (!found && seen_table) print "unreadable"
    }
  ' "$file"
}

check_console() {
  local console="$1" root="$2"
  local pkg="$console/package.json" cargo="$console/Cargo.toml"
  local provenance="$root/.agents/skills/PROVENANCE.md"
  local exact='^(npm:(@[^/]+/)?[^@]+@)?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$'
  if [[ -f "$pkg" ]]; then
    if ! jq -e . "$pkg" >/dev/null 2>&1; then
      findings+=$'\n'"  $pkg is not valid JSON"
    else
      findings+=$'\n'"$(jq -r --arg re "$exact" --arg pkg "$pkg" '
        [ (.dependencies // {}), (.devDependencies // {}), (.optionalDependencies // {}), (.overrides // {}) ]
        | add // {}
        | to_entries[]
        | select((.value | type) == "string")
        | select((.value | test($re)) | not)
        | "  \($pkg) \(.key): \"\(.value)\" is not an exact version"' "$pkg")"
    fi
  fi
  [[ -f "$cargo" ]] || return 0
  local req want source="$cargo"
  req="$(laravel_requirement "$cargo" member)"
  [[ -n "$req" ]] || return 0
  if [[ "$req" == workspace ]]; then
    source="$root/Cargo.toml"
    req=""
    [[ -f "$source" ]] && req="$(laravel_requirement "$source" workspace)"
    if [[ -z "$req" || "$req" == workspace ]]; then
      findings+=$'\n'"  $cargo inherits laravel-rust from the workspace, and [workspace.dependencies] of $source names none; pin it there as \"=X.Y.Z\""
      return 0
    fi
  fi
  if [[ "$req" == unreadable ]]; then
    findings+=$'\n'"  $source requires laravel-rust in a form the guard cannot read; pin it as laravel-rust = \"=X.Y.Z\""
    return 0
  fi
  if [[ ! "$req" =~ ^=[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    findings+=$'\n'"  $source requires laravel-rust \"$req\"; pin it as \"=X.Y.Z\""
  fi
  want="$(sed -nE 's/.*laravel-rust ([0-9]+\.[0-9]+\.[0-9]+).*/\1/p' "$provenance" 2>/dev/null)"
  want="${want%%$'\n'*}"
  if [[ -z "$want" ]]; then
    findings+=$'\n'"  $provenance is missing or names no laravel-rust version; copy the skills from FerroUI's agent kit"
  elif [[ "${req#=}" != "$want" ]]; then
    findings+=$'\n'"  $source pins laravel-rust ${req#=}, the skills in .agents/skills/ are $want's; copy the skills of FerroUI's agent kit for ${req#=}"
  fi
}

# True when the folder holds a package.json and a Cargo.toml that requires laravel-rust in any form.
is_console() {
  local dir="$1"
  [[ -f "$dir/package.json" && -f "$dir/Cargo.toml" ]] || return 1
  [[ -n "$(laravel_requirement "$dir/Cargo.toml" member)" ]]
}

check_all() {
  local root="$1" dir
  for dir in "$root"/app/*/; do
    dir="${dir%/}"
    if is_console "$dir"; then check_console "$dir" "$root"; fi
  done
}

# Checks what an edit of the file reaches: its console, or every console for the root Cargo.toml or the skills' provenance.
check_edit() {
  local file="$1" root="$2" dir
  case "$file" in
  "$root/Cargo.toml" | */.agents/skills/PROVENANCE.md) check_all "$root" ;;
  */package.json | */Cargo.toml)
    dir="$(dirname -- "$file")"
    if [[ "$(dirname -- "$dir")" == "$root/app" ]] && is_console "$dir"; then check_console "$dir" "$root"; fi
    ;;
  *) ;;
  esac
}

report() {
  findings="$(printf '%s' "$findings" | sed '/^[[:space:]]*$/d')"
  [[ -z "$findings" ]] && return 0
  echo "console_pins_guard: the console pins disagree:" >&2
  printf '%s\n' "$findings" >&2
  echo "Pin the version you read on the registry (npm install <pkg>@<version> --save-exact) and keep laravel-rust and .agents/skills/ on one version." >&2
  return 1
}

self_test() {
  local tmp failed=0
  tmp="$(mktemp -d)" || exit 1
  trap 'rm -rf "$tmp"' EXIT
  local exact='{ "dependencies": { "@ferrohealth/ui": "0.17.0" } }'
  # case <name> <want: pass|fail> <expected text or -> <app Cargo.toml> [root Cargo.toml] [app folder] [app package.json, - for none] [edited file]
  # The app folder is app/demo-console unless named; the package.json pins @ferrohealth/ui exactly unless given; with an
  # edited file (relative to the root) the hook's check runs, otherwise --all.
  case_() {
    local name="$1" want="$2" needle="$3" member="$4" rootfile="${5-}" app="${6:-demo-console}" edited="${8-}" dir="$tmp/$1"
    local npm="${7:-$exact}"
    mkdir -p "$dir/app/$app" "$dir/.agents/skills"
    printf 'the skills of a new application of laravel-rust 0.4.0\n' >"$dir/.agents/skills/PROVENANCE.md"
    printf '%s\n' "$member" >"$dir/app/$app/Cargo.toml"
    [[ "$npm" != - ]] && printf '%s\n' "$npm" >"$dir/app/$app/package.json"
    [[ -n "$rootfile" ]] && printf '%s\n' "$rootfile" >"$dir/Cargo.toml"
    findings=""
    if [[ -n "$edited" ]]; then check_edit "$dir/$edited" "$dir"; else check_all "$dir"; fi
    local out got=pass
    out="$(report 2>&1)" || got=fail
    if [[ "$got" != "$want" ]]; then
      echo "console_pins_guard: self-test failed: $name: wanted $want, got $got${out:+: $out}" >&2
      failed=1
    elif [[ "$needle" != - && "$out" != *"$needle"* ]]; then
      echo "console_pins_guard: self-test failed: $name did not say '$needle': $out" >&2
      failed=1
    fi
  }
  local pkg=$'[package]\nname = "demo-console"\n\n[dependencies]'
  case_ written-pin pass - "$pkg"$'\nlaravel-rust = "=0.4.0"'
  case_ written-table pass - "$pkg"$'\nlaravel-rust = { version = "=0.4.0", features = ["inertia"] }'
  case_ written-range fail 'pin it as "=X.Y.Z"' "$pkg"$'\nlaravel-rust = "0.4"'
  case_ written-other fail 'pins laravel-rust 0.5.0' "$pkg"$'\nlaravel-rust = "=0.5.0"'
  case_ written-git fail 'cannot read' "$pkg"$'\nlaravel-rust = { git = "https://example.invalid/laravel-rust" }'
  case_ no-laravel pass - "$pkg"$'\nserde = "1.0.0"'
  local root=$'[workspace]\nmembers = ["app/demo-console"]\n\n[workspace.dependencies]'
  case_ inherited-dotted pass - "$pkg"$'\nlaravel-rust.workspace = true' "$root"$'\nlaravel-rust = "=0.4.0"'
  case_ inherited-table pass - "$pkg"$'\nlaravel-rust = { workspace = true, features = ["inertia"] }' "$root"$'\nlaravel-rust = { version = "=0.4.0" }'
  case_ inherited-root-table pass - "$pkg"$'\nlaravel-rust.workspace = true' "$root"$'\n\n[workspace.dependencies.laravel-rust]\nversion = "=0.4.0"'
  case_ inherited-range fail 'Cargo.toml requires laravel-rust "^0.4.0"' "$pkg"$'\nlaravel-rust.workspace = true' "$root"$'\nlaravel-rust = "^0.4.0"'
  case_ inherited-other fail 'pins laravel-rust 0.3.1' "$pkg"$'\nlaravel-rust.workspace = true' "$root"$'\nlaravel-rust = "=0.3.1"'
  case_ inherited-missing fail 'names none' "$pkg"$'\nlaravel-rust.workspace = true' "$root"$'\nserde = "1.0.0"'
  case_ inherited-no-root fail 'names none' "$pkg"$'\nlaravel-rust.workspace = true'
  case_ inherited-wrong-table fail 'names none' "$pkg"$'\nlaravel-rust.workspace = true' $'[dependencies]\nlaravel-rust = "=0.4.0"'
  local viewer=$'[package]\nname = "demo-viewer"\n\n[dependencies]'
  case_ another-name pass - "$viewer"$'\nlaravel-rust = "=0.4.0"' '' demo-viewer
  case_ another-name-other fail 'pins laravel-rust 0.5.0' "$viewer"$'\nlaravel-rust = "=0.5.0"' '' demo-viewer
  case_ another-name-npm-range fail '"^0.17.0" is not an exact version' "$viewer"$'\nlaravel-rust = "=0.4.0"' '' demo-viewer \
    '{ "dependencies": { "@ferrohealth/ui": "^0.17.0" } }'
  case_ another-name-edit-npm fail 'is not an exact version' "$viewer"$'\nlaravel-rust = "=0.4.0"' '' demo-viewer \
    '{ "dependencies": { "react": "~19.2.0" } }' app/demo-viewer/package.json
  case_ another-name-edit-cargo fail 'pin it as "=X.Y.Z"' "$viewer"$'\nlaravel-rust = "0.4"' '' demo-viewer '' \
    app/demo-viewer/Cargo.toml
  local server=$'[package]\nname = "demo-server"\n\n[dependencies]'
  case_ server-no-package-json pass - "$server"$'\nlaravel-rust = "0.4"' '' demo-server -
  case_ server-no-laravel pass - "$server"$'\nserde = "1.0.0"' '' demo-server '{ "devDependencies": { "vite": "^8.0.0" } }'
  case_ server-edit pass - "$server"$'\nserde = "1.0.0"' '' demo-server '{ "devDependencies": { "vite": "^8.0.0" } }' \
    app/demo-server/package.json
  case_ nested-package-json pass - "$viewer"$'\nlaravel-rust = "=0.4.0"' '' demo-viewer '' app/demo-viewer/resources/package.json
  [[ "$failed" == 0 ]] || exit 1
  echo "console_pins_guard: self-test OK (a console found by what it holds under any folder name, by --all and by the hook; a written and an inherited laravel-rust pin checked against the skills; a range, another version, a git source and an inherited pin the root lacks each refused; an app without a package.json or laravel-rust skipped)."
  exit 0
}

command -v jq >/dev/null 2>&1 || { echo "console_pins_guard: needs jq" >&2; exit 1; }

case "${1:-}" in
--self-test) self_test ;;
--all)
  root="$(git rev-parse --show-toplevel)"
  check_all "$root"
  report || exit 1
  echo "console_pins_guard: every console's pins agree"
  exit 0
  ;;
*) ;;
esac

payload="$(cat)" || exit 0
file="$(jq -r '.tool_input.file_path // empty' <<<"$payload" 2>/dev/null)" || exit 0
[[ -n "$file" ]] || exit 0
case "$file" in */node_modules/* | */target/*) exit 0 ;; *) ;; esac
root="$(git -C "$(dirname -- "$file")" rev-parse --show-toplevel 2>/dev/null)" || exit 0

check_edit "$file" "$root"
report || exit 2
exit 0
