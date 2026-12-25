# Provenance

- Upstream: https://github.com/yannh/kubernetes-json-schema
- Ref: commit `d1c4696e4196b30341bd6831f1eaead0585ce936`
- Files: `v1.36.0-standalone-strict/`, the schemas of the kinds the chart renders for Kubernetes
  1.36.0, the floor of its `kubeVersion`; `LICENSE` (Apache-2.0)
- Fetched by: `scripts/vendor/kubernetes-schemas.sh`. Never hand-edit; re-run
  the script to update (.claude/rules/vendored-corpora.md)
- Consumer: `deploy/helm/gates/manifest-schemas.sh`, run by
  `deploy/helm/validate.sh` over every render of the chart
