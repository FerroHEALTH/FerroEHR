# Operation flow map (cdr-benchmark v0.19.0)

This record maps every operation the cdr-benchmark v0.19.0 mix sends through
FerroEHR, from the request's first byte to its last row and byte, with what
each step costs and whether a specification or a binding rule needs it
(#6239, under #6236). Each step is marked **required**, with its citation,
or **our own design**, with the decision taken on it: delete, merge or keep.

It was measured at main `8707c954f6` on PostgreSQL 19.0, after #6633 wrote a
system audit record in one statement. The figures change with the code, so
re-measure before relying on one.

**A benchmark record, not a conformance record.** No openEHR specification
governs how a request is executed inside the CDR: the steps marked our own
design are ours to change, and the steps marked required name the text that
binds them.

## How it was measured

The budget harness (`app/ferroehr-rest/tests/it/statement_budget/`) drives
the assembled router with authentication, the access evaluator, the audit
drain and the local access log, over the IPS composition (128 KB, 402 node
rows), 10 measured requests a path after 3 warm ones. Per request it counts:

- **round trips:** the statements the request sends on the clinical and
  party pools inside the request (`paths.rs`);
- **nested:** the statements PostgreSQL runs inside them (functions,
  triggers);
- **WAL B:** the row records the request writes, as `pg_walinspect` reads
  them (`statement_budget::wal`), the background rounds left out;
- **wire B:** the bytes on the database wire in both directions, split by
  statement through a protocol relay (`statement_budget::wire`, #6286);
- **conversions:** the representation changes of the body
  (`openehr_its::conversion`).

The harness ran against a `postgres:19.0` container with the testkit's
settings. The counts do not depend on the host load.

## The mix

cdr-benchmark v0.19.0 (`docs/guides/architecture.md` at the tag) sends, per
job operation, 77% reads, 15% creates, 6% updates and 2% deletes; 90% of them
on compositions, 8% on directories and 2% on `EHR_STATUS`. A composition is
sent as canonical JSON 40%, FLAT 30%, canonical XML 20% and STRUCTURED 10%.
Beside the job operations run the query workload (template reads, stored
query `PUT`, `GET` and list, EHR-scoped and population AQL), one EHR create
and 45 template example reads per new-EHR job, and one administrative EHR
delete per 100 jobs.

The template example reads (5.7 per 100 operations), the EHR create, the
template reads and the stored queries are paths of the harness too. The
administrative EHR delete is not yet: its statements re-plan on every call,
which #6834 settles before it joins.

| Operation | Share of job operations |
|---|---|
| composition read | 69.3% |
| composition create | 13.5% |
| directory read | 6.2% |
| composition update | 5.4% |
| composition delete | 1.8% |
| `EHR_STATUS` read | 1.5% |
| directory create, update, delete | 1.8% together |
| `EHR_STATUS` update | 0.5% |

## Per path

| Path | Conversions | Round trips | Nested | WAL B | Wire B (sent / received) |
|---|---:|---:|---:|---:|---|
| read JSON | 0 | 1 | 1 | 775 | 1,462 / 129,372 |
| read XML | 2 | 1 | 1 | 775 | 1,462 / 129,372 |
| read FLAT | 2 | 1 | 1 | 775 | 1,462 / 129,372 |
| read at time | 0 | 1 | 1 | 775 | 1,493 / 129,372 |
| read from the version copy | 0 | 1 | 1 | 775 | 1,470 / 214 |
| EHR read | 1 | 1 | 1 | 575 | 1,269 / 286 |
| `EHR_STATUS` read | 0 | 1 | 1 | 703 | 1,406 / 1,354 |
| commit JSON | 5 | 4 | 0 | 176,585 | 200,789 / 399 |
| commit XML | 5 | 4 | 0 | 176,601 | 200,789 / 399 |
| commit FLAT | 5 | 4 | 0 | 176,484 | 200,785 / 399 |
| update JSON | 5 | 4 | 0 | 176,405 | 200,859 / 679 |
| delete | 2 | 4 | 0 | 3,597 | 3,024 / 705 |
| `CONTRIBUTION` commit | 6 | 4 | 0 | 176,976 | 200,987 / 399 |
| `EHR_STATUS` commit | 4 | 4 | 0 | 4,170 | 3,556 / 600 |
| directory create | 5 | 4 | 1 | 5,197 | 3,918 / 521 |
| directory update | 4 | 4 | 1 | 4,138 | 3,617 / 636 |
| directory delete | 2 | 4 | 1 | 3,569 | 3,002 / 608 |
| EHR create | 11 | 12 | 0 | 8,058 | 6,020 / 801 |
| template read | 0 | 4 | 2 | 1,035 | 2,883 / 1,924,509 |
| template example | 1 | 4 | 2 | 1,043 | 2,899 / 201 |
| stored query store | 0 | 7 | 0 | 1,584 | 1,853 / 337 |
| stored query read | 1 | 3 | 0 | 751 | 1,518 / 319 |
| stored query list | 1 | 3 | 0 | 519 | 1,260 / 319 |
| stored query run | 1 | 4 | 1 | 1,958 | 3,527 / 2,087 |
| party read | 0 | 3 | 3 | 1,035 | 2,850 / 1,627 |
| party commit | 8 | 6 | 7 | 5,971 | 6,201 / 512 |
| single-EHR AQL | 2 | 2 | 1 | 1,758 | 2,951 / 1,345 |
| population AQL | 2 | 1 | 1 | 4,762 | 5,491 / 543 |
| demographic AQL | 2 | 3 | 3 | 1,027 | 3,389 / 7,100 |
| ITI-81 page | 0 | 1 | 1 | 567 | 1,496 / 25,132 |

The STRUCTURED format takes the FLAT path with its own serializer, so it costs
what FLAT costs. A composition commit's wire is the composition itself:
199,199 of its 200,796 sent bytes are the one guarded statement.

## The common spine

Every request passes these steps.

| # | Step | Cost | Verdict |
|---|---|---|---|
| 1 | Edge stack: request id, panic catch, timeout, body ceiling (`ferrohealth-server`) | CPU only | required: the family's server contract; a panic is a clean 500 (`reliability.md`) |
| 2 | Authentication: Basic against the credential cache, or a bearer JWT verified (`extensions/auth`) | CPU, no statement on a cache hit | required: ITS-REST `overview.md` §Security, SMART App Launch 2.x |
| 3 | One connection per pool per request, given back after the last statement (#5879, #5986, #6255) | one checkout per pool | required by the pool rules; keep |
| 4 | The access decision, from copies confirmed on the request's own first statement per store (#6251, #6320) | no round trip of its own; one nested `party_door.party_revisions` call | required: EHDS Art 9 and the exact-reads rule (#5891); keep |
| 5 | The operation's own statements | per group below | per group below |
| 6 | Render: canonical JSON served from the stored text; XML, FLAT and STRUCTURED parsed and rendered | the conversions column | required: ITS-REST `Resources.md` §Simplified Formats and the canonical XML schema |
| 7 | The access-log entry, one statement on the audit pool, durable before the response | one round trip; 431 to 639 B of WAL a read | required: EHDS Annex II 3.2 (every access) and the audit-completeness rule; how it is written is our own design (§The audit step) |

## Reads

```mermaid
sequenceDiagram
    participant C as Client
    participant S as FerroEHR
    participant D as Clinical store
    participant A as Audit store
    C->>S: GET .../composition/{uid}
    S->>S: authenticate, decide from copies
    S->>D: version read, party revisions on the same statement
    D-->>S: canonical text and revisions
    S->>S: confirm copies, render the format asked for
    S->>A: access-log entry (one INSERT)
    A-->>S: durable
    S-->>C: 200 body
```

| Step | Round trips | Rows | WAL B | Wire B | Verdict |
|---|---:|---:|---:|---|---|
| version read with the party revisions (`party_door.party_revisions`, one nested call) | 1 | 0 | 0 | 67 / 129,340 | required: ITS-REST `ehr.md` GET COMPOSITION; the revisions ride on it by the exact-reads rule (#6320); keep |
| render XML or FLAT: parse the stored text, render the format | 0 | 0 | 0 | 0 | required: ITS-REST §Simplified Formats; JSON is served verbatim with no conversion; keep |
| access-log entry | 1 (audit) | 1 | 775 | 1,395 / 32 | required: EHDS Annex II 3.2; written once (§The audit step); the 1,395 bytes it sends, 95% of a read's, are under study for what can move to the shared part with each entry still read back whole |

A read writes no clinical row. The EHR read (575 B) and the `EHR_STATUS` read
(703 B) have the same shape.

## Commits (composition create, update, delete, `CONTRIBUTION`)

```mermaid
sequenceDiagram
    participant C as Client
    participant S as FerroEHR
    participant P as Party store
    participant D as Clinical store
    participant A as Audit store
    C->>S: POST .../composition (JSON, XML, FLAT or STRUCTURED)
    S->>S: authenticate, parse, validate against the template
    S->>P: binding and grant revision
    S->>D: gate read: writability, tip, policy revisions
    S->>S: decompose into nodes, build version and audit
    S->>A: access-log entry held under reservation R
    S->>D: one guarded statement: contribution, audit, version, nodes, reservation R
    D-->>S: written, or a failed condition
    S-->>C: 201 Location, ETag
    Note over A: the next chainer round releases R
```

| Step | Round trips | Rows | WAL B (IPS) | Wire B | Verdict |
|---|---:|---:|---:|---|---|
| binding and grant revision (party store) | 1 | 0 | 0 | 47 / 66 | required: the exact-reads rule (#5891); **merge** into the gate read through `party_door`, as reads do (#6838) |
| gate read: writability, restriction, tip, access and policy revisions | 1 | 0 | 0 | 111 / 114 | required: ITS-REST `ehr.md` (412 on a stale `If-Match`, 409 on an EHR that is not modifiable); keep, and take the party revisions on it (#6838) |
| parse and validate the body | 0 | 0 | 0 | 0 | required: RM `COMPOSITION` invariants and the template (ITS-REST 400 and 422); keep |
| the access-log entry, held under the write's reservation | 1 (audit) | 1 entry, 1 hold | 575, plus 141 for the hold and 136 for its two indexes | 1,349 / 32 | required: audit before domain (#5747, #5986); keep |
| one guarded statement: contribution, `commit_audit_facts`, version, `vo_head`, node rows, event outbox row, reservation | 1 | 2 contribution, 1 audit, 1 version, 1 head, 402 nodes, 1 outbox, 1 reservation | 176,577 in all: nodes 86,115, `node_hot_pkey` 32,000, the seven secondary node indexes 41,022, body TOAST 13,456, the version and its 11 indexes 1,191 | 199,199 / 138 | contribution, audit, version identity and signature are required (RM common §Committal and Audits, §Digital Signature); the node rows and their indexes are our own design, kept by measurement (#6210, #6229, #6393); the outbox row is written only while a reader is granted; keep |
| render the committer and description of `AUDIT_DETAILS` for `commit_audit_facts` (two `to_canonical_json`) | 0 | 0 | 0 | 0 | our own design: kept, a few microseconds each |
| release of the hold (chainer round) | 0 on the request | the hold row deleted | counted in the round | | our own design under the reservation rule (#5762): an entry stays unread and unsealed until its write commits; keep |

A `CONTRIBUTION` of the IPS composition has the same four statements; the
guarded statement writes every version of the contribution. A delete reads
what it deletes on the gate read and writes 3,597 B. An update writes a new
version as a create does.

## `EHR_STATUS` and directory

```mermaid
sequenceDiagram
    participant S as FerroEHR
    participant P as Party store
    participant D as Clinical store
    participant A as Audit store
    S->>P: binding and grant revision
    S->>D: gate read
    S->>A: access-log entry held under R
    S->>D: guarded statement: version, head, subject columns, reservation R
    Note over S,D: EHR_STATUS notifies replicas only when its subject moved (#6298)
```

| Step | Round trips | WAL B | Verdict |
|---|---:|---:|---|
| the four statements of a commit | 4 | `EHR_STATUS` 4,163; directory create 5,197, update 4,138, delete 3,569 | as for commits; keep |
| `EHR_STATUS`: the promoted subject columns and the access copy dropped, only when the subject moved | 0 (on the guarded statement) | | our own design (#5513, #6298); keep |
| directory: `directory_slot_held`, one nested call | 0 | | our own design for the one directory an EHR holds (ITS-REST `ehr.md` DIRECTORY); keep |

## Party

```mermaid
sequenceDiagram
    participant S as FerroEHR
    participant P as Party store
    participant A as Audit store
    S->>P: guarded party statement with the policy revisions
    S->>A: system audit record, its tokens resolved in the same statement
```

| Step | Round trips | Verdict |
|---|---:|---|
| guarded party statement, binding facts and policy revisions (#6257, #6271) | 2 | required: RM demographic versioning and the exact-reads rule; keep |
| system audit record in one statement: `audit.search_tokens_of` takes the token hold and resolves the tokens in two nested statements (#6633) | 1 | required: EHDS Annex II 3.2, IHE BALP; done (#6633: party read 6 to 3 round trips, party commit 9 to 6) |
| `binding_changed()` notification on a `PERSON` commit | 1 delivered | our own design (#6284): only when a binding row changed; keep |

A party commit's seven nested statements are its two policy-revision reads,
the binding triggers' two change sets and notify, and the record's token hold
and token statement.

## EHR create, templates and stored queries

```mermaid
sequenceDiagram
    participant S as FerroEHR
    participant P as Party store
    participant D as Clinical store
    participant A as Audit store
    S->>P: binding and grant revision
    S->>D: policy and definition revision
    S->>D: the path's own statements
    S->>A: access-log entry or system record
```

| Step | Round trips | Wire B | Verdict |
|---|---:|---|---|
| the confirm reads, `binding_grant_revision` (party) and `policy_revision`/`definition_revision` (clinical), each a round trip of its own | 2 | 86 / 127 | required: the exact-reads rule (#5891); **merge** each into the first statement of its own pool, as #6320 did for reads (#6837) |
| EHR create: `BEGIN`, the gate read twice, two `commit_audit_facts` inserts, the `ehr` and outbox inserts, the reservation, `COMMIT` | 10 of 12 | 4,290 sent | the EHR and its `EHR_STATUS` with their audit are required (ITS-REST `ehr.md`, RM common §Committal and Audits); the shape is our own design: **merge** into one read and one guarded statement, as commits are (#6836) |
| template read: `SELECT content FROM template_store` | 1 | 72 / 1,924,350 | required: ITS-REST `definition.md`, the OPT itself; the server allocates about 9.6 MB per read copying it: **merge** the copies (#6840) |
| template example: `EXISTS` on `template_store`, the example built from the cached compiled template | 1 | 72 / 42 | required: the exact-reads rule, the template is still stored; keep |
| stored query store: `DELETE` of any case variant, then `INSERT` | 2 | 230 / 62 | our own design: **merge** into one `INSERT … ON CONFLICT DO UPDATE` (#6835) |
| stored query run: the stored text, the EHR's existence, the query, the served versions | 4 | | required: ITS-REST `query.md` (404 on an unknown EHR); the served versions as for single-EHR AQL (#6839) |
| the system record of a template or stored-query read, one statement | 1 (audit) | 2,725 to 2,741 sent | required: EHDS Annex II 3.2; keep (#6633) |

## AQL and ITI-81

```mermaid
sequenceDiagram
    participant S as FerroEHR
    participant D as Clinical store
    participant A as Audit store
    S->>D: the query, its revisions confirmed on its first row (#6320)
    D-->>S: rows
    S->>D: single-EHR only: the versions the rows name
    S->>A: one access-log entry per EHR served (one INSERT)
```

| Step | Round trips | WAL B | Wire B | Verdict |
|---|---:|---:|---|---|
| the query with the access condition in its one statement | 1 | 0 | single-EHR 237 / 1,033; population 103 / 511 | required: AQL 1.1 and EHDS Art 9 (the rows a caller may not read never leave the database); keep |
| single-EHR: `read_served`, the origins and template ids of the served versions for the access record | 1 | 0 | 353 / 280 | required content (EHDS Annex II 3.2, categories and origin); its own round trip is our own design: **merge** into the query's statement, the record byte-identical (#6839) |
| access-log entries, one per EHR served | 1 (audit) | single-EHR 1,758 (2 entries), population 4,762 (6 entries) | 2,361 and 5,388 sent | required: EHDS Annex II 3.2 for each person whose data is accessed; keep, one statement for all |
| ITI-81: the page from `access_log_index` | 1 | 567 (its own entry) | 320 / 25,100 | required: IHE ITI-81 and the BALP AuditEvent; keep |

## The audit step

Each event is written once: an access-log entry into `access_log_entry`, a
system record into `audit_event`, sealed by window and delivered by a cursor
per sink (#6241, #6242, #6280).

| Per entry | `37c5dd3279` (before #6242) | main `ef9de89e6a` |
|---|---|---|
| statements on the request | one intake statement, plus the chainer's round | one `INSERT` |
| nested statements of a read | 2 | 0 |
| WAL, composition read | 2,634 | 775 |
| WAL, single-EHR AQL | 2,087 | 879 |
| WAL, population AQL | 1,777 | 793 |
| WAL, commit | 2,543 | 988 |
| wire sent by the entry write, composition read | | 1,395 |
| background per entry | link row, intake delete, head move, checkpoint | the search copy into `access_log_index` (about 0.9 kB of WAL: the row and its six indexes) and one seal row a window |

`37c5dd3279` ran on PostgreSQL 18.6 and main on 19.0;
`docs/benchmarks/pg19/README.md` shows the server leaves these WAL figures
within 0.8%.

What remains beside the one write, and why:

| Second touch of one event | Verdict |
|---|---|
| the hold row of a write's entry, inserted with it and deleted by the chainer round | required: audit before domain with the reservation semantics (#5762, #5986): an entry stays unread and unsealed until its write commits, and is discarded when it never does |
| the search copy in `access_log_index`, built off the request path | our own design (#6319): each of its indexes serves a read the specifications ask for (ITI-81 patient, agent, date and token parameters; EHDS Annex II 3.3 review); keep |
| the seal row a window | required: CRA Annex I Part I (2)(f) "report on corruptions", met by sealed windows (citations on #6239); keep |
| the delivery cursor per sink | our own design: one cursor row per sink, no row per entry; keep |

## Background work

| Task | Work |
|---|---|
| chainer round | releases the holds of the writes that committed since the last round, in one statement |
| frontier round, once a second | copies new entries into `access_log_index` in one batch |
| sealer, once a minute per log | one read of the window's ids and digests, one seal row, one signature |
| verification | walks the sealed windows in paced steps |
| delivery (syslog, FHIR Feed) | a cursor per sink, only while a sink is configured |
| care projector | applies stamped `PERSON`s to `access_care` and analyzes it after a write of 1,000 rows or more (#6630) |

## Decisions

Every step above is marked. The system record's five round trips are merged
into one (#6633). The steps marked merge, each its own issue under #6239:

| Issue | Step | Paths | Round trips |
|---|---|---|---|
| #6835 | the stored query store's `DELETE` and `INSERT` | stored query store | 7 to 6 |
| #6836 | the EHR create's transaction | EHR create | 12 to at most 4 |
| #6837 | the confirm reads on the first statement of each pool | templates, stored queries, EHR create | up to 2 fewer each |
| #6838 | the party revisions on the commit's gate read | every commit | 4 to 3 |
| #6839 | `read_served` in the query's statement | single-EHR AQL, stored query run | 1 fewer each |
| #6840 | the template text's copies | template read | allocations only |
| #6834 | the administrative EHR delete's plans, and its budget | EHR delete | |

Every other step of our own design is kept with the measured reason in its
row.
