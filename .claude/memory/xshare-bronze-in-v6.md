<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

---
name: xshare-bronze-in-v6
description: the xShare industry label Bronze (EEHRxF Yellow Button Download and One-time Share) is part of FerroEHR v6.0.0, with eIDAS- and GDPR-compliant authentication; Silver follows (owner 2026-11-23)
metadata:
  type: project
---

The xShare industry label at Bronze level is in scope for v6.0.0. Every
statement on the Yellow Button Declaration of Conformity must be true of the
running system: an authenticated individual downloads at least one EHDS
priority category as an EEHRxF FHIR bundle, and shares it once through a
time-limited SMART Health Link. Authentication complies with eIDAS and GDPR,
and the bundles carry the required codes and patient metadata and pass the
automated validation. Silver (produce and consume, Gazelle testing) follows.

**Why:** the owner wants the label: "make bronze part of v6 ... so the SMART
is also proper eIDAS and GDPR and everything is properly done".

**How to apply:** the orchestrator prepares the self-assessment answers with
evidence; Cadasto, as the legally established organisation, submits the form,
never an agent. The "real medical data" statement is the owner's call, since
nothing runs in production. Related: [[ferroehr-v6-major]],
[[ferrohealth-not-in-production]].
