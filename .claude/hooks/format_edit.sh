#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Claude Code PostToolUse hook (matcher: Edit|Write), from FerroUI's agent
# kit. An edited frontend file of a console (a .ts, .tsx, .mts, .js, .mjs,
# .css or .json file) meets `vp check --fix` from that console's folder:
# Vite Plus formats it, applies the lint fixes and runs the type-aware lint.
# A diagnostic it cannot fix exits 2, which feeds it back as a correction. A
# console without its `node_modules` is skipped: the hook never installs
# anything. The whole-program gates (`npm run types:check`, `cargo clippy`)
# run per change, never per edit.
#
# A console is an `app/<name>/` folder that holds a `package.json` and a
# `Cargo.toml` requiring `laravel-rust`, whatever the folder is called.
#
#   format_edit.sh               the hook, with the payload on stdin
#   format_edit.sh --self-test

set -uo pipefail

# True when the folder holds a package.json and a Cargo.toml that names laravel-rust as a dependency.
is_console() {
  local dir="$1"
  [[ -f "$dir/package.json" && -f "$dir/Cargo.toml" ]] || return 1
  grep -Eq '^[[:space:]]*(\[[^]#]*\.)?laravel-rust[[:space:]]*[].=]' "$dir/Cargo.toml"
}

# Runs Vite Plus over the edited file a payload names; returns 2 with the diagnostics when it cannot fix them.
format_edit() {
  local payload="$1" file root rel name console vp out
  command -v jq >/dev/null 2>&1 || return 0
  file="$(jq -r '.tool_input.file_path // empty' <<<"$payload" 2>/dev/null)" || return 0
  [[ -n "$file" && -f "$file" ]] || return 0

  case "$file" in
  */node_modules/* | */public/build/* | */bootstrap/ssr/* | */target/*) return 0 ;;
  *.ts | *.tsx | *.mts | *.cts | *.js | *.jsx | *.mjs | *.cjs | *.css | *.json) ;;
  *) return 0 ;;
  esac
  [[ "$(basename -- "$file")" == package-lock.json ]] && return 0

  root="$(git -C "$(dirname -- "$file")" rev-parse --show-toplevel 2>/dev/null)" || return 0
  rel="${file#"$root"/}"
  case "$rel" in
  app/*/*) ;;
  *) return 0 ;;
  esac
  name="${rel#app/}"
  console="$root/app/${name%%/*}"
  is_console "$console" || return 0
  vp="$console/node_modules/.bin/vp"
  [[ -x "$vp" ]] || return 0

  if ! out="$(cd "$console" && "$vp" check --fix "$file" 2>&1)"; then
    head -n 80 <<<"$out" >&2
    echo "format_edit: fix the diagnostics above in $file (.claude/rules/console-laravel.md); a suppression needs a written reason." >&2
    return 2
  fi
  return 0
}

self_test() {
  local tmp failed=0
  tmp="$(mktemp -d)" || exit 1
  trap 'rm -rf "$tmp"' EXIT
  tmp="$(cd "$tmp" && pwd -P)"
  git -C "$tmp" init -q || exit 1
  # app <name> <dependency lines> <vp exit>: a package.json, a Cargo.toml, a source file and a stub vp that logs its run.
  app() {
    local dir="$tmp/app/$1"
    mkdir -p "$dir/node_modules/.bin" "$dir/resources/js"
    printf '{ "dependencies": { "@ferrohealth/ui": "0.17.0" } }\n' >"$dir/package.json"
    printf '[package]\nname = "%s"\n\n[dependencies]\n%s\n' "$1" "$2" >"$dir/Cargo.toml"
    printf '#!/usr/bin/env bash\necho %q >>%q\nseq 1 100 | sed "s/^/diagnostic /"\nexit %q\n' \
      "$1" "$tmp/ran" "$3" >"$dir/node_modules/.bin/vp"
    chmod +x "$dir/node_modules/.bin/vp"
    printf 'export {};\n' >"$dir/resources/js/app.tsx"
  }
  app demo-console 'laravel-rust = "=0.4.0"' 0
  app demo-viewer 'laravel-rust.workspace = true' 0
  app demo-failing $'\n[dependencies.laravel-rust]\nversion = "=0.4.0"' 1
  app demo-server 'serde = "1.0.0"' 0
  app demo-commented '# laravel-rust = "=0.4.0"' 0
  mkdir -p "$tmp/src"
  printf 'export {};\n' >"$tmp/src/main.ts"
  # case_ <name> <file> <want exit> <want the stub run: yes|no>
  case_() {
    local name="$1" file="$2" want="$3" ran="$4" got out did=no
    rm -f "$tmp/ran"
    out="$(format_edit "$(jq -n --arg f "$file" '{tool_input: {file_path: $f}}')" 2>&1)"
    got=$?
    [[ -f "$tmp/ran" ]] && did=yes
    if [[ "$got" != "$want" || "$did" != "$ran" ]]; then
      echo "format_edit: self-test failed: $name: wanted exit $want and run $ran, got exit $got and run $did" >&2
      failed=1
    fi
    if [[ "$want" == 2 && ("$out" != *"diagnostic 80"* || "$out" == *"diagnostic 81"*) ]]; then
      echo "format_edit: self-test failed: $name did not keep the first 80 lines of the diagnostics" >&2
      failed=1
    fi
  }
  case_ a-console "$tmp/app/demo-console/resources/js/app.tsx" 0 yes
  case_ a-console-of-another-name "$tmp/app/demo-viewer/resources/js/app.tsx" 0 yes
  case_ a-console-package-json "$tmp/app/demo-viewer/package.json" 0 yes
  case_ a-diagnostic-left "$tmp/app/demo-failing/resources/js/app.tsx" 2 yes
  case_ a-server-app "$tmp/app/demo-server/resources/js/app.tsx" 0 no
  case_ laravel-rust-in-a-comment "$tmp/app/demo-commented/resources/js/app.tsx" 0 no
  case_ a-rust-file "$tmp/app/demo-console/Cargo.toml" 0 no
  case_ outside-app "$tmp/src/main.ts" 0 no
  [[ "$failed" == 0 ]] || exit 1
  echo "format_edit: self-test OK (a console found by what it holds under any folder name; a server app, a commented laravel-rust, a Rust file and a file outside app/ skipped; diagnostics cut at 80 lines)."
  exit 0
}

case "${1:-}" in
--self-test) self_test ;;
*) ;;
esac

payload="$(cat)" || exit 0
format_edit "$payload"
