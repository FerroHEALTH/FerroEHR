# app/ferroehr-viewer

The FerroEHR Viewer: a Laravel for Rust app (`laravel-rust`, the library
named `app`) whose pages are Inertia React pages on `@ferrohealth/ui`. It
keeps no clinical record and no database. It holds the user's session and
credential in its own process (`ferrohealth-session`) and reads the CDR over
its public ITS-REST surface with the user's own credential, so the CDR
authorizes and logs every read as it does any other client's.

The playbook is `.claude/rules/console-laravel.md` and the design rules are
`.claude/rules/console-ui.md`. Every page is drawn from the canvas screens
and checked on the CI `console-screens` artifact.

## Layout

- `src/config/`: the file `FERROEHR_VIEWER_CONFIG` names. `[cdr] base_url`
  is the CDR's product root (`…/ferroehr/rest/`); the viewer derives
  `openehr/v1/` and `status` from it. `[sign_in] basic` offers the CDR
  account form beside the provider's button, and
  `[sign_in.demo_account]` shows a public demo's account.
- `src/cdr/`: the client over `openehr-its` and the typed `CdrError` and
  `Failure`; a page sees a kind and a status, never a body.
- `src/views/`: the typed view model behind every page's props.
- `src/http/`: handlers, each module declaring its pages' routes, and
  middleware (CSP with a nonce, `no-store`,
  `no-referrer`, frame refusal, history encryption).
- `resources/js/`: the pages with their own words (`<Page>.en.ts`,
  `<Page>.nl.ts`), layouts, the `en` and `nl` catalogs that compose them
  and the record tab registry (`lib/record-tabs.ts`). Where a new page puts
  its words, screens, routes and tab is `.claude/rules/console-ui.md` section 2.
- `tests/it/`: the integration suite over a `wiremock` CDR and a test
  OpenID Provider; `tests/e2e/`: the Playwright screens, run in CI only,
  with each page's spec and stub CDR answers in `tests/e2e/pages/`.
- `tests/fixtures/cdr/`: invented CDR answers both suites read.

## Verify

From this folder: `cargo nextest run -p ferroehr-viewer`,
`cargo clippy -p ferroehr-viewer --all-targets -- -D warnings`,
`npm ci --ignore-scripts`, `npm run check`, `npm run types:check`,
`npm test`, `npm run build`. The browser suite (`npm run test:e2e`) runs in
CI, never on a shared machine.
