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
- Photograph a page that is longer than the screen in a window as tall as
  the page: set the viewport to its `scrollHeight`, take the screenshot,
  then restore it. Playwright's `fullPage` lays the page out in a sliver for
  a moment, so the sidebar takes the desktop for a phone and an open menu is
  gone from the picture, and a sticky bar sits where the first screen ends.
  A page whose table grows with the window never fits one, and keeps
  `fullPage`.
- Photograph an open menu, a dialog or a chart being pointed at as the
  screen shows it, without `fullPage`, and assert after it that what was
  open still is. FerroUI's `tests/e2e/photograph.ts` does all of this.
- Before a pull request that moves a pixel merges, download the artifact
  (`gh run download <run> -n <artifact>`) and look at every screen it
  touches, in light and dark and at phone width, against the approved
  canvas the issue names. Improve what does not match; green tests are not
  done.
- Compare them with the screenshots of the last run on `main`, and explain
  every difference, not the largest ones:

  ```sh
  node .claude/skills/console-screens-in-ci/scripts/compare-captures.mjs OLD_DIR NEW_DIR
  ```

  It prints each place that differs once, with all the screens that differ
  there, the smallest place first, and leaves none out. Go through the whole
  list. Name for each place what changed and why; open the screens of a place
  you cannot name, old beside new. A close button that lay on top of the
  product switcher was 266 pixels on a phone, and went unseen through three
  releases because the differences were read by size, from the top.
- Expect some that are no change: a clock, a request id, today in a
  calendar, a step of one or two along an edge. Say so of each, after you
  have looked. A difference that comes and goes between two runs of the same
  code is one of these; compare two such runs when you are not sure.
- When you change a shared component, look for the screens that use it in a
  way its own tests do not: a page that scrolls a region inside a sheet, a
  menu that hides a part of one.
- The pull request body says, per screen and state, what was looked at
  and what was fixed. Screenshots stay artifacts and are never committed.
