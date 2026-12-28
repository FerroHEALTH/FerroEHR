#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# No two services of the quickstart ask for one host port (no specification
# governs this: our own design). A reader stacks the overlays on
# docker-compose.yml as they come, so the default host port of a service is its
# own across the base file, its profiles and every overlay. The deployment
# probes set ports of their own and never meet a clash.
#
# docker-compose.dev.yml and docker-compose.replicas.yml are left out: they run
# from a checkout, and replicas moves the servers to ports of its own. So is
# docker-compose.production.yml, which stands alone and never beside them.
#
#   scripts/checks/compose-ports.sh              check the tree
#   scripts/checks/compose-ports.sh --self-test  prove each refusal
#
# Exit 0 when every port has one service, 1 naming each clash, 2 on a usage
# error.
set -euo pipefail

# published FILE: "<host port> <owner>" for each port FILE publishes, with
# every `${VARIABLE:-default}` read as its default. The owner is the variable
# that sets the port, so one service published in the network namespace of
# another by an overlay is still one, and the service where no variable does.
published() {
  yq -o=json '.services // {}' "$1" | jq -r '
    def host: gsub("\\$\\{(?<name>[A-Za-z_0-9]+)(:?-(?<value>[^{}]*))?\\}"; "\(.name)=\(.value // "")");
    to_entries[] | .key as $service | (.value.ports // [])[]
    | (if type == "object" then (.published // "" | tostring | host)
       else (tostring | host | split("/")[0] | split(":") | if length > 1 then .[-2] else "" end) end)
    | select(. != "")
    | if contains("=") then split("=") | "\(.[1]) \(.[0])" else "\(.) \($service)" end'
}

check() {
  local file all="" clashes
  for file in "$@"; do
    all+="$(published "$file")"$'\n'
  done
  all="$(sed '/^$/d' <<< "$all" | LC_ALL=C sort -u)"
  if [[ -z "$all" ]]; then
    echo "compose-ports: no file publishes a port, so the scan is broken." >&2
    return 1
  fi
  if grep -vE '^[0-9]+ ' <<< "$all" >&2; then
    echo "compose-ports: the ports above have no number as their default." >&2
    return 1
  fi
  clashes="$(awk '{ names[$1] = names[$1] " " $2; count[$1]++ } END { for (port in count) if (count[port] > 1) print port ":" names[port] }' <<< "$all" | LC_ALL=C sort)"
  if [[ -n "$clashes" ]]; then
    echo "compose-ports: more than one service publishes the same port by default (each named by its variable):" >&2
    echo "$clashes" >&2
    return 1
  fi
}

self_test() {
  local work fails=0
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' RETURN
  # shellcheck disable=SC2016 # Compose reads the variables
  {
    printf 'services:\n  a:\n    ports: ["${BIND:-127.0.0.1}:${A_PORT:-8080}:80", "8443:443"]\n' > "$work/base.yml"
    printf 'services:\n  b:\n    ports: ["${B_PORT:-8081}:8080"]\n' > "$work/apart.yml"
    printf 'services:\n  b:\n    ports: ["127.0.0.1:${B_PORT:-8080}:90"]\n' > "$work/short.yml"
    printf 'services:\n  b:\n    ports: [{target: 90, published: "${B_PORT:-8443}"}]\n' > "$work/long.yml"
    printf 'services:\n  c:\n    ports: ["${A_PORT:-8080}:80"]\n' > "$work/moved.yml"
    printf 'services:\n  b:\n    ports: ["${B_PORT}:90"]\n' > "$work/unset.yml"
  }
  check "$work/base.yml" "$work/apart.yml" || { echo "compose-ports: self-test failed: ports apart were refused." >&2; fails=1; }
  local bad
  check "$work/base.yml" "$work/moved.yml" || { echo "compose-ports: self-test failed: a port an overlay moves to another service was refused." >&2; fails=1; }
  for bad in short long unset; do
    if check "$work/base.yml" "$work/$bad.yml" 2> /dev/null; then
      echo "compose-ports: self-test failed: the case '$bad' passed." >&2
      fails=1
    fi
  done
  [[ "$fails" == 0 ]] || exit 1
  echo "compose-ports: self-test OK."
}

case "${1:-}" in
  --self-test) self_test ;;
  "")
    cd "$(dirname "${BASH_SOURCE[0]}")/../.."
    files=()
    for file in docker-compose*.yml; do
      case "$file" in
        docker-compose.dev.yml | docker-compose.replicas.yml | docker-compose.production.yml) ;;
        *) files+=("$file") ;;
      esac
    done
    check "${files[@]}"
    echo "compose-ports: every service of the ${#files[@]} files publishes a port of its own."
    ;;
  *) echo "usage: $0 [--self-test]" >&2; exit 2 ;;
esac
