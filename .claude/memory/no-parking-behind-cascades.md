---
name: no-parking-behind-cascades
description: Never park finished work because it forces a family version cascade (a fhir-types minor, ihe-* bumps); run the cascade at once across the repos
metadata:
  type: feedback
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

When a change forces a new minor of a shared crate (fhir-types, ihe-atna, ihe-iti and the like) and so a release in every product that uses it, run that cascade straight away. Do not park the change in a later "blocked" milestone waiting for a planned pass.

**Why:** on 2026-11-27 the owner objected to FerroBRIDGE #2276 (the fhir-types 0.4.0 normalized-concept overlay) sitting as a draft in v0.2.0: "why park it then the other repo's also need to change ... we are waiting for something that maybe never happens". The other repos may need the change too, and parked work rots behind main.

**How to apply:** land the change, release the shared crate, then start one worker per downstream repo (FerroAUDIT for ihe-atna, FerroPIX for ihe-iti, then FerroFED, FerroEHR, FerroBRIDGE) in the same round, with exact briefs of what each must change. Related: [[no-half-solutions]], [[releases-before-v0-1-0]].
