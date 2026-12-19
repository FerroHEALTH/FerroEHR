---
name: console-components
description: Builds a FerroHEALTH console page from @ferrohealth/ui and the shadcn v4 registry (Base UI), in that order, and adds our own code only for what is FerroHEALTH's. Use when creating or changing a page, layout or component under a console's resources/js/, or when choosing where a piece of UI comes from.
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Console components

A console page is assembled, not drawn. Look for each piece in this order
and stop at the first that has it.

1. **`@ferrohealth/ui`**, pinned exactly in the console's `package.json`.
   It holds what must look the same in every product: the shell
   (`AppShell`, shadcn's `sidebar-07`), `PageHeader`, `DataTable`, the
   status badges, empty and error states, the common pages (sign-in,
   signed out, session expired, 403, 404, unavailable, preferences, help,
   audit trail), the flow layer (`@ferrohealth/ui/flow`, React Flow with
   elkjs) and the shadcn primitives. Its API at the pinned version is
   `docs/api.md` in FerroUI at the tag `v<pin>`
   (`https://github.com/FerroHEALTH/FerroUI/blob/v<pin>/docs/api.md`), and
   its gallery shows every component in every brand.
2. **The `@ferrohealth` shadcn registry**, for blocks a console copies and
   adapts (`components.json` names it at the release it pins). A block
   becomes the console's own code once added.
3. **shadcn**, the v4 registry on Base UI (`shadcn-ui/ui`,
   `apps/v4/registry/`): the blocks `sidebar-07`, `dashboard-01`,
   `login-03`, the data-table and tasks examples, `command`, `sheet`,
   `dialog`, `alert`, `alert-dialog`, `dropdown-menu`, `tabs`, `sonner`, `empty`,
   `skeleton`, `chart`. Add with `npx shadcn@<pinned> add <name>`, never by
   hand. A generated file changes only for the tokens, the words and
   accessibility.
4. **Our own code**, only for what is FerroHEALTH's: a clinical display, a
   flow node type, a product's own badge mapping. A piece another console
   could use is asked of FerroUI (an issue there), never built twice.

## The page

- The first page is `OverviewPage`, the same shape in every console: the
  title "Overview", one line and one primary action, four stat cards each
  with a context line, Needs attention, one or two charts, and at most a
  status card and a table card. Everything else is its own page.
- One `h1` (from `PageHeader`), one primary button; the rest in a More
  menu, a destructive action last, in red, after a separator.
- A page shows its title, its controls and at most one short line.
  Optional columns sit behind the table's View menu; secondary detail in a
  sheet, a tab or a disclosure. Calm never means less information: no
  safety step, legal notice or openEHR concept is dropped.
- A state is a shape, an icon and a word (`StatusBadge`), never a colour
  alone. A list's rows carry a stable key from the data.
- Lists, searches and worklists that show a patient show name, birth date
  and sex; a national identifier is masked behind Reveal.
- Brand colour only on the primary button and the active navigation item;
  no gradients. Light mode is the designed mode; dark mode works through
  the tokens.
- Links go through `LinkProvider link={Link}` with Inertia's `Link`, and no
  `<Link>` carries `prefetch` (skill `console-props-privacy`).

## Sources

The component rules are FerroUI's `.claude/rules/console-ui.md` and
`.claude/rules/console-design.md`; the screens are the approved canvas the
console's issue names. The libraries' documentation at the pinned version
decides an API question; Context7 serves React, Base UI, React Flow,
Tailwind and shadcn.
