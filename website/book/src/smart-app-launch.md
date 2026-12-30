# SMART App Launch

FerroEHR is the **resource server** of a SMART on openEHR platform: a clinical
app is launched with an OAuth 2.0 access token from an authorization server,
and the CDR checks the token, enforces the SMART on openEHR scopes it carries,
and holds a `patient/` grant to the EHR of the launch context. FerroEHR never
issues tokens, registers clients, or serves the OAuth 2.0 endpoints itself.
Token checking and scope enforcement run on `ferrohealth-smart`, the crate
every FerroHEALTH product shares.

The authorization server is **FerroSMART**, the FerroHEALTH family's SMART App
Launch 2.x authorization server ([Behind FerroSMART](behind-ferrosmart.md)).
It narrows each request to the client's ceiling and the person's roles, asks
the person's consent, and puts the launch context in the token response and
the access token. An OpenID Connect provider, such as Keycloak or ZITADEL,
signs the person in upstream of it and issues no token FerroEHR reads
([Enterprise identity providers](identity-providers.md#behind-ferrosmart)).
The three ways an app starts:

- **EHR launch:** an EHR registers the record on screen at FerroSMART's EHR
  launch API and opens the app with `iss` and `launch`; the viewer does this
  from a patient's record
  ([Launching an app from the viewer](#launching-an-app-from-the-viewer);
  SMART App Launch 2.2.0, Launch App: EHR Launch).
- **Standalone launch:** an app that asks for `launch/patient` gets
  FerroSMART's patient picker, which looks the EHR up at the openEHR base
  under its `subject_namespace` as the signed-in person
  (`GET /ehr?subject_id=…&subject_namespace=…`) and puts its `ehrId` in
  context (SMART on openEHR, Context Selection; SMART App Launch 2.2.0,
  Launch App: Standalone Launch).
- **Backend Services:** a system client takes the client credentials grant
  with a `private_key_jwt` assertion; FerroEHR reads its token as the system,
  since its `sub` is its `client_id` (SMART App Launch 2.2.0, Backend
  Services; RFC 9068 §2.2).

`docker-compose.ferrosmart.yml` runs the whole platform from the quickstart
([Docker Compose](installation/compose.md#behind-ferrosmart)). FerroSMART's
own setup is its [architecture](https://github.com/FerroHEALTH/FerroSMART/blob/ferrosmart-v0.27.0/docs/architecture.md), sections 13.17
(launching an app from an EHR) and 13.21 (a product behind FerroSMART).

<!-- toc -->

## Launching an app from the viewer

SMART App Launch 2.2.0 has the EHR start an EHR launch by opening the app's
launch URL with `iss`, the base, and `launch`, "an opaque handle to the EHR
context" (Launch App: EHR Launch, Request). The specification gives the EHR
no way to hand the authorization server that context, so FerroSMART takes it
through its own EHR launch API, the `launch_registration_endpoint` its
discovery document `{issuer}/.well-known/smart-configuration` names
(FerroSMART's architecture, [§13.17, Launching an app from an EHR](https://github.com/FerroHEALTH/FerroSMART/blob/ferrosmart-v0.27.0/docs/architecture.md)).

The viewer is that EHR. With `[oidc]` set and `[launch]` listing apps, a
patient's record carries an **Open in** item per app in its menu, and a
click does this:

1. The viewer reads the EHR's status with your own session, so you launch
   only for a record you may read.
2. Its server posts the context to FerroSMART, authenticated by the
   `private_key_jwt` client assertion of its `[oidc]` client (`aud`
   FerroSMART's issuer, `typ` `client-authentication+jwt`): the app's
   `client_id`, `resource` (the openEHR base), `ehrId` of the record,
   `patient` when the subject's namespace is one of
   `launch.patient_namespaces`, and `need_patient_banner=false`, since the
   viewer already shows whose record it is.
3. FerroSMART answers `201` with a fresh `launch` value, single use, for
   that app and that base alone. The viewer sends the browser to
   `{launch_url}?iss={resource}&launch={value}`. The app then reads the
   base's discovery document, which names FerroSMART, and the person logs
   in and consents there; the token response carries the context the viewer
   registered.

The key never reaches the browser, the page names each app by its name and
client id alone, and the viewer logs no launch value. A launch FerroSMART
refuses is drawn on the record with its status.

FerroSMART takes the launch from a `confidential_asymmetric` client whose
scopes list `system/launch.c`, so the viewer's client registration lists it
beside the scopes its users sign in with. Each app it launches is a client of
the authorization code grant. List the apps in the viewer:

```toml
[launch]
resource = "https://ehr.example.org/ferroehr/rest/openehr/v1"
patient_namespaces = ["example.mrn"]

[[launch.app]]
name = "Growth chart"
client_id = "growth-chart"
launch_url = "https://apps.example.org/growth/launch"
```

The viewer refuses to start when `[launch]` lists an app and `[oidc]` is not
set, or its `[oidc]` client holds no key: the launch is signed with ML-DSA,
RS384 or ES384. `docker-compose.ferrosmart.yml` launches the example app.

## Scopes are enforced on every route

Whenever `[auth]` is on, every route carries a SMART on openEHR requirement,
and a credential whose scopes do not meet it is refused with `403` and the
`insufficient_scope` challenge (RFC 6750 §3.1). There is no switch: a route the
table does not know is refused too, so a route can never answer to a token
that carries no grant for it. A bearer token's scopes come from its `scope`
claim; a Basic user's from the `hold_scopes` grants of its `PERSON`
([Operational policy](operational-policy.md)), and the first administrator's
`[auth] product_scope` from `[authz.rbac] first_admin`. With
authentication off nothing is checked.

The scopes, the role gate and the access evaluator are all checked: SMART only narrows,
and never lets through what a role or a policy refuses (see
[Security](security.md#authorization)). How the scopes and the access
evaluator combine, with worked examples, is on [SMART scopes and openEHR
access control](explanation/smart-scopes.md).

## The scope grammar

SMART on openEHR resource scopes have the form
**`<compartment>/<resource>.<permissions>`**:

- **Compartment:** `patient` (the launch context's EHR only), `user` (what
  the user may see), or `system` (a backend service, no user).
- **Resource:** one of three families, `composition-<template-id>`,
  `template-<template-id>`, or `aql-<stored-query-name>`.
- **Permissions:** any combination of `c` create, `r` read, `u` update,
  `d` delete, `s` search/execute, in any order (`.crud`, `.rs`, `.sr`).

Resource ids accept wildcards: `*` matches within one `::`-delimited namespace
segment, `**` matches across namespaces, and a bare `*` or `**` matches every
id. Every other character, `::` and `.` included, is literal. The permission
tail is split at the *last* dot, so template ids and query names keep their
internal dots and versions.

| Scope | Grants |
|---|---|
| `user/composition-*.crud` | Create, read, update, and delete any composition, and the EHR's other data. |
| `user/composition-MyHospital::*.r` | Read compositions of any template in the `MyHospital` namespace (not sub-namespaces). |
| `user/template-*.cruds` | Full access to template definitions. |
| `user/aql-*.s` | Run any query; its rows are the compositions your `composition-` read scopes cover. |
| `patient/composition-*.r` | Read the compositions of the launch context's EHR only. |
| `system/aql-org.openehr::bloodpressure.v1.s` | A backend service may run that one stored query. |

The FHIR v1 suffixes (`.read`, `.write`) are not part of this grammar. A token
may carry SMART on FHIR scopes beside these; they grant nothing on an openEHR
route.

## What each route requires

| Routes | Requirement |
|---|---|
| COMPOSITION and versioned-composition operations | `composition-<template>` with the operation's permission, the template read from the body or the stored version |
| EHR, `EHR_STATUS`, whom the EHR is about, `DIRECTORY`, a read of a `CONTRIBUTION`, the item tags, an export and an import of an EHR extract (`/message`) | `composition-` with the operation's permission over every template: they are the EHR's data, and the draft names no family of their own |
| a commit of a `CONTRIBUTION` | `composition-*` (or `**`) with `c`, and for each member what the route that makes its change alone needs: `u` for a modification and an attestation, `d` for a deletion. For a COMPOSITION on the template of the version it follows and, for a modification, the one it writes; for an `EHR_STATUS`, a `FOLDER` and the `EHR_ACCESS` over every template. One member the scopes do not cover refuses the whole set |
| an import of an extract into an EHR (`POST /message/import/{ehr_id}`) | `composition-*` (or `**`) with `c`, and for each version it adds to an object the EHR holds `u`, or `d` for a deletion, on the templates a member of a `CONTRIBUTION` needs them for. An `EHR_STATUS` and an `EHR_ACCESS` are always changed. One version the scopes do not cover refuses the whole import |
| the parties of an extract | beside the requirement of the route, that of the DEMOGRAPHIC API. An import that carries parties is refused without it, and an export gives a masked item (`is_masked`) in place of each party but the caller's own `PERSON`. Beyond the scopes each party is judged as its own route judges it |
| operational templates, archetypes and artefacts | `template-<template>` with the operation's permission, the template from the `{template_id}` path parameter. An upload that replaces a stored ADL 1.4 archetype needs `u` beside `c` |
| query execution | `aql-<query>` with `s`, the query from the `{qualified_query_name}` path parameter |
| stored-query definitions | `aql-<query>` with the operation's permission |
| the DEMOGRAPHIC API | a client the CDR grants `access_demographic`, or the `[auth] product_scope`: no SMART on openEHR scope covers demographic data |
| the ADMIN API | the `[auth] product_scope` |
| the terminology API, the ITI-81 audit retrieval, what the caller reaches (`GET /access/reach`) | an authenticated caller |

> [!NOTE]
> **An unresolved resource id matches only a bare wildcard.** A template upload
> or list, an ad-hoc query and an EHR-level operation name no template or query,
> so only a scope on every resource (`*` or `**`) covers them. Grant those
> scopes deliberately.
>
> **A record's person and their representative write no definition.** An upload
> of a template or an archetype and a store of a query answer `403` to them with
> any scope, since every user shares what they would change.

### What a query returns

An `aql-` scope decides whether a query runs. The `composition-` scopes with
read permission decide which compositions it returns, together with the
[access evaluator](access-control.md): a query returns a composition only when
a `composition-` read grant covers its template and the evaluator admits it.
FerroEHR puts both into the query's one SQL statement, so `COUNT`, `LIMIT`
and paging see only those rows.

- `user/aql-*.s user/composition-org.example::vitals.v1.r` returns vital signs
  compositions and nothing else. A `COUNT` over every composition counts only
  them.
- A token with `aql-` scopes and no `composition-` read scope gets `403` for
  every query of a patient's record, a `COUNT`, a stored query and a cohort
  included. A query of the access log needs the `aql-` scope alone.
- The EHR's own data needs `composition-` read over every template (`*` or
  `**`), as its routes do: an `EHR_STATUS`, a path below `ehr_status` of an
  `EHR` in any clause, a `FOLDER`, an `EHR_ACCESS`, a query that joins a party to
  its EHR (`FROM PERSON p CONTAINS EHR e`), and an `EHR` row that no contained composition decides, such as
  `SELECT e/ehr_id/value FROM EHR e`. In
  `FROM EHR e CONTAINS COMPOSITION c`, the composition decides the row. A
  query that needs this data, by a token whose `composition-` read scopes name
  some templates, gets `403`.
- A query that asks for a template by its id, `WHERE
  c/archetype_details/template_id/value = '…'`, gets `403` when your scopes cover
  none of the templates it names.
- The `403` names the missing scope. The scopes and the query with its parameters
  alone decide it, before the record is read, so it is the same for every patient and
  for an EHR that is not there. What the [access evaluator](access-control.md)
  or the patient keeps back stays out of a `200` without a word.
- **Compositions of templates your scopes do not name stay out of a `200`, and
  nothing in the answer says so.** No rows, or a `COUNT` of 0, means: none that
  you may read. Compare the `composition-` scopes you were granted, the `scope` of
  the token response, with the templates your application needs, and never show
  such an answer as "no documents".
- Template patterns match as in the grammar above, against the template id
  as stored, with case kept.
- An update may name another template than the version before it. A query of
  `ALL_VERSIONS` returns the versions whose own template a grant covers, and
  one of the latest versions goes by the latest template. The update itself
  needs a grant for both templates.
- The rule is the same for `patient/`, `user/` and `system/` grants. A
  `patient/` grant is also held to the launch context's EHR.

SMART on openEHR is silent on how a scope bounds a query's result
(master08 §Resource Scopes), so these rules are FerroEHR's own design: a scope
never widens access, through a query either.

A `system/aql-*` grant "would grant access to all registered and ad-hoc AQL
queries system-wide" (master08 §Resource Scopes), so it counts only for a
backend client: a client the CDR grants `query_system_wide`.

Both client grants are policy the CDR holds, read on every request with no
restart: a capability of a `ROLE` the client's `AGENT` performs, coded
`openehr_access::query_system_wide` or
`openehr_access::access_demographic`, under an `[authz.grants] allowed`
that admits the code. See
[Operational policy](policy-examples.md#a-backend-client-and-a-demographic-client)
for a worked example. A grant counts for a client's own app-only token; a
person signed in through that client holds the person's grants.

## Launch context: binding to one EHR

When an app is launched for a patient, your authorization server puts the
openEHR EHR id of the launch context in the token's `ehrId` claim
(master07 §Context Selection). The SMART layer checks a `patient/` grant for
its resource family and permission, and the
[access evaluator](access-control.md#a-patients-own-ehr) holds a caller whose
grants are `patient/` grants alone to that one EHR:

- the grant reaches only the EHR its token's `ehrId` names, so a token that
  names none reaches no EHR through it; the person's own records by identity
  alone need `user/` grants (master08 §Resource Scopes);
- any operation on another EHR is refused with `403` `refused-not-subject`,
  recorded as step 0 (subject), whether its path, its single-EHR query or
  import scope, its manifest or its result names that EHR; so is an operation
  that names no EHR, such as creating an EHR;
- a query runs only within the launch context's EHR, named by its single-EHR
  `ehr_id` parameter or `openehr-ehr-id` header; a query naming no EHR, or
  another one, is refused, as is one over parties, which are in no EHR;
- it reaches EHR data alone, never a template definition;
- a write under a grant of `patient/` scopes alone is the person's own: it is
  marked as inserted by the person and may not alter a version a professional
  committed ([EHDS Art. 5](access-control.md#information-a-person-inserts-ehds-art-5)).

`user/` and `system/` grants carry no such binding, and when a `user/` grant
covers the same operation the wider grant wins.

A `system/` grant belongs to a backend client acting for no person. A token
its issuer's profile marks app-only holds `system/` grants alone: one that
carries a `user/` or `patient/` scope is refused with `403`, because no person
stands behind it. Such a client commits only under a grant of the CDR
([Who the caller is](identity-providers.md#who-the-caller-is)).

## The discovery document

With `[auth.smart] discovery = true`, the server serves the SMART configuration
document, **unauthenticated**, at:

```text
GET /ferroehr/rest/.well-known/smart-configuration
```

(relative to the REST root, or to `[auth.smart] platform_base_url` when set). The
document is built from the metadata of one `[auth]` issuer, read at boot:
`[auth] described_issuer`, else the one issuer whose metadata FerroEHR has. Several such issuers without
`described_issuer`, or none, refuse the start
([the described issuer](installation/config-auth.md#the-described-issuer)). It carries the
authorization, token, registration, introspection and revocation endpoints,
the grant types and client authentication methods it supports, and its
`jwks_uri`. It therefore needs an issuer whose metadata names a
`token_endpoint`, which the document requires (SMART App Launch 2.2.0,
Conformance, §Metadata). An issuer read from a `jwks_file` has no metadata of
its own: `[auth.smart] issuer_metadata_file` names a JSON file with its RFC 8414 §2
metadata, which must name an `[auth]` issuer read from a `jwks_file` and hold
every endpoint to `https` (a loopback host excepted). The issuer it names may
stand anywhere in the list, beside a Basic users' issuer listed first. Without
it, `enabled = true` refuses the start.

```bash
export FERROEHR__AUTH__ISSUER__IDP__ISSUER=https://as.example/realms/ferroehr
export FERROEHR__AUTH__ISSUER__IDP__AUDIENCE=ferroehr-api
export FERROEHR__AUTH__SMART__DISCOVERY=true
# The URL clients reach the server at, which the absolute service URLs hang
# off; required.
export FERROEHR__SERVER__PUBLIC_BASE_URL=https://cdr.example.com
```

The authorization server's registry is the one list of clients, so the app
signs persons in once it is registered there.

A document looks like:

```json
{
  "jwks_uri": "https://as.example/realms/ferroehr/certs",
  "authorization_endpoint": "https://as.example/authorize",
  "token_endpoint": "https://as.example/token",
  "token_endpoint_auth_methods_supported": ["client_secret_basic", "private_key_jwt"],
  "token_endpoint_auth_signing_alg_values_supported": ["RS384", "ES384"],
  "grant_types_supported": ["authorization_code", "client_credentials"],
  "scopes_supported": [
    "openid", "profile", "launch",
    "user/composition-*.cruds", "user/template-*.cruds", "user/aql-*.cruds",
    "system/composition-*.cruds", "system/template-*.cruds", "system/aql-*.cruds"
  ],
  "services": {
    "org.openehr.rest": {
      "baseUrl": "https://cdr.example.com/ferroehr/rest/openehr/v1",
      "description": "The openEHR REST API baseUrl"
    }
  },
  "response_types_supported": ["code"],
  "code_challenge_methods_supported": ["S256"],
  "capabilities": [
    "permission-user", "client-confidential-symmetric",
    "client-confidential-asymmetric", "launch-standalone",
    "context-openehr-ehr", "openehr-permission-v1",
    "ferroehr-restriction-binds-system"
  ]
}
```

- **`token_endpoint_auth_signing_alg_values_supported`** is copied from the
  authorization server's metadata whenever `private_key_jwt` is listed, as
  SMART App Launch 2.2.0 (Client Authentication: Asymmetric, Advertising
  server support) requires of a server that supports it.
- **`services`** names the openEHR REST service; `org.fhir.rest` is never
  advertised, because FerroEHR serves no FHIR API for clinical data. Each
  `baseUrl` is **absolute**, built from
  [`server.public_base_url`](installation/config-server.md#public_base_url-the-one-public-url),
  `server.base_path` and `api.base_path`, which is why that key is required.
- **`capabilities`** carries what the server enforces: `context-openehr-ehr`,
  `openehr-permission-v1` and `ferroehr-restriction-binds-system` always
  (every restriction the person gives binds a system caller's reads, whoever
  it names, see [the access policy](access-policy.md)), `permission-user`, and
  `permission-patient` whenever an issuer is trusted; the client
  types and launch modes the issuer supports; `sso-openid-connect`, with the
  `issuer` member it requires, when the issuer's metadata lists the `openid`
  scope; `context-openehr-episode` when `episode_launch` is on;
  and your `[auth] capabilities`, where `launch-base64-json` goes if your apps
  read it.
- **`grant_types_supported`** names only `authorization_code` and
  `client_credentials`, whatever else the issuer advertises: the implicit and
  password grants are deprecated (master06 §Deprecated Flows).
- **`code_challenge_methods_supported`** always carries `S256` and never
  `plain`.
- **`scopes_supported`** lists `[auth] scopes_supported` when set, otherwise
  the scopes the route table honours above, with the `patient/` ones only when
  an issuer is bound. It never copies the issuer's own list: "the server SHALL
  support all scopes listed here".

With `enabled = false` the path is not mounted at all (404).

## Configuration keys

The keys live in `[auth]` and `[auth.smart]`; see the
[configuration reference](installation/config-auth.md#authsmart).

| Key | Default | Meaning |
|---|---|---|
| `FERROEHR__AUTH__SMART__DISCOVERY` | `false` | Serve the discovery document. |
| `FERROEHR__SERVER__PUBLIC_BASE_URL` | unset (**required when enabled**) | The URL clients reach the server at, e.g. `https://cdr.example.com`: the absolute `services.*.baseUrl` values are it, `server.base_path` and `api.base_path`. |
| `FERROEHR__AUTH__SMART__PLATFORM_BASE_URL` | unset | Base the discovery document hangs off. Unset = the REST root (`/ferroehr/rest`). A leading path is honoured (`/gateway/v1` → `/gateway/v1/.well-known/smart-configuration`). |
| `FERROEHR__AUTH__SMART__EPISODE_LAUNCH` | `false` | Advertise episode launch context and narrow each request of a launch to the token's `episodeId` (experimental). |
| `FERROEHR__AUTH__PRODUCT_SCOPE` | `__ferroehr.platform` | The scope that admits the ADMIN API and, beside a client the CDR grants `access_demographic`, the DEMOGRAPHIC API. |
| `FERROEHR__AUTH__CAPABILITIES` | `[]` | Capabilities the discovery document adds. |
| `FERROEHR__AUTH__SCOPES_SUPPORTED` | `[]` | The scopes the discovery document lists. |

> [!NOTE]
> Episode context is experimental, and SMART on openEHR leaves the meaning
> of `episodeId` to the platform. FerroEHR reads it as `issuer|id`, the
> `DV_IDENTIFIER` the care delivery environment gives the episode of care,
> and narrows every request of the launch to it: the app reads and queries
> that episode's compositions, the compositions placed in no episode and
> the data your access policy's `episode_shared` names. A composition of
> another episode answers `403` with `refused-outside-episode` on a named
> read and is left out of every query, count and page. A launch in an
> episode that no live care relationship of the caller names answers `400`
> on every request, as a query's `caseload_episodes` does.
