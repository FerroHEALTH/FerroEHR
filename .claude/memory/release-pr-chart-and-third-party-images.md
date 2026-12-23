---
name: release-pr-chart-and-third-party-images
description: Every release ships a chart version above the last tag's, raised by a chart change since that tag or by the release PR; the chart lane's image read-back judges first-party images only, third-party tags (FerroTERM) are legitimately not X.Y.Z
metadata:
  type: feedback
---

At the v4.3.0 cut (2026-09-14) the release PR went red on `chart-version-guard` because only `appVersion` was bumped: every release needs a chart `version` of its own, above the last tag's. The `chart` leg then refused the packaged chart because `artifacthub.io/images` carried `ghcr.io/rubentalstra/ferroterm:0.1.3`, a third-party image whose tag can never equal the FerroEHR version; #3376 made the read-back judge first-party images only, and `publish-chart.yml` dispatch was the recovery lane.

**Why:** the release procedure has two chart steps that are easy to skip, and a sibling product's image tag is not a release-consistency defect.

**How to apply:** `scripts/checks/chart-version-guard.sh` and the preflight say whether `version:` in `Chart.yaml` is free; raise it in the release PR when no chart change since the last tag did; a chart-leg refusal naming a `ferroterm` (or other sibling) image is a lane bug, not a release bug. Related: [[session-workflow-gotchas]].
