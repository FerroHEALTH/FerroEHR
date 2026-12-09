---
name: recheck-blocked-issues
description: Blocked and upstream-report issues are re-checked against upstream on a cadence; the open list never only grows
metadata:
  type: feedback
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

The owner (2026-12-07) found that issues pile up, and that blocked-upstream and upstream-report issues are never looked at again once filed. Every open issue in every family repository is re-checked against today's facts. Each one either:
- is done now;
- names a still-live blocker; or
- is closed with evidence: done, obsolete, duplicate, or fixed upstream.

**Why:** an issue that is filed and then never revisited hides work that has become doable, and it hides upstream fixes that already landed.

**How to apply:**
- The orchestrator runs an open-issue audit across all repositories at least once per release cycle and whenever the owner asks. The method is in the audit brief: classify each issue, re-check each upstream link with its URL and date, and post a dated re-check comment on each blocked issue.
- A worker that files an upstream-report or blocked issue also records the upstream link that will show when it clears.
- Related: [[active-milestone-only]], [[no-parking-behind-cascades]].

**Apply, don't only recommend (owner, 2026-12-08):** the 2026-12-07 audit only wrote recommendations, nothing moved, and the owner saw "no movement at all". An audit pass applies its result on the tracker directly: it closes with evidence, sets the active milestone, creates the next active milestone where one is missing, and posts dated re-checks. Only owner questions and unsure closures go back as a list. A repository's own triage rule (for example FerroEHR's `cnf-triage.md`) outranks the generic audit brief.
