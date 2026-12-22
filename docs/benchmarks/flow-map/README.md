# Operation flow map (cdr-benchmark v0.24.0)

This record maps every operation the cdr-benchmark v0.24.0 mix sends through
FerroEHR, from the request's first byte to its last row and byte, with what
each step costs and whether a specification or a binding rule needs it
(#6239, under #6236). Each step is marked **required**, with its citation,
or **our own design**, with the decision taken on it: delete, merge or keep.

The statement figures are the budget harness's measured report at main
`458e47d9c4` (2026-12-18), read from the CI log of the statement budget on
the head of #7741 (run 50193902200, Linux, PostgreSQL 19). The thread CPU
figures are the nightly `cpu-budget` job of 2026-12-17 at main `dc898817f6`
(run 49958179820, round 1). The mix's request counts are the FerroEHR run
of 2026-12-12 posted on #6239. The figures change with the code, so
re-measure before relying on one.

**A benchmark record, not a conformance record.** No openEHR specification
governs how a request is executed inside the CDR: the steps marked our own
design are ours to change, and the steps marked required name the text that
binds them.

## How it was measured

The budget harness (`app/ferroehr-rest/tests/it/statement_budget/`) drives
the assembled router with authentication, the access evaluator, the audit
drain and the local access log, over the IPS composition (128 KB, 402 node
rows), 10 measured requests a write path and 15 a read path, after 3 warm
ones. A path's costs are measured with the `sqlx::query` events off, as a
server pays them, and its round trips in a pass of their own (#7611). Per
request it counts:

- **round trips:** the statements the request sends on the clinical, party
  and audit pools (`paths.rs`);
- **pings:** the connections the request checks out of a pool, each given
  back with sqlx's release ping, a round trip no statement counts (#7533);
- **nested:** the statements PostgreSQL runs inside them (functions,
  triggers);
- **WAL B:** the row records the request writes, as `pg_walinspect` reads
  them (`statement_budget::wal`), stored bodies left out (#7324) and an
  access record counted whole, its row and its search indexes (#7552);
- **wire B:** the bytes on the database wire in both directions
  (`statement_budget::wire`, #6286). The CI log prints no wire figure, so
  the table gives the ceiling, which sits at or just above the measure;
- **conversions:** the representation changes of the body
  (`openehr_its::conversion`).

The counts do not depend on the host load.

## The mix

cdr-benchmark v0.24.0 (`docs/guides/architecture.md` §The plan and
`docs/guides/benchmark.md` §Workload mix at the tag) plans per job 4 to 25
compositions created, a composition POST for one and a CONTRIBUTION for two,
3 to 5 updates each after a GET of the composition, 0 or 2 to 3 deletes, 20
to 75 reads (90% composition, 2% `EHR_STATUS`, 8% directory) topped up to
77% of the job's tasks, history reads (a composition version read, a read
at an instant, the CONTRIBUTION read, an `EHR_STATUS` read at an instant), 6
to 14 single-EHR AQL queries, and 45 template examples in a new-EHR job. A
composition is sent as canonical JSON 40%, FLAT 30%, canonical XML 20% and
STRUCTURED 10%. Beside the jobs run the query workload (template reads,
stored query `PUT`, `GET` and list, and the transport and engine AQL
sections), one EHR create per new-EHR job and one administrative EHR delete
per 100 jobs.

The requests of one run (`--ehrs 200`, 24 workers), and the harness path
that measures each:

| Operation | Requests | Share | Harness path |
|---|---:|---:|---|
| GET composition: latest, at an instant, by version id | 96,664 | 56.8% | read JSON, XML, FLAT, STRUCTURED; read at time; read from the version copy |
| AQL: the single-EHR section, the transport and engine sections | 21,133 | 12.4% | single-EHR AQL, population AQL, population AQL matches, stored query run; the section's shapes in `aql_single_ehr_buffers` and `aql_population_reads` |
| POST CONTRIBUTION of one or two compositions, `Prefer: return=representation` | 9,804 | 5.8% | contribution commit, sent with `return=minimal` (§Commits) |
| POST composition, `Prefer: return=minimal` | 9,780 | 5.7% | commit JSON, XML, FLAT, STRUCTURED |
| GET `EHR_STATUS`, latest and at an instant | 8,989 | 5.3% | `EHR_STATUS` read, `EHR_STATUS` read at time |
| GET template example | 8,844 | 5.2% | template example |
| PUT composition | 7,760 | 4.6% | update JSON |
| DELETE composition | 2,455 | 1.4% | delete |
| GET CONTRIBUTION | 1,959 | 1.2% | contribution read |
| GET EHR | 1,800 | 1.1% | EHR read |
| GET directory | 718 | 0.4% | directory read |
| POST EHR with an `EHR_STATUS` body, `Prefer: return=representation` | 221 | 0.1% | EHR create, sent with no body (§EHR create, templates and stored queries) |

Below 0.1% each: the template GET, the stored query `PUT`, `GET` and list,
the directory POST and PUT, the `EHR_STATUS` PUT, the administrative EHR
delete, the `GET /ehr?subject_id=…` lookup after a `409` on an EHR create,
and the ten `OPTIONS` requests of the set-up. The harness measures all but
the last two. The PUT of a composition and of a directory follows a GET of
it, counted with the reads.

## Per path

| Path | Conversions | Round trips | Pings | Nested | WAL B | Wire B (ceiling) |
|---|---:|---:|---:|---:|---:|---:|
| read JSON, XML, FLAT, STRUCTURED | 0 | 1 | 1 | 1 | 1,190 | 130,314 to 130,362 |
| read at time | 0 | 1 | 1 | 1 | 1,190 | 130,345 |
| read from the version copy | 0 | 1 | 1 | 1 | 1,190 | 1,164 |
| EHR read | 1 | 1 | 1 | 1 | 982 | 974 |
| `EHR_STATUS` read | 0 | 1 | 1 | 1 | 1,110 | 2,240 |
| `EHR_STATUS` read at time | 0 | 1 | 1 | 1 | 1,110 | 2,216 |
| directory read | 0 | 1 | 1 | 1 | 1,110 | 2,246 |
| contribution read | 5 | 1 | 1 | 1 | 1,254 | 1,972 |
| commit JSON | 5 | 1 | 1 | 1 | 161,524 | 200,754 |
| commit XML | 5 | 1 | 1 | 1 | 161,548 | 200,754 |
| commit FLAT | 5 | 1 | 1 | 1 | 161,722 | 200,750 |
| commit STRUCTURED | 5 | 1 | 1 | 1 | 161,050 | 200,700 |
| update JSON | 5 | 2 | 1 | 1 | 160,900 | 201,110 |
| delete | 2 | 2 | 1 | 1 | 3,576 | 3,301 |
| contribution commit | 6 | 2 | 1 | 1 | 161,899 | 85,686 |
| contribution commit, representation | 10 | 2 | 1 | 1 | 140,899 | 85,686 |
| `EHR_STATUS` commit | 4 | 2 | 1 | 1 | 3,693 | 3,728 |
| directory create | 5 | 2 | 1 | 2 | 4,632 | 4,013 |
| directory update | 4 | 2 | 1 | 2 | 3,598 | 3,826 |
| directory delete | 2 | 2 | 1 | 2 | 3,548 | 3,182 |
| EHR create | 11 | 2 | 1 | 1 | 7,145 | 5,616 |
| EHR delete (admin) | 0 | 8 | 3 | 23 | 24,583 | 2,038 |
| template read | 0 | 2 | 2 | 0 | 997 | 888 |
| template example | 0 | 1 | 1 | 1 | 1,005 | 878 |
| stored query store | 0 | 5 | 2 | 1 | 1,560 | 2,134 |
| stored query read | 1 | 1 | 1 | 1 | 997 | 993 |
| stored query list | 1 | 1 | 1 | 1 | 973 | 930 |
| stored query run | 1 | 3 | 1 | 1 | 2,692 | 5,038 |
| single-EHR AQL | 2 | 1 | 1 | 1 | 2,476 | 3,814 |
| population AQL | 2 | 1 | 1 | 1 | 4,826 | 2,063 |
| population AQL matches | 2 | 1 | 1 | 1 | 5,922 | 11,798 |
| ITI-81 page | 0 | 1 | 1 | 1 | 886 | 20,647 |
| party read | 0 | 2 | 1 | 1 | 997 | 4,492 |
| party commit | 8 | 7 | 4 | 4 | 5,177 | 6,861 |
| demographic contribution commit, representation | 11 | 14 | 5 | 2 | 5,400 | 6,087 |
| demographic AQL | 2 | 1 | 1 | 1 | 989 | 10,340 |

A composition commit's wire is the composition itself, and its WAL is the
node rows (§Commits). The commit WAL fell from 176,585 to 161,524 B since
the last map: the stored body's TOAST (13,456 B) is no longer counted, and
the rest, about 1.6 kB, came off with the cuts since. The read wire of 130 kB is the stored IPS body;
a client that takes gzip is served the stored member (#7558, #7701). Many
ceilings sit above these figures: #7744 brings them down.

## The common spine

Every request passes these steps.

| # | Step | Cost | Verdict |
|---|---|---|---|
| 1 | Edge stack: request id, panic catch, timeout, body ceiling (`ferrohealth-server`) | in the rest stage, 73 to 260 µs of thread CPU | required: the family's server contract; a panic is a clean 500 (`reliability.md`) |
| 2 | Request log | one line only for a refused or failed request (#7546); the request span costs under 1% of server CPU (#7547) | our own design, operational: keep at `warn` |
| 3 | Authentication: Basic against the credential cache, or a bearer JWT verified (`extensions/auth`) | CPU, no statement on a cache hit | required: ITS-REST `overview.md` §Security, SMART App Launch 2.x |
| 4 | One connection per pool per request, given back after the last statement (#5879, #5986, #6255) | one checkout and one release ping per pool | the checkout is required by the pool rules; the ping on a connection released idle is not: delete, #7211 (waits on sqlx). A clinical write whose statement writes its own entries takes no audit connection (#7743) |
| 5 | The access decision, from copies confirmed on the request's own first statement per store (#6251, #6320, #6837); each request revision read once beside the access revision (#7740) | no round trip of its own where the path has a statement on that store; one nested `party_door.party_revisions` call | required: EHDS Art 9 and the exact-reads rule (#5891); keep |
| 6 | The operation's own statements | per group below | per group below |
| 7 | Render: canonical JSON served as the stored gzip member to a client that takes gzip, else its text inflated once and kept (#7558, #7701); XML, FLAT and STRUCTURED rendered on a version's first read in that form, then served from the kept rendering (#7696) | the conversions and encode columns | required: ITS-REST `Resources.md` §Simplified Formats and the canonical XML schema |
| 8 | Response compression at level 3 (#7632) | 4 to 5% of server CPU under load (#7547) | our own design; content coding is negotiated (RFC 9110 §8.4.1, §12.5.3): keep, its cost is below the run-to-run spread |
| 9 | The access-log entry, durable before the response: in a clinical write's own statement, else in the gathered intake on the audit pool | a read's entry writes 1,190 B of WAL | required: EHDS Annex II 3.2 (every access); that it is durable before the answer is our own audit-completeness rule (#7693); how it is written is our own design (§The audit step) |

## Reads

```mermaid
sequenceDiagram
    participant C as Client
    participant S as FerroEHR
    participant D as Clinical store
    participant A as Audit store
    C->>S: GET .../composition/{uid}
    S->>S: authenticate, decide from copies
    S->>D: head and version read, party revisions on the same statement
    D-->>S: stored body and revisions
    S->>S: confirm copies; serve the gzip member, or render once and keep
    S->>A: access-log entry (gathered intake)
    A-->>S: durable
    S-->>C: 200 body
```

| Step | Round trips | Rows | WAL B | Verdict |
|---|---:|---:|---:|---|
| the head and version read with the party revisions (`party_door.party_revisions`, one nested call): 13 buffers, 15 with the party revisions, 19 for an earlier version, which also reads its own root node and the trunk head's origins (#7556) | 1 | 0 | 0 | required: ITS-REST `ehr.md` GET COMPOSITION; the revisions ride on it by the exact-reads rule (#6320); keep |
| render XML, FLAT or STRUCTURED on a version's first read in that form; a repeated read is served the kept rendering (#7696) | 0 | 0 | 0 | required: ITS-REST §Simplified Formats; keep |
| the access-log entry: heap row 584 B, search keys GIN 291 B, four B-tree leaves of 64 to 88 B | 1 (audit, gathered) | 1 | 1,190 | required: EHDS Annex II 3.2; written once (§The audit step) |

A read writes no clinical row. The EHR read reads the status and access ids
from their head rows (#7721, PR #7737) and renders the EHR (1 conversion).
The `EHR_STATUS` read, at an instant or not, and the directory read have the
same shape. The version read of the mix reads the first version of a
composition its job updated, so it is the earlier-version case.

The CONTRIBUTION read takes one round trip: one statement that reads the
audit, the versions, the content identities and the policy revisions (#7289),
and in a ride the party store's revisions through `party_door`, one nested
statement, as the template example and the stored query reads do (#7212,
#7745).

## Commits (composition create, update, delete, `CONTRIBUTION`)

```mermaid
sequenceDiagram
    participant C as Client
    participant S as FerroEHR
    participant D as Clinical store
    C->>S: POST .../composition (JSON, XML, FLAT or STRUCTURED)
    S->>S: authenticate, decide from copies, parse, validate against the template
    opt an update, a delete, a CONTRIBUTION, or a create that is not plain
        S->>D: gate read: writability, tip, policy revisions, party revisions through party_door
    end
    S->>S: decompose into nodes, build version, audit and access-log entry
    S->>D: one guarded statement: contribution, audit, version, nodes, outbox, access-log entry
    D-->>S: written, or a failed condition (then judged again on the gate read path)
    S-->>C: 201 Location, ETag
```

| Step | Round trips | WAL B (IPS) | Verdict |
|---|---:|---:|---|
| gate read: writability, restriction, tip, access and policy revisions, and the binding and grant revisions through `party_door` (one nested statement) | 1, none on a plain create | 0 | required: ITS-REST `ehr.md` (412 on a stale `If-Match`, 409 on an EHR that is not modifiable) and the exact-reads rule (#5891). A plain create (an event composition with no attestation, no transaction and a valid body) is judged on the copies and guarded by its statement (#7664). For an update, the same change needs three more guard facts for a gain of about 1% of PostgreSQL time: keep (#7668, closed as not planned) |
| parse and validate the body | 0 | 0 | required: RM `COMPOSITION` invariants and the template (ITS-REST 400 and 422); keep |
| one guarded statement: contribution, `commit_audit_facts`, version, `vo_head`, node rows, event outbox row, and the access-log entry with its search keys | 1 | 161,524 in all: nodes 86,115, `node_hot_pkey` 32,000, the six secondary node indexes about 39,600, the version and its ten indexes about 1,190, the access-log entry and its indexes about 1,100, the outbox row and its index about 560, the head, contribution and audit rows with their indexes about 970 | contribution, audit, version identity and signature are required (RM common §Committal and Audits, §Digital Signature); the node rows and their indexes are our own design, kept by measurement (#6210, #6229, #6393, #7555); the entry is required (EHDS Annex II 3.2), and writing it in the write's own transaction, one WAL flush for both, is our own design (#7557); the outbox row is written only while a reader is granted; keep |
| render the committer and description of `AUDIT_DETAILS` for `commit_audit_facts` (two `to_canonical_json`) | 0 | 0 | our own design: kept, a few microseconds each |
| a CONTRIBUTION under `return=representation`: the answer built from what the commit wrote, its uid, its audit and an `OBJECT_REF` per version (`create_ehr_contribution`) | 0, and 4 conversions | 0 | the body is required (ITS-REST `ehr.md` POST CONTRIBUTION); building it from the commit is our own design, as an EHR create does (#7742). An attestation, an unchanged re-send, a delete and a person under an access delay still read it back: those answers hold what only the store knows |

A plain create sends one statement on one checkout. A clinical write took
an audit connection first and sent nothing on it while its statement writes
its own entries; it now takes one only when its records need the audit pool
(#7743). A `CONTRIBUTION` of the IPS composition has the same two statements,
and its guarded statement writes every version of the contribution. A delete
reads what it deletes on the gate read and writes 3,576 B, about 1,100 of
them its access-log entry.

Where the audit store is another database, or the clinical role may not
write the access log, a write keeps the reservation path: the entry is held
on the audit pool before the guarded statement and released after it, two
statements more (#5762, #5986). A party write and a write that commits no
guarded statement keep it too (#7557).

## `EHR_STATUS` and directory

```mermaid
sequenceDiagram
    participant S as FerroEHR
    participant D as Clinical store
    S->>D: gate read, party revisions through party_door
    S->>D: guarded statement: version, head, subject columns or slot, access-log entry
    Note over S,D: EHR_STATUS notifies replicas only when its subject moved (#6298)
```

| Step | Round trips | WAL B | Verdict |
|---|---:|---:|---|
| the two statements of a commit | 2 | `EHR_STATUS` 3,693; directory create 4,632, update 3,598, delete 3,548 | as for commits; keep |
| `EHR_STATUS`: the promoted subject columns and the access copy dropped, only when the subject moved | 0 (on the guarded statement) | | our own design (#5513, #6298); keep |
| directory: `directory_slot_held`, one nested call | 0 | | our own design for the one directory an EHR holds (ITS-REST `ehr.md` DIRECTORY); keep |

The mix's lock task and directory update each read before they write: the
`EHR_STATUS` GET and the directory GET are the reads of §Reads.

## Party

```mermaid
sequenceDiagram
    participant S as FerroEHR
    participant P as Party store
    participant A as Audit store
    S->>P: guarded party statement with the policy revisions
    S->>A: system audit record, its tokens resolved in the same statement
```

The party paths are the demographic workload of cdr-benchmark
(`--workload demographic`), not the EHR mix.

| Step | Round trips | Verdict |
|---|---:|---|
| guarded party statement, binding facts, the binding and grant revision and the policy revisions through `clinical_door`, in `BEGIN` … `COMMIT` (#6257, #6271) | the rest | required: RM demographic versioning and the exact-reads rule; keep |
| the access fences' look at `pg_stat_activity` for the clinical transactions a withdrawn grant may still land under (#6851) | 1 | our own design under the exact-reads rule (#5891): no write lands under a grant the store no longer holds; keep |
| system audit record in one statement, its tokens resolved in the same statement (#6633, #7710) | 1 | required: EHDS Annex II 3.2, IHE BALP; keep |
| `binding_changed()` notification on a `PERSON` commit | 1 delivered | our own design (#6284): only when a binding row changed; keep |
| a demographic CONTRIBUTION under `return=representation`: the answer built from what the commit wrote, its uid, its audit and an `OBJECT_REF` per version (`create_demographic_contribution`) | 0 | the body is required (ITS-REST `demographic_contribution_create`); building it from the commit is our own design, as the EHR CONTRIBUTION does (#7749). An attestation, an unchanged re-send and a person under an access delay still read it back |

A party commit measures 7 round trips and 4 nested statements, an
ORGANISATION, GROUP or AGENT commit 6 and 2, a ROLE commit 13 and 5, and a
demographic CONTRIBUTION of one `PERSON` 14 and 2. A
party read measures 2 round trips and 1 nested statement.

## EHR create, templates and stored queries

```mermaid
sequenceDiagram
    participant S as FerroEHR
    participant P as Party store
    participant D as Clinical store
    participant A as Audit store
    S->>P: binding and grant revision, where no statement carries it
    S->>D: the path's own statements, the policy and definition revisions on the first
    S->>A: system record, where the path writes one
```

| Step | Round trips | Verdict |
|---|---:|---|
| EHR create: the gate read, then one guarded statement with the `ehr`, `EHR_STATUS`, audit, outbox and access-log rows (#7611) | 2 | the EHR and its `EHR_STATUS` with their audit are required (ITS-REST `ehr.md`, RM common §Committal and Audits). The mix asks `return=representation`, served from what the commit built with no read-back (`ehr_created_object`), and sends an `EHR_STATUS` with a subject, which the harness does not; 0.1% of the mix: keep |
| administrative EHR delete: 8 statements, 23 nested deletes of every row the EHR holds | 8 | required: the erasure of the EHR (#6834); one per 100 jobs: keep |
| template read: the access copies confirmed, the definitions cache serves the text (#6840), and the system record | 2 | required: ITS-REST `definition.md` and EHDS Annex II 3.2; its ride stage takes 48 µs for its own party read; 0.1% of the mix: keep |
| template example: `EXISTS` on `template_store` with the policy, definition and party revisions on the one statement (#7212), the example built from the cached compiled template as RM (#7574) | 1 | required: the exact-reads rule, the template is still stored; keep |
| stored query store: one `INSERT … ON CONFLICT DO UPDATE` and the system record under its reservation, in `BEGIN` … `COMMIT` (#6835, #7104, #7710) | 5 | required: ITS-REST `definition.md` and the system record; 0.1% of the mix: keep |
| stored query read and list: the rows with the policy, definition and party revisions | 1 | required: ITS-REST `definition.md`; keep (#6837, #7212) |
| stored query run: the stored text, the EHR's existence for a REST `ehr_id`, the query with the served versions | 3 | required: ITS-REST `query.md` (404 on an unknown EHR); 0.1% of the mix: keep |

The AQL transport section runs on four surfaces: ad-hoc POST and ad-hoc GET
send the query's one statement; stored POST, which addresses the entry's
`__ehr` form with `$ehr_uid` bound, sends the stored text's read and the
query; stored GET with the REST `ehr_id` sends all three
(`execute_stored_query`, `check_ehr_ids` in
`app/ferroehr/src/service/query/execute.rs`). Each surface carries about
100 requests a run.

## AQL and ITI-81

```mermaid
sequenceDiagram
    participant S as FerroEHR
    participant D as Clinical store
    participant A as Audit store
    S->>D: the query, its revisions confirmed on its first row (#6320)
    D-->>S: rows, with the facts of the versions they name (#6839)
    S->>A: the access record: an entry per EHR, or one entry with a member per EHR
```

| Step | Round trips | WAL B | Verdict |
|---|---:|---:|---|
| the query with the access condition in its one statement, the served versions' origins and template ids for the access record on its rows | 1 | 0 | required: AQL 1.1, EHDS Art 9 (the rows a caller may not read never leave the database) and EHDS Annex II 3.2 (categories and origin); keep |
| the access record: a single-EHR query writes the statement's entry and the EHR's; a query that served two or more EHRs writes one entry with a member per EHR (#7667), on a writer apart from single-EHR reads (#7659) | 1 (audit) | single-EHR 2,476 (2 entries); population 4,826 (1 entry, 5 members); matches 5,922 | required: EHDS Annex II 3.2 for each person whose data is accessed; keep |
| ITI-81: the page from `access_log_entry` and its members, the render policy and shared parts read once a page (#7722) | 1 | 886 (its own entry) | required: IHE ITI-81 and the BALP AuditEvent; keep |

The single-EHR section of the mix (`chart`, `latest_bp`,
`temperature_trend`, `problem_list`, `latest_news`, `count_only`), about
94% of its AQL, is held by `aql_single_ehr_buffers` on a store of
benchmark-sized EHRs: at most 28 to 223 shared buffers a query (each ceiling
the measure plus 15%), against 1,280 to 1,780 in the mix of 2026-12-12 (#7543, #7553, #7562, #7707, #7713). The harness's single-EHR
path is a metadata query of the same statement shape. The engine section's
population queries are held by `aql_population_reads` (#7554).

## Thread CPU by stage

The statement counts above say what a request sends; this table says what
the server's own code costs it. Each figure is the lower-quartile request
in µs of thread CPU, from the nightly `cpu-budget` job of 2026-12-17 at main
`dc898817f6` (run 49958179820, round 1), as `statement_budget::cpu` charges
it (#6321). **Caller and ride** is authentication, verification, the
binding, its lookup, the gates, the committer, the ride's copies, scopes
and checks and the stack below them; **entry** is the access record from its
event to its gathered write, or the system record on the template and party
paths. Runners differ by up to about 1.8 times, so compare paths within one
run.

| Path | Total | Caller and ride | Access | Decode | Handler | Encode | Entry | Rest |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| read JSON | 628 | 125 | 22 | 0 | 163 | 15 | 174 | 103 |
| read XML | 592 | 119 | 22 | 0 | 151 | 14 | 157 | 97 |
| read FLAT | 593 | 121 | 21 | 0 | 155 | 17 | 162 | 98 |
| read STRUCTURED | 626 | 121 | 21 | 0 | 157 | 17 | 175 | 96 |
| read at time | 626 | 120 | 22 | 0 | 160 | 17 | 172 | 95 |
| read from the version copy | 564 | 121 | 25 | 0 | 131 | 17 | 157 | 94 |
| EHR read | 563 | 126 | 23 | 0 | 115 | 8 | 160 | 88 |
| `EHR_STATUS` read | 565 | 114 | 22 | 0 | 142 | 11 | 163 | 83 |
| directory read | 544 | 113 | 22 | 0 | 134 | 11 | 154 | 83 |
| contribution read | 690 | 166 | 24 | 0 | 180 | 8 | 189 | 96 |
| commit JSON | 4,614 | 145 | 31 | 600 | 3,589 | 9 | 123 | 97 |
| commit XML | 5,641 | 142 | 29 | 1,744 | 3,439 | 9 | 118 | 97 |
| commit FLAT | 6,472 | 146 | 29 | 2,570 | 3,454 | 9 | 119 | 99 |
| commit STRUCTURED | 6,963 | 144 | 28 | 3,103 | 3,434 | 9 | 119 | 95 |
| update JSON | 4,928 | 167 | 34 | 608 | 3,778 | 10 | 140 | 121 |
| delete | 711 | 142 | 24 | 0 | 326 | 0 | 109 | 91 |
| contribution commit | 5,693 | 168 | 35 | 448 | 4,718 | 0 | 178 | 117 |
| `EHR_STATUS` commit | 845 | 158 | 30 | 13 | 408 | 0 | 116 | 100 |
| directory create | 849 | 151 | 29 | 14 | 421 | 0 | 112 | 103 |
| EHR create | 754 | 134 | 23 | 0 | 383 | 0 | 121 | 73 |
| EHR delete (admin) | 1,217 | 288 | 7 | 0 | 394 | 0 | 280 | 201 |
| single-EHR AQL | 724 | 124 | 26 | 5 | 224 | 9 | 217 | 86 |
| population AQL | 665 | 124 | 26 | 3 | 197 | 9 | 196 | 92 |
| population AQL matches | 1,014 | 134 | 29 | 6 | 454 | 14 | 247 | 106 |
| ITI-81 page | 1,751 | 114 | 13 | 0 | 1,375 | 0 | 141 | 82 |
| template read | 491 | 157 | 16 | 0 | 80 | 1 | 56 | 154 |
| template example | 719 | 110 | 14 | 0 | 438 | 2 | 47 | 81 |
| stored query store | 1,318 | 255 | 30 | 0 | 572 | 0 | 225 | 188 |
| stored query read | 376 | 118 | 13 | 0 | 92 | 6 | 49 | 76 |
| stored query list | 365 | 116 | 14 | 0 | 86 | 5 | 48 | 76 |
| stored query run | 872 | 137 | 43 | 0 | 315 | 10 | 234 | 105 |
| party read | 472 | 125 | 14 | 0 | 169 | 5 | 53 | 93 |
| party commit | 1,564 | 285 | 30 | 37 | 699 | 0 | 222 | 259 |

| Stage | Verdict |
|---|---|
| caller and ride | required: ITS-REST `overview.md` §Security, SMART App Launch 2.x and the exact-reads rule (#5891). A ride that reads the party store on its own statement costs 48 to 51 µs against 6 to 8 µs on a read that rides its statement: the template read, keep (0.1% of the mix) |
| access | required: EHDS Art 9 and the access model; keep |
| decode, encode | required: ITS-REST §Simplified Formats and the canonical XML schema; canonical JSON is served from the stored text with no conversion, and a repeated XML, FLAT or STRUCTURED read is served the version's kept rendering (#7696, #7701) |
| handler | the operation's statements and its validation, per group above; a commit's handler is the IPS composition (128 KB, 402 nodes) |
| entry | required: EHDS Annex II 3.2 and audit completeness; how it is built is our own design, cut by #7103, #7111, #7113 and #7552: on a read 154 to 175 µs, on a commit 109 to 178 µs |
| rest | routing, the edge stack and the middleware outside every stage: the family's server contract (request id, panic catch, timeout, body ceiling, request log); keep |

## Work outside the request

The CPU table counts the request's own polls and what the gathered writer
runs for it. Two steps run on other tasks, so neither the statement budget
nor the CPU budget sees them. Measured on main `148ddf2e79` with the budget
harness under a `pprof` sampler at 4,999 Hz, over 15,000 EHR reads on a
macOS host (sampled thread time, system calls included):

| Step | Per request | Verdict |
|---|---:|---|
| the request itself | 160 µs | |
| sqlx's release ping: a `Sync` and its `ReadyForQuery` on every connection given back to a pool (`sqlx-core` 0.9.1 `Floating::return_to_pool`) | 194 µs | no specification or rule needs it for a connection released idle: delete, #7211 (an upstream sqlx change) |
| the frontier round's second writing and parse of each entry | 29 µs | removed: #7213, then #7552 removed the index copy it fed |

The frontier round now only merges the access log's GIN pending list
(`audit.access_log_clean_pending()`), every 10,000 entries or once the log
has rested 10 s, so no request merges it (#7552).

## The audit step

Each event is written once, with its search keys on its own row: an
access-log entry into `access_log_entry` (and, for a request that served
several EHRs, one member per EHR into `access_log_member`, #7667), a system
record into `audit_event`. Records are sealed by window and delivered by a
cursor per sink (#6241, #6242, #6280). The search index copy, its cursor and
its catch-up `503` are gone (#7552).

| Per request | main `ef9de89e6a` (last map) | main `458e47d9c4` |
|---|---:|---:|
| WAL, composition read | 775, plus about 900 in the index copy off the request | 1,190, the row and its search indexes |
| WAL, single-EHR AQL | 1,758, plus the copy | 2,476 |
| WAL, population AQL | 4,762 (6 entries), plus the copy | 4,826 (1 entry, 5 members) |
| statements of a write's entry | the hold, then the release | none of its own: in the guarded statement (#7557) |

The mix measured the copy at 1.9 kB of WAL a request, a quarter of all WAL,
before #7552 removed it (#6239, 2026-12-12; PR #7567).

How the entry is written:

| Step | Verdict |
|---|---|
| a read's entry in the gathered intake on the audit pool, a durable commit shared by the reads in flight (#7545, the writer count configurable, #7154) | the record is required (EHDS Annex II 3.2); durable before the answer is our own rule (#7693); the gathering is our own design: keep |
| a clinical write's entry in its guarded statement, committed with the write by one WAL flush, where the audit and clinical stores share a database (#7557) | our own design; keep |
| a population request's entries on a writer apart from single-EHR reads, so no read waits for a batch of about 230 (#7659) | our own design; keep |
| the token ids the writers know sent as integers, checked against the token epoch, only new codings inserted (#7552, #7721 PR #7723) | our own design; keep |

What remains beside the one write, and why:

| Second touch of one event | Verdict |
|---|---|
| the hold row of a write's entry, only on the reservation path (another database, a party write) | required there: audit before domain with the reservation semantics (#5762, #5986) |
| the GIN pending-list merge | our own design (#7552): the search keys serve ITI-81's patient, agent, date and token parameters and the EHDS Annex II 3.3 review; keep |
| the seal row a window | required: CRA Annex I Part I (2)(f) "report on corruptions", met by sealed windows (citations on #6239); keep |
| the delivery cursor per sink | our own design: one cursor row per sink, no row per entry; keep |

Open on the read's entry: reads measured slower on main than on rc10 with
the held-intake path at 0.256 ms a request (#7721).

## Background work

| Task | Work |
|---|---|
| chainer round | releases the holds of the writes on the reservation path that committed since the last round, in one statement |
| frontier round | merges the access log's GIN pending list |
| sealer, once a minute per log | one read of the window's ids and digests, one seal row, one signature |
| verification | walks the sealed windows in paced steps |
| delivery (syslog, FHIR Feed) | a cursor per sink, only while a sink is configured |
| care projector | applies stamped `PERSON`s to `access_care` and analyzes it after a write of 1,000 rows or more (#6630) |
| statistics | refreshes the partitioned parents' statistics at boot, 1, 5 and 15 minutes later, then hourly (#7687) |

## Decisions

Every step above is marked. The issues under #6239, by the map that found
them.

The first map (to `d20b9af8aa`):

| Issue | Step | Paths | State |
|---|---|---|---|
| #6633 | the system record's five round trips | template read, stored query store, party paths | done: one statement |
| #6835 | the stored query store's `DELETE` and `INSERT` | stored query store | done: one upsert |
| #6836 | the EHR create's transaction | EHR create | done: 12 to 4 round trips |
| #6837 | the confirm reads on the first statement of each pool | template example, stored query read and list | done |
| #6838 | the party revisions on the commit's gate read | every commit | done |
| #6839 | `read_served` in the query's statement | single-EHR AQL, stored query run | done |
| #6840 | the template text's copies | template read | done: served from the cache |
| #6834 | the administrative EHR delete's plans, and its budget | EHR delete | done; budgeted |

The CPU split and the sampler (`148ddf2e79`) and the rest of the mix
(#7288):

| Issue | Step | Paths | State |
|---|---|---|---|
| #7211 | sqlx's release ping on an idle connection | every checkout of every path | open (v6.1.0), waits on sqlx |
| #7212 | the ride's own party read on reads that have a clinical statement | template example, stored query read and list | done (#7535) |
| #7213 | the frontier's second writing and parse of each entry | every path that writes an entry | done (#7218) |
| #7289 | the CONTRIBUTION read's five statements | contribution read | done: 5 to 2 round trips |
| #7745 | the ride's own party read on the CONTRIBUTION read | contribution read | done: 2 to 1 round trips, with one nested statement more |
| #7290, #7295 | the JSON document between the simplified tree and STRUCTURED text | read and commit STRUCTURED | done |

The overhead map and performance plan of 2026-12-12 (cdr-benchmark v0.24.0
beside EHRbase 2.40.0, on #6239):

| Issue | Step | State |
|---|---|---|
| #7543, #7553, #7562, #7707, #7713 | single-EHR AQL buffers | done: at most 28 to 223 buffers a query |
| #7554 | population AQL buffers | done |
| #7552 | the access-log index copy | done: removed, keys on the entry |
| #7545 | entries per intake statement | done |
| #7546, #7547 | the request log at `info`; a symbolised profile | done: the log ships at `warn`; the span is under 1% of server CPU |
| #7555 | the guarded commit statement | done |
| #7556 | the composition read's rows | done: head and version only |
| #7557 | a write's two WAL flushes | done: the entry in the write's statement |
| #7558, #7701 | the response body compressed per request | done: the stored gzip member served |
| #7664 | the gate read of a plain create | done: 2 to 1 round trips |
| #7668 | the gate read of an update and a CONTRIBUTION of creates | closed as not planned: about 1% of PostgreSQL time for three more guard facts |
| #7659, #7667 | population entries | done: a writer apart, one entry with members |
| #7722, #7740 | the ITI-81 page's reads, the request revisions read twice | done |
| #7721 | reads slower on main than on rc10 | open; the token check (#7723) and GET EHR's head rows (#7737) merged |

This map, at `458e47d9c4`:

| Issue | Step | Paths | Decision |
|---|---|---|---|
| #7742 | the stored CONTRIBUTION read back to answer `return=representation` | CONTRIBUTION commit (5.8% of the mix) | done: the answer built from what the commit wrote |
| #7743 | a second connection checkout with no statement the harness counts | every clinical write | done: the audit connection taken only when the records need it |
| #7745 | the CONTRIBUTION read's own party read | contribution read (1.2%) | merge, as #7212 did |
| #7744 | ceilings left above their measured figures | many paths | lower every ceiling to its measured figure and the suite's margin |

Kept with their measured reason, each below 0.2% of the mix: the template
read's own party read, the stored query store's five statements, the stored
query run's three, the EHR create's eleven conversions and the
administrative EHR delete's eight statements.

Every other step of our own design is kept with the measured reason in its
row.
