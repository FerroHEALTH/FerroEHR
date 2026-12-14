#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# String-built-SQL guard for every layer that builds SQL at runtime.
#
# The AQL engine builds SQL dynamically from attacker-controlled query text, so
# the one property that keeps it safe is that the SQL SHAPE comes from our own
# code and every user-supplied value arrives as a bound parameter. The OWASP SQL
# Injection Prevention Cheat Sheet names the failure mode this guard blocks:
# "Validated data is not necessarily safe to insert into SQL queries via string
# building"
# (https://cheatsheetseries.owasp.org/cheatsheets/SQL_Injection_Prevention_Cheat_Sheet.html).
#
# Five shapes fail, over the three directories that build SQL at runtime —
# `app/ferroehr/src/aql/`, `app/ferroehr/src/storage/` and
# `app/ferroehr/src/system_log/` (the ITI-81 audit retrieval, the other
# `sea-query` site):
#   1. `format!`/`write!`/`writeln!` whose literal holds a SQL keyword AND an
#      interpolation — an interpolated clause is string-built SQL by definition.
#      Each invocation is read whole, across lines (macro_literals), so a format
#      string on the line after `format!(` is seen too (#6916).
#   2. `push_str("…<SQL keyword>…")` — assembling a statement fragment by
#      fragment onto a String, the shape step 1 usually grows into.
#   3. `push_str(<runtime value>)` — a value appended to a string being built.
#      Whether that string is SQL cannot be decided by grep, so the rule is
#      strict and legitimate sites are exempted by name below.
#   4. `AssertSqlSafe(format!(…))` — the sqlx injection guard waived over an
#      interpolated string, which is the assertion being false.
#   5. `.replace("…", …)`/`.replacen("…", …)` — a marker in a text swapped for
#      a value, the same string building under another name (#6921). Each call
#      is read across lines (replace_calls); a statement whose shape varies is
#      written through `SqlText`.
#
# What this guard CANNOT see, so that nobody mistakes a green run for the whole
# property: an identifier passed to `sea_query::Alias::new` is indistinguishable
# from our own generated alias at the grep level. That half is pinned by tests
# instead — `app/ferroehr/tests/it/sql_injection.rs` asserts that every quoted
# identifier in the emitted SQL comes from the closed set, over a corpus of
# queries carrying hostile text in every user-supplied position.
#
# The ratchet (#6916). Reading each macro call whole found interpolated SQL
# literals the line-at-a-time rule 1 had missed. Their number is held in
# sql-string-building.count beside this script: with --all the guard fails when
# the violations rise above it and passes when they hold or fall. --update
# writes a lower count and never a higher one. Without --all every violation
# fails, as before.
#
# Usage: scripts/checks/sql-string-building.sh [--all | --update | --self-test | <file>...]
#   no args     → the changed files that fall inside the scanned directories
#   --all       → every tracked .rs file in those directories, held to the count
#   --update    → as --all, and writes the measured count when it is lower
#   --self-test → runs the guard over a fixture the guard flags, once with a
#   space-carrying exemption naming it and once with no exemption at all, and
#   asserts the first is accepted and the second rejected; then over a
#   `format!` whose interpolated SQL literal sits on the line after the macro,
#   which must be rejected, and the same call with nothing interpolated, which
#   must be accepted, and the interpolated call again with an exemption whose
#   needle is one line of it, which must be accepted; then the `SqlText` writes in a file
#   other than its own, which must be rejected; then a marker filled by
#   `replace` or `replacen`, on one line, across lines and from a `format!`,
#   each of which must be rejected; then --all over that one violation against a count of 1,
#   which must pass, and against a count of 0, which must fail. The exemption list is
#   read line by line, and an iteration never shown to honour a needle with a
#   space is a green light nobody has tested (reliability.md §enforcement tiers).
set -euo pipefail

if [[ "${1:-}" == "--self-test" ]]; then
  cd "$(dirname "$0")/../.."
  self_root="$(mktemp -d)"
  trap 'rm -rf "$self_root"' EXIT
  mkdir -p "$self_root/scripts" "$self_root/app/ferroehr/src/storage"
  cp -R scripts/checks scripts/lib "$self_root/scripts/"
  self_file='app/ferroehr/src/storage/self_test.rs'
  # Rule 3 flags this line: a runtime value appended to a string under
  # construction. Its exemption needle carries two spaces.
  printf '    out.push_str(&render(a, b, c));\n' > "$self_root/$self_file"
  self_guard="$self_root/scripts/checks/sql-string-building.sh"
  self_fail=0
  # <label>|<exemption list>|<expected exit: 0 accept, 1 reject>
  self_cases=(
    "a needle carrying spaces|${self_file}:out.push_str(&render(a, b, c))|0"
    "the same line with no exemption||1"
  )
  for self_case in "${self_cases[@]}"; do
    label="${self_case%%|*}"
    rest="${self_case#*|}"
    exempt="${rest%%|*}"
    want="${rest#*|}"
    awk -v repl="EXEMPT='${exempt}'" '
      /^EXEMPT=/ { print repl; skip = 1; next }
      skip && /'"'"'$/ { skip = 0; next }
      !skip { print }
    ' "$self_guard" > "$self_guard.case"
    got=0
    (cd "$self_root" && bash scripts/checks/sql-string-building.sh.case "$self_file" >/dev/null 2>&1) || got=1
    if [[ "$got" != "$want" ]]; then
      echo "::error::--self-test: ${label} — expected exit ${want}, got ${got}." >&2
      self_fail=1
    else
      echo "  self-test: ${label} → exit ${got} as expected"
    fi
  done
  # Rule 1 over an invocation split across lines (#6916).
  self_multi='app/ferroehr/src/storage/self_test_multi.rs'
  # <label>|<format string>|<expected exit>
  multi_cases=(
    "a multi-line format! with an interpolated SQL literal|\"SELECT a FROM t WHERE id = {}\"|1"
    "the same multi-line format! with nothing interpolated|\"SELECT a FROM t WHERE id = 1\"|0"
  )
  for multi_case in "${multi_cases[@]}"; do
    label="${multi_case%%|*}"
    rest="${multi_case#*|}"
    literal="${rest%%|*}"
    want="${rest#*|}"
    printf 'fn q(id: u32) -> String {\n    format!(\n        %s,\n        id\n    )\n}\n' \
      "$literal" > "$self_root/$self_multi"
    got=0
    (cd "$self_root" && bash scripts/checks/sql-string-building.sh "$self_multi" >/dev/null 2>&1) || got=1
    if [[ "$got" != "$want" ]]; then
      echo "::error::--self-test: ${label} — expected exit ${want}, got ${got}." >&2
      self_fail=1
    else
      echo "  self-test: ${label} → exit ${got} as expected"
    fi
  done
  # An exemption needle taken from one line of a multi-line call matches it.
  printf 'fn q(id: u32) -> String {\n    format!(\n        "SELECT a FROM t \\\n         ORDER BY b, {} LIMIT 1",\n        id\n    )\n}\n' \
    > "$self_root/$self_multi"
  awk -v repl="EXEMPT='${self_multi}:ORDER BY b, {} LIMIT 1'" '
    /^EXEMPT=/ { print repl; skip = 1; next }
    skip && /'"'"'$/ { skip = 0; next }
    !skip { print }
  ' "$self_guard" > "$self_guard.case"
  got=0
  (cd "$self_root" && bash scripts/checks/sql-string-building.sh.case "$self_multi" >/dev/null 2>&1) || got=1
  if [[ "$got" != 0 ]]; then
    echo "::error::--self-test: a needle from one line of a multi-line call — expected exit 0, got ${got}." >&2
    self_fail=1
  else
    echo "  self-test: a needle from one line of a multi-line call → exit 0 as expected"
  fi

  # The SqlText exemption holds in its own file alone: the same push_str in any
  # other file fails, under the real exemption list (#6921).
  self_text='app/ferroehr/src/storage/self_test_text.rs'
  printf 'fn push(&mut self, piece: &str) {\n    self.text.push_str(piece);\n}\n' > "$self_root/$self_text"
  got=0
  (cd "$self_root" && bash scripts/checks/sql-string-building.sh "$self_text" >/dev/null 2>&1) || got=1
  if [[ "$got" != 1 ]]; then
    echo "::error::--self-test: the SqlText push_str outside its file — expected exit 1, got ${got}." >&2
    self_fail=1
  else
    echo "  self-test: the SqlText push_str outside its file → exit 1 as expected"
  fi
  rm -f "$self_root/$self_text"

  # The served.rs exemptions name their own texts alone: another interpolated
  # SQL literal in that file fails, under the real exemption list (#7553).
  self_served='app/ferroehr/src/aql/sql/served.rs'
  mkdir -p "$self_root/app/ferroehr/src/aql/sql"
  printf 'fn f(name: &str) -> String {\n    format!("SELECT a FROM {name} WHERE b = 1")\n}\n' \
    > "$self_root/$self_served"
  got=0
  (cd "$self_root" && bash scripts/checks/sql-string-building.sh "$self_served" >/dev/null 2>&1) || got=1
  if [[ "$got" != 1 ]]; then
    echo "::error::--self-test: an unlisted interpolation in served.rs — expected exit 1, got ${got}." >&2
    self_fail=1
  else
    echo "  self-test: an unlisted interpolation in served.rs → exit 1 as expected"
  fi
  rm -f "$self_root/$self_served"

  # Rule 5: a marker filled by replace or replacen fails, on one line or across
  # two (#6921).
  self_fill='app/ferroehr/src/storage/self_test_fill.rs'
  fill_cases=(
    "a replace on one line|    let sql = TEXT.replace(\"\$E\", ehr);"
    "a replacen across lines|    let sql = TEXT.replacen(\n        \"\$N1\",\n        &first,\n        1,\n    );"
    "a replace of a format! pattern|    let sql = TEXT.replace(&format!(\"\$N{at}\"), &n);"
  )
  for fill_case in "${fill_cases[@]}"; do
    label="${fill_case%%|*}"
    printf 'fn f() {\n%b\n}\n' "${fill_case#*|}" > "$self_root/$self_fill"
    got=0
    (cd "$self_root" && bash scripts/checks/sql-string-building.sh "$self_fill" >/dev/null 2>&1) || got=1
    if [[ "$got" != 1 ]]; then
      echo "::error::--self-test: ${label} — expected exit 1, got ${got}." >&2
      self_fail=1
    else
      echo "  self-test: ${label} → exit 1 as expected"
    fi
  done
  rm -f "$self_root/$self_fill"

  # The ratchet: --all holds the one remaining violation to the count.
  printf 'fn q(id: u32) -> String {\n    format!(\n        "SELECT a FROM t WHERE id = {}",\n        id\n    )\n}\n' \
    > "$self_root/$self_multi"
  rm -f "$self_root/$self_file"
  (cd "$self_root" && git init -q && git add -A)
  for ratchet_case in "a count of 1 holds one violation|1|0" "a count of 0 refuses one violation|0|1"; do
    label="${ratchet_case%%|*}"
    rest="${ratchet_case#*|}"
    count="${rest%%|*}"
    want="${rest#*|}"
    printf '# self-test\n%s\n' "$count" > "$self_root/scripts/checks/sql-string-building.count"
    got=0
    (cd "$self_root" && bash scripts/checks/sql-string-building.sh --all >/dev/null 2>&1) || got=1
    if [[ "$got" != "$want" ]]; then
      echo "::error::--self-test: ${label} — expected exit ${want}, got ${got}." >&2
      self_fail=1
    else
      echo "  self-test: ${label} → exit ${got} as expected"
    fi
  done
  [[ "$self_fail" -eq 0 ]] || exit 1
  echo "sql-string-building --self-test: the exemption list honours a needle with spaces, rule 1 reads a call across lines, rule 5 refuses a filled marker, and --all holds the count — OK."
  exit 0
fi

# shellcheck source=scripts/lib/guard-args.sh
. "$(dirname "$0")/../lib/guard-args.sh"
guard_known_flags "[--all | --update | --self-test | <file>...]" "--all --update --self-test" "$@"
cd "$(dirname "$0")/../.."

# The directories whose SQL is built at runtime. Everything else in the tree
# uses `sqlx::query!`/`query_as!` over static SQL, which the compiler checks.
SCOPE='app/ferroehr/src/aql/ app/ferroehr/src/storage/ app/ferroehr/src/system_log/'

# Clause-introducing keywords. A literal holding one of these is a statement
# fragment, not prose.
KEYWORDS='SELECT|FROM|WHERE|ORDER[[:space:]]+BY|GROUP[[:space:]]+BY|HAVING|JOIN|INSERT[[:space:]]+INTO|UPDATE[[:space:]]|DELETE[[:space:]]+FROM|UNION|LIMIT|OFFSET'

# Narrow, named exemptions, one per line. Each is a `file:needle` pair: the
# needle must appear on the flagged line for the exemption to apply, so it cannot
# silently widen to a neighbouring statement, and it may carry spaces.
#
# `ddl_template.rs` renders MIGRATION FILES, not statements a server executes:
# its inputs are the two `Domain` constants in the same file and a committed
# template, and its only consumer is a test that compares the rendering with the
# committed migrations. Nothing here reaches a connection.
#
# `audit_shared.rs` names a statement's shared-part CTEs `s0`, `s1`, … by an
# index the statement builder counts itself, with no request input, and binds
# every value; its one `push_str` writes the shared part's JSON text, which is
# bound as a value, not SQL (#6395).
#
# `render/index.rs` and `render/nodes.rs` write JSON text, a body's RFC 8785
# form and a node row's fragment, which a statement binds as a value.
#
# `aql/sql/served.rs` writes the served-facts wrapper around the statement
# sea-query rendered (#6839), in four calls, each from our own aliases,
# module constants or sea-query-rendered SQL, with no request text: the
# locator pairs name the builder's version-locator aliases; the two
# `ORDER BY` clauses name its hidden sort keys and a fixed `ASC` or `DESC`;
# the statement itself wraps the rendered query, the module's served-versions
# constant and the facts the module's constants spell. Owner ruling of
# 2026-11-30 on #6839: the leanest design, about ten allocations a build
# against about 310 for the typed form. Over named EHRs it writes three more
# texts (owner ruling of 2026-12-13 on #7553), each exempted by its own needle.
# Over the population, the outer select names `q`'s own columns, the
# builder's aliases, so the served facts `q` carries stay in it (the same
# ruling, delegated, on #7554):
# NOTE: the wrapper after the hoisted CTEs interpolates only builder CTE names, the exempted locator union and module constants.
# NOTE: the served-versions read interpolates only builder CTE names, the exempted locator union and module constants.
# NOTE: its root-archetype probe interpolates only builder CTE names, the exempted locator union and module constants.
# Any other interpolation in the file is still refused, which --self-test proves.
#
# `storage/sql_text.rs` is `SqlText`, the one type a statement whose shape
# varies with a count is written through (owner ruling of 2026-12-01 on
# #6921). Its two `push_str` calls write a `&'static str` piece and another
# `SqlText`; its other inputs are integers: placeholder numbers, CTE
# indices and our own constants such as an advisory lock class. It takes no
# `String`, no `&str` of a shorter life, no `Display` and no generic, so no
# request or stored text reaches its statement, and every value is bound. The exemption names that file alone: the same
# `push_str` anywhere else still fails, which --self-test proves.
EXEMPT='app/ferroehr/src/storage/ddl_template.rs:out.push_str(&line.replace(KINDS, &kinds))
app/ferroehr/src/storage/version_repo/audit_shared.rs:text.push_str(piece)
app/ferroehr/src/storage/version_repo/audit_shared.rs:ELSE id END FROM s{at})
app/ferroehr/src/storage/version_repo/audit_shared.rs:(SELECT id FROM s{at})
app/ferroehr/src/storage/render/index.rs:out.push_str(plain)
app/ferroehr/src/storage/render/index.rs:out.push_str(self.raw_text(id))
app/ferroehr/src/storage/render/index.rs:out.push_str(literal)
app/ferroehr/src/storage/render/nodes.rs:out.push_str(body.member_text(kept.member))
app/ferroehr/src/storage/render/nodes.rs:out.push_str(body.key(kept.member))
app/ferroehr/src/storage/render/nodes.rs:out.push_str(value)
app/ferroehr/src/aql/sql/served.rs:format!("ORDER BY {order}")
app/ferroehr/src/aql/sql/served.rs:format!("SELECT q.\"{vo}\", q.\"{sv}\" FROM q")
app/ferroehr/src/aql/sql/served.rs:format!(" ORDER BY {order}")
app/ferroehr/src/aql/sql/served.rs:SELECT \"q\".*{selected} FROM \"q\"{tail}
app/ferroehr/src/aql/sql/served.rs:SELECT {columns}{selected} FROM \"q\"{tail}
app/ferroehr/src/aql/sql/served.rs:{ctes}, \"served_s\" AS ({served})
app/ferroehr/src/aql/sql/served.rs:AS archetype FROM ({union}) AS served_a(vo_id, sys_version)
app/ferroehr/src/aql/sql/served.rs:ext.node_archetype_node_id(n.archetype, n.rm_version)) FROM {n} n
app/ferroehr/src/storage/sql_text.rs:self.text.push_str(piece)
app/ferroehr/src/storage/sql_text.rs:self.text.push_str(&other.text)'

# The committed ratchet count.
COUNT_FILE=scripts/checks/sql-string-building.count
committed_count() {
  [[ -f "$COUNT_FILE" ]] || return 0
  awk '/^[[:space:]]*(#|$)/ { next } { print; exit }' "$COUNT_FILE" | tr -d '[:space:]'
}

collect() {
  if [[ "${1:-}" = "--all" || "${1:-}" = "--update" ]]; then
    # shellcheck disable=SC2086 # SCOPE is a deliberate list of pathspecs
    git ls-files -- $SCOPE
  elif [[ "$#" -gt 0 ]]; then
    printf '%s\n' "$@"
  else
    # shellcheck disable=SC2086
    git diff --name-only origin/main...HEAD -- $SCOPE 2>/dev/null ||
      git ls-files -- $SCOPE
  fi
}

failures=0
report() {
  printf '%s\n' "$1" >&2
  failures=$((failures + 1))
}

# Whether `$1:$2` (file, line body) is one of the named exemptions.
# The list is read line by line: a needle is arbitrary source text and may hold
# spaces, which word splitting would break into entries that never match.
exempted() {
  local file=$1 body=$2 entry needle
  while IFS= read -r entry; do
    [[ -n "$entry" ]] || continue
    [[ "${entry%%:*}" = "$file" ]] || continue
    needle=${entry#*:}
    case $body in
    *"$needle"*) return 0 ;;
    *) ;;
    esac
  done < <(printf '%s\n' "$EXEMPT")
  return 1
}

# macro_literals <file>: one line per string literal inside a `format!`,
# `write!` or `writeln!` invocation, as `<line>\t<call>\t<literal>`: the line
# the macro starts on, the whole call on one line, and the literal. The call is
# read to its balancing parenthesis, skipping string, raw-string and char
# literals and line comments, so an invocation split across lines is one call.
macro_literals() {
  local file="$1"
  perl -0777 -ne '
    my $src = $_;
    my $n = length $src;
    while ($src =~ /\b(?:format|write|writeln)!\s*\(/g) {
      my $start = $-[0];
      my $i = pos($src);
      my $depth = 1;
      my @lits;
      while ($i < $n && $depth > 0) {
        my $rest = substr($src, $i, 8);
        if ($rest =~ /^b?r(#*)"/) {
          my $open = length($&);
          my $close = "\"" . $1;
          my $j = index($src, $close, $i + $open);
          last if $j < 0;
          push @lits, substr($src, $i, $j + length($close) - $i);
          $i = $j + length($close);
          next;
        }
        my $c = substr($src, $i, 1);
        if ($c eq "\"") {
          my $j = $i + 1;
          while ($j < $n) {
            my $d = substr($src, $j, 1);
            if ($d eq "\\") { $j += 2; next }
            last if $d eq "\"";
            $j++;
          }
          push @lits, substr($src, $i, $j + 1 - $i);
          $i = $j + 1;
          next;
        }
        if (substr($src, $i, 2) eq "//") {
          my $j = index($src, "\n", $i);
          $i = $j < 0 ? $n : $j;
          next;
        }
        if (substr($src, $i, 4) =~ /^\x27(?:\\.|[^\\\x27])\x27/) {
          $i += length($&);
          next;
        }
        $depth++ if $c eq "(";
        $depth-- if $c eq ")";
        $i++;
      }
      my $line = 1 + (substr($src, 0, $start) =~ tr/\n//);
      (my $call = substr($src, $start, $i - $start)) =~ s/\s+/ /g;
      for my $lit (@lits) {
        (my $flat = $lit) =~ s/\s+/ /g;
        print "$line\t$call\t$flat\n";
      }
    }
  ' "$file"
}

# replace_calls <file>: the line of each `.replace(` or `.replacen(` call whose
# pattern is a string literal or a `format!`, read across lines.
replace_calls() {
  local file="$1"
  perl -0777 -ne '
    while (/\.replacen?\s*\(\s*(?:b?r#*"|"|&\s*format!)/g) {
      print 1 + (substr($_, 0, $-[0]) =~ tr/\n//), "\n";
    }
  ' "$file"
}

# The double-quoted substrings of a line, one per output line. Rust string
# literals in the scanned code carry no escaped double quotes, so the naive
# split is exact here.
quoted() { local text="$1"; printf '%s\n' "$text" | grep -o '"[^"]*"' || true; }

files=$(collect "$@")
[[ -n "$files" ]] || {
  echo "sql-string-building: no files in scope to check."
  exit 0
}

for f in $files; do
  [[ -f "$f" ]] || continue
  case $f in
  *.rs) ;;
  *) continue ;;
  esac

  while IFS=: read -r line body; do
    [[ -n "${line:-}" ]] || continue
    exempted "$f" "$body" && continue

    # (2) a clause keyword pushed onto a String
    if grep -qE 'push_str[[:space:]]*\([[:space:]]*"' <<<"$body"; then
      while IFS= read -r lit; do
        [[ -n "$lit" ]] || continue
        grep -qE "$KEYWORDS" <<<"$lit" || continue
        report "$f:$line: SQL fragment $lit pushed onto a String — assemble the \
statement with \`sea-query\` instead (scripts/checks/sql-string-building.sh)"
      done < <(quoted "$body")
    fi

    # (3) a runtime value appended to a string under construction. Each
    # `push_str(` on the line is judged separately, so a line that also pushes a
    # literal cannot shield a value push.
    while IFS= read -r push; do
      [[ -n "$push" ]] || continue
      grep -qE 'push_str[[:space:]]*\([[:space:]]*r?#*"' <<<"$push" && continue
      report "$f:$line: a runtime value is appended to a string ($push) — if that \
string is SQL, bind the value; if it is not, add a named exemption with its \
reason (scripts/checks/sql-string-building.sh)"
    done < <(printf '%s\n' "$body" | grep -oE 'push_str[[:space:]]*\([^)]*' || true)

    # (4) the sqlx injection guard waived over an interpolated string
    if grep -qE 'AssertSqlSafe[[:space:]]*\([[:space:]]*format!' <<<"$body"; then
      report "$f:$line: \`AssertSqlSafe\` over a \`format!\` — the assertion is \
false for an interpolated statement (scripts/checks/sql-string-building.sh)"
    fi
  done < <(grep -nE 'format!|write!|writeln!|push_str|AssertSqlSafe' "$f" || true)

  # (5) a text filled by `replace`/`replacen`
  while IFS= read -r line; do
    [[ -n "${line:-}" ]] || continue
    body=$(sed -n "${line}p" "$f")
    exempted "$f" "$body" && continue
    report "$f:$line: a text filled by \`replace\` — a marker swapped for a value is \
string-built SQL; write the statement through \`SqlText\` (scripts/checks/sql-string-building.sh)"
  done < <(replace_calls "$f")

  # (1) an interpolated literal that carries a clause keyword, in an invocation
  # read whole across lines; an exemption needle is matched against the call.
  while IFS=$'\t' read -r line call lit; do
    [[ -n "${line:-}" ]] || continue
    exempted "$f" "$call" && continue
    grep -qE "$KEYWORDS" <<<"$lit" || continue
    grep -q '{' <<<"$lit" || continue
    report "$f:$line: interpolated SQL literal $lit — build the clause with \
\`sea-query\`'s typed API and bind every value (scripts/checks/sql-string-building.sh)"
  done < <(macro_literals "$f")
done

if [[ "${1:-}" = "--all" || "${1:-}" = "--update" ]]; then
  held=$(committed_count)
  [[ "$held" =~ ^[0-9]+$ ]] || {
    echo "::error::sql-string-building: $COUNT_FILE holds no count." >&2
    exit 2
  }
  if [[ "$failures" -gt "$held" ]]; then
    echo "sql-string-building: $failures violation(s), above the count of $held in $COUNT_FILE — see above." >&2
    exit 1
  fi
  if [[ "$failures" -lt "$held" ]]; then
    if [[ "$1" = "--update" ]]; then
      awk -v n="$failures" '/^[[:space:]]*(#|$)/ && !done { print; next } !done { print n; done = 1; next } { print }' \
        "$COUNT_FILE" >"$COUNT_FILE.new" && mv "$COUNT_FILE.new" "$COUNT_FILE"
      echo "sql-string-building: the count fell from $held to $failures; $COUNT_FILE now holds $failures."
    else
      echo "sql-string-building: $failures violation(s), below the count of $held; run --update to lower $COUNT_FILE."
    fi
    exit 0
  fi
  echo "sql-string-building: $failures violation(s), at the count of $held."
  exit 0
fi
if [[ "$failures" -gt 0 ]]; then
  echo "sql-string-building: $failures violation(s) — see above." >&2
  exit 1
fi
echo "sql-string-building: OK."
