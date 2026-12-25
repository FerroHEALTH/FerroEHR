#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# Every document of a rendered chart must satisfy the Kubernetes JSON schema of
# its kind, at the oldest Kubernetes the chart admits (`kubeVersion`), with no
# unknown field. kubeconform reads only a file whose name ends in a manifest
# suffix and answers 0 for one it did not read, so the render is handed over as
# `.yaml` and the count it reports is held to the number of documents (#8064).
# A kind with no published schema (a CustomResource such as ServiceMonitor)
# counts as read and is named.
#
# Usage: deploy/helm/gates/manifest-schemas.sh <rendered-manifests.yaml>
#        deploy/helm/gates/manifest-schemas.sh --self-test
# Needs kubeconform, yq and jq, and the network for the schemas. No
# specification governs this gate: our own design.
set -euo pipefail

HELM_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
KUBERNETES="$(sed -nE 's/^kubeVersion: *">=([0-9]+\.[0-9]+\.[0-9]+).*/\1/p' "${HELM_DIR}/ferroehr/Chart.yaml")"
[[ -n "$KUBERNETES" ]] || { echo "manifest-schemas: Chart.yaml names no kubeVersion floor" >&2; exit 1; }

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
# One cache for every render of a run, when the caller names it.
CACHE="${KUBECONFORM_CACHE:-$work/schemas}"
mkdir -p "$CACHE"

# The wait before the next attempt, times the number of the one that failed.
RETRY_SECONDS=5

# Whether the kubeconform report $1 says that a schema could not be downloaded.
undelivered() {
  jq -e 'any(.resources[]?; .status == "statusError" and ((.msg // "") | startswith("failed downloading schema")))' \
    <<<"$1" >/dev/null 2>&1
}

check() {
  local render="$1" documents report read attempt status=0
  cp "$render" "$work/render.yaml"
  documents="$(yq -o=json -I=0 'select(. != null)' "$work/render.yaml" | grep -c . || true)"
  # A schema that could not be downloaded says nothing about the manifest, so the
  # gate asks for it again; the schemas it has stay in the cache.
  for attempt in 1 2 3 4; do
    status=0
    report="$(kubeconform -strict -summary -verbose -output json -ignore-missing-schemas \
      -kubernetes-version "$KUBERNETES" -cache "$CACHE" "$work/render.yaml")" || status=1
    undelivered "$report" && [[ "$attempt" -lt 4 ]] || break
    sleep "$((attempt * RETRY_SECONDS))"
  done
  if ! jq -e '.summary' <<<"$report" >/dev/null 2>&1; then
    echo "  kubeconform gave no report: ${report:0:300}"
    return 1
  fi
  jq -r '.resources[] | select(.status == "statusInvalid" or .status == "statusError")
    | "  \(.kind) \(.name): \(.msg)"' <<<"$report"
  read="$(jq '.summary | .valid + .invalid + .errors + .skipped' <<<"$report")"
  if [[ "$documents" -eq 0 || "$read" -ne "$documents" ]]; then
    echo "  kubeconform read $read of $documents rendered documents"
    return 1
  fi
  [[ "$status" -eq 0 ]] || return 1
  jq -r --arg k "$KUBERNETES" '"  \(.summary.valid) documents satisfy the Kubernetes \($k) schemas"
    + (if .summary.skipped > 0 then
        ", no schema is published for: " + ([.resources[] | select(.status == "statusSkipped") | "\(.kind) \(.name)"] | join(", "))
      else "" end)' <<<"$report"
}

self_test() {
  local failures=0 case_name want got
  cat >"$work/good" <<'YAML'
apiVersion: v1
kind: ConfigMap
metadata:
  name: probe
data:
  key: value
---
apiVersion: v1
kind: Service
metadata:
  name: probe
spec:
  ports:
    - port: 80
YAML
  sed 's/^spec:$/specification: {}\nspec:/' "$work/good" >"$work/unknown-field"
  sed 's/port: 80/port: eighty/' "$work/good" >"$work/wrong-type"
  printf '# no document\n' >"$work/empty"
  for case_name in good:0 unknown-field:1 wrong-type:1 empty:1; do
    want="${case_name##*:}" got=0
    check "$work/${case_name%%:*}" >"$work/answer" 2>&1 || got=1
    if [[ "$got" != "$want" ]]; then
      echo "manifest-schemas self-test: ${case_name%%:*} gave $got, wanted $want: $(cat "$work/answer")" >&2
      failures=$((failures + 1))
    fi
  done
  # A stand-in whose first answer lacks a schema: the gate asks again. One that
  # never gets it is refused.
  RETRY_SECONDS=0
  kubeconform() {
    local asked
    asked="$(cat "$work/asked")"
    echo $((asked + 1)) >"$work/asked"
    if [[ "$asked" -lt "$UNDELIVERED" ]]; then
      echo '{"resources":[{"kind":"Service","name":"probe","status":"statusError","msg":"failed downloading schema at x"}],"summary":{"valid":1,"invalid":0,"errors":1,"skipped":0}}'
      return 1
    fi
    echo '{"resources":[],"summary":{"valid":2,"invalid":0,"errors":0,"skipped":0}}'
  }
  for case_name in 1:0 9:1; do
    UNDELIVERED="${case_name%%:*}" want="${case_name##*:}" got=0
    echo 0 >"$work/asked"
    check "$work/good" >"$work/answer" 2>&1 || got=1
    if [[ "$got" != "$want" ]]; then
      echo "manifest-schemas self-test: $UNDELIVERED failed download(s) gave $got, wanted $want: $(cat "$work/answer")" >&2
      failures=$((failures + 1))
    fi
  done
  [[ "$failures" -eq 0 ]] || return 1
  echo "manifest-schemas self-test: OK (a good manifest passes; an unknown field, a wrong type and an empty render are refused; a failed download is asked for again)"
}

case "${1:-}" in
  --self-test) self_test ;;
  "") echo "usage: $0 <rendered-manifests.yaml> | --self-test" >&2; exit 2 ;;
  *) check "$1" ;;
esac
