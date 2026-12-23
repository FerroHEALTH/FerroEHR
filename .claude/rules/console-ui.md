---
paths: ["app/ferroehr-viewer/**"]
---

# The FerroEHR Viewer's own rules (`app/ferroehr-viewer`)

The viewer is a Laravel for Rust app (`laravel-rust`, pinned `=0.4.0`)
whose pages are React components that Inertia hands their props, drawn with
`@ferrohealth/ui`, the family's React library on shadcn
(FerroHEALTH/FerroUI), pinned exactly in the viewer's `package.json`. No
openEHR specification governs the rendering stack: the owner's decision of
2026-12-18 for every FerroHEALTH console. The design of record is the
approved canvas of the FerroEHR screens (`EHR-*`), and the rebuild is
tracked on #7760.

The family's console rules come first and are not repeated here: the
console section of `CLAUDE.md` (`AGENTS.md` links to it), the playbook
`.claude/rules/console-laravel.md` (read it by hand: its `paths` name the
kit's `app/*-console` folders), the skills `console-components`,
`console-i18n`, `console-props-privacy`, `console-sign-in` and
`console-screens-in-ci`, and FerroUI's `docs/api.md` and component rules at
the tag of the pinned version. This file keeps what is particular to the
FerroEHR Viewer.

## 1. The library leads the UI

- **The viewer writes its own pages and the parts only FerroEHR has** (a
  composition drawn by template path, a template's tree, the AQL editor's
  diagnostics, a version's lineage), composed from the library's
  primitives. Everything else is `@ferrohealth/ui`'s, and a gap is an issue
  on FerroHEALTH/FerroUI named on the FerroEHR issue that waits on it,
  never a local copy, a shadow component or a stylesheet override.

## 2. The shape

- **A client of the CDR over ITS-REST and FerroEHR's extension routes, and
  nothing else.** Every request is an ordinary request to the CDR's public
  surface, sent from the viewer's server. The viewer may depend on
  `crates/openehr-*`; it never depends on `app/ferroehr` or
  `app/ferroehr-rest`. A page that needs what the CDR does not serve gets a
  CDR issue first, and never draws data the CDR did not send. Each read is
  checked against the docs text under `docs/specs/openehr/ITS-REST/`, and a
  wrong answer is fixed in the CDR, never worked around in the viewer.
- **The viewer is a showcase** (`.claude/memory/viewer-is-a-demo.md`): it
  shows every capability of the CDR, with one instance and its memory
  session store, and no production machinery of its own.
- **A route is a handler that renders an Inertia page** with typed props
  from the viewer's view models, never a `serde_json::Value`. A part a page
  reads that failed is drawn as the library's error state beside the parts
  that read, with the CDR's status.
- **Every word is a message** of the viewer's catalogs; the server sends
  data and stable codes, never prose.
- **A form is an Inertia form** that posts to the viewer and is answered
  with a `303` back to its page.
- **A page owns its words, its screens, its routes and its tab**, so pages
  built side by side touch different lines:
  - its words are `resources/js/pages/<Page>.en.ts` and `<Page>.nl.ts`
    beside the page: its section, and its own `nav` and `notices` words. The
    English file declares them on `@/lang/compose`, the Dutch one is typed
    `typeof en.<section>`, and `lang/` finds both by their names, so no
    list names a page;
  - a view type it alone reads is declared in the page, and
    `types/view.ts` keeps what several pages share;
  - its screens are `tests/e2e/pages/<page>.spec.ts`, and what the stub CDR
    answers it is `tests/e2e/pages/<page>.cdr.ts`, an `answers` list built
    with `tests/e2e/answer.ts`. Two files that answer one request fail the
    run by name, so an answer matches this page's request alone;
  - its routes are a `routes(route: &mut Router)` function in its handler
    module under `src/http/handlers/`, which `src/routes.rs` calls inside
    the signed-in group, one line per module in name order;
  - a record's tab is one line of `resources/js/lib/record-tabs.ts`, in
    name order, whose `order` places it in the header and whose title is
    the `tab` word of the page's own section;
  - it documents itself in a book page of its own under
    `website/book/src/viewer/`, a view of a record under `viewer/record/`,
    with one line in `SUMMARY.md`;
  - a name or a notice of no one page goes into `nav` or `notices` of
    `lang/en.ts` and `nl.ts`, whose keys stand in name order.

## 3. Patient data, each rule held by a test

- **Lists, searches and worklists show each patient by name, birth date and
  sex**, with the subject id masked. A national identifier stays masked
  behind Reveal, which is a `POST` the CDR logs.
- **Every view and search of patient data is a CDR read the access log
  records**, and the page says the view is logged.
- **No national identifier, name, birth date or search term in a URL, a
  prop the screen does not show, the history or a log.** A search is a
  `POST` body. A path may hold an id the CDR mints (an EHR id, a version
  uid, a contribution uid).
- **No token in any answer**: the access token, the refresh token, a code
  and a verifier stay in `ferrohealth-session`'s server-side session.
- **`Cache-Control: no-store` and a nonce-based Content-Security-Policy on
  every answer**, prefetch off, and Inertia history encryption on every
  page, cleared on the signed-out and session-expired pages.
- **No clinical value, token or password in a log line, a `Debug`
  rendering or an error** (`.claude/rules/personal-data.md`): a refusal from
  the CDR is logged by its status only.

## 4. Tests and screens

- **Rust:** `cargo nextest run -p ferroehr-viewer` drives the app
  in-process against a `wiremock` OpenID Provider and CDR.
- **Browser:** CI's viewer job runs the formatter and linter, the type
  check, the unit tests, the build and `npm audit`, then Playwright and axe
  at WCAG 2.2 AA on a desktop and a phone, light and dark, into the
  `console-screens` artifact. The browser run is CI's, never a shared
  machine's.
- **Every page is checked on its CI screenshots against the canvas**
  before its pull request merges, and improved where it differs.
- **A pull request that adds or changes a page refreshes the book's
  screenshots in the same change.** `scripts/site/console-screens.sh RUN_ID`
  copies that pull request's own `console-screens` captures, light and dark,
  into `website/book/src/viewer/img/`, and the book's viewer page that
  describes the screen shows it there. A screen that no longer exists loses
  its image.
