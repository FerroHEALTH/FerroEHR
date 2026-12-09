<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

---
name: no-openehr-sm-citations
description: the openEHR SM (Service Model) is never cited as an authority in any family repo, because SM is being deprecated (owner 2026-12-01)
metadata:
  type: feedback
---

Never cite the openEHR SM (Service Model, including the Platform Admin
Service and its `I_*` interfaces) for a design, a NOTE or a conformance
claim. Owner, 2026-12-01: "we will never citate the openEHR SM because SM
will be depricated".

**Why:** SM is on its way out, so a citation to it would point at a text
that stops being an authority.

**How to apply:** for openEHR service behaviour cite ITS-REST (and the RM,
AM, AQL and BASE specifications) instead. If only SM covers a question,
say so plainly; do not lean on SM. Related: [[official-specs-lead]].
