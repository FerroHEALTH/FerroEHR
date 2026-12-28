# Using the API

FerroEHR exposes the openEHR **REST API** (ITS-REST 1.2.0, the development text
that follows Release-1.1.0, and the version the server reports): a resource-based HTTP
interface for creating EHRs, committing and retrieving versioned clinical
documents, managing folders and contributions, and running queries. This part is
the practical reference for client developers: the resources and their
operations, the headers that drive versioning and content negotiation, and the
error contract. For the complete endpoint reference (every path, parameter, and
schema), open the Swagger UI of the live sandbox at
<https://sandbox.ferroehr.eu/ferroehr/rest/swagger-ui> and sign in with the
public demo credentials `ferroehr` / `ferroehr`. That server generates the
document from its own handlers, so it describes the running release and its
"Try it out" buttons issue real requests. The sandbox's landing surface,
<https://sandbox.ferroehr.eu>, is the viewer over the same server and
takes the same credentials. This book explains how to *use* the API.

## Base path

The openEHR REST API hangs off a configurable base path, which defaults to:

```text
/ferroehr/rest/openehr/v1
```

Only what openEHR ITS-REST defines, at the development master FerroEHR pins,
is served there. FerroEHR's other
interfaces sit beside it, under the same REST root:

| Namespace | Default path | Holds |
|---|---|---|
| openEHR REST API | `/ferroehr/rest/openehr/v1` | the ITS-REST routes: EHR, composition, directory, contribution, demographic parties, definition, query, the admin EHR deletes |
| FerroEHR extensions | `/ferroehr/rest/extensions/v1` | FerroEHR's own routes, on their own version line: party relationships, the archetype library, EHR Extract messages, the cohort query and the admin extensions |
| FHIR and IHE | `/ferroehr/rest/fhir/r4` | the IHE ITI-81 `AuditEvent` retrieval |

Every path in these chapters is relative to the openEHR base unless the page
says otherwise. So "`POST /ehr`" means
`POST http://your-host:8080/ferroehr/rest/openehr/v1/ehr`. The base path is set
with `FERROEHR__API__BASE_PATH`, and it may be shortened as far as
`/ferroehr/v1` (see
[Shortening the REST base path](../installation/config-server.md#base_path-shortening-the-rest-base-path)).

The status and documentation routes hang off the **REST root**, which the server
derives from the base path by dropping the segments that name the openEHR API:
`/ferroehr/rest` by default. The public, unauthenticated status probe is at
`/ferroehr/rest/status` and interactive docs at `/ferroehr/rest/swagger-ui` at
the access level `openapi_ui` names (by default any authenticated principal, so
a browser prompts for the API credential; the documents list the whole enabled
operation surface). Every deployment serves that UI from its own routes, so your
own server always documents its own surface. The health probes stay at the
process root whatever the base path is: `/health`, `/health/liveness`,
`/health/readiness`.

## Capability discovery

An `OPTIONS` request to the **API base path** returns the server's
**conformance manifest**: the product name and version, the vendor, the openEHR
REST API version it implements, the conformance profile its conformance record
earns, and the API groups this deployment actually mounts.

```shell
curl -X OPTIONS -i \
  http://localhost:8080/ferroehr/rest/openehr/v1
```

The response carries an `Allow` header and a JSON body:

```json
{
  "solution": "FerroEHR",
  "solution_version": "…",
  "vendor": "Cadasto B.V.",
  "restapi_specs_version": "1.2.0",
  "conformance_profile": "…",
  "endpoints": ["/ehr", "/definition", "/query", "/demographic"]
}
```

Two things to know before you build discovery on it:

- **`endpoints` is the live set**, not a fixed list: `/admin` appears only when
  the admin API is enabled. It covers the **standardised** openEHR groups only;
  FerroEHR's own extension families (health, management, messaging, item tags,
  the archetype-source routes) declare themselves through the served OpenAPI
  document instead.
- **The identity fields are configurable** (`[api.options]`, see
  [Server, database & telemetry](../installation/config-server.md#apioptions));
  their defaults are the build's own provenance.
- **`restapi_specs_version` names the text the server implements**: `1.2.0`,
  the development text openEHR has not released yet. It holds every operation of
  Release-1.1.0 at the same path, so a client written for 1.1.0 finds what it
  calls. What it states anew is the change type and the lifecycle state of a
  direct write that names none, and in FLAT and STRUCTURED the suffix `|units`
  of a quantity (`|unit` is still read) and `/_time_asserted` of an evaluation.
  The value is the same under both `spec_profile` settings, which choose the
  Reference Model generation and not the API.
- **`conformance_profile` is derived from the conformance record.** The build
  reads the committed Veredictum summary (`docs/conformance/ferroehr/summary.md`
  in the repository) and sends `BASE+OPTIONS` when the BASE rows and the
  OPTIONS rows the run claimed have none failed and none errored, `BASE` when
  only the BASE rows do, and leaves the member out otherwise. ITS-REST types
  the member as a free string and the openEHR conformance framework names no
  profiles, so these values are FerroEHR's own. No configuration key sets it.
  The current record holds the committer deviation as failed BASE rows
  ([Known deviations](../conformance.md#known-deviations)), so the server
  leaves the member out.

> [!NOTE]
> The manifest lives at the API base path and nowhere else. Point discovery
> at the base path.

## Authentication

Requests are authenticated unless auth is explicitly disabled. Two mechanisms
ship:

- **HTTP Basic:** a configured user store; send `Authorization: Basic …`.
  The examples in this book use `-u user:password` with curl.
- **OAuth2 / OIDC bearer tokens:** send `Authorization: Bearer <token>`,
  validated against a configured issuer (Keycloak, Entra ID, any
  standards-compliant provider).

Authorization is coarse role-based access control by default (a `USER` role for
clinical operations, an `ADMIN` role for admin operations), with optional
attribute-based policies on top. The full picture (mechanisms, roles, the
pseudonymisation boundary) is in [Security](../security.md).

### Which status a credential problem gets

The distinction matters when you are writing a client, because only one of these
means "fix your credential":

| Situation | Status | What it means |
|---|---|---|
| No `Authorization` header | `401` | with a `WWW-Authenticate` challenge listing the schemes this server implements, and **no** `error=` code: nothing has gone wrong yet ([RFC 6750 §3.1](https://www.rfc-editor.org/rfc/rfc6750#section-3.1)) |
| Credential presented and rejected | `401` | the challenge carries `error="invalid_token"`: expired, revoked, malformed (a bearer token outside the [RFC 6750 §2.1](https://www.rfc-editor.org/rfc/rfc6750#section-2.1) `b64token` alphabet included), or simply wrong |
| `Authorization` header malformed | `400` | two `Authorization` headers, or a header that is no scheme followed by a space and a credential. The server never got as far as a credential, so this is a request defect (`error="invalid_request"`) |
| Authenticated, not permitted | `403` | for a bearer caller the challenge carries `error="insufficient_scope"`, naming what is missing |
| The token issuer is unreachable | `503` | with `Retry-After`. No token can be validated, so the server cannot decide; it is **not** a statement about your credential ([RFC 9110 §15.6.4](https://www.rfc-editor.org/rfc/rfc9110#section-15.6.4)). Retry; do not discard the token |

Two Basic-auth details worth knowing: the credential must be **padded** base64
(RFC 7617 §2 defers to RFC 4648, whose
[§3.2](https://www.rfc-editor.org/rfc/rfc4648#section-3.2) requires the pad
characters; an unpadded credential is refused), and an unknown username costs
the same time as a known one, so response timing reveals nothing about which
accounts exist.

> [!WARNING]
> The quickstart ships a throwaway Basic user (`ferroehr` / `ferroehr`), and so
> do the examples in this book. Replace it before any real use.

## The chapters here

- **[Resource walkthroughs](resources.md):** EHR, EHR_STATUS, COMPOSITION,
  DIRECTORY, and CONTRIBUTION, each with real curl examples, the headers they
  need, and the status codes they return.
- **[Content negotiation & errors](content-negotiation.md):** choosing JSON or
  XML, the simplified formats, the `Prefer` header, `ETag`/`If-Match` optimistic
  concurrency, the commit-metadata headers, and the error response shape.

For querying, see [Querying with AQL](../querying-aql.md); for loading
templates, [Templates & validation](../templates-validation.md); for the admin,
messaging and management surfaces,
[Admin & messaging APIs](../operations-admin-apis.md).
