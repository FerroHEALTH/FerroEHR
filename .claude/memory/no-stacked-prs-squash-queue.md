---
name: no-stacked-prs-squash-queue
description: The FerroHEALTH merge queues squash, so stacked PRs conflict once the lower one lands; land one PR at a time, or let the top PR carry the stack and close every issue it delivers
metadata:
  type: feedback
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

The merge queues in the FerroHEALTH repositories squash-merge. A PR stacked on another always goes UNMERGEABLE once the PR below it lands, because the squash commit replaces the branch history the upper PR was built on. Seen on 2026-11-26 in FerroEHR (#6708 and #6712 behind #6709 and #6713), in FerroSMART (#914 to #916 behind #917), and when #6714's squash emptied #6667 and #6679 without closing their issues.

**Why:** each such collision cost a dequeue, a merge of main, a re-run of CI on a saturated runner pool, and issues left open that the squash delivered but did not close.

**How to apply:** brief workers to open one PR at a time and merge main in before opening the next. When a stack already exists, the top PR carries it and its body has one `Closes #N` line per issue it delivers; the lower PRs are closed with a comment naming the merged one. After any squash merge that carried other PRs' work, check that every delivered issue actually closed. Related: [[worker-scratch-subfolders]].
