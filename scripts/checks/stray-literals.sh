#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Stray-literal guard: a string a reader sees belongs in a catalog under
# locales/, never in the code (no specification governs this: our own
# design).
#
# It reads the hand-written .rs files under each ROOT, up to the file's
# `#[cfg(test)]` module, and reports every string literal that reads as
# words a reader sees. A file reached only through a `#[cfg(test)]` module
# declaration, `#[path]` included, is test code and is passed over with
# every module it declares in turn; the declarations are read from every
# .rs file of the crate that holds a file read (the Rust Reference,
# Modules, "Module Source Filenames" and "The path attribute"):
#
#   1. the value of an attribute a reader sees or hears (`aria-label`,
#      `title`, `placeholder`, `alt`, `data-label`, `aria-description`,
#      `aria-roledescription`, `aria-valuetext`, `label`) holding a letter;
#   2. a text node of a `view!`: a literal between two tags (`>"Close"<`)
#      or alone on its line, holding a letter;
#   3. any other literal holding words: an upper-case letter, or a space
#      next to a letter, outside its `{}` placeables, and not a class list.
#
# A single lower-case word in code (`=> "fatal"`) reads as a key and is
# passed over, so a word drawn that way is review's to catch. Lines that
# speak to a developer are passed over: `expect(`, log macros,
# `write!(f`, `f.write_str(`, `debug_struct(`, `.field(`, a lint's `reason`, assertions and
# attributes. A literal the check reads wrong is allowed by a line of the
# allow file, and a file the check does not cover is skipped there:
#
#   allow <perl regex matched against the literal's text>   # the reason
#   skip <path or directory prefix, from the repository root> # the reason
#
# The baseline file holds `<count> <path>` lines for a tree whose strings
# are still moving to the catalogs: a file may hold up to its count and no
# more, and a file not named may hold none. A file below its count passes
# with a one-line note, so a pull request that moves strings to the catalogs
# touches no baseline and conflicts with no other one; the scheduled
# ratchet-tighten workflow runs --update on main and opens the one pull
# request that lowers the counts (#4554). With --update the script lowers
# each count to what it finds and removes a file that holds none. It never
# raises a count and never adds a file: a rise that has to stay is a hand
# edit of the baseline in a change that says why.
#
# Usage:
#   scripts/checks/stray-literals.sh [--update] [ROOT...]  # no ROOT: the viewer, as CI runs it
#   scripts/checks/stray-literals.sh --files <f.rs>...     # named files
#   scripts/checks/stray-literals.sh --self-test           # prove the guard catches
#
# A named file is read from the repository root, else from the caller's
# directory, so a path relative to either works.
#
# The allow file is scripts/checks/stray-literals.allow and the baseline
# scripts/checks/stray-literals.baseline, both optional.
#
# Exit 0 = clean, 1 = a stray literal (listed as file:line: literal), 2 =
# a usage error.
set -Eeuo pipefail

caller="$PWD"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

# The tree the CI job reads when no ROOT is named.
readonly DEFAULT_ROOT=app/ferroehr-viewer/src

# Runs a copy of this guard in a miniature project and asserts its verdicts.
self_test() {
  local self work project answer status
  self="$root/scripts/checks/stray-literals.sh"
  work="$(mktemp -d)"
  # shellcheck disable=SC2064 # expand now: the path is fixed and the trap runs after this function returns
  trap "rm -rf '$work'" EXIT
  project="$work/project"
  answer="$work/answer"
  mkdir -p "$project/scripts/checks" "$project/src"
  cp "$self" "$project/scripts/checks/stray-literals.sh"

  fail() {
    echo "stray-literals: SELF-TEST FAILED: $1" >&2
    exit 1
  }
  # Writes a Rust file at src/$1 holding $2 literals a reader sees, beside a
  # key the guard passes over.
  literals() {
    local file="$1" count="$2"
    awk -v n="$count" 'BEGIN {
      print "pub fn level() -> String {"
      print "    \"fatal\".to_owned()"
      print "}"
      for (i = 1; i <= n; i++) printf "pub fn text%d() -> String {\n    let s = \"Words number %d\";\n    s.to_owned()\n}\n", i, i
    }' >"$project/src/$file"
  }
  run() {
    status=0
    bash "$project/scripts/checks/stray-literals.sh" "$@" >"$answer" 2>&1 || status=$?
    printf '%s\n' "$status"
  }
  baseline_of() {
    local file="$1"
    awk -v f="src/$file" '$2 == f { print $1 }' "$project/scripts/checks/stray-literals.baseline"
  }
  write_baseline() {
    local rows="$1"
    {
      printf '# The miniature baseline.\n'
      if [[ -n "$rows" ]]; then printf '%s\n' "$rows"; fi
    } >"$project/scripts/checks/stray-literals.baseline"
  }

  printf 'allow ^Cadasto B\\.V\\.$   # the maker legal name\n' >"$project/scripts/checks/stray-literals.allow"
  literals held.rs 2
  literals clean.rs 0
  printf 'pub fn maker() -> String {\n    let s = "Cadasto B.V.";\n    s.to_owned()\n}\n' >"$project/src/maker.rs"
  write_baseline "2 src/held.rs"

  [[ "$(run src)" == 0 ]] || fail "a tree within its baseline was refused: $(cat "$answer")"
  grep -q 'note:' "$answer" && fail "a tree at its baseline was noted as a fall: $(cat "$answer")"

  # A new literal in a file the baseline does not name fails and is named,
  # and --update never adds the file.
  literals clean.rs 1
  [[ "$(run src)" == 1 ]] || fail "a new literal passed"
  grep -qF 'src/clean.rs:5: "Words number 1"' "$answer" || fail "a new literal was not named: $(cat "$answer")"
  [[ "$(run --update src)" == 1 ]] || fail "--update passed a new literal"
  [[ -z "$(baseline_of clean.rs)" ]] || fail "--update added a file to the baseline"
  [[ "$(run --files src/clean.rs)" == 1 ]] || fail "--files passed a new literal"
  grep -qF 'src/clean.rs:5: "Words number 1"' "$answer" || fail "--files did not name the literal: $(cat "$answer")"
  [[ "$(run --files src/held.rs src/maker.rs)" == 0 ]] || fail "--files refused files within the baseline: $(cat "$answer")"
  [[ "$(run --update --files src/held.rs)" == 2 ]] || fail "--update took named files"
  literals clean.rs 0

  # A rise in a listed file fails, and --update never raises its count.
  literals held.rs 3
  [[ "$(run src)" == 1 ]] || fail "a rise past the baseline passed"
  grep -qF 'src/held.rs holds 3 stray literal(s), 2 allowed' "$answer" || fail "a rise was not named: $(cat "$answer")"
  [[ "$(run --update src)" == 1 ]] || fail "--update passed a rise"
  [[ "$(baseline_of held.rs)" == 2 ]] || fail "--update raised the count to $(baseline_of held.rs)"

  # A fall passes with the note and leaves the baseline, and --update lowers
  # the count, then removes the file that holds none.
  literals held.rs 1
  [[ "$(run src)" == 0 ]] || fail "a fall was refused: $(cat "$answer")"
  grep -qF 'note: 1 file(s) hold fewer than' "$answer" || fail "a fall was not noted: $(cat "$answer")"
  [[ "$(baseline_of held.rs)" == 2 ]] || fail "a check changed the baseline"
  [[ "$(run --update src)" == 0 ]] || fail "--update refused a fall: $(cat "$answer")"
  [[ "$(baseline_of held.rs)" == 1 ]] || fail "--update did not lower the count to 1"
  literals held.rs 0
  [[ "$(run --update src)" == 0 ]] || fail "--update refused a file that holds none: $(cat "$answer")"
  [[ -z "$(baseline_of held.rs)" ]] || fail "--update kept a file that holds none"
  [[ "$(run src)" == 0 ]] || fail "the emptied baseline was refused: $(cat "$answer")"

  # The allow line exempts its literal, and without it the literal fails.
  : >"$project/scripts/checks/stray-literals.allow"
  [[ "$(run src)" == 1 ]] || fail "the maker literal passed with no allow line"
  grep -qF 'src/maker.rs:2: "Cadasto B.V."' "$answer" || fail "the literal was not named: $(cat "$answer")"

  # The committed allow file passes a configuration refusal that opens with
  # the key it names, bare or as key = value, and still refuses words.
  cp "$root/scripts/checks/stray-literals.allow" "$project/scripts/checks/stray-literals.allow"
  printf 'pub fn refusals() -> [String; 2] {\n    [\n        format!("auth.oidc.issuer is required: {}", 1),\n        format!("auth.oidc.enabled = true requires: {}", 2),\n    ]\n}\n' >"$project/src/refusal.rs"
  [[ "$(run --files src/refusal.rs)" == 0 ]] || fail "a configuration refusal naming its key was refused: $(cat "$answer")"
  printf 'pub fn text() -> String {\n    let s = "auth = on requires";\n    s.to_owned()\n}\n' >"$project/src/refusal.rs"
  [[ "$(run --files src/refusal.rs)" == 1 ]] || fail "words without a dotted key passed as a configuration refusal"

  # A file reached only through a `#[cfg(test)]` module declaration, by
  # `#[path]` or by name, is test code with every module it declares, read
  # as a tree or named; declared without the gate, it is read.
  rm "$project/src/refusal.rs"
  printf 'pub fn level() -> u8 {\n    1\n}\n\n#[cfg(test)]\n#[path = "settings_tests.rs"]\nmod tests;\n' >"$project/src/settings.rs"
  printf 'mod nested;\n\nfn words() -> String {\n    let s = "Words in a test";\n    s.to_owned()\n}\n' >"$project/src/settings_tests.rs"
  literals nested.rs 1
  mkdir -p "$project/src/store"
  printf '#[cfg(test)]\n// The unit tests.\npub(crate) mod tests;\n' >"$project/src/store.rs"
  literals store/tests.rs 1
  [[ "$(run src)" == 0 ]] || fail "a test module reached through #[cfg(test)] was read: $(cat "$answer")"
  [[ "$(run --files src/settings_tests.rs src/nested.rs src/store/tests.rs)" == 0 ]] || fail "a named test module was read: $(cat "$answer")"
  printf 'pub fn level() -> u8 {\n    1\n}\n\n#[path = "settings_tests.rs"]\nmod tests;\n' >"$project/src/settings.rs"
  [[ "$(run src)" == 1 ]] || fail "a module declared without #[cfg(test)] passed as test code"
  grep -qF 'src/settings_tests.rs:4: "Words in a test"' "$answer" || fail "the ungated module was not read: $(cat "$answer")"
  grep -qF 'src/nested.rs:5: "Words number 1"' "$answer" || fail "the ungated module's own module was not read: $(cat "$answer")"
  grep -q 'src/store/tests.rs' "$answer" && fail "the gated module by name was read: $(cat "$answer")"

  echo "stray-literals: self-test OK (a new literal, a rise, a fall with its note, --update lowering and never raising, an allow line, named files, the configuration refusals the allow file passes and the test modules a #[cfg(test)] declaration reaches, #[path] included)."
}

if [[ "${1:-}" = "--self-test" ]]; then
  self_test
  exit 0
fi

update=0
if [[ "${1:-}" = "--update" ]]; then
  update=1
  shift
fi
named=0
if [[ "${1:-}" = "--files" ]]; then
  named=1
  shift
fi
case "${1:-}" in
  -*)
    echo "usage: scripts/checks/stray-literals.sh [--update] [ROOT...] | --files <f.rs>... | --self-test" >&2
    exit 2
    ;;
  *) ;;
esac
if [[ "$named" -eq 1 && "$update" -eq 1 ]]; then
  echo "stray-literals: --update measures whole trees and takes no --files" >&2
  exit 2
fi

allow="scripts/checks/stray-literals.allow"
baseline="scripts/checks/stray-literals.baseline"

files=()
if [[ "$named" -eq 1 ]]; then
  scope="the named files"
  for file in "$@"; do
    [[ "$file" == *.rs ]] || continue
    if [[ ! -f "$file" && -f "$caller/$file" ]]; then
      file="$caller/$file"
    fi
    [[ -f "$file" ]] || continue
    files+=("${file#"$root"/}")
  done
else
  if [[ "$#" -eq 0 ]]; then
    set -- "$DEFAULT_ROOT"
  fi
  for dir in "$@"; do
    if [[ ! -d "$dir" ]]; then
      echo "stray-literals: $dir is no directory" >&2
      exit 2
    fi
  done
  scope="$*"
  while IFS= read -r file; do
    files+=("$file")
  done < <(find "$@" -type f -name '*.rs' | LC_ALL=C sort)
fi
if [[ "${#files[@]}" -eq 0 ]]; then
  echo "stray-literals: no .rs file in $scope"
  exit 0
fi

# Sets `normalized` to `path` with every `.` and `name/..` segment folded
# away.
normal() {
  local path="$1"
  local part
  local -a out=() parts=()
  IFS='/' read -r -a parts <<<"$path"
  for part in "${parts[@]}"; do
    case "$part" in
      . | '') ;;
      ..) ((${#out[@]})) && unset 'out[${#out[@]}-1]' ;;
      *) out+=("$part") ;;
    esac
  done
  local IFS='/'
  normalized="${path%%[^/]*}${out[*]}"
}

# Prints the directory of the crate that holds `file`: its nearest ancestor
# with a Cargo.toml, else the repository root.
crate_of() {
  local file="$1"
  local dir="${file%/*}"
  [[ "$dir" == "$file" ]] && dir="."
  while [[ "$dir" != "." && "$dir" != "/" && ! -f "$dir/Cargo.toml" ]]; do
    case "$dir" in
      */*) dir="${dir%/*}" ;;
      *) dir="." ;;
    esac
  done
  printf '%s\n' "$dir"
}

# Sets `target` to the file the module `name` declared in `declarer` loads,
# `path` being its `#[path]` value or `-`, and `owned` to 1 when that file
# resolves its own modules beside it as a mod.rs file does. `beside` is 1
# when `declarer` itself does.
resolve() {
  local declarer="$1" beside="$2" name="$3" path="$4" base stem dir
  base="${declarer%/*}"
  [[ "$base" == "$declarer" ]] && base="."
  stem="${declarer##*/}"
  stem="${stem%.rs}"
  if [[ "$path" != "-" ]]; then
    target="$base/$path"
    owned=1
  else
    case "$beside:$stem" in
      1:* | *:main | *:mod | *:lib) dir="$base" ;;
      *) dir="$base/$stem" ;;
    esac
    if [[ -f "$dir/$name/mod.rs" ]]; then
      target="$dir/$name/mod.rs"
    else
      target="$dir/$name.rs"
    fi
    owned=0
  fi
  normal "$target"
  target="$normalized"
}

# Prints the files reached only as test code: the target of every
# `#[cfg(test)]` module declaration in the crates of the files read, and
# every module those files declare in turn, one normalized path per line.
test_files() {
  local -A crates=() children=() testing=()
  local -a sources=() queue=()
  local file crate declarer gated name path entry beside target owned head=0
  for file in "$@"; do
    crates[$(crate_of "$file")]=1
  done
  for crate in $(printf '%s\n' "${!crates[@]}" | LC_ALL=C sort); do
    while IFS= read -r file; do
      sources+=("$file")
    done < <(find "$crate" \( -name target -o -name .git -o -name .claude -o -name node_modules \) -prune \
      -o -type f -name '*.rs' -print | LC_ALL=C sort)
  done
  [[ "${#sources[@]}" -gt 0 ]] || return 0
  # NOTE: an attribute applies to the next item only, so a line that is neither an attribute, a comment nor blank clears what is pending.
  while IFS=$'\t' read -r declarer gated name path; do
    normal "$declarer"
    declarer="$normalized"
    children[$declarer]+="$name"$'\t'"$path"$'\n'
    if [[ "$gated" == 1 ]]; then
      resolve "$declarer" 0 "$name" "$path"
      queue+=("$target"$'\t'"$owned")
    fi
  done < <(awk '
    FNR == 1 { gated = 0; path = "-" }
    /^#\[cfg\(test\)\][ \t]*$/ { gated = 1; next }
    /^#\[path[ \t]*=[ \t]*"[^"]+"\][ \t]*$/ {
      path = $0
      sub(/^#\[path[ \t]*=[ \t]*"/, "", path)
      sub(/"\][ \t]*$/, "", path)
      next
    }
    /^#!?\[/ || /^[ \t]*(\/\/.*)?$/ { next }
    /^(pub(\([a-z:_ ]+\))?[ \t]+)?mod[ \t]+[A-Za-z_][A-Za-z0-9_]*[ \t]*;[ \t]*$/ {
      name = $0
      sub(/^(pub(\([a-z:_ ]+\))?[ \t]+)?mod[ \t]+/, "", name)
      sub(/[ \t]*;[ \t]*$/, "", name)
      printf "%s\t%d\t%s\t%s\n", FILENAME, gated, name, path
    }
    { gated = 0; path = "-" }
  ' "${sources[@]}")
  while ((head < ${#queue[@]})); do
    file="${queue[head]%$'\t'*}"
    beside="${queue[head]##*$'\t'}"
    head=$((head + 1))
    [[ -z "${testing[$file]:-}" ]] || continue
    testing[$file]=1
    while IFS=$'\t' read -r name path; do
      [[ -n "$name" ]] || continue
      resolve "$file" "$beside" "$name" "$path"
      queue+=("$target"$'\t'"$owned")
    done <<<"${children[$file]:-}"
  done
  [[ "${#testing[@]}" -gt 0 ]] || return 0
  printf '%s\n' "${!testing[@]}" | LC_ALL=C sort
}

tests="$(test_files "${files[@]}")"
read_files=()
for file in "${files[@]}"; do
  normal "$file"
  read_files+=("$normalized")
done
files=("${read_files[@]}")
echo "stray-literals: reading ${#files[@]} .rs files in $scope."

found="$(
  TESTLIST="$tests" awk -v allowfile="$allow" '
    function wordy(t,    bare, n, i, toks, plain) {
      bare = t
      gsub(/\{[^{}]*\}/, "", bare)
      if (bare !~ /[A-Za-z]/) return 0
      n = split(bare, toks, /[ \t]+/)
      plain = 1
      for (i = 1; i <= n; i++) if (toks[i] != "" && toks[i] !~ /^fui-[a-z0-9-]+$/) plain = 0
      if (plain) return 0
      if (bare ~ /[A-Z]/) return 1
      if (bare ~ /[A-Za-z][ \t]/ || bare ~ /[ \t][A-Za-z]/) return 1
      return 0
    }
    function classes(t,    n, i, toks) {
      n = split(t, toks, /[ \t]+/)
      for (i = 1; i <= n; i++) if (toks[i] != "" && toks[i] !~ /^fui-[a-z0-9-]+$/) return 0
      return 1
    }
    BEGIN {
      nallow = 0
      nskip = 0
      while ((getline line < allowfile) > 0) {
        sub(/[ \t]+#.*$/, "", line)
        if (line ~ /^[ \t]*(#|$)/) continue
        if (line ~ /^allow[ \t]+/) {
          sub(/^allow[ \t]+/, "", line)
          sub(/[ \t]+$/, "", line)
          allow[++nallow] = line
        } else if (line ~ /^skip[ \t]+/) {
          sub(/^skip[ \t]+/, "", line)
          sub(/[ \t]+$/, "", line)
          skip[++nskip] = line
        } else {
          print "stray-literals: " allowfile ": unreadable line: " line > "/dev/stderr"
          exit 2
        }
      }
      ntest = split(ENVIRON["TESTLIST"], testing, "\n")
      for (i = 1; i <= ntest; i++) if (testing[i] != "") test[testing[i]] = 1
      visible = "(^|[^A-Za-z-])(aria-label|title|placeholder|alt|data-label|aria-description|aria-roledescription|aria-valuetext|label)[ \t]*=[ \t]*$"
    }
    FNR == 1 {
      off = 0
      for (i = 1; i <= nskip; i++) if (index(FILENAME, skip[i]) == 1) off = 1
      if ($0 ~ /@generated/) off = 1
      if (FILENAME in test) off = 1
    }
    off { next }
    /^#\[cfg\(test\)\]/ { off = 1; next }
    /^[ \t]*\/\// { next }
    /^[ \t]*#!?\[/ { next }
    /reason = "|expect\(|logging::|info!\(|warn!\(|error!\(|debug!\(|trace!\(|log!\(|write!\(f|write_str\(|debug_struct\(|\.field\(|assert|panic!\(|unreachable!\(|include_str!\(/ { next }
    {
      code = $0
      while ((s = index(code, "r#\"")) > 0) {
        rest = substr(code, s + 3)
        e = index(rest, "\"#")
        if (e == 0) { code = substr(code, 1, s - 1); break }
        code = substr(code, 1, s - 1) substr(rest, e + 2)
      }
      n = length(code)
      i = 1
      while (i <= n) {
        c = substr(code, i, 1)
        if (c == "'"'"'" && substr(code, i + 2, 1) == "'"'"'") { i += 3; continue }
        if (c != "\"") { i++; continue }
        start = i
        lit = ""
        i++
        while (i <= n) {
          c = substr(code, i, 1)
          if (c == "\\") { lit = lit substr(code, i, 2); i += 2; continue }
          if (c == "\"") break
          lit = lit c
          i++
        }
        pre = substr(code, 1, start - 1)
        after = substr(code, i + 1)
        i++
        hit = 0
        if (pre ~ visible) {
          hit = lit ~ /[A-Za-z]/
        } else if (pre ~ /[A-Za-z:-]=$/) {
          hit = 0
        } else if (pre ~ />[ \t]*$/ && after ~ /^[ \t]*</) {
          hit = lit ~ /[A-Za-z]/
        } else if (pre ~ /^[ \t]*$/ && after ~ /^[ \t]*$/) {
          hit = lit ~ /[A-Za-z]/ && !classes(lit)
        } else {
          hit = wordy(lit)
        }
        if (!hit) continue
        allowed = 0
        for (a = 1; a <= nallow; a++) if (lit ~ allow[a]) allowed = 1
        if (!allowed) print FILENAME ":" FNR ": \"" lit "\""
      }
    }
  ' ${files[@]+"${files[@]}"}
)"

counts="$(printf '%s\n' "$found" | sed -n 's/^\([^:]*\):[0-9]*:.*/\1/p' | LC_ALL=C sort | uniq -c | awk '{print $1, $2}')"

if [[ "$update" -eq 1 ]]; then
  lowered=""
  if [[ -f "$baseline" ]]; then
    lowered="$(printf '%s\n' "$counts" | awk '
      NR == FNR { if (NF == 2) have[$2] = $1; next }
      /^[[:space:]]*(#|$)/ { next }
      NF == 2 && have[$2] + 0 > 0 { print ((have[$2] + 0 < $1 + 0) ? have[$2] : $1), $2 }
    ' - "$baseline")"
  fi
  {
    printf '# %s: %s\n' "SPDX-FileCopyrightText" "Cadasto B.V."
    printf '# %s: %s\n' "SPDX-License-Identifier" "BUSL-1.1"
    echo "# The stray literals each file may still hold while its strings move to"
    echo "# the catalogs; lowered by scripts/checks/stray-literals.sh --update."
    if [[ -n "$lowered" ]]; then printf '%s\n' "$lowered"; fi
  } > "$baseline"
  echo "stray-literals: wrote $baseline"
fi

status=0
while IFS= read -r entry; do
  [[ -n "$entry" ]] || continue
  count="${entry%% *}"
  file="${entry#* }"
  allowed=0
  if [[ -f "$baseline" ]]; then
    allowed="$(awk -v f="$file" '$2 == f { print $1 }' "$baseline")"
    allowed="${allowed:-0}"
  fi
  if [[ "$count" -gt "$allowed" ]]; then
    status=1
    echo "stray-literals: $file holds $count stray literal(s), $allowed allowed:" >&2
    printf '%s\n' "$found" | awk -v f="$file:" 'index($0, f) == 1' >&2
  fi
done <<< "$counts"

fell=0
if [[ "$named" -eq 0 && -f "$baseline" ]]; then
  fell="$(printf '%s\n' "$counts" | awk '
    NR == FNR { if (NF == 2) have[$2] = $1; next }
    /^[[:space:]]*(#|$)/ { next }
    NF == 2 && $1 > have[$2] + 0 { fell++ }
    END { print fell + 0 }
  ' - "$baseline")"
fi

if [[ "$status" -ne 0 ]]; then
  echo "stray-literals: move each string into the catalog under locales/ and look it up, or allow a literal that is no reader's text in $allow with the reason." >&2
  exit 1
fi
echo "stray-literals: no stray literal in $scope"
if [[ "$fell" -gt 0 ]]; then
  echo "stray-literals: note: $fell file(s) hold fewer than $baseline allows; the scheduled ratchet-tighten workflow lowers the counts."
fi
