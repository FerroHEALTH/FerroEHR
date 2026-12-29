# System architecture

This chapter explains how FerroEHR is built and where your data lives, in
practical terms. You do not need any of it to use the API, but it clarifies why
the server behaves the way it does: why the conformance claims are checkable, why
versioning is exact, and why AQL does not degenerate into a document scan. Two
ideas run through everything: the openEHR *specification layer* is generated from
the official machine-readable models, and the *storage* is designed for
PostgreSQL 19, with PostgreSQL 18 supported.

<!-- toc -->

## Two layers

```mermaid
flowchart TB
    specs["openEHR machine-readable specifications<br/>(Reference Model · XML schemas · OpenAPI — vendored &amp; pinned)"]

    subgraph gen ["Specification layer (generated, never hand-edited)"]
        types["Reference Model types (two generations) · canonical JSON &amp; XML<br/>ITS-REST contract (development master) · AQL 1.1 parser · Simplified Formats"]
    end

    subgraph app ["Application layer (the server)"]
        rest["REST adapter (axum)<br/>authentication · authorization · wire mapping"]
        sm["Service layer<br/>(our own design)"]
        core["Platform: PG19 storage · versioning ·<br/>AQL→SQL engine · validation · signing"]
        ext["Optional integrations<br/>(FHIR audit and terminology · events · multimedia — compiled in by cargo feature)"]
    end

    db[("PostgreSQL 19")]

    specs -->|deterministic codegen, drift-checked in CI| gen
    rest --> sm
    core -->|implements| sm
    core --> ext
    app --> gen
    core --> db
```

**The specification layer is generated.** openEHR publishes its Reference
Model, serialization schemas, and REST contract as machine-readable models.
FerroEHR generates its Rust types, canonical JSON/XML (de)serialization, the
REST API contract, and the AQL front end directly from those models. The
consequence for you: the server's data shapes and wire contract cannot silently
drift from the standard. A continuous-integration check regenerates everything
and fails the build on any divergence. A specification update is a
regeneration. That layer is also published for reuse, as
[standalone Rust crates](../crates.md).

**The application layer is the server.** It holds everything the generated
layer does not: storage, the query execution engine, validation, and security.
This is where design choices specific to FerroEHR live. The optional
integrations (the FHIR audit rendering and terminology client, change events,
S3 multimedia) sit beside it in their own crate behind additive cargo features,
so a build without them contains none of their code; see
[Beyond the core](../beyond-core/index.md). FHIR R4 resource mapping is not
part of FerroEHR: it is [FerroBRIDGE](https://github.com/FerroHEALTH/FerroBRIDGE),
a separate server that reaches FerroEHR over ITS-REST. The Helm chart deploys it
in the same release with `bridge.enabled=true`; see
[Kubernetes & Helm](../installation/kubernetes-integrations.md#ferrobridge-the-fhir-bridge-off-by-default).

What you actually deploy is small: **one self-contained server binary** plus
PostgreSQL. No JVM, no language runtime, and a pure-Rust TLS stack. The
published container image is distroless and non-root, with no shell and no
package manager. (It is not a *static* binary: the server links the system C
library dynamically, which is why the image is the `cc` distroless variant. See
[Operations](../operations.md#the-container-image-and-pod-hardening).) The
[viewer](../viewer/index.md) is a separate, optional binary and image
that talks to the server strictly over the public REST API.

## Two specification generations, one selectable set

The Reference Model is not pinned to a single version. The generated layer emits
**two generations side by side** (the latest released one and the development
one), and a single configuration key, `deployment.spec_profile`, picks which set the server
runs: `development` (Reference Model 1.2.0 with BASE 1.3.0, the default) or
`stable` (Reference Model 1.1.0 with BASE 1.2.0). Because openEHR's minor
releases are additive supersets, what is valid under `stable` is valid under
`development`, with one exception: the type of `GENERIC_ENTRY.data`. The reverse is
not guaranteed, so the profile also acts as an
**acceptance boundary** in both directions:

- Surface the selected generation does **not** define is refused: a commit of a
  document that uses it stores nothing, and an AQL `FROM` class or a path
  attribute RM 1.1.0 does not declare is rejected at planning time. The error
  names the active profile. An import and an archive load store what they
  receive, and a read refuses it.
- Released surface the development line later dropped **stays accepted** under
  `stable`: the request is read by that generation's own reader at ingress, and
  the one attribute the newer generation removed is validated and then dropped
  (the server recomputes it) rather than stored.

Stored content is never silently rewritten to fit another generation. See
[`deployment.spec_profile`](../installation/configuration.md#deploymentspec_profile) for the direction
contract and how to change it on an existing deployment.

## The native service API

Internally the server is organised around the openEHR **Platform Service
Model**, a standard catalogue of service components (EHR, Composition,
Directory, Contribution, Query, Definition, Terminology, Admin, Messaging,
System Log, and more), with one module per component and its methods following
that component's own operations. The REST layer is a thin protocol adapter over that
native API. Practically, this means the HTTP behaviour you observe maps onto the
standard's own service definitions, and the same core can be driven by adapters
other than REST.

## Two domains, three pools, one request path

The server holds one connection pool per storage domain, and which pool a
service module uses is fixed by what that module stores. The clinical pool
serves the openEHR record, the demographic pool serves parties and their
identifiers, and the audit pool the access log.

```mermaid
flowchart LR
    rest["REST adapter"]
    subgraph clin ["clinical modules"]
        ehrsvc["service::ehr · query · admin<br/>definition · message · validity"]
    end
    subgraph dem ["identity module"]
        demsvc["service::demographic<br/>(parties)"]
    end
    subgraph lnk ["crossings"]
        lnksvc["service::linkage<br/>(cohort, AQL demographic join)"]
    end
    audit["system_log store"]
    pc[("clinical pool<br/>ferroehr_clinical → clinical")]
    pd[("party pool<br/>ferroehr_party → party")]

    rest --> ehrsvc
    rest --> demsvc
    rest --> lnksvc
    ehrsvc --> pc
    audit --> pc
    demsvc --> pd
    lnksvc -. "hop 1: the parties" .-> pd
    lnksvc -. "hop 2: the EHRs whose subject names them" .-> pc
```

A cohort and the AQL demographic join are the calls that need both domains.
Each selects parties on the demographic pool, then finds the EHRs whose
`EHR_STATUS.subject` names those parties on the clinical pool. The two hops are
two connections in the application. No statement performs the join, and under
separated credentials no role could issue one.

Each pool takes its own DSN from `[database.<domain>] url`, defaulting to
`[database] url`. Leave every domain unset and all three pools
authenticate as the first, which keeps the schema separation and drops the
credential separation. Preparing the schema spans every schema at once, so it
runs on `[database] migrate_url` rather than on any of them. The local Audit Record
Repository is written on the clinical pool, into its own `audit` schema. See
[Operations](../database-operations.md#database-roles-and-least-privilege) for the
roles and [the threat model](../threat-model.md#what-each-database-credential-can-reach)
for what each credential can reach.

## Storage: the node model on PostgreSQL 19

A clinical composition is a deep tree. Storing each as one large JSON blob makes
queries slow: extracting a single value forces the database to read and
decompress the whole document every time. FerroEHR instead **decomposes** each
versioned object into one row per structural node, in a single unified table:

- Each node carries an integer **interval index** so that AQL's `CONTAINS`
  (structural nesting) becomes a fast integer-range join rather than a
  tree-walk.
- Hot query predicates (RM type, archetype, name, path, and the owning EHR)
  are promoted to indexed columns. The archetype identifier is stored split into
  its parts as well, which is what lets a query naming a parent archetype match
  data created with a specialisation of it.
- The node's own content is stored as **canonical openEHR JSON, verbatim**
  (compressed, with the structural children pruned into their own rows). There
  is no proprietary encoding and no translation step: what the storage holds is
  exactly what the API serves, which makes both querying and debugging
  straightforward.

## Versioning: an append-only table and one head row

Versioning uses a single **version table** rather than separate "current" and
"history" tables. A version is one row whose content is written once
and never changed, and nothing closes it. It carries the time of its commit and
no validity interval: a version was in force from its own commit until that of
the next one. The times, and between equal times the order of commit, answer
what the record held at any instant. Branches are modelled explicitly, so an
imported or branched version stands beside the trunk without ambiguity.

What is current is kept apart, in one **head row** per versioned object that
names its latest version, on the trunk or a branch. A commit inserts the new
version and moves the head in the same transaction. The keys of the version
table admit one version at each place in the tree, so of two writers that aim at
the same place one is refused there and judged again. The
[storage architecture](storage.md#versioning-an-append-only-table-and-one-mutable-head-row)
page shows the tables.

FerroEHR therefore serves both `LATEST_VERSION` and `ALL_VERSIONS` (the record
as it is now, or across its entire history) from one place. Time-ordered UUIDv7 keys
keep inserts index-friendly, and every write emits a contribution and an audit
row in the *same* transaction, so the change-control trail is never out of step
with the data.

There is also a **cold tier**: an administrator can archive EHRs and demographic
parties into the cold partitions of the tables that hold them, shrinking the
hot partitions that serve everyday traffic. Archived records stay readable by id and come back
automatically on write, but they leave the AQL-visible store until then. The
trade is spelled out in
[Admin & messaging APIs](../operations-admin-apis.md).

> [!NOTE]
> openEHR does not define a database schema; it defines *semantics*
> (versioning, indelibility, canonical data fidelity). FerroEHR is free to
> choose the storage design that best serves those semantics on PostgreSQL,
> and its versioning behaviour is verified against the specification, not
> against any particular table layout.

## The AQL engine

An AQL query is parsed, then its paths are typed against the generated Reference
Model (which types an attribute may hold, whether it is multi-valued, which
concrete types a slot can contain). From that typed form it is lowered to a
single SQL statement: `CONTAINS` chains become interval joins on the node table,
leaf values are extracted with PostgreSQL's JSON path functions, and ordered
comparisons on quantities and date/times go through small immutable helper
functions that implement openEHR's own magnitude and temporal semantics, which
also makes them usable in indexes. The result is assembled into the standard
`RESULT_SET` shape.

Anything the engine cannot lower is a typed refusal naming the construct, never
a silently different answer. See [Querying with AQL](../querying-aql.md) for the
language and its supported feature envelope.

## What this means for you

- **Checkable conformance.** The wire contract and data types are generated from
  the standard and drift-checked, and the conformance catalogue is executed
  against a live server with its records committed to the repository, so the
  conformance claims are machine-derived. See
  [Conformance](../conformance.md).
- **Exact versioning.** Nothing is overwritten; every version and its audit are
  retained and readable.
- **Operational simplicity.** One self-contained binary and a PostgreSQL 18 or 19
  database; see [Installation](../installation/index.md).
