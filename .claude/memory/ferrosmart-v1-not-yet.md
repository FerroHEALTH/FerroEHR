---
name: ferrosmart-v1-not-yet
description: Do not start work on FerroSMART's ferrosmart-v1.0.0 milestone until the owner says so
metadata:
  type: feedback
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

Do not start the FerroSMART `ferrosmart-v1.0.0` milestone (owner 2026-11-26: "do not start SMART 1.0.0").

**Why:** the owner holds that milestone back; FerroSMART work happens only in the milestones the owner opens.

**How to apply:** start no worker on ferrosmart-v1.0.0 issues and never count it as free work when slots open; FerroSMART crate releases other products need (ferrohealth-smart, -authz, -session) still go ahead when a dependant needs them.

What another product needs from FerroSMART before its next milestone ships as its own small release (a crate milestone named as its tag, or a ferrosmart patch release), never by starting ferrosmart-v1.0.0.
