# Server, database & telemetry

The listener (`[server]`), the REST surface (`[api]`), the PostgreSQL
connection (`[database]`), the observability section (`[telemetry]`), and the
usage report (`[usage_report]`). Precedence, the
environment-name grammar, and file discovery are on the
[Configuration reference](configuration.md) index.

<!-- toc -->

## `[server]`

The HTTP listener: the section every FerroHEALTH product shares
(`ferrohealth-server`), so the keys and their behaviour are the same in each.
It carries the stack every request passes through: the server's request id,
the request timeout, the body limit, the concurrency bound, compression, the
request log, the health routes and the bounded drain on `SIGTERM`.

```toml
[server]
listen = "0.0.0.0:8080"
base_path = ""
request_timeout = "30s"
header_read_timeout = "30s"
idle_timeout = "2min"
body_limit = "64MiB"
drain_delay = "0s"
shutdown_timeout = "10s"
max_concurrent_requests = 256
max_waiting_requests = 256
retry_after = "1s"
trusted_proxies = []
forwarded_header = "forwarded"
compression = true
compression_min_size = "1KiB"
compression_level = 3
request_decompression = true
# public_base_url = "https://cdr.example.com"
```

| Key | Type | Default | Description |
|---|---|---|---|
| `listen` | socket address | `0.0.0.0:8080` | The IP address and port the listener binds: every interface at the port the container image exposes. A host name is refused at startup. `PORT` alone gives `0.0.0.0:<PORT>`, and `FERROEHR__SERVER__LISTEN` wins over both. Set `127.0.0.1:8080` to keep a bare binary on the loopback. |
| `base_path` | string | empty | The path every route is served under, the health routes included. Empty serves them at the process root. The openEHR API path is [`api.base_path`](#api). |
| `request_timeout` | duration | `"30s"` | A request still running after this long is answered `503` (RFC 9110 §15.6.4), or `408` when its body is still arriving (RFC 9110 §15.5.9), as RFC 9457 problem details. |
| `header_read_timeout` | duration | `"30s"` | How long a client may take to send its request head, counted from accept for a connection's first request and from the first byte of each later request on a kept-alive connection; a client that has not sent it by then, one that sent nothing after connecting included, is disconnected. Bounds the slow-header and the silent connection, which no other limit reaches. `"0s"` is refused. |
| `idle_timeout` | duration | `"2min"` | How long a kept-alive HTTP/1.1 connection may wait for its next request; past it the server closes the connection with a clean end of stream. Keep it longer than the idle timeout of your clients (Go's `http.DefaultTransport` keeps an idle connection 90 s) and of any load balancer, ingress controller or proxy in front, so they close an idle connection first and never send a request into one the server is closing. `"0s"` is refused. |
| `body_limit` | size | `"64MiB"` | The largest request body any route reads, refused `413` above it. The bulk routes (operational-template upload, `/message/import`) take up to this; [`api.body_limit`](#api) narrows the rest of the clinical surface below it. The largest operational template in the vendored CKM corpus is several megabytes, well below this ceiling. |
| `drain_delay` | duration | `"0s"` | On `SIGTERM` or `SIGINT`, readiness answers `503` this long while the listener still accepts, so an orchestrator stops routing first. |
| `shutdown_timeout` | duration | `"10s"` | Then the listener closes and the requests in flight get this long to finish; a connection still open after it is dropped. |
| `max_concurrent_requests` | int | `256` | The requests served at once. Past it a request waits for a slot (`max_waiting_requests`, `admission_wait`) and is answered `503` with `Retry-After` and the openEHR error body when the queue is full or the wait expires, so offered load beyond capacity cannot exhaust memory. The health routes are never refused or queued, so readiness holds while the server sheds. The bound is always on; `0` is refused. See [sizing the bound](#sizing-max_concurrent_requests). |
| `max_waiting_requests` | int | `256` | The requests past `max_concurrent_requests` that may wait for a slot at once, first come first served. A request that finds the queue full is answered `503` at once. The requests in flight and waiting never exceed the two bounds together. `0` keeps no queue and refuses every request past the bound at once. |
| `admission_wait` | duration | 100 milliseconds | How long a request past `max_concurrent_requests` waits for a slot before it is answered `503`, written with the `ms` or `s` unit. It rides out a short stall, such as a database WAL flush, that would otherwise refuse requests the server answers a moment later. The wait counts in the request's latency. `"0s"` keeps no queue. |
| `retry_after` | duration | `"1s"` | The `Retry-After` of a `503` or `429` the listener writes, in whole seconds (RFC 9110 §10.2.3). |
| `trusted_proxies` | list | `[]` | The reverse proxies, as addresses or CIDR blocks, whose forwarded client address is believed. Empty, every request is named by its peer address. |
| `forwarded_header` | enum{forwarded,x-forwarded-for} | `forwarded` | The header a trusted proxy names the client in (`Forwarded` is RFC 7239). |
| `compression` | bool | `true` | Compress a response with gzip or Brotli when the client accepts one. |
| `compression_min_size` | size | `"1KiB"` | The smallest response body that is compressed. |
| `compression_level` | int | `3` | The level gzip and Brotli compress a response at, from `1` (fastest) to `9` (smallest); a level outside that range is refused at startup. At `3` the encoder spends about 15% less CPU than at `6` for 1 to 9% more bytes on FerroEHR's rendered responses. A body FerroEHR stores compressed goes out as stored to a client that accepts gzip, whatever the level. |
| `request_decompression` | bool | `true` | Decode a request body sent with `Content-Encoding: gzip` (or `x-gzip`) or `br` before any route reads it. Any other coding is refused `415` with `Accept-Encoding: gzip, br`, and `body_limit` and `api.body_limit` hold the decoded size, so a body that decodes past them is refused `413` without decoding the rest. FerroEHR turns it on, since compressing a request is the client's choice; `false` serves a compressed body undecoded. |
| `public_base_url` | string | unset | The URL clients reach the server at, through any proxy in front of it: `https://cdr.example.com`, or with the path a proxy serves it under (`https://gw.example.com/cdr`). FerroEHR's own key beside the shared section, and the one place a deployment names its public URL; see [below](#public_base_url-the-one-public-url). An absolute `http(s)` URL with no userinfo, query or fragment. Required with `auth.smart.discovery`, `[auth.scim]` or `[auth.dpop]` under `auth.enabled`. |

### Sizing `max_concurrent_requests`

The bound counts requests in flight, not requests per second. The memory a server holds grows with what each request in flight keeps (its body, its parsed query, its wait for a database connection), so the bound is what keeps a replica inside its memory when the offered load passes its capacity. Unbounded, one instance under the capacity test grew to 9.9 GB resident at about 4096 requests in flight and was killed by the kernel; with 256 it refused the excess `503` and kept serving.

To size it for your deployment:

- **In flight at your target rate.** By Little's law, requests in flight are the rate times the latency. The capacity test's mix at 2000 requests per second held about 24 in flight on average and under 80 at the p99, so 256 refuses nothing there.
- **A multiple of the pool.** Past a few times `database.max_connections` a request only waits for a connection. 256 is about 9 times the largest default pool of 30; raise the bound with the pool, not past it by much.
- **Memory per request.** Allow a few megabytes per request in flight for clinical commits and AQL with large results, and keep the bound times that inside the replica's memory limit.

A `503` with `Retry-After` under the bound tells a client to back off; add replicas when it shows at your normal load. The `/metrics` series `ferrohealth_server_admission_waits_total`, `ferrohealth_server_admission_wait_duration_seconds` (by `outcome`, `admitted` or `expired`) and `ferrohealth_server_admission_refusals_total` (by `reason`, `queue_full` or `wait_expired`) show how often requests wait and why they are refused. Many `wait_expired` refusals mean stalls longer than `admission_wait`; many `queue_full` refusals mean sustained load past capacity.

A refusal the listener writes itself (`408`, `413`, `429`, `503`) and a handler
that panics (`500`) answer as RFC 9457 problem details. A handler that outruns
`request_timeout` is a `503`, so a client never reads it as a request it may
send again unchanged; `408` answers only a body that did not arrive in time. `413`
and `429` are not in the ITS-REST status table; ITS-REST admits them as
additional, non-conflicting codes, and they are what RFC 9110 §15.5.14 and
RFC 6585 §4 define for these refusals. A panic's message reaches neither the
body nor the log.

### `public_base_url`: the one public URL

A server behind a proxy cannot read from a request the URL its client
addressed, so three things that publish or check an absolute URL take it from
`public_base_url`. Each derives its URL from it and `server.base_path`, the
path the server mounts every route under:

| Consumer | URL |
|---|---|
| The SMART discovery document's `services.org.openehr.rest.baseUrl` | `public_base_url` + `server.base_path` + `api.base_path` |
| Every SCIM `meta.location` and the SCIM discovery documents | `public_base_url` + `server.base_path` + `/scim/v2` |
| The URL a DPoP proof's `htu` is compared with (RFC 9449 §4.3, check 9) | `public_base_url` + `server.base_path` + the request path |

With `public_base_url = "https://gw.example.com/cdr"` and
`base_path = "/ehr"`, the discovery document names
`https://gw.example.com/cdr/ehr/ferroehr/rest/openehr/v1`, a SCIM User lives at
`https://gw.example.com/cdr/ehr/scim/v2/Users/<id>`, and a DPoP proof for
`GET /ehr/ferroehr/rest/openehr/v1/ehr` names
`https://gw.example.com/cdr/ehr/ferroehr/rest/openehr/v1/ehr`. A trailing `/`
on either is ignored.

Every request gets a request id the server mints, which the request log and the
access record carry and the response returns in `X-Request-Id`. A client's own
`X-Request-Id` is returned to it unchanged and never recorded.

### `[server.caller_rate]`: per-caller request rates

```toml
[server.caller_rate]
requests_per_second = 1024
burst = 2048
```

| Key | Type | Default | Description |
|---|---|---|---|
| `requests_per_second` | int | (required in the table) | Sustained requests per second one authenticated subject may send on the clinical API. |
| `burst` | int | (required in the table) | How many requests one subject may send at once before the rate applies. |

Unset, no caller is limited. The chart and the Compose quickstart set the values
above.

**This is not `max_concurrent_requests`, and you can tell them apart from the
status alone.** `max_concurrent_requests` protects *capacity*: too many
requests in flight at once, from anyone, and the excess is refused `503` +
`Retry-After`. The caller rate protects *fairness*: one caller asking too often
over time, refused `429` + `Retry-After`. A `503` means the server is full; a
`429` means you are asking too fast.

The limit is keyed on the authenticated subject, the only fair key for a
clinical API: a hospital behind one NAT is a single address. It sits inside
authentication, so the health routes, the status document and the discovery
document are never refused by it.

> [!TIP]
> **Benchmarking this server?** Lift the caller rate first, or you will measure
> it instead of the server. The project's own measurement lanes compose an
> overlay that does exactly that, and both instruments refuse to write a record
> if the server answered any `429`.

### `[server.tls]`: native TLS and mutual-TLS client authentication

Native TLS termination on the main listener, unset by default; deployments
commonly terminate TLS at an ingress. `client_auth = "required"` is the IHE
ATNA ITI-19 mutually-authenticated-node posture (see the
[Audit trail chapter](../audit-integrity.md#node-authentication-iti-19-mutual-tls)). The
separate-port management listener always stays plain HTTP, so under
`deployment.profile = "production"` setting `management.listen` opens the
[`plaintext_listener`](configuration.md#deploymentprofile) gap.

```toml
[server.tls]
certificate_file = "/etc/ferroehr/server.pem"
key_file = "/etc/ferroehr/server.key"
client_auth = "none"
min_version = "1.3"
# reload_interval = "1min"
```

| Key | Type | Default | Description |
|---|---|---|---|
| `certificate_file` | path | (required in the table) | Server certificate chain (PEM), the leaf first. A missing, unreadable or certificate-less file stops startup. |
| `key_file` | path | (required in the table) | Server private key (PEM), read as a secret file. A key that does not belong to the leaf stops startup. |
| `client_auth` | enum{none,optional,required} | `none` | Client-certificate policy. `optional` verifies a certificate when one is presented and still accepts connections without; `required` rejects any client without a verified certificate at the handshake. |
| `client_ca_file` | path | unset | The explicit CA bundle client certificates must chain to, never the web PKI. Required when `client_auth` is `optional` or `required`, and refused at load when it is `none`, since a listener under `none` asks no client certificate. |
| `min_version` | enum{"1.3","1.2"} | `"1.3"` | The lowest TLS version this listener negotiates. `"1.0"` and `"1.1"` are refused when the configuration is read (RFC 8996). |
| `reload_interval` | duration | unset | How often the certificate, key and client CA are read again while the server runs. The files are always read again on `SIGHUP`. A changed pair is served, and a changed client CA verifies, from the next handshake on without a restart; a read that fails is logged and the running configuration stays. |
| `healthcheck_identity_file` | path | unset | The client certificate chain and key, in one PEM, that `ferroehr healthcheck` presents to a listener requiring one. |

Set `client_auth = "required"` beside `client_ca_file` for mutual TLS: the file
alone is refused at load (GHSA-52mf-qg39-4q4j).

`ferroehr healthcheck` speaks TLS to a TLS listener over the loopback and
accepts exactly the leaf certificate in `certificate_file`.

A listener picks the TLS 1.3 key exchange group by its own rank, whatever
order the client lists: the post-quantum hybrid group X25519MLKEM768
(RFC 10024) first, then P-384, X25519 and P-256. A client that offers the
hybrid group agrees on it, and a client without it still connects. Every
client FerroEHR opens offers X25519MLKEM768 first, then X25519, P-256 and
P-384. The
[post-quantum inventory](https://github.com/FerroHEALTH/FerroEHR/blob/main/docs/post-quantum.md)
lists every cryptographic use and whether it resists a quantum computer.

> [!NOTE]
> `min_version` defaults to **1.3 only**, as RFC 9325 §3.1.1 has it supported.
> Setting `"1.2"` enables 1.2 *alongside* 1.3, with the four forward-secret
> suites RFC 9325 §4.2 recommends; pick it only for a client that cannot do
> 1.3, such as an older integration engine or a pinned Java runtime.

> [!NOTE]
> An EC certificate must name its curve. RFC 5480 §2.1.1 forbids explicit
> curve parameters, TLS clients refuse such a certificate, and the server
> refuses the pair at startup. LibreSSL (the `openssl` that ships with macOS)
> writes explicit parameters from `genpkey` and `req -newkey ec` unless you add
> `-pkeyopt ec_param_enc:named_curve`; `openssl ecparam -name prime256v1
> -genkey` writes a named curve.

## `[api]`

The openEHR REST surface the listener serves.

```toml
[api]
base_path = "/ferroehr/rest/openehr/v1"
openapi_ui = "private"
system_id = "cdr.hospital.example"   # unset: the host of server.public_base_url
# basic_issuer = "cdr.hospital.example" # unset: system_id
# body_limit = "16MiB"
```

| Key | Type | Default | Description |
|---|---|---|---|
| `base_path` | string | `/ferroehr/rest/openehr/v1` | ITS-REST base path all API routes hang off. Shortening it is supported; see [below](#base_path-shortening-the-rest-base-path). The served OpenAPI document describes whatever paths this setting produces, never the defaults. |
| `openapi_ui` | enum{off,admin_only,private,public} | `private` | Who may read the Swagger UI and the OpenAPI documents under the REST root: `off` does not mount them, `admin_only` needs the admin role, `private` needs any authenticated principal (unauthenticated is `401` with the server's `WWW-Authenticate` challenge, so a browser prompts for the Basic credential), `public` needs nothing. The documents list the whole enabled operation surface, admin and message groups included, so `public` discloses it to anyone who can reach the port; the [hosted sandbox](https://sandbox.ferroehr.eu/ferroehr/rest/swagger-ui) sets it deliberately. With authentication off the guard admits everyone, as the management endpoints do. |
| `cors` | table | absent | `[api.cors]`, the CORS protocol answers (Fetch Standard §3.2.3): `allow_origins`, `allow_methods`, `allow_headers`, `expose_headers`, `allow_credentials` and `max_age` (a duration), each named for the header it sets. Absent, no CORS header is sent. `allow_origins = ["*"]` admits any origin, which the server warns about at boot and which refuses `allow_credentials`. Production lists its origins. |
| `body_limit` | size | unset | The largest body the ordinary clinical surface accepts, below [`server.body_limit`](#server), which the bulk routes keep. Unset, every route takes the listener's limit. A value at or above the listener's is refused at startup. The largest example composition in the vendored corpus is 526 KB; raise it if your compositions embed large `DV_MULTIMEDIA` data. |
| `admin` | bool | `false` | Serve the ADMIN API group (physical delete); off, every admin route answers `405`. |
| `system_id` | string | unset ⇒ the host of [`server.public_base_url`](#server); with neither, `localhost` in a `sandbox` and a refused start in `production` | **This deployment's own openEHR system identifier**; see [below](#system_id-the-data-authoring-identity). Set a stable, deployment-unique name in production (`FERROEHR__API__SYSTEM_ID`). |
| `basic_issuer` | string | unset ⇒ `system_id` | The `DV_IDENTIFIER.issuer` of a Basic user's login: the issuer a commit's committer names a Basic caller by, and a placeholder committer must name (`FERROEHR__API__BASIC_ISSUER`). A client that sends the placeholder for a Basic user, such as the viewer's `[cdr] basic_issuer`, names the same value. |

### `base_path`: shortening the REST base path

ITS-REST leaves the API base to the deployment and fixes only the version
segment at its end, so you may shorten `base_path`. The shape is checked at
boot, and a value that breaks a rule stops the server with an error naming the
key and every rule it broke:

- The first segment is `ferroehr`. `/ferroehrx/v1` and `/x/ferroehr/v1` are
  refused. This segment is not configurable away.
- The last segment is `v1`, the openEHR API version this server implements.
  The shortest accepted value is therefore `/ferroehr/v1`.
- No trailing slash, no empty segment (`//`), and every segment uses only the
  unreserved URL characters `A-Z a-z 0-9 - . _ ~`.

The status and documentation routes hang off the **REST root**, which the server
derives from `base_path` by dropping the segments that name the openEHR API: the
trailing `v1`, plus an `openehr` segment directly before it when you spell one.

| `base_path` | REST root | Status document |
|---|---|---|
| `/ferroehr/rest/openehr/v1` (default) | `/ferroehr/rest` | `/ferroehr/rest/status` |
| `/ferroehr/openehr/v1` | `/ferroehr` | `/ferroehr/status` |
| `/ferroehr/v1` | `/ferroehr` | `/ferroehr/status` |
| `/ferroehr/cdr/v1` | `/ferroehr/cdr` | `/ferroehr/cdr/status` |

The Swagger UI (`{rest root}/swagger-ui`), the OpenAPI documents
(`{rest root}/api-docs/…`) and the SMART discovery document
(`{rest root}/.well-known/smart-configuration`) move with it. The health family
is served under `server.base_path`, which is empty by default, so it stays at the
process root: `/health`, `/health/liveness`, `/health/readiness`.

Set it from the environment with:

```bash
FERROEHR__API__BASE_PATH=/ferroehr/v1
```

> [!NOTE]
> The `ferroehr healthcheck` subcommand, which the published container images
> run as their Docker health check, asks `GET /health/readiness` on the
> `server.listen` port over the loopback, so `api.base_path` does not move it.

### Behind a path-prefixed reverse proxy

A proxy that mounts the CDR under a prefix stacks that prefix on top of
`base_path`. A proxy serving the server at `/cdr` with the default base path
gives clients URLs like:

```text
https://cdr.example.org/cdr/ferroehr/rest/openehr/v1/definition/template/adl1.4
```

Two ways to shorten that. Strip the prefix at the proxy, so the server sees the
path it serves (nginx `proxy_pass http://cdr:8080/;` with the trailing slash,
Caddy `handle_path`, Traefik `StripPrefix`). nginx then sends on the path it has
decoded, so write a rule that refuses a path as a `location`, which reads the decoded
one, and never on `$request_uri`. Or shorten the base path:

```bash
FERROEHR__API__BASE_PATH=/ferroehr/v1
```

which gives `https://cdr.example.org/cdr/ferroehr/v1/definition/template/adl1.4`.

Whichever you choose, tell every client. The server builds its `Location`
headers and its served OpenAPI paths from its own `api.base_path`, and it
cannot see a prefix the proxy adds. Name the prefix in
[`server.public_base_url`](#public_base_url-the-one-public-url), which the
SMART discovery document, the SCIM locations and the DPoP check read. The
[FerroEHR Viewer](../viewer/index.md) names the CDR's product root in its own
`cdr.base_url`, which must match.

### `system_id`: the data-authoring identity

`system_id` is the identifier this CDR stamps into the data it authors. It
appears on the wire in three places:

- **`EHR.system_id`**, recorded when an EHR is created. The openEHR RM
  (`EHR Information Model`, *EHR Identifier Allocation*) says the
  `EHR.system_id` "should be set to the value that would normally be used for
  locally created EHRs": a value the deployment chooses, not a product
  constant.
- **`AUDIT_DETAILS.system_id`** on every commit for which the client did not
  supply one through the `openehr-audit-details` header. The openEHR REST API
  requires that "when `system_id` is not provided by the client, the server
  MUST set it to its own configured system identifier".
- **`OBJECT_VERSION_ID.creating_system_id`:** the middle segment of every
  version identifier the server mints
  (`<object_id>::<creating_system_id>::<version>`).

Practical notes:

- **Unset, it is derived.** The host of `server.public_base_url` names the
  system, so `https://cdr.hospital.example` stamps `cdr.hospital.example`.
  With neither key a `production` deployment refuses to start, and a
  `sandbox` stamps `localhost`. No default names the product: the identifier
  is written into every record and read by every system the data reaches.
  `[audit] source_id`, `[audit] role_code_system` and `[api] basic_issuer`
  take this value when they are unset.
- **The value must be a legal openEHR UID:** a UUID, an ISO OID, or an
  internet id (a reverse-domain / DNS-style name) per the openEHR BASE
  identification grammar. The server judges it with the same validating
  constructor its reader uses and **refuses to boot** on an illegal value,
  because it becomes the `creating_system_id` segment of every version
  identifier the server mints and an illegal value would produce ids the
  server's own reader rejects. A DNS-style name like `cdr.hospital.example` is
  valid; an empty value, or one containing the `::` field separator, is not.
- **Choose it before going live and keep it stable.** The value is stored with
  each EHR and each version; changing it later affects only *newly* authored
  data: existing EHR ids, audit rows and version identifiers are never
  rewritten, and previously issued `OBJECT_VERSION_ID`s stay valid. The next
  version of an object committed here follows the last one, under the new id
  (RM common, *Moving Version Containers*). Set the key itself: an id derived
  from `server.public_base_url` changes when the address does.
- **Make it unique per system**, so data exchanged between openEHR systems
  keeps unambiguous provenance. A node of a federation must hold a
  `system_id` no other member uses (Federation Tier N42a); the sandbox
  fallback `localhost` is the same on every node that leaves it and
  `server.public_base_url` unset. See
  [FerroEHR as a federation node](../beyond-core/federation-node.md#admission-n42a).
  A copy of a store that runs beside its source, such as a test system, gets
  its own `system_id` before its first write: otherwise both write the same
  version id for different content.
- **`system_id` is not `[api.options]`.** `system_id` says *which system
  authored the data*; [`[api.options]`](#apioptions) is the *display*
  identity of the `OPTIONS` System-Options manifest. Rebranding changes the
  manifest and nothing in stored data; changing `system_id` changes what new
  data says about its origin and leaves the manifest alone.

### `[api.options]`

The System-Options manifest identity (`OPTIONS` on the API base path, e.g.
`OPTIONS /ferroehr/rest/openehr/v1`, the System API's one location). This is
the deployment's *display* identity only; the identifier stamped into authored
data is [`system_id`](#system_id-the-data-authoring-identity).

| Key | Type | Default | Description |
|---|---|---|---|
| `solution` | string | `FerroEHR` | Product name. |
| `solution_version` | string | the build's version | Product version. |
| `vendor` | string | `Cadasto B.V.` | Providing organisation: by default the manufacturer of the release, the name `ferroehr --version` and `GET /management/info` give. |
| `restapi_specs_version` | string | the ITS-REST version this build implements (`1.2.0`, the development text) | The openEHR REST API edition advertised. |

The defaults are derived from the build rather than typed into the handler.
Override them only to rebrand. The manifest's `conformance_profile` is no
identity field and has no key here: the build derives it from the committed
conformance record (see [Using the API](../using-the-api/index.md#capability-discovery)).

## `[database]`

PostgreSQL connection.

```toml
[database]
url = "postgres://ferroehr:ferroehr@localhost:5432/ferroehr"
migrations = "apply"
connection_budget = 40
# max_connections and min_connections: unset, sized from the instance
acquire_timeout = "30s"
statement_timeout = "1min"
```

| Key | Type | Default | Description |
|---|---|---|---|
| `url` | secret URL | `postgres://ferroehr:ferroehr@localhost:5432/ferroehr` | Connection DSN. The default suits a local from-source run against a localhost PostgreSQL, and the server logs a prominent warning at boot while it is in use; **production MUST set it**. Credentials are redacted from every rendering. `DATABASE_URL` is a recognized lower-priority alias. |
| `url_file` | path | unset | Read the DSN from a file instead of the key above, for a mounted secret. Preferred over the environment form in Kubernetes: an environment value is readable through `/proc/<pid>/environ` and inherited by every child process. At most one of the pair, where the built-in development default does not count as "set". |
| `migrate_url` | secret URL | unset | DSN that PREPARES the schema, used for that one boot step and then closed. Preparation spans every schema of a database at once, which no domain-scoped runtime credential can do, so a deployment separating the runtime roles names the credential that can here. It prepares every domain whose DSN reaches the SAME DATABASE, which is the whole of the separated-credential posture, where each domain has a login role of its own on one database; a domain whose DSN reaches a different database is prepared on that database's `database.<domain>.migrate_url` (on the domain's own DSN when that is unset). Which it is, is read from the server (`pg_control_system()` plus `current_database()`), never from the DSN text. Unset, it falls back to `url`. See [Operations → Which credential prepares the schema](../database-operations.md#which-credential-prepares-the-schema). |
| `migrate_url_file` | path | unset | Read `migrate_url` from a file instead, for a mounted secret. At most one of the pair. |
| `migrations` | enum{apply,verify} | `apply` | Whether the server applies its embedded migrations at boot. `apply` is what makes an empty configuration boot against an empty database. `verify` issues **no DDL at all**: it checks that the database already carries exactly this build's migrations and refuses to start otherwise, so the serving DSN can authenticate as a role with no DDL rights. That check still READS every `_sqlx_migrations` table of each database, which no least-privilege role can do, so pair it with `migrate_url` above and with `ferroehr db migrate` run out of band; see [Operations](../database-operations.md#which-credential-prepares-the-schema). |
| `connection_budget` | int | `40` | The most connections the instance opens to PostgreSQL while it serves: its three pools, the audit runtime's four and its listener connections together. The pools are sized inside it, and a `max_connections` whose pools and listeners exceed it is refused at startup. The default lets two instances share PostgreSQL's default `max_connections` of 100. See [Sizing the pool](#sizing-the-pool). |
| `max_connections` | int | unset | The size of each domain's pool (clinical, party and audit each have one). Unset, it is four per core the server may run on, at least 10, within the pool's share of `connection_budget`, and never more than `server.max_concurrent_requests`. See [Sizing the pool](#sizing-the-pool). |
| `min_connections` | int | unset | Connections each pool keeps open while idle, which the server opens before it answers ready. Unset, the server keeps every connection of the pool. A one-shot command (`ferroehr db migrate`, `party-binding refill`) opens only what it uses. |
| `acquire_timeout` | duration | `"30s"` | How long to wait for a free connection before failing. |
| `statement_timeout` | duration | `"1min"` | `statement_timeout` and `idle_in_transaction_session_timeout` applied to every pooled connection; `"0s"` leaves the server defaults. |

### Sizing the pool

A request checks a connection out of a pool at its first statement and keeps
it between its statements. It gives it back as soon as it turns to work that
runs no statement: decoding the request body, encoding the answer, rendering
an ITI-81 page, and the response's way out once its access record is written.
It also gives a pool's connection back when it turns to the other domain's
pool: the party connection its authentication and access decision read on
goes back when its clinical work begins. A request also gives back what it
keeps while it waits on the terminology server or uploads large media to the
blob store. A write keeps its connections from the read that gates it to its
commit. How long a
request holds each connection shows in `db_pool_hold_duration_seconds`,
and how long requests wait for a connection in
`db_pool_acquire_duration_seconds`. A pool needs about the arrival rate times
the hold time, and room for a burst above that: every request that arrives
during a pause of the server or the database wants a connection when the
pause ends. A request holds a connection about as long as it runs on a core,
so four connections per core is about what the server keeps in use with every
core busy, and the burst above it waits in the pool rather than failing.

A write takes a connection of the audit pool first, for the records it
writes before it commits, and then a connection of its own domain's pool,
clinical or party. Its transaction therefore never waits for the audit pool,
and no two requests wait for each other across the pools. The audit pool
has the same size as each domain pool (`max_connections`, or the size derived
from the cores), so it is never the smaller one. It also takes the access
records of reads and the party domain's writes, so a write that finds it
busy waits for it before it takes its other connection, holding none. Watch
`db_pool_acquire_duration_seconds{pool="audit"}`: a rising wait there means
the pools need to grow together.

Every pool metric carries a `pool` label naming the pool it measures:
`clinical`, `party` and `audit` for the three domain pools, and
`audit_runtime` for the audit runtime's own pool. `db_pool_connections` has a
series per pool and `state` (`idle`, `in_use`), and
`db_pool_acquire_duration_seconds`, `db_pool_hold_duration_seconds` and
`db_pool_nested_acquires_total` record each wait, hold and nested acquire
under the pool it was taken from. Read each pool by itself: a wait on the
audit pool and one on the clinical pool have different causes.
`db_pool_nested_acquires_total` also counts, with an `order` label, a
request that took its audit connection after a domain one
(`audit_after_domain`), a request that kept a connection idle while it
waited for a pool or for another request's work (`kept_while_waiting`), and
a write that asked the other domain's pool for a connection while it held
its own audit and domain connections (`inside_a_write`). Each
is 0 on a server that works as designed; a count above 0 is a defect to
report.

Each instance opens at most `connection_budget` connections: one listener
connection per database its listeners reach (one when every domain shares a
DSN), four for the audit runtime (the access-log chainer, the forwarders and
the chain verification), and three pools that share the rest evenly. At the
default of 40 with one listener connection, each pool holds at most 11, so an
instance opens at most 3 × 11 + 4 + 1 = 38, and two instances, 76, fit
PostgreSQL's default `max_connections` of 100 less its three
`superuser_reserved_connections`, with 21 left for your tools ([Running several
instances](several-instances.md#connection-budget)). Set the budget to
PostgreSQL's `max_connections`, less its reserved slots and what your tools
use, over your instances; give a single instance at a high rate a larger
budget and PostgreSQL the room for it. The server logs its pool size and
connection count at startup, and warns when one instance alone may open more
connections than the server it reaches admits.

A one-shot command (`ferroehr db migrate`, `party-binding refill` and the
other subcommands) opens only the connections it uses, so it runs beside the
instances inside what your tools are left.

Before it answers ready, the server opens every connection of each pool
unless `min_connections` keeps fewer, so an instance restarted under load
opens none while its first requests arrive. A connection opened under load
keeps its request waiting for the connection and the session to be set up,
and at 3,000 requests a second those waits filled the server's admission
bound in the first second. Keep the connections of every instance inside
PostgreSQL's budget too: an instance that cannot open them does not start.

### Sizing PostgreSQL's memory

Every connection an instance opens is a PostgreSQL backend process. The
server opens its whole pools before it answers ready, so the backends exist
from the start, not only under load. Each backend also keeps the statements
the server prepares on it (up to 356 per connection) with their cached
plans, which lets PostgreSQL skip planning on the hot paths (#7156). Size
PostgreSQL's memory as the sum of:

- `shared_buffers`;
- the memory of every backend, times the connections your instances open:
  `connection_budget` per instance, or the three pools, the audit runtime's
  four and the listener connections when those come to less;
- the page cache your store's hot data needs, which takes whatever is left.

{{#include ../../generated/postgres-memory.md}}

Where PostgreSQL runs outside a container, the same sum sets its share of
the host's memory. `min_connections` keeps fewer connections open while
idle, which saves their memory at the price of opening the rest under load.

### Warming the buffers after a restart

A restarted or failed-over PostgreSQL starts with empty shared buffers, and
every read misses until traffic has read the hot set back in. Load
`pg_prewarm` and keep its `autoprewarm` worker on: the worker writes the list
of blocks in shared buffers to `autoprewarm.blocks` every
`pg_prewarm.autoprewarm_interval` (five minutes by default) and at shutdown,
and loads those blocks back after the next start ([PostgreSQL 18
documentation, F.30
`pg_prewarm`](https://www.postgresql.org/docs/18/pgprewarm.html)). Both
settings take effect only at server start:

```conf
# postgresql.conf
shared_preload_libraries = 'pg_stat_statements,pg_prewarm'
pg_prewarm.autoprewarm = on
```

The worker needs no `CREATE EXTENSION`. The quickstart compose file starts
PostgreSQL this way; on a managed PostgreSQL, add `pg_prewarm` to the
provider's list of preloaded libraries.

`db_buffer_blocks` on `GET /management/prometheus` shows whether the hot set
fits: it carries the database's `blks_hit` and `blks_read` from
`pg_stat_database` as `kind="hit"` and `kind="read"`, one series per pool,
read every 30 seconds in the background, never on a request or a scrape
([PostgreSQL 18 documentation, 27.2.17
`pg_stat_database`](https://www.postgresql.org/docs/18/monitoring-stats.html#MONITORING-PG-STAT-DATABASE-VIEW)).
The hit ratio is `rate(hit) / (rate(hit) + rate(read))`; a ratio that stays
low after the first minutes asks for more `shared_buffers`. The Grafana
dashboard the chart and the compose observability overlay ship plots it per
pool, and the viewer's **Server** page lists the counters under **Metrics**.

`statement_timeout` is the backstop for every statement. An AQL query
(ad hoc or stored) and the composition-count statistics stop sooner when their
caller goes away: a client that disconnects, or the AQL engine's own
[`record.query.timeout`](config-integrations.md#recordquery), closes the statement's
connection, its pool slot frees at once, and every pooled session sets
PostgreSQL's `client_connection_check_interval` to one second, so the backend
stops the statement within about a second. Other statements run to their end
or to this timeout, so keep it **above** `record.query.timeout`: the AQL engine's
typed refusal then fires first and this only catches what the engine does not
govern.

### Keeping values out of PostgreSQL's log

PostgreSQL writes every refused statement into its own log. For a refused key
or row it adds a `DETAIL` line with the values, such as the subject id of an EHR,
a login name or an identifier of a person. Only a superuser, or a login granted
the right, may turn that off. FerroEHR does it for its own sessions where its
login may, and otherwise warns at start that your database logs the values. Set
this on your own database, and in the parameter group of a managed one:

```conf
# postgresql.conf
log_error_verbosity = terse
```

`terse` leaves out `DETAIL`, `HINT`, `QUERY` and `CONTEXT` ([PostgreSQL 18
documentation, 19.8.2](https://www.postgresql.org/docs/18/runtime-config-logging.html#GUC-LOG-ERROR-VERBOSITY)).
The error, its constraint and the statement stay, and FerroEHR binds every
value apart from the statement. This works for a log that goes to `stderr` or
`syslog`. A `csvlog` or `jsonlog` holds the `DETAIL` at every setting: change
`log_destination`, or keep that log under your rules for patient data.
CloudNativePG always logs as `csvlog`. FerroEHR warns at start when it finds one
of the two. A reload is enough. Where you cannot change the
configuration, `GRANT SET ON PARAMETER log_error_verbosity TO` the logins of
FerroEHR does the same for its sessions. Keep
`log_parameter_max_length_on_error` at its default of `0`, which logs no bound
value. The compose files FerroEHR ships set `terse`.

## `[database.<domain>]`

One DSN per storage domain. Every domain always lives in its own schema
(`clinical`, `party`, `audit`) and every pool carries only its own on
its `search_path`, so no statement can reach another domain's relations without
naming a schema it is not granted. Setting a `url` here adds the CREDENTIAL
separation, and (if the DSN names another host) lets the domain live in a
database or cluster of its own.

```toml
[database.party]
url_file = "/run/secrets/db-party-dsn"
```

| Key | Type | Default | Description |
|---|---|---|---|
| `database.clinical.url` | secret URL | unset | DSN the clinical domain connects on (role `ferroehr_clinical`). Unset, it uses `database.url`. |
| `database.party.url` | secret URL | unset | DSN the party (demographic) domain connects on (role `ferroehr_party`). Unset, it uses `database.url`. |
| `database.audit.url` | secret URL | unset | DSN the audit repository is written through. Unset, it uses `database.url`. |
| `database.<domain>.url_file` | path | unset | Read that domain's DSN from a file instead, for a mounted secret. At most one of the pair. |

Why a schema is not always enough: a base backup, WAL archiving and physical
replication carry every schema of a database together
([PostgreSQL 19, Backup and Restore](https://www.postgresql.org/docs/19/backup-dump.html)),
so a separation that must survive those is a separation of databases. The Swiss
EPDV Art. 10 Abs. 1 lit. b asks for storage "von anderen Datenbeständen getrennt"
and the DSV Art. 4 Abs. 5 for the log to be kept "getrennt vom System, in welchem
die Personendaten bearbeitet werden"; openEHR reads the same way for the identity
cross-reference, which "could be located on different machines" (BASE
`architecture_overview/master07-security.adoc` §Anonymity). No openEHR spec
governs pools or database roles: this is our own design.

What the server checks at boot:

- a runtime role that can read another domain's relations is refused, always;
- two domains configured on **different** DSNs that turn out to authenticate as
  the **same** database role are refused: a separation that exists only in the
  configuration is worse than none, because it reads as one that holds;
- a missing domain role is a warning under `deployment.profile = "sandbox"` and a
  refusal under `production`, where there are no grants to separate anything
  with.

Each database is prepared on its own migration credential. `[database] migrate_url`
names one database; a domain whose DSN reaches another database is prepared
there, and verified there under `migrations = "verify"`, on the credential named in
`[database.<domain>]`:

```toml
[database.party]
url_file = "/run/secrets/db-party-dsn"                   # postgres://ferroehr_party:…@party-db/…
migrate_url_file = "/run/secrets/db-party-migrate-dsn"   # postgres://ferroehr_migrator:…@party-db/…
```

| Key | Type | Default | Description |
|---|---|---|---|
| `database.<domain>.migrate_url` | secret URL | unset | DSN that prepares the database the domain lives in, when that is not the database `database.migrate_url` reaches. Used for that one step and closed again. Unset, such a database is prepared on the domain's own `url`, which a DML-only runtime role cannot do: it is refused on the first bookkeeping table it cannot read. |
| `database.<domain>.migrate_url_file` | path | unset | Read it from a file instead, for a mounted secret. At most one of the pair. |

The server refuses to start when a domain's `url` and its `migrate_url` reach
different databases.

## `[telemetry]`

The console, the request log and the OpenTelemetry export: the section every
FerroHEALTH product shares (`ferrohealth-telemetry`). With no
`[telemetry.otlp]` table nothing is exported.

```toml
[telemetry]
format = "auto"
filter = "info,hyper=warn,tower=warn,h2=warn,ferrohealth_telemetry::request=warn"
logged_query_parameters = []
# environment = "production"

# [telemetry.otlp]
# endpoint = "http://collector:4317"
# traces = true
# metrics = true
# sample_ratio = 1.0
```

| Key | Type | Default | Description |
|---|---|---|---|
| `format` | enum{auto,json,pretty} | `auto` | Stdout rendering. `auto` picks `json` when stdout is not a TTY and the human format when it is. `NO_COLOR` turns colour off. |
| `filter` | string | `info,hyper=warn,tower=warn,h2=warn,ferrohealth_telemetry::request=warn` | Console filter directives, refused at boot when they do not parse; also the value `/management/loggers` resets to. `RUST_LOG` is a lower-priority fallback. The filter decides what the console writes and never thins a trace. |
| `logged_query_parameters` | list of strings | `[]` | The query parameters whose values the request log may carry, each cut to 64 characters. Empty, the request log carries no query value. |
| `environment` | string | unset | The `deployment.environment.name` resource attribute of every span and metric. |
| `otlp.endpoint` | secret URL | (required in the table) | OTLP/gRPC collector endpoint; `https://` speaks TLS. Credentials in it are masked in every rendering. |
| `otlp.traces` | bool | `true` | Export FerroEHR's spans. |
| `otlp.metrics` | bool | `true` | Push the metrics over OTLP beside the Prometheus pull surface. One meter provider feeds both. |
| `otlp.sample_ratio` | float | `1.0` | The share of traces sampled (`0.1` is a common production start). A client's `traceparent` is never read: every request starts a trace of the server's own. |
| `otlp.trust_roots_file` | path | unset | PEM trust roots the collector's certificate may chain to, beside the platform's; the export reaches the collector only while a revocation check clears its chain ([verification by root](config-integrations.md#how-an-outbound-tls-table-verifies-a-peer)). Refused at boot beside an endpoint that is not `https://`, and when the file holds no PEM certificate. |
| `otlp.trust_roots_without_revocation_file` | path | unset | PEM trust roots of a private PKI that publishes no revocation service, trusted for the collector with no revocation check and named at start. Refused at boot beside an endpoint that is not `https://`, and when the file holds no PEM certificate. |
| `otlp.client_identity_file` | path | unset | PEM client certificate chain and key, for mutual TLS with the collector. Refused at boot beside an endpoint that is not `https://`, and when the file lacks a PEM certificate or a PEM private key. |

The `service.name` of every span and metric is `ferroehr`, and
`service.version` is the release and its commit.

The request log writes one line per request it lets through: the method, the
matched route template, the status, the latency and the server's request id,
never a body, the raw path or a header value. A `5xx` line is at `error`, a
`4xx` line at `warn` and every other line at `info`. It records the `http.server.request.duration`
histogram, scraped as `http_server_request_duration_seconds` with the
`http_request_method`, `http_route`, `http_response_status_code` and
`url_scheme` labels, and the `http.server.active_requests` counter of the
requests in flight, scraped as `http_server_active_requests` with the
`http_request_method` and `url_scheme` labels.

> [!TIP]
> The ASCII boot banner follows the rendering that is actually installed, not the
> configured word: it prints for `pretty`, and for `auto` only when stdout is a
> terminal. Under `json`, and under `auto` off a terminal (a container, a pipe
> into a log collector) stdout is parseable JSON from the first byte.

> [!NOTE]
> Instrument names carry no Prometheus suffix; the exporter derives one. A
> counter named `auth_failures` is scraped as `auth_failures_total`, and units
> add `_seconds`/`_bytes`. Over OTLP the unsuffixed name is what a collector
> receives.

### The request log and its cost

The shipped filter sets the request log's target,
`ferrohealth_telemetry::request`, to `warn`: a refused or failed request writes
its line, and a successful one does not. Every other `info` line of the server,
the boot and readiness lines among them, is still written. The request
duration histogram counts every request whatever the filter, and the access
record of each request ([the access log](../access-log.md)) is written whatever
the filter.

A successful request's line is the cost this saves: the container runtime
reads every line and the log driver stores it, so at `info` the log pipeline
does work for every request the server answers. Measured with cdr-benchmark
against the published image in a Podman VM whose log driver is journald, that
work was about a twelfth of the server's own CPU per request at `info`, and
`warn`, `error` and this filter all removed it, while throughput and latency did
not separate the filters. The figures and the decision are on
[FerroEHR issue #7546](https://github.com/FerroHEALTH/FerroEHR/issues/7546).

To log every request, set `filter = "info"` (`FERROEHR__TELEMETRY__FILTER=info`),
and size the log pipeline for one line per request.

The scrape endpoint itself is not opened here; it is
[`management.endpoints.prometheus`](config-auth.md#management), which is `off`
until you name a level.

## `[usage_report]`

The daily installation report to FerroPULSE, the collector Cadasto B.V. runs.
It is **on by default**, and every boot logs one line saying whether it is on.
What a report carries, when it is sent, the network it needs and the privacy
notice are on the [Usage report](../usage-report.md) page.

```toml
[usage_report]
enabled = true
endpoint = "https://report.ferropulse.eu/v1/report"
deployment = "unknown"
```

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `true` | Send the report. `false` sends nothing and writes nothing to the database for it. In a CI run (`GITHUB_ACTIONS` or `CI` set to `true` or `1`) the report is off whatever this says. Environment: `FERROEHR__USAGE_REPORT__ENABLED`. |
| `endpoint` | URL | `https://report.ferropulse.eu/v1/report` | Where reports go. Must be an absolute `https` URL without credentials; plain `http` is accepted for a loopback host only. Anything else is refused when the configuration is read. Environment: `FERROEHR__USAGE_REPORT__ENDPOINT`. |
| `deployment` | enum{helm,compose,binary,unknown} | `unknown` | How the instance was deployed, as the report states it. The Helm chart sets it to `helm`. Environment: `FERROEHR__USAGE_REPORT__DEPLOYMENT`. |
| `state_dir` | path | unset | Refused. The section is the one every FerroHEALTH product shares, where this key names the directory of the instance id; FerroEHR keeps the instance id and the counts in the clinical database, so every replica reports as one installation. |

Under the Helm chart, set the switch with `usageReport.enabled`. The chart
writes `enabled` and `deployment = "helm"` into the rendered file itself and
refuses to render if either is also set under `config.usage_report`;
`endpoint` passes through `config.usage_report` unchanged.
