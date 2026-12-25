#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Vendor the Kubernetes JSON schemas the chart's manifests are checked against
# (#8371), for the oldest Kubernetes the chart admits (`kubeVersion`).
#
# The gate (deploy/helm/gates/manifest-schemas.sh) reads them from the tree, so
# no run asks the network for a schema. A kind the chart starts to render needs a
# line in KINDS and a run of this script; until then the gate refuses it.
#
# Upstream: github.com/yannh/kubernetes-json-schema at the commit below, made
# from the OpenAPI document of each Kubernetes release; Apache-2.0 (LICENSE
# vendored alongside).
set -euo pipefail

HELM_DIR="$(cd "$(dirname "$0")/../.." && pwd)/deploy/helm"
ROOT="$HELM_DIR/schemas"

REPO="yannh/kubernetes-json-schema"
COMMIT="d1c4696e4196b30341bd6831f1eaead0585ce936"
KUBERNETES="$(sed -nE 's/^kubeVersion: *">=([0-9]+\.[0-9]+\.[0-9]+).*/\1/p' "$HELM_DIR/ferroehr/Chart.yaml")"
[[ -n "$KUBERNETES" ]] || { echo "Chart.yaml names no kubeVersion floor" >&2; exit 1; }
SET="v${KUBERNETES}-standalone-strict"

# Each kind as upstream names its file: the kind, its group and its version.
KINDS=(
  configmap-v1
  cronjob-batch-v1
  deployment-apps-v1
  horizontalpodautoscaler-autoscaling-v2
  ingress-networking-v1
  job-batch-v1
  networkpolicy-networking-v1
  poddisruptionbudget-policy-v1
  secret-v1
  service-v1
  serviceaccount-v1
)

mkdir -p "$ROOT/$SET"
fetch() {
  curl -fsSL --retry 5 --retry-all-errors --proto '=https' --proto-redir '=https' \
    "https://raw.githubusercontent.com/${REPO}/${COMMIT}/$1" -o "$2"
  echo "vendored ${2#"$HELM_DIR"/} @ ${COMMIT}"
}

fetch LICENSE "$ROOT/LICENSE"
for kind in "${KINDS[@]}"; do
  fetch "$SET/$kind.json" "$ROOT/$SET/$kind.json"
done

cat >"$ROOT/PROVENANCE.md" <<EOF
# Provenance

- Upstream: https://github.com/${REPO}
- Ref: commit \`${COMMIT}\`
- Files: \`${SET}/\`, the schemas of the kinds the chart renders for Kubernetes
  ${KUBERNETES}, the floor of its \`kubeVersion\`; \`LICENSE\` (Apache-2.0)
- Fetched by: \`scripts/vendor/kubernetes-schemas.sh\`. Never hand-edit; re-run
  the script to update (.claude/rules/vendored-corpora.md)
- Consumer: \`deploy/helm/gates/manifest-schemas.sh\`, run by
  \`deploy/helm/validate.sh\` over every render of the chart
EOF
echo "wrote ${ROOT#"$HELM_DIR"/}/PROVENANCE.md"
