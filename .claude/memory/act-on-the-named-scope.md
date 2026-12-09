<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

---
name: act-on-the-named-scope
description: a bulk action on issues, PRs or repos covers only the repository or set the owner named; it is never widened to the whole family on the orchestrator's own reading (owner 2026-11-23)
metadata:
  type: feedback
---

When the owner asks for an action on one repository's issues or PRs, the
orchestrator does it there and nowhere else. Widening it to every family
repository needs the owner's words. Owner, 2026-11-23, after the orchestrator
began closing every family repository's upstream-report issues when only
FerroSMART's were meant: "not across the family, only in SMART for now".

**Why:** a bulk close, merge or edit across twelve repositories is hard to
undo and changes trackers the owner did not ask about.

**How to apply:** take the scope from the owner's message: the repository
of the issues they pasted or linked, or the one they name. For other
repositories, say that the same applies there and let the owner decide.
Related: [[decide-dont-ask]].
