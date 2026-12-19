---
name: console-sign-in
description: Wires a FerroHEALTH console's sign-in, sign-out and session watch through ferrohealth-session (FerroSMART) as a Laravel for Rust request guard, with the pages from @ferrohealth/ui. Use when touching authentication, the operator type, protected routes, the sign-in, signed-out, session-expired or sign-in-stopped pages, Log out, or the session watch in a console (app/<name>/ with a package.json and a Cargo.toml requiring laravel-rust).
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Console sign-in

Sign-in goes through the deployment's OpenID Provider with
`ferrohealth-session` (FerroSMART, the version the console's `Cargo.toml`
pins). Tokens never reach the browser. Laravel's social login, the
session guard with a users table, password hashing and remember-me
cookies are not used. The recipe in full is section 5 of
`.claude/rules/console-laravel.md`; the crate's own docs (`src/lib.rs`,
`src/routes.rs`) decide its API.

## The server

- `Operator` implements `laravel::auth::Authenticatable` by hand, with no
  password and no remember token.
- A `#[singleton]` service implements `RequestGuard` (`type User =
  Operator`) and reads `ferrohealth-session`'s cookie and record
  (`<docs>/authentication.md`, "Stateless authentication"). Pages sit
  behind `Authenticate::via::<ConsoleSession>()`; handlers take
  `Authenticated<Operator>`.
- The crate's handlers (`/login`, `/launch`, `/auth/callback`, `/logout`,
  `/session`) go on the `web` routes, and its `SessionLayer` is appended
  to the `web` group through `laravel::http::layer`. Its `[oidc]` and
  `[session]` sections load through `ferrohealth-config` from a file whose
  path is an environment variable.
- Sign-out calls `inertia.clear_history()`.
- No token, session id, `state`, `nonce` or verifier reaches a prop, the
  laravel session, a log line or a `Debug` rendering.

## The pages

From `@ferrohealth/ui`, never drawn again in the console:

- `SignInPage`: one provider button, and a basic form only where the
  product's configuration asks for one; with no provider configured, pass
  `basic` alone and the page draws only the form.
- `SignInStoppedPage`: the crate's `Pages::stopped` code and retry flag,
  in the package's words.
- Signed out and session expired, from the crate's `Pages`.
- Log out in the user menu: `account.viewer.signOut = { action: '/logout',
  fields: { _token } }` submits a real form `POST`, because the answer may
  redirect to the provider's end-session endpoint, which an Inertia visit
  cannot follow.
- The session watch: `useSessionWatch` against `GET`/`POST /session`
  sends a signed-in page to sign-in once the session has ended, across
  tabs.

## Tests

`acting_as(&operator)` skips the guard in a feature test. Cover the guest
redirect to the login page, each stopped code rendered as its page, and
Log out answering with the redirect. No real token or identifier in a
fixture.
