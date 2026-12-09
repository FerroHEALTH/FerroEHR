<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

---
name: file-upstream-reports
description: upstream reports are filed on the upstream's own tracker, after an independent check against the current spec text (owner 2026-12-08)
metadata:
  type: feedback
---

The owner wants FerroHEALTH to contribute back: the defects, contradictions and silences recorded in `upstream-report` issues (FerroFED #212 and the like) are filed on the upstream's own tracker as human-readable issues, including every point where a specification conflicts with the EHDS Regulation, the GDPR or other EU law. On 2026-12-08, 71 reports went to syntaric/openehr-federation-spec as #8 to #78. This replaces the older practice of keeping the report only in-repo.

**Why:** the owner: "we should contribute back", and a report kept in our tracker never reaches the people who can fix the text.

**How to apply:** before posting, re-check every report against the upstream's current text, de-duplicate against its open issues and PRs, and have a second worker who never saw the drafts verify each quote and EU-law citation (the 2026-12-08 check found 5 small quote slips and 1 report to withdraw). No AI attribution, no internal names, never the privileged MyHealth@EU catalogue text. Public posting under the owner's account is the owner's call each time: workers draft, the owner approves. Related: [[recheck-blocked-issues]].
