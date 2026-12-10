#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Installs packages on a GitHub-hosted runner from the Ubuntu archive alone
# (#6722). A plain `apt-get update` fails when any third-party source of the
# runner image is broken: packages.microsoft.com answered 403 on the ubuntu
# 26.04 image and failed jobs that never use it. The refresh reads the Ubuntu
# sources only and keeps the other lists as they are; a package that cannot be
# installed still fails the install, loudly.
#
# The Ubuntu sources are every source file that names the Ubuntu archive, in
# `/etc/apt/sources.list` or under `/etc/apt/sources.list.d/`, whatever the
# file is called. A runner image that carries none (#7457) gets one written
# for its own release from `/etc/os-release`, signed by the Ubuntu archive
# keyring; a missing release or keyring still fails loudly.
#
# Usage: scripts/lib/apt-install.sh <package>...
#        scripts/lib/apt-install.sh --self-test
set -euo pipefail

readonly KEYRING=usr/share/keyrings/ubuntu-archive-keyring.gpg
# A source that names an Ubuntu archive host: archive, ports or security, and
# their regional and cloud mirrors.
readonly UBUNTU_URI='https?://([A-Za-z0-9-]+\.)*(archive|ports|security)\.ubuntu\.com(/|[[:space:]]|$)'

# names_ubuntu FILE: whether FILE holds a source entry for the Ubuntu archive.
names_ubuntu() {
  [[ -s "$1" ]] || return 1
  grep -qE '^(deb |Types:)' "$1" || return 1
  grep -qE "$UBUNTU_URI" "$1"
}

# write_sources ROOT OUT ARCH: writes the deb822 Ubuntu sources of the release
# ROOT/etc/os-release names into OUT/ubuntu.sources.
write_sources() {
  local root="$1" out="$2" arch="$3" codename archive security
  codename="$(sed -nE 's/^(VERSION_CODENAME|UBUNTU_CODENAME)=//p' "$root/etc/os-release" 2>/dev/null |
    tr -d '"' | sed -n 1p)"
  if [[ -z "$codename" ]]; then
    echo "::error::apt-install: no Ubuntu apt source list, and $root/etc/os-release names no release" >&2
    return 1
  fi
  if [[ ! -s "$root/$KEYRING" ]]; then
    echo "::error::apt-install: no Ubuntu apt source list, and no keyring at /$KEYRING to verify one" >&2
    return 1
  fi
  case "$arch" in
    amd64 | i386)
      archive=http://archive.ubuntu.com/ubuntu
      security=http://security.ubuntu.com/ubuntu
      ;;
    *)
      archive=http://ports.ubuntu.com/ubuntu-ports
      security="$archive"
      ;;
  esac
  cat > "$out/ubuntu.sources" <<EOF
Types: deb
URIs: $archive
Suites: $codename $codename-updates
Components: main universe
Signed-By: /$KEYRING

Types: deb
URIs: $security
Suites: $codename-security
Components: main universe
Signed-By: /$KEYRING
EOF
  echo "apt-install: no Ubuntu apt source list on this runner; wrote one for $codename ($arch)" >&2
}

# collect_sources ROOT OUT ARCH: copies every Ubuntu source file under
# ROOT/etc/apt into the directory OUT, or writes one when there is none.
collect_sources() {
  local root="$1" out="$2" arch="$3" file found=0
  shopt -s nullglob
  for file in "$root/etc/apt/sources.list" "$root"/etc/apt/sources.list.d/*.list \
    "$root"/etc/apt/sources.list.d/*.sources; do
    if names_ubuntu "$file"; then
      cp "$file" "$out/"
      found=1
    fi
  done
  shopt -u nullglob
  # NOTE: sources.list(5), apt reads only `*.list` and `*.sources` from a parts directory, so the
  # copy of `sources.list` takes a `.list` name that keeps its one-line format.
  if [[ -f "$out/sources.list" ]]; then
    mv "$out/sources.list" "$out/ubuntu-sources.list"
  fi
  [[ "$found" -eq 1 ]] || write_sources "$root" "$out" "$arch"
}

self_test() {
  local tmp fails=0
  tmp="$(mktemp -d)"
  trap 'rm -r "$tmp"' RETURN
  # fresh NAME: a runner root with the release and the keyring, and its output.
  fresh() {
    mkdir -p "$tmp/$1/etc/apt/sources.list.d" "$tmp/$1/usr/share/keyrings" "$tmp/$1-out"
    printf 'VERSION_CODENAME=resolute\n' > "$tmp/$1/etc/os-release"
    printf 'key' > "$tmp/$1/$KEYRING"
  }
  expect() {
    if [[ "$1" != "$2" ]]; then
      echo "self-test: $3: expected '$2', got '$1'" >&2
      fails=$((fails + 1))
    fi
  }
  listing() { find "$1" -type f -exec basename {} \; | sort | tr '\n' ' '; }
  local ubuntu='Types: deb\nURIs: http://azure.archive.ubuntu.com/ubuntu/\nSuites: resolute\nComponents: main\n'
  local microsoft='deb [arch=amd64] https://packages.microsoft.com/ubuntu/26.04/prod resolute main\n'

  fresh deb822
  printf '%b' "$ubuntu" > "$tmp/deb822/etc/apt/sources.list.d/ubuntu.sources"
  printf '%b' "$microsoft" > "$tmp/deb822/etc/apt/sources.list.d/microsoft-prod.list"
  collect_sources "$tmp/deb822" "$tmp/deb822-out" amd64 2> /dev/null
  expect "$(listing "$tmp/deb822-out")" "ubuntu.sources " "the deb822 Ubuntu file, no third party"

  fresh renamed
  printf '%b' "$ubuntu" > "$tmp/renamed/etc/apt/sources.list.d/azure-mirror.sources"
  printf 'deb http://azure.archive.ubuntu.com/ubuntu resolute-security main\n' \
    > "$tmp/renamed/etc/apt/sources.list"
  printf 'Types: deb\nURIs: https://packages.microsoft.com/ubuntu/26.04/prod\nSuites: resolute\n' \
    > "$tmp/renamed/etc/apt/sources.list.d/microsoft.sources"
  collect_sources "$tmp/renamed" "$tmp/renamed-out" amd64 2> /dev/null
  expect "$(listing "$tmp/renamed-out")" "azure-mirror.sources ubuntu-sources.list " \
    "an Ubuntu source under any name and in sources.list, no third party"

  fresh none
  printf '%b' "$microsoft" > "$tmp/none/etc/apt/sources.list.d/microsoft-prod.list"
  collect_sources "$tmp/none" "$tmp/none-out" amd64 2> /dev/null
  expect "$(listing "$tmp/none-out")" "ubuntu.sources " "a written source alone"
  expect "$(grep -c '^Suites: resolute' "$tmp/none-out/ubuntu.sources")" "2" "the written source names the release"
  expect "$(grep -c 'archive.ubuntu.com/ubuntu$' "$tmp/none-out/ubuntu.sources")" "1" "the archive on amd64"

  fresh ports
  collect_sources "$tmp/ports" "$tmp/ports-out" arm64 2> /dev/null
  expect "$(grep -c 'ports.ubuntu.com/ubuntu-ports$' "$tmp/ports-out/ubuntu.sources")" "2" \
    "the ports archive off amd64"

  fresh nokey
  rm "$tmp/nokey/$KEYRING"
  if collect_sources "$tmp/nokey" "$tmp/nokey-out" amd64 2> /dev/null; then
    echo "self-test: a runner without the keyring must fail" >&2
    fails=$((fails + 1))
  fi

  fresh norelease
  printf 'NAME=Ubuntu\n' > "$tmp/norelease/etc/os-release"
  if collect_sources "$tmp/norelease" "$tmp/norelease-out" amd64 2> /dev/null; then
    echo "self-test: a runner whose os-release names no release must fail" >&2
    fails=$((fails + 1))
  fi

  if [[ "$fails" -ne 0 ]]; then
    echo "apt-install: self-test: $fails failure(s)" >&2
    return 1
  fi
  echo "apt-install: self-test OK (a deb822 Ubuntu file, an Ubuntu source under any name and in sources.list, a written source on the archive and the ports archive, and the refusals without a keyring or a release)."
}

if [[ "${1:-}" == "--self-test" ]]; then
  self_test
  exit
fi
if [[ $# -eq 0 ]]; then
  echo "apt-install: name at least one package" >&2
  exit 2
fi

sudo=()
if [[ "$(id -u)" -ne 0 ]]; then
  sudo=(sudo)
fi

parts="$(mktemp -d)"
trap 'rm -r "$parts"' EXIT
collect_sources "" "$parts" "$(dpkg --print-architecture)"
chmod 0755 "$parts"

# NOTE: apt.conf(5), apt-get reads only the lists of the sources it is configured with, so the
# install names the same sources as the refresh, which a written source needs.
ubuntu_only=(-o Dir::Etc::sourcelist=/dev/null -o Dir::Etc::sourceparts="$parts")
${sudo[@]+"${sudo[@]}"} apt-get update "${ubuntu_only[@]}" -o APT::Get::List-Cleanup=0
${sudo[@]+"${sudo[@]}"} apt-get install "${ubuntu_only[@]}" -y --no-install-recommends "$@"
