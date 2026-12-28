#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# The files of the quickstart a release attaches (no specification governs
# this: our own design). Whoever follows the book downloads these and nothing
# else: docker-compose.yml, the overlays the book stacks on it, the Caddyfile
# one of them reads, docker-compose.production.yml with its configuration, the
# SQL that makes the database logins, and quickstart-examples.tar.gz, a folder
# with a template and a document to store. Each has a `<file>.sha256sum` beside it. The
# release lane attaches what `stage` writes, and docker/smoke-test.sh follows
# the book with the same set, so a command that needs a file no release
# attaches fails there.
#
#   quickstart-files.sh list
#       Prints the name of every asset, one a line.
#   quickstart-files.sh stage <dir> [<version>]
#       Writes the set into <dir>, an empty directory, and checks every
#       checksum. With a version every FerroEHR image is pinned to it
#       (quickstart-compose.sh); without one the files name the images main
#       builds, as the repository does.
#   quickstart-files.sh --self-test
#       Proves that a staged set is what `list` prints, that its checksums
#       hold, and that a release's set names no `:main` image.
set -euo pipefail

usage() {
  echo "usage: quickstart-files.sh list | stage <dir> [<version>] | --self-test" >&2
  exit 2
}

cd "$(dirname "$0")/../.."

readonly EXAMPLES=quickstart-examples
readonly FILES=(
  docker-compose.yml
  docker-compose.keycloak.yml
  docker-compose.terminology.yml
  docker-compose.caddy.yml
  docker-compose.observability.yml
  docker-compose.db-publish.yml
  docker-compose.production.yml
  ferroehr.production.toml
  Caddyfile
)
# What an administrator runs against a PostgreSQL of their own.
readonly SEPARATE_LOGINS=separate-logins.sql

list() {
  local file
  for file in "${FILES[@]}" "$SEPARATE_LOGINS" "$EXAMPLES.tar.gz"; do
    printf '%s\n%s.sha256sum\n' "$file" "$file"
  done
}

# The examples, by the names the book gives them.
examples() {
  local dir="$1"
  mkdir "$dir"
  cp deploy/quickstart/README.md deploy/quickstart/vital-signs.json "$dir/"
  cp corpus/templates/ckm/vital-signs.opt "$dir/vital-signs.opt"
  cp corpus/templates/dt_coded_text_binding_sct.opt "$dir/coded-text.opt"
  cp corpus/fixtures/composition/terminology_binding_sct_member.json "$dir/coded-text.json"
  cp corpus/fixtures/composition/terminology_binding_sct_non_member.json "$dir/coded-text-not-in-value-set.json"
  cp LICENSE-CC-BY-SA-3.0 LICENSE-CC-BY-SA-4.0 "$dir/"
}

stage() {
  local dir="$1" version="${2:-}" file work
  local -a pinned=()
  [[ -d "$dir" ]] || { echo "quickstart-files: $dir is not a directory" >&2; return 1; }
  [[ -z "$(find "$dir" -mindepth 1 -maxdepth 1)" ]] || { echo "quickstart-files: $dir is not empty" >&2; return 1; }
  cp "${FILES[@]}" "$dir/"
  cp "docker/postgres/$SEPARATE_LOGINS" "$dir/"
  if [[ -n "$version" ]]; then
    while IFS= read -r file; do
      pinned+=("$file")
    done < <(grep -lE 'ghcr\.io/ferrohealth/ferroehr(-postgres|-viewer)?:' "$dir"/docker-compose*.yml)
    bash scripts/release/quickstart-compose.sh "$version" "${pinned[@]}"
  fi
  work="$(mktemp -d)"
  examples "$work/$EXAMPLES"
  # COPYFILE_DISABLE keeps macOS's own metadata files out of the archive.
  COPYFILE_DISABLE=1 tar -C "$work" -czf "$dir/$EXAMPLES.tar.gz" "$EXAMPLES"
  rm -rf "${work:?}"
  (
    cd "$dir"
    for file in "${FILES[@]}" "$SEPARATE_LOGINS" "$EXAMPLES.tar.gz"; do
      sha256sum "$file" > "$file.sha256sum"
    done
    sha256sum --check --quiet ./*.sha256sum
  )
}

self_test() {
  local work version held
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' RETURN
  version="$(sed -nE 's/^version = "(.*)"$/\1/p' Cargo.toml | sed -n 1p)"
  mkdir "$work/release" "$work/main"
  stage "$work/release" "$version" > /dev/null
  stage "$work/main"
  if [[ "$(list | LC_ALL=C sort)" != "$(find "$work/release" -type f -exec basename {} \; | LC_ALL=C sort)" ]]; then
    echo "quickstart-files self-test: the staged set is not the one the list names" >&2
    return 1
  fi
  if grep -nE 'ghcr\.io/ferrohealth/ferroehr(-postgres|-viewer)?:main' "$work/release"/*.yml; then
    echo "quickstart-files self-test: a release's file pulls the images main builds" >&2
    return 1
  fi
  if ! cmp -s docker-compose.yml "$work/main/docker-compose.yml"; then
    echo "quickstart-files self-test: a set without a version differs from the repository" >&2
    return 1
  fi
  held="$(tar -tzf "$work/release/$EXAMPLES.tar.gz")"
  if ! grep -qx "$EXAMPLES/vital-signs.json" <<< "$held"; then
    echo "quickstart-files self-test: the examples hold no vital-signs.json" >&2
    return 1
  fi
  echo "quickstart-files: self-test OK (the set, its checksums and its image pins hold)"
}

case "${1:-}" in
list)
  [[ "$#" -eq 1 ]] || usage
  list
  ;;
stage)
  [[ "$#" -eq 2 || "$#" -eq 3 ]] || usage
  stage "$2" "${3:-}"
  ;;
--self-test)
  [[ "$#" -eq 1 ]] || usage
  self_test
  ;;
*) usage ;;
esac
