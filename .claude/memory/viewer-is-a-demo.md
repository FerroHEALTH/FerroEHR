---
name: viewer-is-a-demo
description: The FerroEHR Viewer is a demo and showcase only, never an EPD in production; integrators build their own EPD on the FerroEHR CDR, so viewer work stays simple
metadata:
  type: project
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

The FerroEHR Viewer exists for demonstration: it shows what the CDR can do. It is not an EPD (electronic patient record application) and will never run in production. Production users run the FerroEHR CDR and build their own EPD on top of it (owner, 2026-11-26).

**Why:** the owner said so when a viewer design started growing infrastructure for production concerns (a shared Valkey session store for several viewer replicas, a sealed-versus-memory session split for the justification reason).

**How to apply:** keep viewer and console designs as simple as the demo needs: one instance, the memory session store, no high-availability or scale-out machinery. The viewer still shows every v6 server feature (the demo's purpose), correctly and securely, but production-grade engineering goes into the CDR and its APIs, which integrators' EPDs call. When a viewer task proposes new infrastructure, ask whether the CDR's API is the right place instead. Related: [[ferrohealth-not-in-production]], [[no-half-solutions]].
