---
paths: ["app/*-console/**", "app/*/resources/**", "app/*/package.json", "app/*/vite.config.ts", ".agents/**"]
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Laravel for Rust consoles: the playbook

The reference a worker reads before touching a FerroHEALTH console
(FerroPIX first, then FerroTERM, FerroBRIDGE, FerroFED, FerroTASK and the
FerroEHR viewer). It covers `laravel-rust` 0.6.0 with Inertia 3, React 19,
shadcn on Base UI, Tailwind 4 and Vite Plus. It ships in FerroUI's agent kit
(`agent-kit/README.md`), and a product copies it unchanged.

Citation keys:

- `FW <doc> §<section>`: the framework guide at tag v0.6.0, the same
  Markdown the crate bundles (`<docs>/<doc>.md`, located with
  `docs-path.mjs`, section 11).
- `FW src <path>`: framework source at v0.6.0.
- **ref app**: a production laravel-rust 0.4 application with Inertia,
  React 19 and shadcn on Base UI that the owner built and whose patterns
  this playbook reuses. It is cited without name or path.
- **Judgement:** a recommendation of this playbook that no source states.
  Everything else is a cited fact.

## 0. The ten things that matter most

1. The crate is `laravel-rust`, the library is `laravel` (`use laravel::...`),
   and the app's own lib must be named `app` (FW structure §The root
   directory).
2. Default features are `inertia` and `minijinja` only; a console with no
   database does not enable `database-*` (FW src `Cargo.toml` `[features]`).
   Add `opentelemetry` for traces.
3. The docs bundled in the installed crate are the oracle. Find them with
   `node .agents/skills/writing-laravel-rust-apps/scripts/docs-path.mjs`
   (FW development §Version-matched framework documentation).
4. Inertia SSR talks to a hard-coded `http://127.0.0.1:13714`, and only when
   `<base>/bootstrap/ssr/app.js` exists in the app's own directory (FW src
   `crates/http/src/inertia/mod.rs` near line 1011; `inertia-laravel-rust`
   0.1.2 `src/ssr.rs:76-81`). Node must share the console's network
   namespace.
5. Inertia's SSR server listens on 0.0.0.0 with an unauthenticated
   `/shutdown` route unless bound: `inertia({ ssr: { host: '127.0.0.1' } })`
   in `vite.config.ts` (ref app, an upstream report it drafted).
6. Request spans and JSON log lines carry the raw request path. A path with
   a patient or EHR id leaks it (FW tracing §What's traced, warning; FW
   logging §Formats).
7. A `client::Error` turned into `laravel::Error` with `?` logs the URL and
   the start of the response body (FW http-client §Error handling). Map
   every product API failure to a typed error first.
8. Sign-in stays on `ferrohealth-session` (owner decision). Wire it as a
   laravel `RequestGuard` service, not the session guard (FW authentication
   §Stateless authentication). The laravel router cannot nest an axum
   `Router` (FW src `crates/http/src/routing/router.rs`), so the console
   registers that crate's handlers one by one on its `web` routes and
   appends its `SessionLayer` through `laravel::http::layer`
   (`ferrohealth-session` 0.45.0 `src/routes.rs`).
9. Prefetch stays off, history encryption stays on, `TokenMismatch` gets the
   303 redirect renderer, every validation message is a translation key
   (sections 4 and 6).
10. `laravel-rust` is 0.x beta: each minor may break the API (FW
    UPGRADE.md). Pin it, upgrade in one PR per product with the
    `upgrading-laravel-rust` skill, report defects as `upstream-report`
    issues, never patch the registry copy.

## 1. The mental model

**Startup.** `src/main.rs` calls `app::configure().run()`; `src/app.rs`
builds the app with `Application::configure()` and `with_*` closures;
nothing runs until `run` (FW lifecycle §Creating the application). Order:
configuration (process env, then `.env`, provider defaults, your config
files), providers register, your app registers (`#[singleton]`/`#[bind]`
services, listeners, commands, then `with_services`, `with_routing`,
`with_middleware`), then Laravel validates (invalid env, conflicting routes)
and stops on a mistake. Then each provider's `boot`, then your `booted`
callbacks; a boot error stops the app (FW lifecycle §Booting). Services are
built lazily on the first `Inject<T>` and shared afterwards.

**A request.** The kernel strips forwarded headers unless the proxy is
trusted and assigns a request id and context; global middleware (security
headers, TrustHosts, CORS, SpoofMethods, TrimStrings,
ConvertEmptyStringsToNull); the router (else a file from `public/`, else the
fallback, else 404); the `web` group (EncryptCookies, StartSession,
PreventRequestForgery, plus your `HandleInertiaRequests`); route middleware;
the handler. Errors and panics become responses before route middleware see
them; one failing request never takes the server down (FW lifecycle
§Handling a request; FW middleware §Laravel's default middleware).

**Where code goes** (FW structure §The src directory; skill
`writing-laravel-rust-apps` §Where Things Live):

| Thing | Place |
| --- | --- |
| App configuration | `src/app.rs` (`configure()`), `src/main.rs`, `src/testing.rs` |
| Routes | `src/routes/web.rs` (session, CSRF, Inertia), `api.rs` (stateless, `/api` prefix) |
| Handlers | `src/http/handlers/<resource>.rs` with `index`, `show`, `create`, `store`, `edit`, `update`, `destroy`; anything else is a sub-resource module, never a custom verb |
| Middleware | `src/http/middleware/` (`#[middleware]` fns or `impl Middleware`) |
| Input | `#[laravel::input]` structs as `Valid<T>` (body), `#[laravel::query]` as `Query<T>`; every input names its authorization (`anyone`, `authenticated`, a policy) |
| Domain operations | `src/actions/<domain>/`, plain async fns |
| API clients | `src/services/`, registered in `with_services` |
| Config sections | `src/config/`, `#[derive(Section)]` with `#[env(...)]` fields |

**Container.** `app.singleton(async |app| ...)` (lazy), `app.instance(v)`
(built now), `app.bind` (fresh each time); handlers take `Inject<T>`;
register `T`, not `Arc<T>` (FW container §Registering services in
`src/app.rs`).

**Config and `.env`.** Process env beats `.env`. A section is a struct
deriving `Section` with fields `#[env("NAME", required | default = .. |
seconds | separator = ",")]`; no registration; handlers take `Section<T>`,
other code reads `laravel::config().section::<T>()` (FW configuration §Your
own configuration sections). `laravel::config()` panics while routes are
registered; read config from the `with_routing` closure's second argument
(ref app, upstream report). Judgement: `ferrohealth-session`'s `[oidc]` and
`[session]` sections stay on `ferrohealth-config`, loaded in a singleton
factory from a file whose path is an env variable; everything laravel owns
reads env.

**Prelude.** `use laravel::prelude::*;` brings `Request`, `Response`,
`Redirect`, `Json`, `Query`, `Router`, `Params`, `Session`, `Inject`,
`Valid`, `Authenticated`, `route!`, `redirect!`, spans (`5.minutes()`) and
the `or_abort`/`with_context` traits; trait methods only work where the
prelude is imported (FW prelude §What the prelude includes).

## 2. Scaffolding a console inside a product monorepo

**What `laravel new --rust` creates** (FW installation §Creating your
application; FW structure): `Cargo.toml` (`laravel-rust` with
`database-postgres`), `build.rs` (rebuild on new migrations), `.env` with a
generated `APP_KEY`, `.cargo/config.toml` (shared `build-dir`),
`package.json`, `vite.config.ts`, `database/` (users, sessions, queue
tables), `src/` (app, main, testing, lib, routes, handlers, middleware with
`HandleInertiaRequests`, `models/user.rs`, `config/{database,cors,services}.rs`,
an example `inspire` command, event and listener), `resources/`
(`js/app.tsx`, `js/pages/Welcome.tsx`, `js/pages/Error.tsx`,
`views/app.html`, `css/app.css`), `tests/` (`welcome.rs`, `api.rs`),
`AGENTS.md`, `CLAUDE.md` (`@AGENTS.md`) and `.agents/skills/` (nine
skills). The ref app came from Laravel CLI 0.5.5.

A console is the `app/<name>/` folder that holds a `package.json` beside a
`Cargo.toml` requiring `laravel-rust`. The family names it
`<product>-console`; a product with its own name for it keeps that name
(FerroEHR's `app/ferroehr-viewer`), and the kit's hooks find it all the same.

**Do not run the CLI inside a product repo.** Judgement: scaffold once in a
scratch directory to get the current stubs and skills, then build
`app/<product>-console` by hand from this minimal set:

```
app/<product>-console/
  Cargo.toml            [lib] name = "app"; laravel-rust features below
  src/main.rs           app::configure().run()
  src/lib.rs            mod app; pub mod http; pub mod routes; pub mod testing; ...
  src/app.rs            configure(): head, auth, routing, errors, logging, middleware, services
  src/testing.rs        for_testing(env!("CARGO_MANIFEST_DIR")) + with_envs (section 8)
  src/config/*.rs       Section structs (product API base URL, timeouts)
  src/http/middleware/{handle_inertia_requests,content_security_policy}.rs
  src/http/handlers/*.rs
  src/routes/web.rs     ends with route.fallback(async || laravel::abort(404))
  src/services/<product>_api.rs
  resources/views/app.html
  resources/js/{app.tsx,pages/,layouts/,components/ui/,lang/,lib/,hooks/,types/global.d.ts}
  resources/css/app.css (+ vendor/shadcn/tailwind.css)
  package.json, package-lock.json, vite.config.ts, tsconfig.json, components.json, .node-version
  tests/it/main.rs + one module per topic
  .env.example, .agents/skills/ (verbatim), AGENTS.md
```

Drop from the scaffold: `database/`, `build.rs`, `models/`,
`with_migrations`, `.refresh_database()`, the `inspire` command, the example
event and listener, the queue worker script. Do not enable `database-*`,
`redis`, `s3`, `sqs`, `ses`, `reverb` or `search` (FW development §Keeping
Cargo caches lean).

```toml
laravel-rust = { version = "=0.6.0", features = ["opentelemetry"] }  # defaults: inertia, minijinja
[profile.release]
debug = "line-tables-only"   # file and line in error frames (FW errors §Reporting errors)
```

The family's dependency lines already match laravel's: axum 0.8, tower-http
0.7, reqwest 0.13, opentelemetry 0.33 (FW src `Cargo.toml`; FerroPIX root
`Cargo.toml`). Laravel needs Rust 1.99 or later (FW installation); FerroPIX
and FerroTASK pin 1.100.1, FerroTERM 1.99.1.

Monorepo cautions (Judgement unless cited):

- The binary reads `public/`, `resources/views/`, `storage/` and
  `bootstrap/ssr/` from the directory it starts in; set `WORKDIR` or
  `APP_BASE_PATH` in the process environment, never in `.env` (FW deployment
  §What goes on the server; FW configuration §The base path). `cargo run -p
  <console>` from the repo root starts in the wrong directory.
- Tests are fine: `for_testing(env!("CARGO_MANIFEST_DIR"))` (FW testing
  §Configuring your tests).
- `docs-path.mjs` runs `cargo metadata` and finds `laravel-rust` from any
  workspace member (its source).
- The scaffold's `.cargo/config.toml` sets a machine-wide `build-dir`, and
  plain `cargo clean` then wipes it for every app (FW development §The
  shared build cache). The ref app drops it and sets
  `RUST_MIN_STACK = "8388608"`, because deep `#[laravel::test]`s overflow
  the 2 MiB test thread in debug builds.
- Family rules that clash with framework idioms and need a workspace
  decision: zero re-exports (laravel modules `pub use` from `mod.rs`, FW
  structure §Adding your own modules), `missing_docs` and `unreachable_pub`
  on macro output, the forwarder and duplication ratchets over `app/*/src`,
  `clippy.toml` time-library bans next to `laravel::time`, and no
  `unwrap`/`expect`/`assert!` in boot code (put checks in `booted`, which
  returns a `Result`). Run the workspace lints on the PIX spike before
  writing the console rule.

**Node and Vite Plus** (ref app `package.json`): `vite` aliased to
`npm:@voidzero-dev/vite-plus-core`, `vite-plus` 1.10.0,
`laravel-vite-plugin` 3.2, `@inertiajs/react` and `@inertiajs/vite` 3.11,
React 19.3, Tailwind 4.3 with `@tailwindcss/vite`, TypeScript 7,
`@base-ui/react`, `lucide-react`, `class-variance-authority`,
`tw-animate-css`. Scripts: `dev` (concurrently: server, vite),
`dev:server` (nodemon on `src`, `Cargo.*`, `.env` running `cargo run`),
`dev:vite` (`vp dev`), `build` (`vp build`), `build:ssr` (`vp build && vp
build --ssr`), `ssr` (`node bootstrap/ssr/app.js`), `types:check` (`tsc
--noEmit`), `check` (`vp check`), `check:fix`, `test` (`vp test run`),
`test:e2e` (`playwright test`). No queue script in a console. Every
dependency is an exact version, read from the registry the day it is added,
`@ferrohealth/ui` included; the lockfile and `npm ci --ignore-scripts`
install it (the kit's `console_pins_guard.sh` holds the pins).

**`laravel dev`** starts the server, a queue worker and Vite; Rust, Cargo or
`.env` edits rebuild and restart, the browser reloads once the server is
back; Vite hot-reloads `resources/` (FW development §Running your
application locally). In `app.tsx`, listen for the `laravel:restarted`
document event and call `router.reload()` (ref app). Without the CLI,
`cargo run -- <command>` runs any console command.

## 3. Routing, middleware, sessions, errors, logging, HTTP client

**Routing.** `route.get|post|put|patch|delete|options|any|on`, `resource`,
`redirect`, `fallback`, groups with `prefix`, `domain`, `middleware`,
`without_middleware::<M>()`, `with_head`, `precognitive` (FW routing; FW src
`router.rs`). `GET` answers `HEAD`. Routes are identified by handlers:
`route!(handlers::x::show, &id)`, `redirect!(...)` (FW routing §Linking to
routes). Health: `routing.health("/up")`. A page with no handler:
`route.inertia("/about", "About")`.

**Middleware.** `#[middleware] async fn f(request, next)` or a struct
implementing `Middleware`; extractors go before `request`. In
`with_middleware`: `append` (global), `web(|web| ...)`, `api(|api| ...)`,
`replace`, `remove::<T>()`; any Tower layer through
`laravel::http::layer(..)` (FW middleware §Defining middleware, §Customizing
the defaults, §Tower layers). Limits: JSON or form body 2 MB (`LimitBody`),
multipart 16 MB (`LimitUploads`), 30 s per request then 503 (`Timeout`), per
route (FW middleware §Limits). `trust_proxies([...])` with named networks;
the ref app refuses `"*"`, which lets a direct client choose its address
(FW middleware §Trusting proxies).
`trust_forwarded_headers(["X-Forwarded-For", "X-Forwarded-Proto"])` stands
right after it in every console: these are the two headers the console asks
of a proxy, which passes `Host` on unchanged. Left out, a trusted proxy that
passes a client's `X-Forwarded-Host` along lets that client choose the host of
`request.origin()`, which `Redirect::back()` and every generated URL read (FW
middleware §Trusting proxies). In production only `APP_URL`'s host is
served (§Trusting hosts). `SecurityHeaders` adds `X-Frame-Options:
SAMEORIGIN` and `nosniff` only; HSTS and `frame-ancestors 'none'` are yours
(§Security headers).

**CSRF.** `PreventRequestForgery` in `web` passes same-origin requests by
`Sec-Fetch-Site`, else wants the session token; Inertia sends it from the
`XSRF-TOKEN` cookie. A failure is `403` with `X-CSRF-Error: token-mismatch`
(FW csrf). This replaces `ferrohealth_server::same_origin` for the console.

**Sessions.** Drivers `database`, `redis`, `file`, `cookie` (default when
unset, always encrypted, 4 KB limit that includes flashed old input and
errors), `memory` (documented "for tests", lost on restart) (FW session
§Configuration; FW src `crates/http/src/session/store.rs`). Cookie
variables: `SESSION_COOKIE`, `SESSION_DOMAIN` (leave unset),
`SESSION_SECURE_COOKIE` (follows an `https` `APP_URL`), `SESSION_SAME_SITE`
(lax), `SESSION_LIFETIME` (120). Cookies and sessions use `APP_KEY`; the
default cipher is AES-256-CBC, and the ref app forces `Cipher::Aes256Gcm` in
`with_config` and refuses another `APP_CIPHER` (FW encryption
§Configuration). Judgement: the laravel session carries only the CSRF
token, flash, errors and the locale, while operator tokens stay in
`ferrohealth-session`'s server-side store; use `SESSION_DRIVER=cookie` and
keep flashed input small. Never `memory` in production.

**Cache and rate limits.** `CACHE_STORE` `memory` (default), `database`,
`redis`, `failover`, `discard`; `Throttle::per_minute(n)` uses the default
store; memory is per process (FW cache §Configuration; FW rate-limiting
§Cache configuration). Judgement: consoles keep `memory`; several instances
already need sticky sessions for `ferrohealth-session` (its `lib.rs` docs),
so per-instance counters are acceptable. Rate-limit cache keys hold the
client IP.

**Errors.** Handlers return `laravel::Result<T>`; `laravel::abort!(404)`,
`abort_with(503, "...")`, `option.or_abort(404)?`, error types deriving
`Status` (FW errors). `APP_DEBUG=false` in production, always: the debug
page shows the request and the error chain (§Debug mode). In `with_errors`:
`report_all`, `report::<T>`, `dont_report::<T>()`, `render(...)`,
`capture_backtraces(true)` with `error.frames()` (§Reporting errors).
`error.location()` is the `?` that converted the error, at no cost; the
frames start there too, and only a reporter that sends whole traces needs
them. The ref app reports only the error's type, status and frames,
never its message, because a message may quote personal data. Unmatched
URLs run no route middleware, so `web.rs` ends with the fallback to render
the Inertia `Error` page (FW inertia §Error pages).

**Logging and tracing.** Laravel installs the `tracing` subscriber:
`LOG_CHANNEL=stderr`, `LOG_FORMAT=json`, `LOG_LEVEL`/`RUST_LOG` filters;
JSON lines carry `request.{id,method,path,route}`; request lines are `debug`
outside `local` (FW logging). Extra layers and a custom tracer provider go
in `with_logging` (FW logging §Sending logs elsewhere; FW tracing §Exporting
another way). With `opentelemetry`, `OTEL_*` variables export OTLP over
HTTP; spans hide SQL literals and query values but keep the path and cache
keys (FW tracing §What's traced). For the family:

- Do not also start `ferrohealth-telemetry`'s console subscriber; one
  process has one subscriber (Judgement).
- Call `logging.continue_incoming_traces(false)`, matching
  `ferrohealth-telemetry`'s rule that a client's `traceparent` is never
  read (FW tracing §Traces across services; FerroSYS
  `crates/ferrohealth-telemetry/src/lib.rs`).
- Keep patient and EHR ids out of console URL paths. Where that is not
  possible, register a tracer provider whose exporter wraps the OTLP one and
  rewrites each span to its route template, dropping `url.path` and `path`
  (the ref app does this in about 40 lines and has drafted an upstream
  request for an option). JSON log lines still carry `request.path`
  (Judgement: this alone argues for id-free paths).

**HTTP client to the product API.** `laravel::http::client` with one shared
pooled `Client` (30 s timeout, 10 s connect, UA `Laravel-Rust/<version>`), or
a dedicated `Client` inside a service registered with `app.instance` (FW
http-client §Configuring the client, §Dedicated clients). Per request:
`.timeout`, `.retry(n, Backoff::exponential(..))`, `.total_timeout`,
`.ensure_successful()`, `.token(..)`, `url_parameters` for path segments,
never `format!`. Errors: `Connection` (also timeout and TLS), `Status`,
`Decode`, `Invalid` (§Error handling). Custom CA or mTLS through
`configure_transport`, with reqwest from `laravel::http::client::reqwest`
(§Transport options). Each attempt is a span and sends `traceparent`;
credentials and query strings are stripped from logged URLs (§Logging).
Family recipe (Judgement):

- `src/services/<product>_api.rs` wraps a dedicated `Client` with the base
  URL from a `Section`, the operator's access token from the
  `ferrohealth-session` record, and `ensure_successful()`; a `thiserror`
  enum keeps the status and the RFC 9457 problem type, never the body;
  it derives `Status` so the page gets the right 4xx.
- Retry only idempotent GETs.
- Tests: `client::fake().with("host/*", json!(..)).prevent_stray_requests()`,
  one case per success and per refusal status (FW http-client §Testing).

## 4. Inertia end to end

- **Middleware.** `HandleInertiaRequests` implements `inertia::Middleware`
  (`share`, `error_page`, `configure`, `root_view`, `version`), registered
  with `web.append(inertia::middleware(HandleInertiaRequests))`; `render`
  outside it is a 500 (FW inertia §The Inertia middleware).
- **Root view.** `resources/views/app.html` with `{{ vite_react_refresh() }}`,
  `{{ vite("resources/js/app.tsx", "resources/js/pages/" ~ page.component ~ ".tsx") }}`,
  `{{ inertia_head }}`, `{{ inertia }}`; cached outside debug mode, so
  restart after an asset rebuild (FW inertia §The root view). The ref app
  sets `<html lang="{{ page.props.locale }}">` and a pre-paint theme script
  carrying `nonce="{{ csp_nonce() }}"`.
- **Page props.** `inertia::render("Area/Page", props! { a, b => c })` or a
  `Serialize` struct; keys keep their casing; an `if` block omits a prop;
  every prop is visible in the browser (FW inertia §Props). TS page types
  mirror the handler's props.
- **Shared props.** `share` runs before every handler; keep it lean; wrap
  costly or handler-mutated values in `inertia::lazy` (§Shared data). Type
  them once in `resources/js/types/global.d.ts` through
  `declare module '@inertiajs/core' { interface InertiaConfig {
  sharedPageProps: {...} } }` (ref app).
- **Partial reloads.** `lazy`, `optional`, `always`, `merge`,
  `once(..).until(..)`, `scroll_with`, `defer(..).group(..).rescue()`;
  client `<Deferred>`, `<WhenVisible>`, `router.reload({ only })`
  (§Deferred props, §Lazy and other props). Prop callbacks run after the
  handler: capture owned values with `async move`.
- **Prefetch stays off.** Inertia prefetches on hover after 75 ms
  (§Prefetching). Judgement: a console GET calls the product API, which
  audits the access; a hover must not become an audited read. No `prefetch`
  on any `<Link>`; a check greps for it.
- **History encryption on.** `config.encrypt_history(true)` in `configure`,
  and `inertia.clear_history()` on sign-out; needs HTTPS or localhost
  (§History encryption).
- **Flash.** `inertia::flash("key", value)?` or `inertia.flash(..).back()`;
  the client reads `usePage().flash` and checks the type (§Flash data).
  `Redirect::with` writes session flash instead, read in `share`.
- **Forms.** `<Form action method>` first, `useForm` for programmatic
  state; the handler takes `Valid<T>` last and redirects; a failure
  redirects back with `errors`; `invalid!(field => "...")` for checks rules
  cannot express (§Forms, §Validation errors). A field no two rows may share
  is `distinct(code).message("twice")` on the list, which names the field of
  every row that repeats it (`concepts.0.code`); a closed set the page also
  draws is one constant, `one_of(KINDS)` (FW validation §Contains and
  distinct, §Text and choices). Precognition:
  `route.precognitive()` (FW CHANGELOG v0.4.0).
- **Redirects.** 302 becomes 303 after PUT, PATCH, DELETE; to the OpenID
  Provider use `inertia::location(url)` (§Redirects).
- **Expired CSRF.** Register a `TokenMismatch` renderer that answers
  `X-Inertia` visits with `Redirect::back().status(303).with("status", ..)`,
  all three parts kept (§Expired pages).
- **Error page.** `error_page() -> Some("Error")`; `Error.tsx` reads
  `error.{status,message}` and treats shared props as optional (§Error
  pages).
- **Head.** `serverHead: true` in `createInertiaApp`; defaults through
  `with_head(|head, config| head.defaults(Head::new().title_template(..)))`
  and per page `head::merge`; a partial reload keeps the head (FW head §In
  Inertia pages). The new head only applies on a visit, so a language
  switch follows its `PUT` with `router.replace` (ref app).
- **Asset version.** The Vite manifest hash by default (§Asset versioning).
- **SSR.** `INERTIA_SSR=true`, `npm run build:ssr`, `node
  bootstrap/ssr/app.js`; outside debug the bundle is checked once at
  startup; any failure falls back to client rendering (§Server-side
  rendering). The gateway URL is fixed at `127.0.0.1:13714`, and the app
  needs `bootstrap/ssr/app.js` under its own base path (FW src, item 4 of
  section 0). Bind the SSR server to loopback, and make the bundle
  self-contained with a small plugin returning `{ ssr: { noExternal: true }
  }`, because vite-plus 1.10.0 ignores a top-level `ssr` block (ref app).
  Keep server and client renders identical: locale and times come from
  props (skill `inertia-frontend`).
- **CSP with nonces.** A middleware creates a nonce per request, calls
  `view::use_csp_nonce(&nonce)` and sets the header; `vite()` tags and
  built-in error pages carry the nonce; inline scripts use
  `{{ csp_nonce() }}` (FW templates §Content Security Policy nonces). The ref
  app's policy, report-only in debug mode for Vite's dev server:
  `default-src 'self'; script-src 'nonce-..' 'strict-dynamic'; style-src
  'self' 'unsafe-inline'; connect-src 'self'; object-src 'none'; base-uri
  'none'; form-action 'self'; frame-ancestors 'none'; report-to csp;
  report-uri /api/csp-report`, plus a `reporting-endpoints` header. This
  matches the owner's decision for React Flow and Base UI. Judgement: elkjs
  in a worker needs `worker-src`; run `elk.bundled.js` on the main thread or
  serve the worker from `'self'`.
- **Non-page routes** drop the adapter:
  `.without_middleware::<inertia::Adapter<HandleInertiaRequests>>()` (ref
  app, its session-watch route).

## 5. Auth for the family consoles

`ferrohealth-session` 0.45.0 (FerroSMART `crates/ferrohealth-session`) keeps
PKCE state, a server-side session store (opaque id in its own cookie, in
process, sticky across instances), idle and absolute lifetimes, token
refresh (`keep_fresh`), SMART EHR and standalone launch and
justifications. Its `axum` feature holds `GET /login`, `GET /launch`,
`GET /auth/callback`, `POST /logout` and `GET`/`POST /session` as handlers
that read the `SignIn` from the request's extensions, and `SessionLayer`,
which puts it there and hands every page what its request holds. A
Laravel for Rust console registers the handlers on its `web` routes and
appends the layer to its `web` group through `laravel::http::layer`; the
`web` group's `PreventRequestForgery` holds the `POST`s to the console's
own pages, and the console draws every stopped sign-in through its
`Pages` as the data of an Inertia page (`src/lib.rs`, `src/routes.rs`;
`@ferrohealth/ui`'s `SignInStoppedPage` draws it).

Recipe (Judgement, proved on the PIX spike):

1. An `Operator` type implementing `laravel::auth::Authenticatable` by hand
   with no password and no remember token (the ref app does the same for a
   passkey-only user, and its `UserProvider` returns `None` for login
   lookups).
2. A `#[singleton]` service implementing `RequestGuard` with
   `type User = Operator`, reading `ferrohealth-session`'s cookie and record
   (FW authentication §Stateless authentication). Pages sit behind
   `Authenticate::via::<ConsoleSession>()`; handlers take
   `Authenticated<Operator>`; `share` reads `request.user()`.
3. The sign-in handlers of `ferrohealth-session` on the `web` routes; the
   login page marked `#[laravel::auth::page(login)]` so guests land there
   (FW authentication §Marking pages); a visit to the provider leaves an
   Inertia page through `inertia::location`. Log out is a real form `POST`
   (`@ferrohealth/ui`'s `account.viewer.signOut`), because the answer may
   redirect to the provider's end-session endpoint. A missing entry point
   is an issue on FerroSMART, never a copy in the console.
4. On sign-out, `inertia.clear_history()`.

Avoid: the session guard with `model::Users` (needs a database), Laravel's
social login (owner: too weak), password hashing, remember-me cookies,
Laravel's two-factor sign-in, `RequirePassword` and personal access tokens
(the second factor and the tokens are the OpenID Provider's), any token in a
prop or in the laravel session.

## 6. i18n recipe

- **Locale in the session.** A `Locale` enum (`#[serde(rename_all =
  "lowercase")]`, `#[default]` on the default language, derives laravel's
  `Enum`), read by `Locale::of(request)` from `session.get("locale")`; a
  `PUT /language` handler with an `#[validate(anyone)]` input stores it
  (and on the user record if there is one) and redirects back.
- **Shared prop.** `locale => Locale::of(request)` in `share`, typed in
  `sharedPageProps`.
- **`<html lang>`** from the root view on the first page, then
  `router.on('success')` and `router.on('navigate')` set
  `document.documentElement.lang`.
- **UI strings in TypeScript.** `resources/js/lang/<default>.ts` defines the
  object and exports `type Messages`; every other language is declared
  `const en: Messages = {...}`, so a missing key fails `tsc`.
  `lang/index.ts` exports `useMessages()` (`messages[usePage().props.locale]`),
  `locales` (each named in itself) and `isLocale`. Parameterised and plural
  strings are functions, `count: (n: number) => (n === 1 ? '1 task' :
  `${n} tasks`)`. Judgement: use `Intl.PluralRules` inside those functions
  for languages with more plural forms.
- **Validation messages are keys.** `#[validate(required.message("language"),
  invalid = "language")]`; the client maps the key with
  `validationMessage(t, key)`, which also takes one argument after `|`. A
  rule without `.message` shows the framework's English text, so every rule
  carries a key (FW validation §Custom messages and labels).
- **Server-rendered strings** (titles, mail, exports) come from
  `lang/<locale>/<area>.json`, included with `include_str!` per locale.
- **The framework's own translations are not used** (`lang/*.json`,
  `lang::get!`, `APP_LOCALE`; FW localization). A console's words are the
  typed catalog of the page, the server sends keys, and the locale is the
  session's, so a second catalog would hold the same words twice (our own
  design). A validation message passes through the framework's translations
  since 0.5.0 and stays the key, as long as no `lang/` folder names it.
- **Formatting.** `useFormat()` builds `Intl.NumberFormat` and
  `Intl.DateTimeFormat` from the page locale.
- **Switcher.** A shadcn `DropdownMenuRadioGroup` whose change does
  `router.put('/language', { locale }, { preserveScroll: true, onSuccess:
  () => router.replace({ preserveScroll: true, preserveState: true }) })`.
- **Tests.** `assert_see(r#"<html lang="en">"#)`,
  `assert_inertia().equals("locale", "en")`, and a refused locale shows its
  key in `errors.locale`.

Judgement for FerroPIX: the console's Fluent files
(`app/ferropix-console/locales`) move into `resources/js/lang/<locale>.ts`,
and Fluent goes, because every page string now renders in React.

## 7. Frontend

- **`app.tsx`.** `createInertiaApp({ serverHead: true, progress: { color:
  'var(--primary)' }, resolve, layout, withApp })`, pages from
  `import.meta.glob('./pages/**/*.tsx')`, a `layout(name)` that returns the
  app shell except for `Error`, `Auth/` and other frameless pages, and a
  theme provider in `withApp`. Fixture pages exist only in a `--mode e2e`
  build (ref app).
- **Shell.** `@ferrohealth/ui`'s `AppShell`, shadcn's block `sidebar-07`
  with a skip link and `SidebarInset` as the `main` landmark, is the default
  layout; its sign-in page is `login-03`, the first page is `OverviewPage`,
  and `PageHeader` draws the title, one primary action and at most one line
  (skill `console-components`). Shell data (navigation, banners) comes as a
  prop from the handler.
- **shadcn.** `components.json`: `"style": "base-vega"`, `"rsc": false`,
  `"tsx": true`, `"tailwind": { "config": "", "css": "resources/css/app.css",
  "baseColor": "neutral", "cssVariables": true }`, `"iconLibrary": "lucide"`,
  aliases `@/components`, `@/lib/utils`, `@/components/ui`, `@/lib`,
  `@/hooks`. Add with `npx shadcn@<pinned> add <name>`, never by hand;
  generated files change only for brand, translations and accessibility.
  The package's stylesheet already carries shadcn's base stylesheet, so a
  console vendors none of its own.
- **Tailwind 4.** `@import 'tailwindcss';`, then
  `@ferrohealth/ui/styles.css` and `@ferrohealth/ui/themes/<brand>.css`
  (and `flow.css` for a flow view), with `data-brand` on `<html>`;
  `@source` over the package's `dist` so its classes compile,
  `@source '../js'`, and `@source not` for `src`, `storage` and `target`.
  The package sets every shadcn variable from the brand tokens and the dark
  variant; a component uses a token, never a hex value. No
  `tailwind.config.js` (skill `inertia-frontend`).
- **TypeScript.** `strict`, `moduleResolution: "bundler"`, `jsx:
  "react-jsx"`, `paths: { "@/*": ["./resources/js/*"] }`; no `any`, no
  non-null `!`, `import type` for types.
- **Checks.** `vp check` with `lint.options: { denyWarnings: true,
  typeAware: true, typeCheck: true }` and `fmt` settings; `tsc --noEmit`;
  `vp test run` over `resources/js/**/*.test.ts`. `laravel-vite-plugin`
  with `input: 'resources/js/app.tsx'`, `refresh: ['resources/views/**']`,
  `detectTls: false`.
- **Safety.** No `dangerouslySetInnerHTML`; nothing secret in `VITE_*`; a
  URL built from data has its scheme checked.
- **Less text.** A page shows its title, its controls and at most one short
  line; explanations go behind a Tooltip (ref app rule, owner's taste).
- **Flows.** React Flow with elkjs layout on the client from node and edge
  props the handler serialises, never a second fetch (Judgement).

## 8. Testing

- **Rust.** `#[laravel::test] async fn name(app: Application)`; without a
  parameter it is a plain unit test. Requests: `app.get/post/put(..)`,
  `.form([..])`, `.from("/")`, `.with_cookies_from(&resp)`,
  `.acting_as(&user)` (also skips a request guard). Assertions:
  `assert_ok`, `assert_redirect_back_with_errors`, `assert_session_has`,
  `assert_see`, `assert_see_text`, and
  `assert_inertia().component("X").has(..).equals("a.b", v).missing(..)`,
  `scope`/`first`/`each` with `.etc()`, `reload_only`, `load_deferred_props`,
  `flash(..)`; `component(..)` also fails when the page file is missing (FW
  testing; FW inertia §Testing pages; FW authentication §Testing). Per-test
  env: `#[laravel::test(app = factory)]` with
  `app::testing::configure().with_env(..).create()`. Fakes: `client::fake()`
  and swapping a service for a fake constructor (FW testing §Fakes,
  §Swapping services). One test binary, `tests/it/main.rs` with a module
  per topic.
- **`src/testing.rs` for a console.** `crate::configure().for_testing(env!(
  "CARGO_MANIFEST_DIR")).with_envs([("APP_ENV","testing"),
  ("APP_DEBUG","true"), ("CACHE_STORE","memory"), ("INERTIA_SSR","false"),
  ("OTEL_SDK_DISABLED","true"), ("SESSION_DRIVER","memory")])`, no
  `.refresh_database()`; a missing `APP_KEY` is filled in (FW testing
  §Configuring your tests).
- **Must-have cases.** CSP header present with the nonce on the page's
  script, debug mode report-only; locale; guest redirect; each page's
  component and props; each product API refusal status rendered as its
  page; a trusted proxy's `X-Forwarded-Host` changes no redirect.
- **Browser, CI only.** Playwright with `@axe-core/playwright` on the tags
  `wcag2a, wcag2aa, wcag21a, wcag21aa, wcag22aa`, waiting for finite
  animations first and failing on any "Content Security Policy" console
  message; light and dark projects; `webServer` probing `/up`; trace on
  first retry; `failOnFlakyTests` in CI (ref app). Family rule: no local
  browser, container or e2e run. Judgement: the console e2e job starts the
  product server from the same workspace (or its testkit stub) as the API
  the console calls.

## 9. Build, release, deploy

- **Build.** `npm ci`, `npm run build:ssr` (assets in `public/build/`,
  bundle in `bootstrap/ssr/`), then `cargo build --release --locked` (FW
  deployment §Building for production).
- **Ship.** The binary, `public/`, `resources/views/`, `bootstrap/ssr/`, a
  writable `storage/` (FW deployment §What goes on the server). The ref app
  packs exactly these into a tarball with fixed owner, order and mtime.
- **Run.** `SERVER_HOST=0.0.0.0` in a container, `SERVER_PORT`,
  `SERVER_SHUTDOWN_TIMEOUT` (20 s), `SERVER_MAX_CONNECTIONS` (8192),
  `SERVER_IDLE_TIMEOUT` (75 s), `SERVER_BODY_TIMEOUT`; `/up` for health (FW
  deployment). Required env: `APP_ENV=production`, `APP_DEBUG=false`,
  `APP_KEY` (`<bin> key:generate --show`), `APP_URL`.
- **Container (Judgement).** Family images use
  `gcr.io/distroless/static-debian13:nonroot` (FerroPIX
  `docker/console/Dockerfile:21`). With SSR, run the SSR server as a second
  container in the same pod from a distroless Node image (shared loopback
  at `127.0.0.1:13714`), and keep `bootstrap/ssr/app.js` in the console
  image too, since the app checks that file in its own base path. A
  self-contained bundle needs no `node_modules`. Check the binary's libc
  needs against the static base on the spike (the ref app builds on named
  `ubuntu-24.04` runners for glibc 2.39).
- **SBOM.** `syft scan dir:.` over `Cargo.lock` and `package-lock.json`
  before `npm ci`, so it reads lockfiles only, attested with
  `actions/attest` (ref app release workflow).
- **CI jobs** (ref app `ci.yml`): `guards`; `rust-lint` (`cargo fmt
  --check`, `cargo clippy --workspace --all-targets --all-features --locked
  -- -D warnings`, `cargo deny`); `rust-test`; `frontend` (`npm run check`,
  `npm run types:check`, `npm test`, `npm run build`, `npm audit --omit=dev
  --audit-level=high`); `e2e` (`npx playwright install --with-deps
  chromium`, `cargo build --locked`, `npm run test:e2e`, traces uploaded on
  failure); `dependency-review`; one `conclusion`. In a family repo they
  become console jobs with `working-directory: app/<product>-console`,
  gated by `scripts/checks/affected.sh`, feeding the existing `conclusion`
  (Judgement).

## 10. Upgrading

- 0.x minors break the API and Cargo will not cross them on its own;
  patches never need app changes (FW UPGRADE.md; FW upgrading §How upgrades
  work).
- Process (skill `upgrading-laravel-rust`): `cargo pkgid laravel-rust`; bump
  the requirement keeping features; `cargo update -p laravel-rust`; read the
  new `<docs>/upgrade.md` in full; apply every section newer than the start,
  oldest first; update local skill copies; `cargo fmt`, `cargo clippy
  --all-targets`, `cargo test`, `cargo run -- route:list`.
- Family rules: one issue and one PR per product per upgrade; pin `=0.6.0`
  (Judgement, stricter than `"0.6"` plus the lockfile); re-read the
  CHANGELOG and docs index for features that replace own code, filing a
  Task for each one not adopted; copy the skills verbatim from the
  starter kit `laravel/rust` at the matching tag and record the commit (ref
  app rule).
- 0.6.0 items for consoles: `trust_forwarded_headers` (section 3),
  `distinct(field)` and `one_of(CONSTANT)` (section 4). The new table names,
  route parameters, login throttle, two-factor sign-in, password confirmation
  and personal access tokens reach no console: it has no model, no
  `route.resource` and no user of its own (FW upgrade §v0.6.0; section 5).
- 0.5.0 items for consoles: `Request::ip_network()` for an own rate limit
  key, since a guest's limit and the login throttle count an IPv6 `/64` as
  one address (FW upgrade §v0.5.0).
- 0.4.0 items for consoles: `one_of(["a", "b"])` array syntax,
  Precognition, request guards with `or`, `or_session`, `optional`,
  `Response::error` for JSON errors, `Inertia::back()` ignoring
  cross-origin referrers (FW CHANGELOG v0.4.0; FW upgrade §v0.4.0). Since
  0.3 a CSRF mismatch is `403` `TokenMismatch` (FW upgrade §v0.3.0).

## 11. Agents

- **Shipped with the scaffold.** `AGENTS.md` (layout, commands,
  conventions), `CLAUDE.md` importing `@AGENTS.md`, nine skills:
  `writing-laravel-rust-apps` (with `scripts/docs-path.mjs`),
  `database-and-models`, `validation-and-input`, `auth-and-authorization`,
  `queues-and-workflows`, `ai-sdk`, `testing-laravel-rust-apps`,
  `inertia-frontend`,
  `upgrading-laravel-rust` (FW development §Project instructions and
  skills). A console uses the first, the third, the fourth (pages and
  request guards only), the sixth, the seventh and the last.
- **Pattern from the ref app.** `.claude/skills/<name>` are symlinks to
  `.agents/skills/<name>`, and a guard hook refuses edits to them; own
  skills sit beside them; agents on Opus include a `ui-implementer`, a
  `test-writer`, a `security-reviewer` and a `ui-reviewer`; hooks refuse
  attribution, dangerous commands, `.env` reads and edits of generated
  files, and format after each edit (`rustfmt`, `vp check --fix`,
  shellcheck); a framework rule orders sources as bundled docs, then
  skills, then crate source, and a skill that disagrees with the docs is
  an `upstream-report`.
- **Family adaptation (Judgement).** FerroUI's agent kit holds it once
  (`agent-kit/README.md`): the nine skills verbatim under `.agents/skills/`
  at the repository root, symlinked into `.claude/skills/`; this playbook
  as `.claude/rules/console-laravel.md`; the family skills; the
  `ui-implementer` and `ui-reviewer` agents; and the hooks that refuse an
  edit of a framework skill, run `vp check --fix`
  after an edit of a `.ts`, `.tsx` or `.css` file, and hold the pins. No
  Playwright MCP and no local browser: the reviewer reads CI's Playwright
  traces and screenshots. Context7 serves the React, Base UI, React Flow,
  Tailwind and shadcn docs, with the pinned version deciding; for Laravel
  for Rust the bundled docs come first.

## 12. Gotchas

- `laravel::config()` panics during route registration.
- Request spans export the filled-in path; cache keys export as written.
- Inertia SSR binds 0.0.0.0 with `/shutdown`; vite-plus 1.10.0 ignores a
  top-level `ssr` config.
- The root view, the Vite manifest and the SSR bundle's presence are read
  once at startup outside debug mode; restart after each asset deploy.
- `HandleInertiaRequests` runs only on matched `web` routes; keep the
  fallback route.
- `Valid<T>` consumes the body, so it goes last; `ValidRequest<T>` when you
  also need `Request`.
- A missing `mod` line silently drops a file's attributes (FW structure
  §Adding your own modules).
- Read time through `laravel::now()` so tests can travel.
- `let _ = client::fake();` drops the fake at once; bind it.
- The default cipher is AES-256-CBC; force GCM.
- `TRUSTED_PROXIES="*"` lets a direct client pick its address.
- `trust_proxies` alone believes `X-Forwarded-Host` as well; name the headers.
- A language switch needs a visit to apply the new head.
- Deep tests need `RUST_MIN_STACK=8388608`.
- Test database pools cap the acquire timeout at 5 s (only relevant if a
  console ever gets a database).

## 13. Checklist: a new console in a product repo

1. File the issues first; the PIX spike proves sections 2, 3, 5 and 9
   before TERM starts.
2. Scaffold once with `laravel new scratch --rust` outside the repo; record
   the CLI version and the starter-kit commit.
3. Create `app/<product>-console` as a workspace member from the minimal
   set; `laravel-rust = "=0.6.0"` with `opentelemetry`; `[lib] name =
   "app"`; BUSL-1.1 SPDX headers.
4. `src/app.rs`: AES-256-GCM; head title template; logging
   (`continue_incoming_traces(false)`, path-free exporter); errors
   (`capture_backtraces`, report type and status only); middleware (named
   proxies, CSP nonce middleware, `HandleInertiaRequests`); routing (`web`,
   `health("/up")`, fallback); services (product API client,
   `ferrohealth-session` stores); boot checks in `booted`.
5. `HandleInertiaRequests`: `locale`, operator summary, session-watch data;
   `encrypt_history(true)`; `error_page("Error")`; the `TokenMismatch`
   renderer.
6. Auth (section 5): `Operator`, the request guard, the sign-in handlers,
   `clear_history` on sign-out.
7. The product API service with typed errors and no body in any error;
   `client::fake` tests per success and refusal.
8. Frontend: `package.json`, `vite.config.ts` (SSR on loopback, the
   `noExternal` plugin), `tsconfig.json`, `components.json`; `npm install`;
   `@ferrohealth/ui` pinned exactly and its stylesheet and brand theme in
   `app.css`; `npx shadcn add` only for what the package lacks; the layout
   around `AppShell`, `Error.tsx`, `lang/` with `useMessages`,
   `useFormat`, `validationMessage`, the language switch.
9. Pages: one handler module per resource, TS prop types, no `prefetch`,
   every string through `lang/`, every validation message a key.
10. Tests: `src/testing.rs`; `tests/it/` per topic; Playwright and axe
    journeys for CI.
11. CI: console jobs (`vp check`, `tsc`, `vp test run`, `npm run build:ssr`,
    `npm audit`, e2e) feeding `conclusion`; SBOM over both lockfiles.
12. Image and deploy: the console image with `public/`, `resources/views/`,
    `bootstrap/ssr/`; the SSR sidecar on loopback; `APP_DEBUG=false`,
    `INERTIA_SSR=true`, `SERVER_HOST=0.0.0.0`.
13. Agents: adopt FerroUI's agent kit (`agent-kit/README.md`).
14. Delete the old FerroUI console code in the same release with no shims,
    and update the README's built and planned items.
