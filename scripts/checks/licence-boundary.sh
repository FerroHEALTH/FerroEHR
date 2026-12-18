#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The published openehr-* crates carry `MIT OR Apache-2.0`, nothing else in
# the workspace does, and none of them depends on BUSL-1.1 code.
#
# The eleven `crates/*` packages publish under the dual licence `MIT OR
# Apache-2.0` (owner decision 2026-12-12; `openehr-term` adds the CC-BY-SA-3.0
# of the terminology XML it redistributes) so any Rust project can take them.
# The application and the tools stay under the Business Source License 1.1. A
# normal or build dependency from an open crate on a BUSL-1.1 crate would make
# every consumer of the open crates compile BUSL code, which the split exists
# to rule out. Dev-dependencies are exempt: cargo strips them at packaging, so
# one never reaches a consumer.
#
# The BUSL-1.1 crates are the ones `deny.toml` admits by name: cargo-deny
# refuses any other BUSL-1.1 crate in the graph, so that list is complete.
#
# Five assertions, all mechanical:
#   1. every `crates/*` package is classified as open, so a new crate cannot
#      publish without being placed;
#   2. an open crate's `license` is exactly the dual licence (for
#      `openehr-term`, the dual licence AND CC-BY-SA-3.0), so relicensing a
#      crate cannot happen silently;
#   3. no `app/*` or `tools/*` member names MIT in its `license`, so the dual
#      licence reaches no crate outside the list;
#   4. an open crate's `[dependencies]` and `[build-dependencies]`, including
#      the `[target.*]` forms and a dependency renamed with `package =`, name no
#      BUSL-1.1 crate;
#   5. no feature of an open crate names a BUSL-1.1 crate (`dep:x`,
#      `x/feature`, `x?/feature`, or the bare optional-dependency name).
#
# No openEHR spec governs any of this: our own design.
#
# Usage: scripts/checks/licence-boundary.sh [--self-test]
#   no args     → every manifest under crates/, app/ and tools/
#   --self-test → prove each refusal on a mutated copy of the manifests
set -euo pipefail

# shellcheck source=scripts/lib/guard-args.sh
. "$(dirname "$0")/../lib/guard-args.sh"
cd "$(dirname "$0")/../.."

readonly -a OPEN_CRATES=(openehr-base openehr-lang openehr-term openehr-rm openehr-am openehr-proc openehr-cds openehr-its openehr-query openehr-sdt openehr-adl)
readonly DUAL='MIT OR Apache-2.0'
readonly TERM_LICENSE='(MIT OR Apache-2.0) AND CC-BY-SA-3.0'

for tool in yq jq; do
  command -v "$tool" >/dev/null || { echo "error: $tool is required" >&2; exit 1; }
done

# Whether $1 is one of the remaining arguments.
in_set() {
  local wanted="$1" member
  shift
  for member in "$@"; do
    [[ "$member" == "$wanted" ]] && return 0
  done
  return 1
}

# The BUSL-1.1 crates "$1/deny.toml" admits, as a JSON array.
busl_crates() {
  local root="$1"
  yq -p toml -o json '.licenses.exceptions' "$root/deny.toml" |
    jq -c '[.[] | select(any(.allow[]; . == "BUSL-1.1")) | .crate]'
}

# The findings for the manifests under "$1", one `name: message` line each;
# nothing when the tree is clean.
findings() {
  local root="$1" manifest json name license dep want busl_json
  busl_json="$(busl_crates "$root")"
  for manifest in "$root"/app/*/Cargo.toml "$root"/tools/*/Cargo.toml; do
    [[ -f "$manifest" ]] || continue
    json="$(yq -p toml -o json '.' "$manifest")"
    name="$(jq -r '.package.name // ""' <<<"$json")"
    license="$(jq -r '.package.license | if type == "string" then . else "" end' <<<"$json")"
    if grep -qwF 'MIT' <<<"$license"; then
      echo "$name: license is \"$license\"; only the published openehr-* crates carry MIT"
    fi
  done
  for manifest in "$root"/crates/*/Cargo.toml; do
    json="$(yq -p toml -o json '.' "$manifest")"
    name="$(jq -r '.package.name // ""' <<<"$json")"
    license="$(jq -r '.package.license // ""' <<<"$json")"
    if ! in_set "$name" "${OPEN_CRATES[@]}"; then
      echo "${name:-$manifest}: not classified as an open crate"
      continue
    fi
    want="$DUAL"
    [[ "$name" == openehr-term ]] && want="$TERM_LICENSE"
    [[ "$license" == "$want" ]] ||
      echo "$name: license is \"$license\"; an open crate is exactly \"$want\""
    # Every normal and build dependency as its package name, so a renamed
    # dependency is judged by the package it actually pulls.
    while IFS= read -r dep; do
      [[ -n "$dep" ]] && echo "$name: depends on the BUSL-1.1 crate $dep outside [dev-dependencies]"
    done < <(jq -r --argjson busl "$busl_json" '
      [ (.dependencies // {}), (."build-dependencies" // {}),
        ((.target // {}) | .[] | (.dependencies // {}), (."build-dependencies" // {})) ]
      | map(to_entries[]) | .[]
      | (if (.value | type) == "object" then (.value.package // .key) else .key end) as $pkg
      | select(any($busl[]; . == $pkg))
      | $pkg' <<<"$json")
    while IFS= read -r dep; do
      [[ -n "$dep" ]] && echo "$name: a feature names the BUSL-1.1 crate $dep"
    done < <(jq -r --argjson busl "$busl_json" '
      (.features // {}) | to_entries[] | .key as $feature | .value[]
      | sub("^dep:"; "") | sub("\\??/.*$"; "")
      | . as $crate | select(any($busl[]; . == $crate))
      | "\(.) (feature \($feature))"' <<<"$json")
  done
}

report() {
  local found="$1"
  if [[ -z "$found" ]]; then
    echo "licence-boundary: OK (the ${#OPEN_CRATES[@]} open crates carry the dual licence and depend on no BUSL-1.1 crate)."
    return 0
  fi
  echo "error: the open-crate licence boundary is crossed" >&2
  echo >&2
  printf '%s\n' "$found" >&2
  echo >&2
  echo "The open crates (${OPEN_CRATES[*]}) publish under $DUAL so any" >&2
  echo "project can take them; a normal or build dependency on a BUSL-1.1 crate" >&2
  echo "(the ones deny.toml admits) would make every consumer compile BUSL code." >&2
  echo "Keep such a dependency in [dev-dependencies], path-only, or move the code." >&2
  return 1
}

# Proves every refusal rather than trusting it: each mutation runs on a fresh
# copy of the real manifests and deny.toml, and the clean copy and a
# dev-dependency on a BUSL crate must both pass.
self_test() {
  local tmp failures=0
  tmp="$(mktemp -d)"
  # shellcheck disable=SC2064 # expand $tmp now, while it is still in scope
  trap "rm -rf '$tmp'" RETURN

  fresh() {
    rm -rf "$tmp/crates" "$tmp/app" "$tmp/tools"
    local manifest
    for manifest in crates/*/Cargo.toml app/*/Cargo.toml tools/*/Cargo.toml; do
      mkdir -p "$tmp/$(dirname "$manifest")"
      cp "$manifest" "$tmp/$manifest"
    done
    cp deny.toml "$tmp/deny.toml"
  }
  # expect LABEL clean|refused [TEXT]: the verdict on the tree as it stands.
  expect() {
    local label="$1" want="$2" text="${3:-}" found
    found="$(findings "$tmp")"
    if [[ "$want" == clean && -n "$found" ]]; then
      echo "self-test: $label was wrongly refused: $found" >&2
      failures=1
    elif [[ "$want" == refused ]] && ! grep -qF "$text" <<<"$found"; then
      echo "self-test: $label was not refused (wanted: $text; got: ${found:-nothing})" >&2
      failures=1
    fi
  }
  local its="$tmp/crates/openehr-its/Cargo.toml"

  fresh
  expect 'the real manifests' clean ''

  fresh
  perl -0pi -e 's/^\[dependencies\]\n/[dependencies]\nferroehr = { path = "..\/..\/app\/ferroehr" }\n/m' "$its"
  expect 'a normal dependency' refused 'openehr-its: depends on the BUSL-1.1 crate ferroehr'

  fresh
  perl -0pi -e 's/^\[dependencies\]\n/[dependencies]\nehr = { package = "ferroehr", path = "..\/..\/app\/ferroehr" }\n/m' "$its"
  expect 'a renamed dependency' refused 'openehr-its: depends on the BUSL-1.1 crate ferroehr'

  fresh
  printf '\n[build-dependencies]\nferrohealth-config = "0"\n' >>"$its"
  expect 'a build dependency' refused 'openehr-its: depends on the BUSL-1.1 crate ferrohealth-config'

  fresh
  printf '\n[target.%s.dependencies]\nferroehr-rest = { path = "../../app/ferroehr-rest" }\n' "'cfg(unix)'" >>"$its"
  expect 'a target dependency' refused 'openehr-its: depends on the BUSL-1.1 crate ferroehr-rest'

  fresh
  perl -0pi -e 's/^\[features\]\n/[features]\nboundary-probe = ["dep:ferroehr"]\n/m' "$its"
  expect 'a dep: feature entry' refused 'openehr-its: a feature names the BUSL-1.1 crate ferroehr (feature boundary-probe)'

  fresh
  perl -0pi -e 's/^\[features\]\n/[features]\nboundary-probe = ["ferroehr?\/x"]\n/m' "$its"
  expect 'a crate/feature entry' refused 'openehr-its: a feature names the BUSL-1.1 crate ferroehr (feature boundary-probe)'

  fresh
  perl -pi -e 's/^license = .*/license = "BUSL-1.1"/' "$tmp/crates/openehr-rm/Cargo.toml"
  expect 'an open crate relicensed BUSL' refused 'openehr-rm: license is "BUSL-1.1"'

  fresh
  perl -pi -e 's/^license = .*/license = "Apache-2.0"/' "$tmp/crates/openehr-sdt/Cargo.toml"
  expect 'an open crate narrowed to Apache-2.0' refused 'openehr-sdt: license is "Apache-2.0"'

  fresh
  perl -pi -e 's/^license = .*/license = "MIT OR Apache-2.0"/' "$tmp/crates/openehr-term/Cargo.toml"
  expect 'openehr-term without its CC-BY-SA-3.0' refused 'openehr-term: license is "MIT OR Apache-2.0"'

  fresh
  perl -pi -e 's/^license\.workspace = true/license = "MIT OR Apache-2.0"/' "$tmp/app/ferroehr/Cargo.toml"
  expect 'an application crate taking the dual licence' refused 'ferroehr: license is "MIT OR Apache-2.0"; only the published openehr-* crates carry MIT'

  fresh
  perl -pi -e 's/^license\.workspace = true/license = "MIT"/' "$tmp/tools/testkit/Cargo.toml"
  expect 'a tool crate taking MIT' refused 'testkit: license is "MIT"'

  fresh
  mkdir -p "$tmp/crates/openehr-new"
  printf '[package]\nname = "openehr-new"\nlicense = "MIT OR Apache-2.0"\n' >"$tmp/crates/openehr-new/Cargo.toml"
  expect 'an unclassified crate' refused 'openehr-new: not classified'

  fresh
  perl -0pi -e 's/^\[dev-dependencies\]\n/[dev-dependencies]\nferroehr = { path = "..\/..\/app\/ferroehr" }\n/m' "$its"
  expect 'a dev-dependency' clean ''

  [[ "$failures" -eq 0 ]] || return 1
  echo "licence-boundary: self-test OK (every crossing and every wrong licence refused, the dev-dependency and the real manifests allowed)."
}

case "${1:-}" in
--self-test)
  self_test
  ;;
"")
  [[ "$#" -eq 0 ]] || guard_usage "[--self-test]"
  report "$(findings .)"
  ;;
*)
  guard_usage "[--self-test]"
  ;;
esac
