#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Refuses a mapping that names a key twice, in the compose files of the
# repository and in the YAML the deploy probes write (#8272).
#
# Docker Compose refuses such a file, and YAML 1.2.2 §3.2.1.1 asks for unique
# keys (<https://yaml.org/spec/1.2.2/#3211-nodes>). Two changes that each add
# one line merge without a conflict, so the doubled key first exists where they
# meet. This reads the files alone: no container, no build.
#
# A probe writes its YAML as a here-document that ends in `YAML`. Each is read
# with a placeholder where the shell puts a value, so what a value holds is not
# judged. A script that builds YAML in another way is not seen here.
#
# No openEHR specification governs this: our own design.
#
# Usage:
#   scripts/checks/yaml-keys.sh              check the tracked files
#   scripts/checks/yaml-keys.sh --self-test  prove both verdicts
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

command -v yq > /dev/null || {
  echo "yaml-keys: yq is not installed" >&2
  exit 2
}

# Prints each key a mapping of the YAML file $1 names twice;
# fails when the file does not parse.
doubled() {
  yq eval --no-doc \
    '.. | select(tag == "!!map") | keys | group_by(.) | .[] | select(length > 1) | .[0]' "$1"
}

# Judges the YAML file $1, named $2 in a refusal, its first line being line $3
# of what it stands in.
judge() {
  local file="$1" name="$2" first="$3" keys key line bad=0
  if ! keys="$(doubled "$file" 2> "$work/error")"; then
    echo "yaml-keys: $name: the YAML from line $first does not parse: $(sed -n 1p "$work/error")" >&2
    return 1
  fi
  while IFS= read -r key; do
    [[ -n "$key" ]] || continue
    line="$(awk -v key="$key:" '{ sub(/^[[:space:]-]*/, "") } index($0, key) == 1 { at = NR } END { print at + 0 }' "$file")"
    echo "yaml-keys: $name:$((first + line - 1)): the key \`$key\` stands twice in one mapping" >&2
    bad=1
  done <<< "$keys"
  return "$bad"
}

# Prints the here-document $1 with a placeholder for each value the shell puts
# in it. `${name:+text}` stands for its text, the fuller of its two forms.
fill() {
  awk '
    { text = text $0 "\n" }
    END {
      while (match(text, /\$\{[A-Za-z_0-9]+:\+([^{}$]|\$[A-Za-z_][A-Za-z_0-9]*|\$\{[A-Za-z_0-9]+\})*\}/)) {
        held = substr(text, RSTART, RLENGTH - 1)
        sub(/^\$\{[A-Za-z_0-9]+:\+/, "", held)
        text = substr(text, 1, RSTART - 1) held substr(text, RSTART + RLENGTH)
      }
      gsub(/\$\(([^()]|\([^()]*\))*\)/, "x", text)
      gsub(/\$\{[^}]*\}/, "x", text)
      gsub(/\$[A-Za-z_][A-Za-z_0-9]*/, "x", text)
      printf "%s", text
    }
  ' "$1"
}

# Judges each YAML here-document of the script $1.
judge_script() {
  local script="$1" name="$2" dir bad=0 n=0
  dir="$(mktemp -d "$work/docs.XXXX")"
  awk -v dir="$dir" '
    !open && /<<-?["\047]?YAML["\047]?/ { open = 1; n++; file = dir "/" n; printf "" > file; print FNR + 1 > (file ".at"); next }
    open && /^[[:space:]]*YAML$/ { open = 0; close(file); next }
    open { print > file }
  ' "$script"
  while [[ -f "$dir/$((n + 1))" ]]; do
    n=$((n + 1))
    fill "$dir/$n" > "$dir/$n.filled"
    judge "$dir/$n.filled" "$name" "$(< "$dir/$n.at")" || bad=1
  done
  documents=$((documents + n))
  return "$bad"
}

documents=0

if [[ "${1:-}" == "--self-test" ]]; then
  refuse() {
    if "$@" 2> "$work/said"; then
      echo "yaml-keys: self-test: accepted what it must refuse: $*" >&2
      exit 1
    fi
  }
  printf 'a:\n  one: 1\n  two: 2\n  one: 3\n' > "$work/twice.yml"
  refuse judge "$work/twice.yml" twice.yml 1
  # The backticks are the refusal's own.
  # shellcheck disable=SC2016
  grep -qF 'twice.yml:4: the key `one`' "$work/said" || {
    echo "yaml-keys: self-test: the refusal names no line and key: $(< "$work/said")" >&2
    exit 1
  }
  printf 'a: [\n' > "$work/broken.yml"
  refuse judge "$work/broken.yml" broken.yml 1
  printf 'a: &a\n  one: 1\nb:\n  <<: *a\n  one: 2\n' > "$work/apart.yml"
  judge "$work/apart.yml" apart.yml 1
  # The probe holds an expansion the shell would make, which is the point.
  # shellcheck disable=SC2016
  printf 'x() {\n  cat <<YAML\nenv:\n  ONE: $HOST\n  ONE: "$(port 1)"\nYAML\n}\n' > "$work/probe.sh"
  refuse judge_script "$work/probe.sh" probe.sh
  # shellcheck disable=SC2016
  grep -qF 'probe.sh:5: the key `ONE`' "$work/said" || {
    echo "yaml-keys: self-test: a probe's refusal names the wrong place: $(< "$work/said")" >&2
    exit 1
  }
  echo "yaml-keys: self-test OK"
  exit 0
fi

cd "$root"
bad=0
files=0
while IFS= read -r file; do
  files=$((files + 1))
  judge "$file" "$file" 1 || bad=1
done < <(git ls-files 'docker-compose*.yml' 'docker/*.yml' 'docker/**/*.yml' 'deploy/hosted/*.yml')
while IFS= read -r script; do
  judge_script "$script" "$script" || bad=1
done < <(git ls-files 'scripts/deploy-probes/*.sh')
[[ "$files" -gt 0 && "$documents" -gt 0 ]] || {
  echo "yaml-keys: read $files compose files and $documents here-documents, so the check sees nothing" >&2
  exit 1
}
[[ "$bad" == 0 ]] || exit 1
echo "yaml-keys: OK ($files compose files and $documents documents of the deploy probes)."
