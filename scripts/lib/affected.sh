#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Which workspace packages a change reaches, for the cargo lanes of ci.yml
# (#6519). No specification governs this: our own design (docs/ci-cd.md).
#
# Usage:
#   scripts/lib/affected.sh <base-rev> <head-rev>
#   scripts/lib/affected.sh --all
#   scripts/lib/affected.sh --self-test
#
# Output, the form $GITHUB_OUTPUT reads:
#   all        true when the change reaches every package
#   packages   the reached packages, space-separated, in workspace order
#   rust       true when any package is reached
#   runs       the reached packages whose code changed, not only comments
#              (scripts/lib/comment-only.sh); the lanes that run code read it
#   viewer     true when ferroehr-viewer's code is reached
#   server     true when the code of a package other than the viewer is reached
#   cargo_args the package arguments of the server lanes, from `runs` (viewer excluded):
#              `--workspace --exclude ferroehr-viewer`, or `-p a@1.0 -p b@1.0 ...`
#   all_args   the package arguments of the whole-workspace lanes (clippy,
#              rustdoc): `--workspace`, or `-p a@1.0 -p b@1.0 ...`
# Each package is named by its package ID spec `<name>@<version>` (`cargo help
# pkgid`), so a member whose name a registry package in the lockfile shares
# stays unambiguous (#7089).
#
# A changed path seeds packages three ways:
#   * under a member's directory: that member, and every member whose Rust
#     source names that directory in a string literal (it reads the files);
#     The CDR's served OpenAPI document also seeds the viewer, whose calls its
#     suite holds to it;
#   * elsewhere: every member whose Rust source names the path, or a directory
#     above it, in a string literal (`"corpus"`, `/../../website/book/src/`,
#     `"docs/{name}.md"`); a path no Rust source names reaches nothing, so a
#     book page reaches only the tests that read that page (#7929);
#   * the build inputs (the toolchain, .cargo/, .config/, the lint and format
#     configurations, cargo-deny's, an orphan under app/, crates/ or tools/,
#     .github/ and the shared scripts under scripts/lib/) reach everything,
#     and so do a third-party line of the root manifest or the lockfile.
# A seed reaches its normal and build dependants transitively, and their
# dev-dependants (cargo metadata, https://doc.rust-lang.org/cargo/commands/cargo-metadata.html).
set -euo pipefail
cd "$(dirname "$0")/../.."

readonly VIEWER=ferroehr-viewer

die() {
  echo "affected: $*" >&2
  exit 1
}

has() {
  local list="$1" word="$2"
  case " $list " in *" $word "*) return 0 ;; *) return 1 ;; esac
}

# {members: [{name, version, dir}], lib: [[from, to]], dev: [[from, to]]}: `to`
# depends on `from` as a normal or build dependency, or as a dev-dependency.
graph() {
  local metadata
  metadata="$(cargo metadata --no-deps --format-version 1 --locked)" || die "cargo metadata failed"
  jq -c '
    .workspace_root as $root
    | [.packages[] | {name, version, dir: (.manifest_path | ltrimstr($root + "/") | rtrimstr("/Cargo.toml"))}] as $members
    | [.packages[] as $p | $p.dependencies[] | select(.path != null)
        | (.path | ltrimstr($root + "/")) as $dir
        | ($members[] | select(.dir == $dir) | .name) as $from
        | {kind: (.kind // "normal"), edge: [$from, $p.name]}] as $deps
    | {members: $members,
       lib: ([$deps[] | select(.kind != "dev") | .edge] | unique),
       dev: ([$deps[] | select(.kind == "dev") | .edge] | unique)}
  ' <<<"$metadata"
}

# The members owning the Rust source files on stdin, space-separated.
members_of() {
  local graph="$1"
  jq -rR --argjson g "$graph" -s '
    split("\n") | map(select(length > 0)) as $files
    | [$g.members[] | select(.dir as $d | $files | any(startswith($d + "/"))) | .name] | join(" ")
  '
}

# The members whose Rust sources name $2, a member's directory, in a string
# literal, space-separated.
readers() {
  local graph="$1" name="$2" leaf files
  leaf="${name##*/}"
  files="$(git grep -l -F -e "\"$name/" -e "/$name/" -e "\"$name\"" -e "/$name\"" -e "\"../$leaf" \
    -- 'app/*.rs' 'crates/*.rs' 'tools/*.rs' || true)"
  [[ -n "$files" ]] || return 0
  members_of "$graph" <<<"$files"
}

# The members whose Rust sources name one of the paths on stdin, each outside
# every member, in a string literal, space-separated. A literal names a path
# when, from the path's top-level name on and cut at a format placeholder `{`
# or a line continuation, it is the path, a directory above it, or (cut) a
# prefix of it. A literal followed by a colon is a key (`"website": ...`).
path_readers() {
  local graph="$1" paths top esc lits="" files
  paths="$(cat)"
  while IFS= read -r top; do
    [[ -n "$top" ]] || continue
    esc="${top//./\\.}"
    lits+="$(git grep -o -E -e "[\"/]$esc(/[^\"]*)?(\"[[:space:]]*:?|\\\\\$)" \
      -- 'app/*.rs' 'crates/*.rs' 'tools/*.rs' || true)"$'\n'
  done < <(awk -F/ '{ print $1 }' <<<"$paths" | sort -u)
  files="$(awk '
    NR == FNR { if (length($0)) paths[++n] = $0; next }
    {
      i = index($0, ":"); file = substr($0, 1, i - 1); lit = substr($0, i + 2)
      if (lit ~ /"[[:space:]]*:$/) next
      cut = 0
      if (lit ~ /\\$/) { lit = substr(lit, 1, length(lit) - 1); cut = 1 }
      else sub(/"[[:space:]]*$/, "", lit)
      c = index(lit, "{")
      if (c > 0) { lit = substr(lit, 1, c - 1); cut = 1 }
      for (k = 1; k <= n; k++) {
        p = paths[k]
        if (p == lit || index(p, lit "/") == 1 || ((cut || lit ~ /\/$/) && index(p, lit) == 1)) {
          print file
          break
        }
      }
    }
  ' <(printf '%s\n' "$paths") <(printf '%s' "$lits") | sort -u)"
  [[ -n "$files" ]] || return 0
  members_of "$graph" <<<"$files"
}

# The member owning a path, or nothing.
owner() {
  local path="$1"
  jq -rn --argjson g "$graph" --arg path "$path" \
    '[$g.members[] | select(.dir as $d | $path | startswith($d + "/")) | .name][0] // ""'
}

# Every lockfile entry as `"name" "version" [source]`, sorted.
lock_entries() {
  awk '/^\[\[package\]\]/ { if (n != "") print n, v, s; n = v = s = "" }
       /^name = / { n = $3 } /^version = / { v = $3 } /^source = / { s = $3 }
       END { if (n != "") print n, v, s }' | sort
}
manifest_diff() { git diff -U0 "$base" "$head" -- Cargo.toml; }
lock_at() { local side="$1"; if [[ "$side" = old ]]; then git show "$base:Cargo.lock"; else git show "$head:Cargo.lock"; fi; }

# The members a root-manifest change reaches, or ALL: a changed line that is a
# member's own `[workspace.dependencies]` path entry reaches that member, any
# other line everything.
manifest_effect() {
  local members line name names=""
  members="$(jq -r '[.members[].name] | join(" ")' <<<"$graph")"
  while IFS= read -r line; do
    case "$line" in
      '+++ '* | '--- '*) continue ;;
      '+'* | '-'*) line="${line#?}" ;;
      *) continue ;;
    esac
    name="${line%% = \{ path = \"*}"
    if [[ "$name" = "$line" ]] || ! has "$members" "$name"; then
      echo ALL
      return
    fi
    names+=" $name"
  done < <(manifest_diff)
  echo "$names"
}

# The members a lockfile change reaches, or ALL: a moved entry with no source
# is a member's version, one with a source a third-party crate.
lock_effect() {
  local members old new name version source names=""
  members="$(jq -r '[.members[].name] | join(" ")' <<<"$graph")"
  old="$(lock_at old | lock_entries)" || { echo ALL; return; }
  new="$(lock_at new | lock_entries)" || { echo ALL; return; }
  while read -r name version source; do
    [[ -n "$name" ]] || continue
    name="${name//\"/}"
    if [[ -n "$source" || -z "$version" ]] || ! has "$members" "$name"; then
      echo ALL
      return
    fi
    names+=" $name"
  done < <(comm -3 <(printf '%s\n' "$old") <(printf '%s\n' "$new"))
  echo "$names"
}

# The seeds of the changed paths on stdin, or ALL.
seeds_of() {
  local paths path top member effect seeds="" seen=" " outside=""
  paths="$(cat)"
  while IFS= read -r path; do
    [[ -n "$path" ]] || continue
    case "$path" in
      Cargo.toml) effect="$(manifest_effect)" ;;
      Cargo.lock) effect="$(lock_effect)" ;;
      rust-toolchain.toml | clippy.toml | rustfmt.toml | deny.toml | .cargo/* | .config/* | .github/* | scripts/lib/*)
        effect=ALL
        ;;
      # The viewer's suite holds every call of the viewer to this document (#8140).
      app/ferroehr-rest/tests/it/snapshots/served-openapi.json) effect="ferroehr-rest $VIEWER" ;;
      app/* | crates/* | tools/*)
        member="$(owner "$path")"
        if [[ -z "$member" ]]; then
          effect=ALL
        else
          top="$(jq -r --arg n "$member" '.members[] | select(.name == $n) | .dir' <<<"$graph")"
          effect="$member"
          if ! has "$seen" "$top"; then
            seen+="$top "
            effect+=" $(readers "$graph" "$top")"
          fi
        fi
        ;;
      *)
        outside+="$path"$'\n'
        effect=""
        ;;
    esac
    if [[ "$effect" = ALL ]]; then
      echo "affected: $path reaches every package" >&2
      echo ALL
      return
    fi
    seeds+=" $effect"
  done <<<"$paths"
  [[ -z "$outside" ]] || seeds+=" $(path_readers "$graph" <<<"$outside")"
  echo "$seeds"
}

# The members the seeds reach, in workspace order.
reach() {
  local seeds="$1"
  jq -rn --argjson g "$graph" --arg seeds "$seeds" '
    def hop($edges; $set): [$edges[] | select(.[0] as $f | $set | any(. == $f)) | .[1]];
    ($seeds | split(" ") | map(select(length > 0)) | unique) as $start
    | {set: $start, grew: true}
    | until(.grew | not;
        .set as $s
        | ($s + hop($g.lib; $s) | unique) as $next
        | {set: $next, grew: (($next | length) > ($s | length))})
    | (.set + hop($g.dev; .set) | unique) as $s
    | [$g.members[].name | select(. as $n | $s | any(. == $n))]
    | join(" ")
  '
}

# emit ALL PACKAGES [RUNS]: RUNS (default PACKAGES) are the packages whose
# code changed, not only their comments; the lanes that run code read them.
emit() {
  local all="$1" packages="$2" runs="${3-$2}" p args=""
  echo "all=$all"
  echo "packages=$packages"
  echo "runs=$runs"
  if [[ -n "$packages" ]]; then echo "rust=true"; else echo "rust=false"; fi
  if has "$runs" "$VIEWER"; then echo "viewer=true"; else echo "viewer=false"; fi
  local every=""
  if [[ "$all" = true ]]; then
    args="--workspace --exclude $VIEWER"
    every="--workspace"
  else
    for p in $packages; do
      every+="${every:+ }-p $(spec_of "$p")"
    done
    for p in $runs; do
      [[ "$p" = "$VIEWER" ]] || args+="${args:+ }-p $(spec_of "$p")"
    done
  fi
  if [[ -n "$args" ]]; then echo "server=true"; else echo "server=false"; fi
  echo "cargo_args=$args"
  echo "all_args=$every"
}

# The package ID spec of member $1: `<name>@<version>`.
spec_of() {
  local member="$1"
  jq -r --arg name "$member" '.members[] | select(.name == $name) | "\(.name)@\(.version)"' <<<"$graph"
}

everything() {
  emit true "$(jq -r '[.members[].name] | join(" ")' <<<"$graph")"
}

self_test() {
  local failures=0 got
  check() {
    local label="$1" paths="$2" want="$3" w
    got="$(printf '%s\n' "$paths" | seeds_of 2>/dev/null)"
    [[ "$got" = ALL ]] || got="$(reach "$got")"
    for w in $want; do
      case "$w" in
        ALL) [[ "$got" = ALL ]] && continue ;;
        NONE) [[ -z "$got" ]] && continue ;;
        +*) [[ "$got" != ALL ]] && has "$got" "${w#+}" && continue ;;
        -*) [[ "$got" != ALL ]] && ! has "$got" "${w#-}" && continue ;;
        *) ;;
      esac
      echo "self-test: $label: expected $w, got '$got'" >&2
      failures=$((failures + 1))
    done
  }
  local diff_text="" lock_old="" lock_new="" q='"'
  manifest_diff() { printf '%s\n' "$diff_text"; }
  lock_at() { local side="$1"; if [[ "$side" = old ]]; then printf '%s\n' "$lock_old"; else printf '%s\n' "$lock_new"; fi; }
  check "a generated crate reaches the server and its dependants" "crates/openehr-rm/src/lib.rs" \
    "+openehr-rm +ferroehr +ferroehr-rest +ferroehr-server -openehr-base"
  check "the viewer reaches the viewer alone of the apps" "app/ferroehr-viewer/src/lib.rs" \
    "+ferroehr-viewer -ferroehr -ferroehr-rest -openehr-rm"
  check "a server source does not reach the spec crates" "app/ferroehr-rest/src/lib.rs" \
    "+ferroehr-rest +ferroehr-server -openehr-rm -ferroehr-viewer"
  check "the corpus reaches the crates that read it" "corpus/README.md" "+ferroehr-rest +openehr-its"
  check "a changelog fragment reaches nothing" "changelog.d/6519-x.changed.md" "NONE"
  check "another workflow reaches everything" ".github/workflows/docs.yml" "ALL"
  check "a composite action reaches everything" ".github/actions/sccache/action.yml" "ALL"
  check "a shared script reaches everything" "scripts/lib/changed-paths.sh" "ALL"
  check "a viewer-only change with its book screenshots reaches the viewer alone" \
    "$(printf '%s\n' app/ferroehr-viewer/resources/js/pages/Record/Tags.tsx app/ferroehr-viewer/src/routes.rs \
      changelog.d/7834-x.added.md website/book/src/viewer/img/record-tags.png website/book/src/viewer/patients.md)" \
    "+ferroehr-viewer -ferroehr -ferroehr-rest -ferroehr-server -openehr-its"
  check "a book page no test reads reaches nothing" "website/book/src/viewer/patients.md" "NONE"
  check "a book page a test reads reaches that test's package" "website/book/src/reference/cli.md" \
    "+ferroehr-server -ferroehr-viewer -openehr-rm"
  check "a CDR crate reaches the server, not the viewer" "app/ferroehr/src/lib.rs" \
    "+ferroehr +ferroehr-rest +ferroehr-server -ferroehr-viewer"
  check "the served OpenAPI document reaches the viewer that asks for its routes" \
    "app/ferroehr-rest/tests/it/snapshots/served-openapi.json" "+ferroehr-rest +ferroehr-server +ferroehr-viewer -openehr-rm"
  check "a mixed change reaches the union" "$(printf '%s\n' app/ferroehr-viewer/src/routes.rs app/ferroehr-rest/src/lib.rs)" \
    "+ferroehr-viewer +ferroehr-rest +ferroehr-server -openehr-rm"
  check "the CI recipe reaches everything" ".github/workflows/ci.yml" "ALL"
  check "the toolchain reaches everything" "rust-toolchain.toml" "ALL"
  check "an orphan under crates/ reaches everything" "crates/no-such-member/x.rs" "ALL"
  check "a long list opening with a build input reaches everything" \
    "$(printf 'rust-toolchain.toml\n'; seq -f 'corpus/p/%g.json' 1 5000)" "ALL"
  diff_text="+openehr-rm = { path = ${q}crates/openehr-rm${q}, version = ${q}9.9.9${q} }"
  check "a member's manifest entry reaches that member" "Cargo.toml" "+openehr-rm +ferroehr -openehr-base"
  diff_text="+serde = { version = ${q}8.8.9${q} }"
  check "a third-party manifest line reaches everything" "Cargo.toml" "ALL"
  lock_old="[[package]]
name = ${q}openehr-rm${q}
version = ${q}9.9.8${q}
[[package]]
name = ${q}serde${q}
version = ${q}8.8.8${q}
source = ${q}registry+https://github.com/rust-lang/crates.io-index${q}"
  lock_new="${lock_old/9.9.8/9.9.9}"
  check "a member's lock move reaches that member" "Cargo.lock" "+openehr-rm -openehr-base"
  lock_new="${lock_old/8.8.8/8.8.9}"
  check "a third-party lock move reaches everything" "Cargo.lock" "ALL"
  # Every member's argument names it alone in the lockfile, a member that
  # shares its name with a registry package included (#7089).
  local spec
  while IFS= read -r spec; do
    if [[ "$spec" != *@* ]] || ! cargo pkgid --locked "$spec" >/dev/null 2>&1; then
      echo "self-test: the argument $spec does not name one package" >&2
      failures=$((failures + 1))
    fi
  done < <(emit false "$(jq -r '[.members[].name] | join(" ")' <<<"$graph")" | sed -n 's/^all_args=//p' | tr ' ' '\n' | grep -v '^-p$')
  # Every member is reachable from its own directory, so none is unmapped.
  local name dir
  while IFS=$'\t' read -r name dir; do
    got="$(reach "$(printf '%s\n' "$dir/src/lib.rs" | seeds_of 2>/dev/null)")"
    has "$got" "$name" || { echo "self-test: member $name is not reached from $dir" >&2; failures=$((failures + 1)); }
  done < <(jq -r '.members[] | [.name, .dir] | @tsv' <<<"$graph")
  [[ "$failures" -eq 0 ]] || die "self-test: $failures failure(s)"
  echo "affected: self-test OK"
}

command -v jq >/dev/null 2>&1 || die "jq is not installed"
graph="$(graph)"
case "${1:-}" in
  --self-test) self_test ;;
  --all) everything ;;
  "") echo "usage: $0 <base-rev> <head-rev> | --all | --self-test" >&2; exit 2 ;;
  *)
    base="$1"
    head="${2:?usage: $0 <base-rev> <head-rev>}"
    paths="$(bash scripts/lib/changed-paths.sh "$base" "$head")"
    seeds="$(seeds_of <<<"$paths")"
    if [[ "$seeds" = ALL ]]; then
      everything
    else
      exec_seeds="$(bash scripts/lib/comment-only.sh "$base" "$head" <<<"$paths" | seeds_of)"
      emit false "$(reach "$seeds")" "$(reach "$exec_seeds")"
    fi
    ;;
esac
