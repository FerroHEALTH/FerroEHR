---
name: console-screens-in-ci
description: Checks a FerroHEALTH console's pages through CI's Playwright run with axe and its screenshots, never a local browser, container or e2e run. Use when adding a page or a journey, when a change moves a pixel, before a UI pull request merges, or when a reviewer needs to see a screen.
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Screens and axe in CI

The family runs browsers, containers and end-to-end tests in CI only. On
a developer machine run `cargo test`, `cargo clippy`, `npm run check`,
`npm run types:check`, `npm test` and `npm run build`; never Playwright, a
browser, a Playwright MCP server, `docker` or `podman`.

## The journey

- Each page has a Playwright journey under the console's e2e folder that
  opens it in its states (loaded, empty, refused, loading) and scans it
  with `@axe-core/playwright` on the tags `wcag2a`, `wcag2aa`, `wcag21a`,
  `wcag21aa` and `wcag22aa`, after finite animations end.
- Light and dark projects, at desktop and phone width; a "Content Security
  Policy" console message fails the run.
- Assertions find elements by role and accessible name, never by a CSS
  class.
- A known axe violation is fixed, never excluded, and no test is weakened,
  skipped or deleted to go green.

## The screenshots

- Every journey saves a screenshot of each state; CI uploads them as an
  artifact.
- A full-page capture renders the page at scroll 0 and photographs past
  the screen, so `PageHeader`'s sticky phone action bar would sit where the
  first screen ends. Before capturing a phone page that is taller than the
  screen and shows `[data-slot="page-actions"]`, set
  the viewport to the page's `scrollHeight`, then restore it, so the bar
  draws after the last card as on the canvas.
- Before a pull request that moves a pixel merges, download the artifact
  (`gh run download <run> -n <artifact>`) and look at every screen it
  touches, in light and dark and at phone width, against the approved
  canvas the issue names. Improve what does not match; green tests are not
  done.
- The pull request body says, per screen and state, what was looked at
  and what was fixed. Screenshots stay artifacts and are never committed.
