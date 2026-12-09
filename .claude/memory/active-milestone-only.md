<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

---
name: active-milestone-only
description: every workable issue goes into the release being worked on now; the far milestones (v0.1.0, v1.0.0) only hold work blocked on another release or upstream (owner 2026-11-24, every family repo)
metadata:
  type: feedback
---

An issue that can be worked on goes into the milestone of the release that is
being worked on now, never a later one that will sit for a while. The far
milestones (FerroBRIDGE v0.1.0, FerroSMART ferrosmart-v1.0.0) hold only work
that waits on another release or on upstream, labelled `blocked-upstream`.
Owner, 2026-11-24: "1.0.0 is just a placeholder for blocked" and "that
milestone will be stuck for a while".

**Why:** issues filed into a later milestone drift and are never finished.

**How to apply:** at filing, pick the active release milestone of that repo;
create the next one only when the current release is cut. When a release must
ship without an item, move that item to the next active release, not to the
blocked placeholder. Related: [[act-on-the-named-scope]].
