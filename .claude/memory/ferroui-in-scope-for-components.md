---
name: ferroui-in-scope-for-components
description: Workers may change FerroUI to add or improve components a product needs; FerroUI is no longer excluded for that
metadata:
  type: feedback
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

FerroUI may be updated, refactored or improved when a product needs a component or a fix (owner 2026-11-26: "you are also allowed to update and or refactor or improve the FerroUI repo ... there should the components go"). This narrows the earlier exclusion of FerroUI from overnight work: FerroUI is worked when a product's UI needs it, and improvements found there may be made too.

**Why:** a missing component belongs in FerroUI, never as a local copy in a product, and waiting for someone else to add it stalls the product.

**How to apply:** a worker that needs a component builds it in FerroUI (issue, PR, release through FerroUI's own process; the orchestrator tags), then the product takes the release. ShareOnboarding-style unrelated FerroUI work still needs a reason from a product.
