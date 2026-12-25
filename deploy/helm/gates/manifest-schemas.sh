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
# A schema that did not arrive says nothing about the chart, so the gate asks again
# with growing pauses before it fails, and then names the download (#8382).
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
# The seconds between two attempts to fetch a schema that did not arrive.
PAUSES=(5 15 45 90)

# kubeconform over the render, asked again while a schema did not arrive.
judge() {
  local pause report status
  for pause in "${PAUSES[@]}" last; do
    status=0
    report="$(kubeconform -strict -summary -verbose -output json -ignore-missing-schemas \
      -kubernetes-version "$KUBERNETES" -cache "$CACHE" "$work/render.yaml")" || status=1
    if [[ "$report" != *"failed downloading schema"* ]]; then break; fi
    if [[ "$pause" == last ]]; then
      echo "  a schema did not arrive after $((${#PAUSES[@]} + 1)) attempts; the chart was not judged" >&2
      break
    fi
    sleep "$pause"
  done
  printf "%s" "$report"
  return "$status"
}

check() {
  local render="$1" documents report read status=0
  cp "$render" "$work/render.yaml"
  documents="$(yq -o=json -I=0 'select(. != null)' "$work/render.yaml" | grep -c . || true)"
  report="$(judge)" || status=1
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
  # A stand-in that answers the first $1 calls as a download that failed.
  for case_name in 2:0 9:1; do
    want="${case_name##*:}" got=0
    echo 0 >"$work/calls"
    (
      # shellcheck disable=SC2329 # judge calls it
      kubeconform() {
        local calls=$(($(cat "$work/calls") + 1))
        echo "$calls" >"$work/calls"
        if [[ "$calls" -le "${case_name%%:*}" ]]; then
          echo '{"resources":[{"kind":"Service","name":"probe","status":"statusError","msg":"failed downloading schema at x"}],"summary":{"valid":1,"invalid":0,"errors":1,"skipped":0}}'
          return 1
        fi
        echo '{"resources":[],"summary":{"valid":2,"invalid":0,"errors":0,"skipped":0}}'
      }
      PAUSES=(0 0 0 0)
      check "$work/good"
    ) >"$work/answer" 2>&1 || got=1
    if [[ "$got" != "$want" ]]; then
      echo "manifest-schemas self-test: a schema missing ${case_name%%:*} times gave $got, wanted $want: $(cat "$work/answer")" >&2
      failures=$((failures + 1))
    fi
  done
  [[ "$failures" -eq 0 ]] || return 1
  echo "manifest-schemas self-test: OK (a good manifest passes; an unknown field, a wrong type and an empty render are refused; a schema that arrives late is waited for, one that never does is named)"
}

case "${1:-}" in
  --self-test) self_test ;;
  "") echo "usage: $0 <rendered-manifests.yaml> | --self-test" >&2; exit 2 ;;
  *) check "$1" ;;
esac
