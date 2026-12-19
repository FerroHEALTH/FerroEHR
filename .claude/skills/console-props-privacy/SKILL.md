---
name: console-props-privacy
description: Keeps patient data private in a FerroHEALTH console's Inertia pages (history encryption, no-store, no prefetch, no browser telemetry carrying props, typed view models that redact, no identifier in a URL, path or log). Use when writing a handler that renders a page, its props struct, shared props, a link, a route path, or anything that logs or traces a request in a console (app/<name>/ with a package.json and a Cargo.toml requiring laravel-rust).
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Inertia props and privacy

Every prop is visible in the browser and stays in its history. FerroUI's
`docs/rendering-model.md` ("Inertia props and privacy") is the rule; the
framework side is `<docs>/inertia.md` (find it with the
`writing-laravel-rust-apps` skill's `docs-path.mjs`).

## On every page

- **History encryption on:** `config.encrypt_history(true)` in
  `HandleInertiaRequests::configure`, and `inertia.clear_history()` on
  sign-out.
- **`Cache-Control: no-store`** on every response, documents and Inertia
  responses alike.
- **No prefetch.** No `prefetch` on any `<Link>`, no `prefetch="mount"`, no
  speculation rules. A console GET reads the product API, which audits the
  read, so a hover must not become an audited read.
- **No browser telemetry carries props.** An error reporter or a trace in
  the browser sends no page props, no form values and no URL query.

## What a page receives

- A handler builds a view-model struct for the page holding only what the
  screen shows. Never serialise a whole record and let the page pick.
- A clinical value or an identifier in a view model has a hand-written
  `Debug` that redacts.
- Shared props stay lean: the operator's display name, the locale, the
  session's seconds left, the flash. Never a patient identifier and never
  a token.
- Nothing secret in a `VITE_*` variable.

## What leaves the server another way

- **No patient or EHR identifier in a URL path or query.** Request spans
  and JSON log lines carry the raw path (`<docs>/tracing.md`,
  `<docs>/logging.md`). A list that can show patient data keeps its page,
  size and sort in a `POST` or the session.
- A `client::Error` turned into `laravel::Error` with `?` logs the URL and
  the start of the body (`<docs>/http-client.md`). Map every product API
  failure to a typed error that keeps the status and the problem type,
  never the body.
- The error handler reports the error's type, status and frames, never its
  message.
- No clinical data in browser storage: `localStorage` holds the theme
  alone.

The FerroTASK operator console shows no patient data at all.
