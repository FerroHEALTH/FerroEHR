#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# docker-compose.production.yml stands alone, so what it has in common with the
# quickstart stands in two files. This guard holds the two together (no
# specification governs this: our own design). The database and the server are
# compared with docker-compose.yml, and Caddy with docker-compose.caddy.yml:
#
#   1. every key of the service is the same in both (image, PostgreSQL flags,
#      limits, capabilities, health check), but for the ones named below, with
#      a `${VARIABLE:-default}` read as its default;
#   2. every variable the quickstart gives the server stands in the other file
#      with the same value, but for the ones named below;
#   3. the store is on the same volume at the same path, so a store moves from
#      one file to the other where it stands.
#
# A new difference is a decision: name it here, or make the two the same.
#
# Usage: scripts/checks/compose-production.sh [--self-test | <root>]
set -euo pipefail
cd "$(dirname "$0")/../.."

readonly PRODUCTION=docker-compose.production.yml

# Where the two forms are wired in their own way: who waits for whom, the
# networks, the secrets' volumes, and the configuration (a file, which allows a
# read-only root, or inline, which does not).
readonly WIRING='["depends_on", "environment", "volumes", "networks", "network_mode", "ports", "configs", "read_only", "sysctls"]'

# What the quickstart gives the server and an installation for real data does
# not: the one login, the toggles of the measured comparison runs and of the
# `s3` profile, which ferroehr.production.toml sets, the log format, and the
# filter, which is the server's own default.
readonly QUICKSTART_ONLY='["FERROEHR__DATABASE__URL", "FERROEHR__DATABASE__MAX_CONNECTIONS",
  "FERROEHR__SERVER__MAX_CONCURRENT_REQUESTS", "FERROEHR__RECORD__SIGNING__ENABLED",
  "FERROEHR__TELEMETRY__FORMAT", "FERROEHR__TELEMETRY__FILTER"]'

# service FILE NAME: the service as JSON, or null.
service() { yq -o=json -I=0 ".services.\"$2\"" "$1"; }

# compare ROOT: prints each difference, a line each.
compare() {
  local root="$1" name other
  while read -r name other; do
    jq -rn --arg name "$name" --arg other "$other" --argjson wiring "$WIRING" --argjson only "$QUICKSTART_ONLY" \
      --argjson ours "$(service "$root/$PRODUCTION" "$name")" --argjson theirs "$(service "$root/$other" "$name")" '
      def defaults: walk(if type == "string" then gsub("\\$\\{[A-Za-z_0-9]+:?-(?<value>[^{}]*)\\}"; .value) else . end);
      # The question of the health check names the login, so its times are held.
      def held: del(.[$wiring[]]) | if .healthcheck then del(.healthcheck.test) else . end | defaults;
      def store: [(.volumes // [])[] | select(type == "string" and startswith("ferroehr-pgdata:"))];
      if $ours == null or $theirs == null then "\($name) is not in both files"
      else
        ($ours | held) as $a | ($theirs | held) as $b
        | ((($a + $b) | keys[]) | select($a[.] != $b[.])
            | "\($name): `\(.)` is not as in \($other)"),
          (if $name == "ferroehr" then
             ($ours.environment // {}) as $a | ($theirs.environment // {}) as $b
             | ($b | keys[]) | select(startswith("FERROEHR__RECORD__MULTIMEDIA__") or IN($only[]) | not)
             | . as $key
             | if ($a | has($key) | not) then "\($name): \($key) is in \($other) alone"
               elif $a[$key] != $b[$key] then "\($name): \($key) is not as in \($other)"
               else empty end
           else empty end),
          (if ($ours | store) != ($theirs | store) then "\($name): the store is not where \($other) has it" else empty end)
      end'
  done <<'PAIRS'
ferroehr-postgres docker-compose.yml
ferroehr docker-compose.yml
caddy docker-compose.caddy.yml
PAIRS
}

self_test() {
  local work failed=0 what edit said
  work="$(mktemp -d)"
  # shellcheck disable=SC2064 # expanded now: `work` is local to this function
  trap "rm -rf '$work'" EXIT
  if [[ -n "$(compare .)" ]]; then
    echo "compose-production --self-test: the files differ as they stand, so no case proves a thing" >&2
    exit 1
  fi
  # what a change of the production file is refused for | the change
  while IFS='|' read -r what edit; do
    cp docker-compose.yml docker-compose.caddy.yml "$PRODUCTION" "$work/"
    yq -i "$edit" "$work/$PRODUCTION"
    said="$(compare "$work")"
    if [[ "$said" != *"$what"* ]]; then
      echo "compose-production --self-test: not refused: $edit (said: ${said:-nothing})" >&2
      failed=1
    fi
  done <<'CASES'
ferroehr-postgres: `command`|.services.ferroehr-postgres.command[-1] = "hba_file=/other"
ferroehr-postgres: `cap_drop`|del(.services.ferroehr-postgres.cap_drop)
ferroehr-postgres: `healthcheck`|.services.ferroehr-postgres.healthcheck.retries = 1
ferroehr-postgres: the store|.services.ferroehr-postgres.volumes[0] = "ferroehr-pgdata:/data"
ferroehr: `image`|.services.ferroehr.image = "ghcr.io/ferrohealth/ferroehr:other"
ferroehr: `security_opt`|del(.services.ferroehr.security_opt)
ferroehr: `privileged`|.services.ferroehr.privileged = true
ferroehr: FERROEHR__API__SYSTEM_ID is in|del(.services.ferroehr.environment.FERROEHR__API__SYSTEM_ID)
ferroehr: FERROEHR_CONFIG is not|.services.ferroehr.environment.FERROEHR_CONFIG = "/other.toml"
caddy: `image`|.services.caddy.image = "caddy:2"
caddy is not in both|del(.services.caddy)
CASES
  [[ "$failed" -eq 0 ]] || exit 1
  echo "compose-production --self-test: OK."
}

case "${1:-}" in
  --self-test) self_test ;;
  -*)
    echo "usage: compose-production.sh [--self-test | <root>]" >&2
    exit 2
    ;;
  *)
    said="$(compare "${1:-.}")"
    if [[ -n "$said" ]]; then
      printf '%s\n' "$said" | sed "s/^/compose-production: $PRODUCTION: /" >&2
      exit 1
    fi
    echo "compose-production: OK."
    ;;
esac
