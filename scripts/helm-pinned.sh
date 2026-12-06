#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The helm the golden renders are pinned to (deploy/helm/.tool-versions), for a
# local run of deploy/helm/validate.sh: CI installs it through
# .github/actions/helm-pinned. The release archive comes from get.helm.sh, is
# checked against the sha256 file published beside it, and is kept under
# target/tools/helm/<version>/.
#
# Usage:
#   scripts/helm-pinned.sh pin       print the pinned version
#   scripts/helm-pinned.sh install   fetch and check the pinned helm once
#   scripts/helm-pinned.sh path      print the directory to put first on PATH
#
#   PATH="$(scripts/helm-pinned.sh path):$PATH" deploy/helm/validate.sh
#
# No specification governs this: our own design.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"

die() {
  echo "helm-pinned: $*" >&2
  exit 1
}

pin() {
  local version
  version="$(awk '$1 == "helm" { print $2 }' "$ROOT/deploy/helm/.tool-versions")"
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "deploy/helm/.tool-versions pins no helm version"
  echo "$version"
}

# The get.helm.sh platform of this host, `<os>-<arch>`.
platform() {
  local os arch
  case "$(uname -s)" in
    Linux) os=linux ;;
    Darwin) os=darwin ;;
    *) die "no helm release for $(uname -s)" ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) arch=amd64 ;;
    arm64 | aarch64) arch=arm64 ;;
    *) die "no helm release for $(uname -m)" ;;
  esac
  echo "$os-$arch"
}

dir() { echo "$ROOT/target/tools/helm/$(pin)/$(platform)"; }

install() {
  local version target archive url expected actual
  version="$(pin)"
  target="$(dir)"
  [[ -x "$target/helm" ]] && return 0
  mkdir -p "$target"
  archive="$target/helm.tar.gz"
  url="https://get.helm.sh/helm-v${version}-$(platform).tar.gz"
  curl --proto '=https' --proto-redir '=https' -sSfL -o "$archive" "$url" || die "cannot fetch $url"
  expected="$(curl --proto '=https' --proto-redir '=https' -sSfL "$url.sha256sum" | awk '{ print $1 }')" || die "cannot fetch $url.sha256sum"
  actual="$(shasum -a 256 "$archive" | awk '{ print $1 }')"
  if [[ -z "$expected" || "$expected" != "$actual" ]]; then
    rm -f "$archive"
    die "$url has sha256 $actual, and the published sum is ${expected:-empty}"
  fi
  tar -xzf "$archive" -C "$target" --strip-components=1 "$(platform)/helm"
  rm -f "$archive"
  "$target/helm" version --short >/dev/null || die "the fetched helm does not run"
}

case "${1:-}" in
  pin) pin ;;
  install) install ;;
  path) install && dir ;;
  *) die "usage: scripts/helm-pinned.sh pin | install | path" ;;
esac
