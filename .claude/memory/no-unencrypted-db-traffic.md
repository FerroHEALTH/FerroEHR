<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

---
name: no-unencrypted-db-traffic
description: No shipped config, compose file, probe or hosted box in the family connects to PostgreSQL without verified TLS; unverified_transport is an operator escape hatch only
metadata:
  type: feedback
---

Every database connection the family ships uses TLS 1.3 with the server verified (`sslmode=verify-full` and `sslrootcert`). That covers quickstart compose files, deployment probes, Helm test values and the hosted sandbox boxes. A test PostgreSQL gets a development CA from a one-shot init service, on the same pattern as FerroPIX's `audit-sink-tls`. FerroPIX's `[db] unverified_transport` stays as a documented escape hatch for operators, but no committed example sets it, and a guard fails if one does (owner, 2026-12-06: "this is not acceptable to have unsecure trafic").

**Why:** the FerroEHR v6.0.0-rc4 preparation switched `unverified_transport` on for the compose, hospital-probe and sandbox PostgreSQL, and the owner rejected shipping unencrypted traffic.

**How to apply:** when a product's own database client cannot verify a server certificate, treat it as a defect to fix. Never work around it with a non-verifying mode. A release candidate waits for this. Related: [[hosted-ops-approved]], [[ferroehr-v6-rc-first]].
