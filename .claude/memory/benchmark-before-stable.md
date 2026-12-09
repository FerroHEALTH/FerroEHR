---
name: benchmark-before-stable
description: Benchmarks never block a release candidate, but every product measures performance against its previous release before a stable release; FerroHEALTH ships enterprise-grade, not slow, software
metadata:
  type: feedback
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

A release candidate is cut without waiting on benchmark work: the FerroEHR 8,000 ops/s programme (#6236 to #6238, #6325) moved to v6.1.0 (owner, 2026-11-28). Before a stable or final release, the product re-runs its benchmark against the previous release and no regression ships unfixed or unaccepted (FerroEHR #6815 for v6.0.0).

The same holds for every product: "we should not create slow mechanisms that are not enterprise-grade software". Each product keeps a perf gate measured against its last published release in its release lane; FerroSMART (#1012) and FerroAUDIT (perf-gate issue in v0.33.0) were the two without one.

**Why:** the owner wants enterprise-grade performance across the family, but performance work must not hold back a release candidate.

**How to apply:** never block an rc on a benchmark issue; always schedule the pre-final benchmark run, and give any product without a perf gate one. Related: [[rc-needs-kubernetes-test]].
