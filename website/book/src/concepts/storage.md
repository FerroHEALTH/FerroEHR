# Storage architecture

How FerroEHR physically stores clinical data. This page goes one level below
the [system architecture](architecture.md): the tables, the write path, the
read paths, and the reasons the layout looks the way it does. If you read the
source, the schema itself is the authority: every column in
`app/ferroehr/migrations/` carries a `COMMENT ON` line with its citation.

One thing up front: **openEHR defines no SQL schema.** What the specs do
define, and what this storage realizes, are the versioning and change-control
semantics (RM `common` change control), canonical data fidelity (ITS-JSON),
and the contribution and audit duties. The relational layout below is
FerroEHR's own PostgreSQL-19-native design, and the RM explicitly sanctions
that freedom: "Although the figure implies physical containment of Versions
by a Versioned object, this is only one possible implementation. Other
implementations (e.g. using orthodox relational structures) might use
references, separate compressed copies, or any other mechanism."

<!-- toc -->

## The big picture

Every versioned object (COMPOSITION, EHR_STATUS, EHR_ACCESS, FOLDER, the
demographic party kinds) is stored twice over, deliberately, in one
transaction:

1. **`version`** holds the version row: identity, version tree position,
   commit instant, lifecycle state, and the canonical JSON body bytes served
   verbatim on point reads. It is written once and never updated.
2. **`node`** holds the same content decomposed: one row per RM structure
   node, carrying a nested-set index and promoted predicate columns, so AQL
   never walks JSON to answer CONTAINS.

```mermaid
flowchart LR
    client[REST client] --> rest["ITS-REST adapter"]
    rest --> svc["service layer<br/>(validation, versioning)"]
    svc --> tx{{"one transaction<br/>per commit"}}
    tx --> audit[(commit_audit)]
    tx --> contrib[(contribution)]
    tx --> vov[(version)]
    tx --> head[(vo_head)]
    tx --> node[(node)]
    vov -. "point read: body bytes verbatim" .-> rest
    node -. "AQL: interval joins + promoted columns" .-> rest
```

The database is PostgreSQL 19 or 18, split into four schemas:

| Schema | Holds |
|---|---|
| `ext` | FerroEHR's own `IMMUTABLE` helper functions (`openehr_magnitude`, `openehr_timestamp`), the runtime roles and the deployment posture |
| `clinical` | the clinical CDR: versions, heads, nodes, EHRs, contributions, templates, queries, tags |
| `party` | the demographic pseudonymisation domain: party versions, heads, nodes, contributions and commit audits |
| `audit` | the IHE ATNA Audit Record Repository (`audit_event`) |

Each carries its own migration set and its own `_sqlx_migrations` bookkeeping
table, applied in that order. The archival tier is not a fifth schema: it is a
partition of the relations it archives, described below.

The instance is **single-tenant**. No relation carries a tenant column and no
row policy scopes a read: several organisations are served by several
instances. openEHR puts multi-tenancy at the layer that hosts several logical
EHR systems rather than inside one (BASE `architecture_overview`
`master06-design_of_the_ehr.adoc` §The EHR System).

### The two pseudonymisation domains

Parties (PERSON, ORGANISATION, GROUP, AGENT, ROLE, PARTY_RELATIONSHIP) live in
`party`, never in `clinical`, and the split is enforced by the database in both
directions: each domain's `version` relation carries a `CHECK` admitting only
its own kinds. The clinical record and the
identity of its subject are therefore never in the same schema, the same
archival tier, or the reach of the same runtime role: GDPR Art. 4(5) and
Art. 32(1)(a), <https://eur-lex.europa.eu/eli/reg/2016/679/oj>. Which role reads
which domain, and how a deployment turns the schema split into a credential
split, is [Operations → Database roles](../database-operations.md#database-roles-and-least-privilege).

The mechanism inside the server is deliberately small: the two domains' change
control and node relations are **rendered from one DDL template**, so they carry
the same names, the same column shape, the same indexes and the same foreign
keys and cannot drift; and the pool serving each domain sets its own
`search_path`. One set of storage code (the nested-set node codec, the
versioning engine, the AQL path machinery) therefore serves both domains
unchanged, and no SQL in the server names a domain schema. A test renders both
files and refuses any difference beyond the kind `CHECK` and the foreign keys
into the `ehr` relation, which the party domain has none of.

Which EHR belongs to which subject is the EHR's own
`EHR_STATUS.subject.external_ref` (RM ehr §EHR Status), which the `ehr`
relation promotes to its subject columns on every EHR create and `EHR_STATUS`
update, so the cohort, the AQL demographic join and the subject lookups all
read it there. Releases before 5.6.0 kept a third domain, `linkage`, for a
cross-reference table; v6 creates none of it.

The wire is unaffected. The ITS-REST Demographic API, the RM change-control
semantics and every version identifier are exactly what they were; only where
the rows physically sit has changed. No openEHR spec governs storage layout:
this is FerroEHR's own design.

## Core tables and how they relate

```mermaid
erDiagram
    ehr ||--o{ contribution : "owns (NULL for parties)"
    contribution ||--|| commit_audit : "its own audit"
    contribution ||--o{ version : "change set members"
    commit_audit ||--o{ version : "commit_audit"
    vo_head ||--o{ version : "the object's current heads"
    version ||--o{ node : "decomposed content (per version)"
    version ||--o{ vo_attestation : "appended attestations"
    template_ref ||--o{ version : "template identity (FK)"
    template_store ||--|| template_ref : "registers"
    ehr ||--o{ ehr_folder : "folder hierarchies (rank order)"
    ehr ||--o{ item_tag : "ITEM_TAGs"

    version {
        text tier PK "hot | cold, the partition key"
        uuid vo_id PK
        int sys_version PK "opaque commit ordinal"
        text kind "COMPOSITION | EHR_STATUS | ..."
        uuid ehr_id FK "NULL for parties"
        int trunk_version "VERSION_TREE_ID part 1"
        int branch_number "0 = trunk"
        int branch_version "0 = trunk"
        timestamptz committed_at "validity is derived from it"
        text lifecycle_state "532/553/523/800/801"
        text creating_system_id "OBJECT_VERSION_ID middle segment"
        text preceding_version_uid
        text signature "VERSION.signature, 0..1"
        jsonb wrapped_original "IMPORTED_VERSION discriminator"
        text body "canonical JSON bytes, lz4"
    }
    vo_head {
        uuid vo_id PK
        int head_sys_version "highest ordinal"
        int trunk_head_sys_version "LATEST_VERSION, on any line"
        int trunk_head_content_key "the head's node rows"
        text lifecycle_state "of the head"
        text tier "hot | cold"
        timestamptz archived_at
        timestamptz restricted_at
        timestamptz retention_hold_at
    }
    node {
        text tier PK "hot | cold, the partition key"
        uuid vo_id PK
        int sys_version PK
        int num PK "pre-order number, root = 0"
        int num_cap "subtree = num..=num_cap"
        int parent_num
        text rm_type
        text archetype "case-folded"
        text name_code "promoted name/defining_code"
        text path "materialized, COLLATE C"
        jsonb data "what no column holds, NULL when nothing remains"
        timestamptz context_start "promoted, COMPOSITION root only"
        text value_type "typed ELEMENT value"
        numeric value_num
        text value_text
        text value_code
        text value_terminology
        text rm_version "archetype header"
        text language "ISO_639-1 code"
        text encoding "IANA_character-sets code"
        boolean origin_compact "origin stored as its value string"
        boolean time_compact "time stored as its value string"
        boolean party_self "a bare PARTY_SELF subject left out"
        boolean uid_derived "the root uid left with the version"
    }
```

Supporting tables not drawn above: `stored_query` (stored AQL, qualified name
plus SemVer), `archetype_store` and `adl2_artefact` (the two DEFINITION
dialects), and the `restriction` and retention registers. The `ehr` table
itself carries the
three creation-immutable values the RM names (`system_id`, `id`,
`time_created`) plus promoted copies of the current EHR_STATUS subject
reference and `is_queryable` / `is_modifiable` flags, which back the
one-EHR-per-subject rule, the AQL full-population gate, and the content-write
guard without probing a JSON root per request.

## Versioning: an append-only table and one mutable head row

Most CDRs split storage into a "current" table and a "_history" table.
FerroEHR does not, and it does not carry a validity interval either.

- **`version` is written once.** A version row and its node rows are never
  updated after commit, which is the property BASE `architecture_overview`
  `master07-security.adoc` §Integrity states. A supersession is therefore one
  insert: no close-out statement, no dead tuple, no index churn on a column
  that changed.
- **Validity is derived from `committed_at`.** The RM already copies the
  contribution audit into every version (RM `common` change control, §Committal
  and Audits), so the commit instant is a column of the version row rather than
  a join, and version *i* is valid over `[committed_at_i, committed_at_i+1)`.
  Time travel is "the version that was the latest at the instant": the row with
  the greatest `committed_at` at or before it, on the trunk or a branch, one
  descending index probe.
- **`vo_head` is the one mutable row per object**, and the only row a commit
  updates. `trunk_head_sys_version` IS `LATEST_VERSION`, the RM's
  `latest_version`: the version added last, on the trunk or a branch.
  `head_sys_version` is the highest ordinal, which the next commit counts on
  from. It also carries the lifecycle state, the template, the tier,
  the archive marker and the legal marks, so "what is current" is one
  primary-key probe. `trunk_head_content_key` names the version whose node
  rows hold the head's content: a version identical to its predecessor reads
  its predecessor's rows, and a `LATEST_VERSION` query joins the node rows on
  this column, so a tree a long chain of identical versions shares is read
  once. None of the columns a commit changes appears in an index,
  which is the condition PostgreSQL 19 §"Heap-Only Tuples (HOT)" states for a
  heap-only update.
- `ALL_VERSIONS` is the unfiltered table; `LATEST_VERSION` is the head row's
  answer.
- The spec-facing version identity is the three-part `OBJECT_VERSION_ID`
  `{object_id, creating_system_id, version_tree_id}`, stored as `vo_id` +
  `creating_system_id` + the `trunk_version`/`branch_number`/`branch_version`
  triple and held unique together. `sys_version` is deliberately not that
  number: it is an opaque per-object commit ordinal (1..n across trunk and
  branch commits) used as the join key for `node` and `vo_attestation`.
- Generated ids use PostgreSQL 19's native `uuidv7()`, so keys are time-ordered
  and index-friendly.
- A logical delete writes a content-less version with lifecycle state `523`;
  nothing is physically deleted.
- An import (EHR-Extract, archive load) stores the wrapped
  `ORIGINAL_VERSION`'s own provenance verbatim in `wrapped_original`, while
  the row's own contribution and audit columns record the local act of
  committal. `NULL` there means a locally created `ORIGINAL_VERSION`;
  `NOT NULL` means the row is an `IMPORTED_VERSION`.

One valid version per lineage at any instant now holds by construction rather
than by any constraint: a version is superseded exactly when a later commit
ordinal exists on the same line, the trunk or one branch of one fork. The latest
version of the object is the one added last on any line. Here a later trunk version
arrived after the branch:

```mermaid
flowchart TD
    subgraph one_object ["one versioned object (vo_id)"]
        v1["sys_version 1<br/>1.0.0 (trunk)<br/>committed_at t1"]
        v2["sys_version 2<br/>2.0.0 (trunk)<br/>committed_at t2"]
        v3["sys_version 4<br/>3.0.0 (trunk)<br/>committed_at t3"]
        b1["sys_version 3<br/>2.1.1 (branch tip)<br/>committed_at t2b"]
        head["vo_head<br/>trunk_head_sys_version 4<br/>head_sys_version 4"]
        v1 --> v2 --> v3
        v2 -.->|branch 1| b1
        head -.->|LATEST_VERSION| v3
    end
```

## Content decomposition: the `node` table

At commit, the accepted composition is decomposed into one row per RM
structure node. Each row holds the node's **canonical openEHR JSON fragment**
(the ITS-JSON encoding) with its structure children pruned out: no alias
compaction, no synthetic fields. A row stores only the part its own columns do
not hold. `_type` is the `rm_type` column, a lowercase `archetype_node_id` is
`archetype`, a plain or simply coded `name` is `name` with its code columns,
and an ELEMENT value in one of the common basic shapes (a quantity, a count,
an ordinal, a coded or plain text, a date, time or duration, an identifier, a
boolean, a URI) sits in typed value columns. An entry's
`language` and `encoding` codes and an archetype root's RM version sit in the
`language`, `encoding` and `rm_version` columns, and its `archetype_details`
and mixed-case `archetype_node_id` are rebuilt from the `archetype` column,
the composition root's together with the template the version row names. The
root's `uid` is the version's `OBJECT_VERSION_ID`, so it is rebuilt from the
version row; a history's `origin` and an event's or action's `time` of the
plain `DV_DATE_TIME` shape are stored as their value string, and an entry's
`subject` that is a bare `PARTY_SELF` is left out. Four boolean markers on
the row (`origin_compact`, `time_compact`, `party_self`, `uid_derived`) say
which of those keys it left out, so the rebuild never has to guess from an
absent key: a fragment of any other shape stays as written, and a row written
before the markers reads as it did.
Everything else stays in `node.data` verbatim, and `data` is empty on two rows
in three. The database functions `ext.node_fragment`, `ext.node_name`,
`ext.node_value`, `ext.node_archetype_node_id`, `ext.node_archetype_details`,
`ext.node_code_phrase`, `ext.node_date_time` and `ext.version_uid` put the omitted keys back, so every reader, AQL included, sees exactly the fragment
the API would serve. A filter or projection on a quantity's magnitude or a
code reads the typed column directly.

A party body decomposes the same way. The party root, each `PARTY_IDENTITY`,
`CONTACT`, `ADDRESS` and `CAPABILITY` nested in it, and the `ITEM_STRUCTURE`
under each get their own row, so a predicate over a contact address reaches it
by the same interval join a clinical predicate uses.

The tree shape is captured as a **nested-set interval**: nodes are numbered
in pre-order (`num`, root = 0), and each row records the maximum number in
its subtree (`num_cap`). "B is contained in A" is then the integer test
`A.num < B.num AND B.num <= A.num_cap`, which makes AQL CONTAINS chains
plain integer range joins instead of JSON tree walks.

```mermaid
flowchart TD
    c["COMPOSITION<br/>num 0, cap 5"] --> s["SECTION<br/>num 1, cap 5"]
    s --> o1["OBSERVATION<br/>num 2, cap 3"]
    o1 --> e1["ELEMENT<br/>num 3, cap 3"]
    s --> o2["EVALUATION<br/>num 4, cap 5"]
    o2 --> e2["ELEMENT<br/>num 5, cap 5"]
```

For the tree above, "OBSERVATIONs inside the SECTION" is
`section.num (1) < obs.num AND obs.num <= section.num_cap (5)`: rows 2 and 4
qualify by arithmetic alone.

Beside the interval, each row promotes the predicates AQL actually filters
on, so hot paths never open the JSON:

- `rm_type` (full RM type names, never compacted), `name`, `archetype`
  (case-folded at write, because openEHR identifier equality is
  case-insensitive);
- the archetype-subsumption columns `arch_entity` / `arch_concept` /
  `arch_major`, parsed from full archetype HRIDs so a query naming a parent
  archetype matches specialised children through an indexed prefix scan (the
  major-version boundary stays hard, as the AM requires);
- `citem_num`, the nearest archetyped ancestor, for archetype-anchored path
  resolution;
- `context_start`, the promoted `EVENT_CONTEXT.start_time` on COMPOSITION
  roots, serving ordering from two partial indexes: one per EHR for a
  dashboard, one over the whole population for a query that orders every
  composition and takes the first page;
- `path`, the node's own step under its parent (`events1.`: the attribute,
  the array index, a closing dot). Reassembly places each row under its
  `parent_num`, and an AQL attribute step matches the step with `parent_num`
  bound.
- `shared`, the members of `data` the row leaves out because an earlier row
  of the same version stores them byte for byte (the participation list a
  FLAT commit copies into every entry, for one), each with that row's
  number. Every read puts the member back from that row, so a fragment reads
  back as written.

## The write path: one transaction per commit

Every write realizes the openEHR contribution rule: a `CONTRIBUTION` lists
the affected `VERSION`s and carries its own audit, and it commits only if
every member commits. In storage terms, one transaction per service-level
write:

```mermaid
sequenceDiagram
    participant R as REST adapter
    participant S as service layer
    participant PG as PostgreSQL 19

    R->>S: commit (COMPOSITION, EHR_STATUS, ...)
    S->>S: validate (RM invariants, WebTemplate, terminology)
    S->>PG: gate read (EHR state, tip, restriction marks, revisions, now())
    S->>PG: audit intake (the access record, under a reservation)
    S->>PG: INSERT commit_audit (change_type, committer, time_committed = the gate read's now())
    S->>PG: INSERT contribution (commit_audit_id, ehr_id)
    S->>PG: INSERT version (new tip, committed_at = now(), body bytes)
    S->>PG: UPSERT vo_head (the object's new heads) — heap-only
    S->>PG: INSERT node rows (decomposed fragments, nested-set numbers)
    S->>PG: INSERT audit_reservation (the access record's reservation)
    S-->>R: OBJECT_VERSION_ID of the new version
```

Details that matter:

- The gate read is one statement that returns everything the write's
  pre-checks are judged on: whether the EHR exists, is modifiable and is
  restricted, the object's current tip and next ordinal with its own
  restriction mark, the policy and definition revisions, and the database
  `now()` the commit stamps.
- The commit statement writes nothing unless what the gate read judged still
  holds: it reads the EHR row `FOR SHARE`, the object's head row and the
  policy and definition revisions. When something moved, the write is judged
  again from a new gate read, at most eight times. No lock serializes two
  writers of one object: a second version at a place already taken is
  refused by the version's keys, and that write is judged again too.
- `time_committed` is always server-computed, never client-supplied; the RM
  requires the committal time to reflect the EHR server's own clock.
- There is no close-out statement: the head row advancing past the previous
  version is what supersedes it, and that update is heap-only because none of
  the columns it changes is indexed.
- The whole chain above is ONE statement (a data-modifying CTE) so the audit,
  the contribution, the version row, the head row and every node row commit or
  roll back together and cost one round trip.
- The body bytes in `version.body` are materialized from the accepted,
  uid-stamped value **before** decomposition, stored as `text` (not `jsonb`,
  which would re-order keys) so a point read serves the canonical
  `_type`-first field order verbatim.

## Read paths

**Point reads** (GET composition, EHR_STATUS, a named version) resolve the
version row and serve `version.body` verbatim: one detoast, no
re-aggregation, zero translation between storage and wire.

**AQL** plans over `node`, with one exception: a whole-object projection
loads the matching `body` rows in a batch instead of reassembling fragments.
CONTAINS chains become nested-set interval joins, class and archetype
predicates hit the promoted columns and their indexes, a COMPOSITION's
`archetype_details/template_id/value` compares the indexed
`version.template_id`, a typed ELEMENT value's magnitude, units, text or code
reads its typed column, other leaf values are
extracted from the rebuilt fragments with `jsonb_path_query_first`, arrays
are unnested with `jsonb_path_query` as a lateral set-returning function, and
comparison and ordering go through `ext.openehr_magnitude` (the `IMMUTABLE`
helper realizing DV_ORDERED ordering semantics) and `ext.openehr_timestamp`
(`STABLE`, because its result depends on the session time zone). The engine
uses no jsonpath item methods, no `JSON_TABLE` and no GIN index. The whole
pipeline has [its own page](aql-engine.md).

**Time travel** (a version at a point in time) is the version that was
the latest at the instant, on the trunk or a branch, served by a descending index
on the same one table.

## The archival tier is a partition

`version`, `node` and `vo_attestation` are each `PARTITION BY LIST (tier)` with
a `hot` and a `cold` partition and no default partition. Archiving an EHR is one
statement (`UPDATE version SET tier = 'cold' WHERE ehr_id = $1`) and
PostgreSQL moves the rows between partitions; the `node` and `vo_attestation`
foreign keys carry their rows across with `ON UPDATE CASCADE`. Restore is the
reverse statement. Archiving never merges the two pseudonymisation domains: each
has its own partitions.

The consequences are deliberate and visible:

- **foreign keys hold across the tier**, which a separate mirror table could
  never do, so an archived version still references its contribution and its
  commit audit;
- **every read path reaches cold by naming the parent relation**, so an
  archived object stays retrievable in one statement with no union view, no
  primary-miss retry and nothing to rebuild when a column is added;
- **AQL stays hot-only**: the emitter writes `tier = 'hot'` as a literal, which
  PostgreSQL prunes at plan time, so archived content leaves the queryable store
  until it is restored;
- a write to an archived object thaws it back to the hot tier first, so a
  versioned object is never split across tiers;
- the cold partitions carry the primary key alone, because nothing queries
  them, and can sit on a cheaper tablespace.

```mermaid
flowchart LR
    subgraph version ["version — PARTITION BY LIST (tier)"]
        vh[(hot)]
        vc[(cold)]
    end
    subgraph node ["node — PARTITION BY LIST (tier)"]
        nh[(hot)]
        nc[(cold)]
    end
    vh -- "UPDATE version SET tier = 'cold'" --> vc
    vc -- "the reverse statement" --> vh
    nh -. "carried across by ON UPDATE CASCADE" .-> nc
    aql["AQL: tier = 'hot' — pruned at plan time"] --> vh
    aql --> nh
    point["point read: the parent relation, either tier"] --> version
```

No openEHR spec governs archival tiers; this is FerroEHR's own design.

## Why this design

The shape follows documented PostgreSQL behaviour rather than habit:

- JSONB has no documented partial detoast: a big single-document design pays
  whole-document decompression for every leaf access. Decomposed fragments
  are small enough to stay under the TOAST threshold, so an AQL leaf access
  touches only the rows it needs. A point read takes the other route on
  purpose: it serves the whole `body` in one detoast.
- GIN indexes serve neither ranges nor ordering, so CONTAINS and ORDER BY
  ride integers and promoted btree columns instead.
- An append-only version table replaces current/history pairs, with
  `ALL_VERSIONS` a plain scan of one relation. The reason it is append-only is
  PostgreSQL's own rule for a heap-only update: it applies when "the update does
  not modify any columns referenced by the table's indexes" (PostgreSQL 19,
  "Heap-Only Tuples (HOT)"). A validity interval cannot satisfy that, because
  the currency predicates index it; a separate head row whose updated columns
  are in no index can, and does.
- Archival is a partition rather than a mirror table for the same kind of
  reason: an `UPDATE` that changes a partition key moves the row, so the tier
  becomes a property of a row in one relation instead of a second relation with
  no foreign keys and a union view over it.

Four comments in the baseline migration cite measurements (a POC-window
p99, the share of node rows carrying at-code archetype text, the average
fragment size, an index-order profile) whose records live on closed tracker
issues rather than in a committed artifact. They are historical notes on the
decisions, not claims this page makes; a number reaches this site only
through a generated include over a committed record.

The performance this buys is measured, not asserted: see
[Performance](../performance.md) for the earned deployment classes and the
committed measurement records behind them.
