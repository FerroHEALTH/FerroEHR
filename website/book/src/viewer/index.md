# FerroEHR Viewer

The FerroEHR Viewer is a web client of a FerroEHR CDR. It reads the CDR over
its public openEHR REST API (ITS-REST 1.2.0, development) with the signed-in user's own
credential, so the CDR authorizes and logs every read as it does any other
client's. It keeps no clinical record and has no database.

It is a Laravel for Rust app whose pages are Inertia React pages on
FerroHEALTH's component library, `@ferrohealth/ui`. Its own image is
`ghcr.io/ferrohealth/ferroehr-viewer`.

The viewer is a demonstration of the CDR, not an EHR for production use: you
build your own EHR on the CDR.

## What it shows

- **[Overview](overview.md)**, at `/`: what the CDR holds, what needs
  attention, the compositions committed each day, the stored queries by
  namespace and the CDR's status. No patient appears on it.
- **[Patients](patients.md)**, at `/patients`: every EHR with its
  subject's name, date of birth and sex, and a search of them.
- **[Audit trail](audit.md)**, at `/audit`: the CDR's audit records of a
  range of days through IHE ITI-81, each patient by name, sex and date of
  birth.
- **[Access log](access-log.md)**, at `/access-log`: the accesses to every
  record, for the privacy officer, and the check of the log's chain.
- **[Parties](parties.md)**, at `/parties`: every party of the demographic
  store with its kind, identifier, roles and relationships, and a search of
  them.
- **[Templates](templates.md)**, at `/templates`: the ADL 1.4 and ADL 2
  templates, the archetypes each uses and the compositions that use it.
- **[Archetypes](archetypes.md)**, at `/archetypes`: the ADL 1.4 and ADL 2
  archetypes, one archetype with its nodes and what each constrains, and the
  templates that use it.
- **[Queries](queries.md)**, at `/queries/build`, `/queries/aql`,
  `/queries/cohort` and `/queries/stored`: a query builder over a
  template's data points, an AQL editor the CDR's parser checks as you
  write, a cohort count by criteria, and the CDR's stored queries, each
  with its AQL, its runs and its versions.
- **[Access policy](access.md)**, at `/access-policy`, `/access-policy/grants`
  and `/access-policy/registers`: the policy in force with its versions and
  its edit, the roles and system agents that hold grants, one role with its
  grants and versions, and the registers the policy reads.
- **[Retention](retention.md)**, at `/retention`: the retention register and
  the EHRs due for disposal.
- **[Server](server.md)**, at `/server` and its pages: the CDR's production
  safeguards, readiness, components, build and licence (`/server`), each
  check of its readiness probe (`/server/health`), its interfaces and SMART
  configuration (`/server/api`), its traffic and gauges (`/server/metrics`),
  what it does now (`/server/activity`), its log filter with Apply and Reset
  (`/server/logging`), the repository's identity and contents
  (`/server/repository`) and the configuration it runs with (`/settings`).
- **[Preferences](preferences.md)**: the theme, the language, the density,
  the date format, the time zone and the single-key shortcuts.
- **Help**: the viewer's and the CDR's releases, the standards they
  implement, and the guides. Its About section names the manufacturer,
  Cadasto B.V., with its postal address, its contact address and its
  website. A line at the foot of every signed-in page names the viewer's
  release and the manufacturer, and links to About.
- **Sign-in, sign-out and an expired session**, and the pages for a page
  that does not exist, a page the CDR does not grant you, and a CDR that does
  not answer.

The product switcher at the top of the sidebar, the user menu at its foot and
the command menu (`Ctrl K`) are on every signed-in page.

![The product switcher open at the top of the sidebar](img/switcher.png)

[The same page in the dark theme](img/switcher-dark.png)

![The user menu open at the foot of the sidebar](img/user-menu.png)

[The same page in the dark theme](img/user-menu-dark.png)

![The command menu](img/command-menu.png)

[The same page in the dark theme](img/command-menu-dark.png)

![The help page: the viewer's and the CDR's releases, the standards they implement and the guides](img/help.png)

[The same page in the dark theme](img/help-dark.png)

![The page for an address that does not exist](img/not-found.png)

[The same page in the dark theme](img/not-found-dark.png)

A page the CDR refuses your account says so, with the request id and the time to
give an administrator. The retention register and the access log need the CDR's
admin role, so there it also names that role, as your site calls it, and the
roles you hold.

![The page for a page the CDR does not grant you](img/forbidden.png)

[The same page in the dark theme](img/forbidden-dark.png)

![The page for a CDR that does not answer](img/unavailable.png)

[The same page in the dark theme](img/unavailable-dark.png)

## What you are offered

The viewer asks the CDR what your role and scopes reach
(`GET /ferroehr/rest/extensions/v1/access/reach`) and leaves out the pages, tabs
and actions that would always refuse you, such as the audit trail, a record's
**Legal marks** or **Delete** for a user who is no administrator. That
answer rests on your role, your scopes and the access policy alone, never on a
record, so what is missing tells you nothing of the record on the page (EHDS
Art. 8). The CDR still decides every request. A page you open by its address
says that the administrator reads it. When the CDR does not answer the
question, the viewer offers everything and draws each refusal.

An account whose role and scopes read no record at all is told so on the
overview.

## The sandbox band

A CDR declares its deployment profile on its public status document
(`deployment.profile` on `GET /ferroehr/rest/status`). When the profile is
`sandbox`, every signed-in page opens with a band that says the deployment
must not hold real patient data. Where your account may read the CDR's full
status document (`GET /management/status`, on the CDR's origin), the band
also counts the production safeguards the deployment has not put in place,
and its Review button opens the [Server overview](server.md) that names
them.
A management surface that is off, or that refuses your account, leaves the
count out. A CDR of the `production` profile raises no band. The hosted
sandbox and the quickstart run as `sandbox`.
The viewer uses an answer for one minute before it asks again.

## Running it

The quickstart compose ships the viewer as the `ferroehr-viewer` service on
port 3000, behind the `viewer` [profile](../installation/compose.md). It
needs a key to seal its cookies, 32 random bytes in base64, which the
quickstart reads from `FERROEHR_VIEWER_APP_KEY`:

```bash
export FERROEHR_VIEWER_APP_KEY="$(openssl rand -base64 32)"
docker compose --profile viewer up
# → http://localhost:3000  (sign in with the quickstart user ferroehr/ferroehr)
```

Standalone, point it at any FerroEHR CDR:

```bash
docker run -p 3000:3000 \
  -e APP_KEY="base64:$(openssl rand -base64 32)" \
  -e APP_URL=http://localhost:3000 \
  -e FERROEHR_VIEWER__CDR__BASE_URL=https://cdr.example.org/ferroehr/rest/ \
  -e FERROEHR_VIEWER__SIGN_IN__BASIC=true \
  ghcr.io/ferrohealth/ferroehr-viewer
```

### On Kubernetes

The Helm chart deploys the viewer as its own Deployment, Service and
ServiceAccount, with an optional Ingress and a NetworkPolicy that confines its
egress to the CDR, DNS and, with OIDC on, the issuer. It is off by default,
and off renders nothing:

```yaml
# values.yaml
viewer:
  enabled: true
  url: https://viewer.example.org
  appKey:
    existingSecret: viewer-app-key   # holds APP_KEY
  ingress:
    enabled: true
    hosts:
      - host: viewer.example.org
        paths:
          - path: /
            pathType: Prefix
  auth:
    oidc:
      enabled: true
      issuer: https://smart.example.org
      clientId: ferroehr-viewer
  # the OIDC client secret is mounted from a Secret you create
  existingSecret: viewer-oidc
```

The chart refuses to render without `viewer.url` and
`viewer.appKey.existingSecret`. Register `<viewer.url>/auth/callback` as the
client's redirection endpoint at the provider. The
[Kubernetes integrations](../installation/kubernetes-integrations.md) page
lists the rest.

The viewer keeps its sessions in its own process, so a restart signs everyone
out, and more than one replica needs sticky sessions at the ingress. Give every
replica the same `APP_KEY`.

## Signing in

![The sign-in page with both ways offered: Continue with FerroSMART, and the CDR account form](img/sign-in.png)

[The same page in the dark theme](img/sign-in-dark.png)

The sign-in page, `/sign-in`, offers what the configuration turns on:

- **An OpenID Provider**, FerroSMART in the family, with `[oidc]`. The
  viewer runs the authorization-code flow with PKCE
  (`ferrohealth-session`) and sends the CDR the access token it receives.
  It authenticates to the provider with a client secret or, with
  `oidc.private_key_file`, with `private_key_jwt`.
- **A CDR account**, with `[sign_in] basic = true`: the user name and
  password of a CDR Basic user. The viewer checks them by reading the list
  of templates of the CDR with them, so an account that may not read it, such
  as a patient's representative, may not use the viewer. It keeps them in the server-side session for the CDR calls
  that follow.

A public demo can show the account to sign in with. Write it in
`[sign_in.demo_account]`, and the sign-in page shows the user name and the
password, each with a button that copies it, above your note and links:

```toml
[sign_in]
basic = true

[sign_in.demo_account]
username = "demo"
password = "demo"
note = "Demo data only, reset every night."
links = [{ label = "Documentation", href = "https://ferroehr.eu/docs/latest/" }]
```

Everyone who reaches the page can read this account, so never write one here
that opens real data. The viewer shows no account you did not write here,
also over a CDR that runs the `sandbox` profile.

![The sign-in page of the hosted sandbox: the demo account with a copy button beside the user name and the password, above the sign-in form](img/sign-in-demo.png)

[The same page in the dark theme](img/sign-in-demo-dark.png)

A configuration that offers neither is refused at startup. The browser holds
only the session cookie, an opaque id; a CDR credential or a token never
reaches it. The routes are `/sign-in`, `/login` (the start of the OpenID
Connect sign-in, which leads to `/sign-in` where no provider is set up),
`/auth/callback` and `/logout`.

![The page shown after you sign out](img/signed-out.png)

[The same page in the dark theme](img/signed-out-dark.png)

![The page shown when your session has expired](img/session-expired.png)

[The same page in the dark theme](img/session-expired-dark.png)

When you sign in again within 15 minutes of the end of a session, in the same
browser tab, you return to the page it ended on. The viewer keeps that page in the
tab alone, never in an address, and gives it to nobody else: another user, and
anyone after you signed out, starts on the overview. It tells users apart by a
mark made with `APP_KEY`, which names nobody. A change you sent after the
session ended is not sent again.

![The page shown when a sign-in was stopped](img/sign-in-stopped.png)

[The same page in the dark theme](img/sign-in-stopped-dark.png)

## Configuration

The viewer reads the TOML file `FERROEHR_VIEWER_CONFIG` names, and
`FERROEHR_VIEWER__<SECTION>__<KEY>` overrides any key
(`FERROEHR_VIEWER__CDR__TLS__TRUST_ROOTS_FILE`; a list item as
`FERROEHR_VIEWER__OIDC__SCOPES__0`). A key that ends in `_file` reads a
secret from that file.

| Key | Default | Meaning |
|---|---|---|
| `server.trusted_proxies` | empty | The proxies in front of the viewer, each an address or a CIDR block, whose `X-Forwarded-For` and `X-Forwarded-Proto` are believed; the viewer reads no other forwarded header. Empty, the headers of every request are ignored, and the viewer takes a request a proxy sent for plain `http` ([Serve the viewer over HTTPS](../installation/https-proxy.md)). |
| `site.organisation` | empty | The organisation, under the product name in the sidebar. |
| `site.profile_url` | none | The user's profile page, the user menu's **Profile**. |
| `site.time_zone` | `UTC` | The IANA time zone dates are shown in for a user who chose none. A zone the time zone database does not hold is a startup error. |
| `site.territory` | none | The country the site cares in, an ISO 3166-1 alpha-2 code (`NL`), which every composition the viewer writes records as its territory. Without it the viewer writes no composition. A code ISO 3166-1 does not hold is a startup error. |
| `terminology.endpoint` | none | The FHIR R4B terminology server the care roles of a form come from: `url` (such as `http://ferroterm:8080/r4b`) with the timeout, `retry`, TLS and credential of [the endpoint table](../installation/config-integrations.md#the-endpoint-table). Without it a form offers the general role alone. |
| `site.products` | empty | The other FerroHEALTH products the site runs, `{ id, url }` each, for the product switcher. |
| `cdr.base_url` | `http://127.0.0.1:8080/ferroehr/rest/` | The CDR's product root. The viewer reads ITS-REST under `openehr/v1/` and the status under `status`. A URL with user information is a startup error. |
| `cdr.public_base_url` | none | The CDR's product root as a browser reaches it. The [Server](server.md) pages link to the CDR below this address alone; without it they show paths and no link. The Helm chart sets it from `config.server.public_base_url`. A URL with user information is a startup error. |
| `cdr.management_base_url` | `/management/` on the origin of `cdr.base_url` | The CDR's management surface, its base path included. Set it when the CDR serves that surface on its own listener (`management.listen`) or under another path (`management.base_path`). The [Server](server.md) pages read it. A URL with user information is a startup error. |
| `cdr.timeout` | `20s` | How long one call to the CDR may take. A dump, a load or an integrity check may take longer, as long as the CDR is not silent for this time. Zero is a startup error, and so is 30 seconds or more: the viewer ends a whole request after 30 seconds. |
| `cdr.purpose_of_use` | none | The purpose of use every request a user makes declares, a code the CDR accepts (`TREAT`; [`[audit] purpose_codes`](../installation/config-audit.md)). The viewer sends it in the header the CDR names. Without it the viewer declares none, and an access policy that requires a purpose refuses every record. |
| `cdr.tls` | the platform's roots | `trust_roots_file`, `trust_roots_without_revocation_file`, `client_identity_file` and `min_version` of the connection to the CDR, as every FerroHEALTH client's TLS section. |
| `sign_in.basic` | `false` | Offer the CDR account form. |
| `sign_in.demo_account` | none | The account of a public demo, which the sign-in page shows to everyone: `username`, `password`, and optionally a `note` and `links`, `{ label, href }` each. An account without `sign_in.basic`, an empty value or a link that is no web address is a startup error. |
| `oidc.*` | none | `ferrohealth-session`'s OpenID client: `issuer`, `client_id`, `client_secret_file` or `private_key_file` with `kid`, `redirect_uri`, `post_logout_redirect_uri`, `scopes` and `tls`. |
| `session.*` | memory store | `ferrohealth-session`'s `store`, `secure_cookie`, `idle_timeout`, `absolute_timeout` and session limits. |

Laravel for Rust reads its own variables beside these:

| Variable | Meaning |
|---|---|
| `APP_KEY` | `base64:` and 32 random bytes, the key the cookies are sealed with. Required. |
| `APP_URL` | The address a browser reaches the viewer at. The viewer answers 400 to a request for any host but this one and its subdomains. |
| `SERVER_HOST`, `SERVER_PORT` | The listener; the image listens on `0.0.0.0:3000`. |
| `LOG_FORMAT`, `LOG_LEVEL` | `text`, or `json` as the image sets it, and the level of the lines on stdout. One line per request names the method, the route's template, the status, the duration and the request id, never the address. |

Set no `OTEL_*` variable: a trace would carry the path of each page, and the path
of a record holds its EHR id. The hop from the proxy to the viewer is plain HTTP
and carries the session cookie and what the pages show, so run the two on one
host or on a network that encrypts, such as a service mesh.

### Commands

- `ferroehr-viewer` serves.
- `ferroehr-viewer config check` reads and checks the configuration, and
  exits `0`, or `1` with the reason on stderr.
- `ferroehr-viewer --version` prints the release, the commit and the build date.
- `ferroehr-viewer healthcheck` asks the running viewer's `/up`; it is the
  image's `HEALTHCHECK`.

### Browser security headers

Every page carries a Content-Security-Policy that admits a script only by
the request's nonce and what that script loads (`script-src 'nonce-…'
'strict-dynamic'`), styles from the viewer's origin and inline, images from
the viewer's origin and `data:`, connections to the viewer's origin alone,
forms that post to the viewer and the OpenID Provider (`form-action`), and
no framing (`frame-ancestors 'none'`). Every response is
`Cache-Control: no-store` and `Referrer-Policy: no-referrer`. The one
exception to `no-store` is a file under `/build/assets/` with the hash of
its content in its name: it holds nothing of a user or a patient, so the
browser keeps it for a year. The pages
encrypt what they keep in the browser's history. A request that changes
state is refused `403` unless the browser's `Sec-Fetch-Site` says it came
from the viewer's own pages or it carries the session's CSRF token.

The viewer keeps no local files of its own, so nothing needs backing up.
