---
name: every-measure-a-badge
description: Every conformance measurement a FerroHEALTH product makes shows as a README badge generated from the committed data and held by CI, as FerroBRIDGE does
metadata:
  type: feedback
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

Each product's README shows a badge for every conformance result it measures: pass lists, corpora, self-assessment tables, hand-run modes, profile examples, post-quantum and so on. Each badge is shields.io endpoint JSON generated from the committed data by the repo's own script, never typed by hand, and a CI check fails when the JSON and the data disagree. The badge states its denominator. It stays short: the label names the spec and version in a few words, and the message is the count (`364/383`, plus at most one short word or a date for a hand-run result). The breakdown of n/a, upstream, deviation and open items with their reasons lives on the conformance page the badge links to, never in the badge text; the generator fails a badge whose label or message runs long (owner, 2026-11-27: "some of them are so extremely long").

Around the badges the README stays minimal: a heading and the badges, at most one short line, never explanatory paragraphs (deviations, grounds and what a count covers live on the linked page). A badge never says "by hand" or carries a date; a result CI can legally run runs in a scheduled CI lane (licensed content fetched at run time, never committed), and only what truly cannot run in CI is measured by hand, with its date on the linked page (owner, 2026-11-27: "way too much text around the badges", "hand written with a date looks unprofessional").

**Why:** the owner pointed at FerroTERM #1391 and said "do we also add proper badges to the readme like what we do for BRIDGE ... we miss a lot of these things in TERM and maybe in others". FerroBRIDGE had 81 badge lines; the others had 15 to 40, and measured results such as FerroTERM's hand-run modes had none.

**How to apply:** whenever a measurement is added or re-measured, its badge comes with it in the same PR. Related: [[challenge-every-conformance-gap]].
