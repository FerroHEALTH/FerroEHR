---
name: releases-before-v0-1-0
description: Products heading to v0.1.0 keep cutting v0.0.x releases for work that must ship before it; v0.1.0 holds the stable release with full docs
metadata:
  type: project
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

FerroBRIDGE (v0.0.30), FerroFED (v0.0.22) and FerroPIX (v0.0.45) are still on the v0.0.x line. Work that has to ship before their v0.1.0 goes into the current or next v0.0.x milestone and is released as v0.0.x, never parked in v0.1.0 (owner 2026-11-26: "if you need to do things before 0.1.0 then we need to keep going with 0.0.45 for it or whatever number is there now").

**Why:** v0.1.0 is the first stable release of each product, with the documentation rewrite and the quality pass done; it should not hold up work that is ready now.

**How to apply:** file and milestone new work in the active v0.0.x milestone; create the next v0.0.(x+1) when the active one is cut; v0.1.0 (and FerroTERM's v0.5.0, FerroSMART's ferrosmart-v0.9.0) hold the docs rewrite and what the stable release needs, nothing urgent. See [[active-milestone-only]].

FerroPIX (owner 2026-11-26): v0.0.46 is the next v0.0.x milestone for ready work; v0.1.0 holds the documentation rewrite (#826); v0.2.0 holds the large performance programme (#752, #712). Upstream reports stay without a milestone.
