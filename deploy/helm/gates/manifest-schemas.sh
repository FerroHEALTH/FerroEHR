#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# Every document of a rendered chart must satisfy the Kubernetes JSON schema of
# its kind, at the oldest Kubernetes the chart admits (`kubeVersion`), with no
# unknown field. kubeconform reads only a file whose name ends in a manifest
# suffix and answers 0 for one it did not read, so the render is handed over as
# `.yaml` and the count it reports is held to the number of documents (#8064).
# The schemas are vendored (schemas/PROVENANCE.md), so a run asks the network for
# nothing. A custom resource, whose schema Kubernetes does not publish, is named in CUSTOM; any other kind without a vendored schema is refused.
#
# Usage: deploy/helm/gates/manifest-schemas.sh <rendered-manifests.yaml>
#        deploy/helm/gates/manifest-schemas.sh --self-test
# Needs kubeconform, yq and jq. No specification governs this gate: our own design.
set -euo pipefail

HELM_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
KUBERNETES="$(sed -nE 's/^kubeVersion: *">=([0-9]+\.[0-9]+\.[0-9]+).*/\1/p' "${HELM_DIR}/ferroehr/Chart.yaml")"
[[ -n "$KUBERNETES" ]] || { echo "manifest-schemas: Chart.yaml names no kubeVersion floor" >&2; exit 1; }

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
# The vendored schemas, by the name upstream gives each file.
SCHEMAS="${HELM_DIR}/schemas/v${KUBERNETES}-standalone-strict"
# The custom resources the chart renders, as kubeconform names a kind to skip.
CUSTOM="monitoring.coreos.com/v1/ServiceMonitor"

check() {
  local render="$1" documents report read status=0
  cp "$render" "$work/render.yaml"
  documents="$(yq -o=json -I=0 'select(. != null)' "$work/render.yaml" | grep -c . || true)"
  report="$(kubeconform -strict -summary -verbose -output json -skip "$CUSTOM" \
    -kubernetes-version "$KUBERNETES" \
    -schema-location "$SCHEMAS/{{.ResourceKind}}{{.KindSuffix}}.json" "$work/render.yaml")" || status=1
  if ! jq -e '.summary' <<<"$report" >/dev/null 2>&1; then
    echo "  kubeconform gave no report: ${report:0:300}"
    return 1
  fi
  if grep -q "could not find schema" <<<"$report"; then
    echo "  a kind has no vendored schema: name it in scripts/vendor/kubernetes-schemas.sh and run that"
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
  sed 's/^kind: Service$/kind: Endpoints/' "$work/good" >"$work/no-schema"
  printf '# no document\n' >"$work/empty"
  for case_name in good:0 unknown-field:1 wrong-type:1 no-schema:1 empty:1; do
    want="${case_name##*:}" got=0
    check "$work/${case_name%%:*}" >"$work/answer" 2>&1 || got=1
    if [[ "$got" != "$want" ]]; then
      echo "manifest-schemas self-test: ${case_name%%:*} gave $got, wanted $want: $(cat "$work/answer")" >&2
      failures=$((failures + 1))
    fi
  done
  [[ "$failures" -eq 0 ]] || return 1
  echo "manifest-schemas self-test: OK (a good manifest passes; an unknown field, a wrong type, a kind without a schema and an empty render are refused)"
}

case "${1:-}" in
  --self-test) self_test ;;
  "") echo "usage: $0 <rendered-manifests.yaml> | --self-test" >&2; exit 2 ;;
  *) check "$1" ;;
esac
