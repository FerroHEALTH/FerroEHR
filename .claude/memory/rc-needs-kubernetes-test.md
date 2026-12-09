---
name: rc-needs-kubernetes-test
description: No FerroEHR release candidate is cut until the Helm chart is proven on a local Kubernetes cluster run under podman
metadata:
  type: feedback
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

Before cutting a FerroEHR release candidate (v6.0.0-rc1 and later), the Kubernetes deployment is tested end to end on a local cluster under podman (kind or minikube with the podman driver). The test covers install, readiness and probes, migrations under several replicas, a REST round trip, the viewer, `helm upgrade` within v6 with the data kept (v6 is the first stable release: no 5.x-to-6 migration, users reimport), restarts, and the documented security settings (owner, 2026-11-27).

**Why:** the owner said "we can not release an RC if the kubernetes is broken", and the chart had never been exercised outside chart linting.

**How to apply:** the rc cut waits for that test issue to close (FerroEHR v6.0.0 milestone). Follow the podman lock rule in v6-common.md, and leave the hosted sandbox boxes alone. Related: [[ferroehr-v6-rc-first]].
