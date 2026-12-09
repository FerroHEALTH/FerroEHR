---
name: never-delete-tags
description: A pushed release tag is never deleted or moved; a wrong tag is superseded by the next patch version
metadata:
  type: feedback
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

A pushed release tag is never deleted or re-pushed, even when it sits on the wrong commit and nothing was published from it (owner 2026-11-25, on `ferrohealth-server-v0.12.3`).

**Why:** a tag is a public, immutable record; consumers and provenance may already reference it.

**How to apply:** leave the wrong tag in place, cut the next patch version from a release PR on main, and tag that. The manual publish lane only recovers a release at its own tag, so it cannot publish from main.
