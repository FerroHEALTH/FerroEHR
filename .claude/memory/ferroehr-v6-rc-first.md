---
name: ferroehr-v6-rc-first
description: FerroEHR v6.0.0 ships as release candidates first; the stable tag waits for the owner after hosted-box testing
metadata:
  type: project
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

FerroEHR v6.0.0 is cut as release candidates first (`v6.0.0-rc1`, `-rc2`, ...), and the stable `v6.0.0` only after the owner has tried it, including on the hosted box, possibly days later (owner 2026-11-25). Work on the v6.0.0 milestone continues between candidates.

**Why:** a release this large will surface issues once it runs on the hosted box, and those get fixed before the stable cut.

**How to apply:** cut `v6.0.0-rc1` on the orchestrator's own call once the v6.0.0 milestone has no open issue (owner 2026-11-25: "you can cut an rc when v6 is empty"), never before. Before the rc, every compose file and deployment default that names a sibling product (FerroPIX, FerroTERM and any other family image) is moved to that product's latest released version, so the rc is tested against the latest family. An rc tag finishes no milestone and keeps the changelog fragments for the stable cut (docs/release.md; worker E16's notes list the files an rc touches). The Zstandard draft GHSA-65wm-j22v-56c3 is closed as not affected (owner 2026-12-18); GHSA-rjw3-cghq-45jm and GHSA-gwh2-7hjm-4pj4 publish with the stable v6.0.0 tag. Never cut the stable tag without the owner.

**Sandbox (owner, 2026-12-06):** every release candidate is also deployed to the hosted sandbox (https://sandbox.ferroehr.eu/) once its release run succeeds, so the owner can try it there; this overrides the default that a pre-release leaves the sandbox alone.

**rc4 (owner, 2026-12-06):** the owner tried v6.0.0-rc4 on the sandbox and confirmed it works (login and everything). The final still waits on #6815 (capacity benchmark against 5.x), #7084 (fixable HIGH/CRITICAL image findings) and the open v6.0.0 perf issues, then on the owner's explicit go for the stable tag.

**v6 scope (owner, 2026-12-07):** v6 is the major release, so as much work as possible lands in v6.0.0, large changes included; nothing is pushed to v6.1.0 to keep v6 small. A worker brief never routes FerroEHR work to v6.1.0 because it is big.
