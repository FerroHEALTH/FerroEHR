# Operation flow map (cdr-benchmark v0.19.0)

This record maps every operation the cdr-benchmark v0.19.0 mix sends through
FerroEHR, from the request's first byte to its last row and byte, with what
each step costs and whether a specification or a binding rule needs it
(#6239, under #6236). Each step is marked **required**, with its citation,
or **our own design**, with the decision taken on it: delete, merge or keep.

It was measured at main `d20b9af8aa` (2026-12-02) on PostgreSQL 19.0, after
#6835, #6836, #6837, #6839 and #6840 merged the steps the first map marked
merge (§Decisions). The figures change with the code, so re-measure before
relying on one. The round trips and nested statements of the commits are
the harness's ceilings after #6838 merged; their WAL and wire bytes are
still the figures of `d20b9af8aa`, which carried a party read of 47 bytes
sent and 74 received that a commit no longer sends.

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
template reads, the stored queries and the administrative EHR delete (#6834)
are paths of the harness too, and so are the STRUCTURED format, the
CONTRIBUTION read, the `EHR_STATUS` read at an instant and the directory read
(#7288).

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
| read JSON | 0 | 1 | 1 | 775 | 1,006 / 129,372 |
| read XML | 0 | 1 | 1 | 775 | 1,006 / 129,372 |
| read FLAT | 0 | 1 | 1 | 775 | 1,006 / 129,372 |
| read at time | 0 | 1 | 1 | 775 | 1,037 / 129,372 |
| read from the version copy | 0 | 1 | 1 | 775 | 1,014 / 214 |
| EHR read | 1 | 1 | 1 | 575 | 813 / 286 |
| `EHR_STATUS` read | 0 | 1 | 1 | 703 | 950 / 1,354 |
| commit JSON | 5 | 3 | 1 | 176,585 | 200,397 / 412 |
| commit XML | 5 | 3 | 1 | 176,601 | 200,397 / 412 |
| commit FLAT | 5 | 3 | 1 | 176,484 | 200,393 / 412 |
| update JSON | 5 | 3 | 1 | 176,412 | 200,467 / 692 |
| delete | 2 | 3 | 1 | 3,597 | 2,632 / 718 |
| `CONTRIBUTION` commit | 6 | 3 | 1 | 176,976 | 200,595 / 412 |
| `EHR_STATUS` commit | 4 | 3 | 1 | 4,170 | 3,164 / 613 |
| directory create | 5 | 3 | 2 | 5,197 | 3,526 / 534 |
| directory update | 4 | 3 | 2 | 4,139 | 3,225 / 649 |
| directory delete | 2 | 3 | 2 | 3,569 | 2,610 / 621 |
| EHR create | 11 | 4 | 0 | 8,058 | 5,256 / 408 |
| template read | 0 | 3 | 2 | 1,035 | 2,811 / 159 |
| template example | 1 | 3 | 2 | 1,043 | 2,860 / 164 |
| stored query store | 0 | 6 | 0 | 1,306 | 1,374 / 315 |
| stored query read | 1 | 2 | 0 | 751 | 1,023 / 282 |
| stored query list | 1 | 2 | 0 | 519 | 765 / 282 |
| stored query run | 1 | 3 | 1 | 1,958 | 2,597 / 2,348 |
| party read | 0 | 3 | 3 | 1,035 | 2,850 / 1,627 |
| party commit | 8 | 7 | 7 | 5,971 | 6,240 / 606 |
| single-EHR AQL | 2 | 1 | 1 | 1,758 | 2,150 / 1,496 |
| population AQL | 2 | 1 | 1 | 4,762 | 5,035 / 543 |
| demographic AQL | 2 | 2 | 3 | 1,027 | 2,786 / 7,539 |
| ITI-81 page | 0 | 1 | 1 | 567 | 1,040 / 25,132 |
| commit STRUCTURED | 5 | 3 | 1 | 176,556 | 200,290 / 395 |
| read STRUCTURED | 3 | 1 | 1 | 775 | 942 / 129,420 |
| contribution read | 5 | 2 | 0 | 855 | 1,089 / 883 |
| `EHR_STATUS` read at time | 0 | 1 | 1 | 703 | 917 / 1,299 |
| directory read | 0 | 1 | 1 | 711 | 875 / 1,371 |

The last five rows are the operations of the mix the harness lacked (#7288),
measured at main `ca8f52cccb`. STRUCTURED goes through the same simplified tree
as FLAT, but its text passed through a JSON document on both sides. The
commit now reads its text straight into the tree, a `|raw` part kept as text
as FLAT keeps it (#7295): 7 to 5 conversions, FLAT's count, and 33,929 to
32,014 allocations. The read writes the tree as text with no document between
them (#7290): 16,159 to 13,862 allocations, below FLAT's 14,729.
A composition commit's wire is the composition itself:
199,263 of its 200,397 sent bytes are the one guarded statement. A template
read is served from the definitions cache once warm, so it sends no
statement for the template (#6840).

## The common spine

Every request passes these steps.

| # | Step | Cost | Verdict |
|---|---|---|---|
| 1 | Edge stack: request id, panic catch, timeout, body ceiling (`ferrohealth-server`) | CPU only | required: the family's server contract; a panic is a clean 500 (`reliability.md`) |
| 2 | Authentication: Basic against the credential cache, or a bearer JWT verified (`extensions/auth`) | CPU, no statement on a cache hit | required: ITS-REST `overview.md` §Security, SMART App Launch 2.x |
| 3 | One connection per pool per request, given back after the last statement (#5879, #5986, #6255) | one checkout per pool | required by the pool rules; keep |
| 4 | The access decision, from copies confirmed on the request's own first statement per store (#6251, #6320, #6837) | no round trip of its own where the path has a statement on that store; one nested `party_door.party_revisions` call on a read | required: EHDS Art 9 and the exact-reads rule (#5891); keep |
| 5 | The operation's own statements | per group below | per group below |
| 6 | Render: canonical JSON served as the stored gzip member to a client that takes gzip, and to any other as the text inflated on a version's first such read, then kept (#7701); XML, FLAT and STRUCTURED parsed and rendered on a version's first read in that form, then served from the version copy's rendering (#7696) | the conversions column | required: ITS-REST `Resources.md` §Simplified Formats and the canonical XML schema |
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
| render XML or FLAT: parse the stored text, render the format, on a version's first read in that form; a repeated read is served the kept rendering (#7696) | 0 | 0 | 0 | 0 | required: ITS-REST §Simplified Formats; JSON is served verbatim with no conversion, as its stored gzip member or its kept inflated text (#7701); keep |
| access-log entry | 1 (audit) | 1 | 775 | 939 / 32 | required: EHDS Annex II 3.2; written once (§The audit step); the 939 bytes it sends are 93% of a read's |

A read writes no clinical row. The EHR read (575 B), the `EHR_STATUS` read
(703 B), the `EHR_STATUS` read at an instant (703 B) and the directory read
(711 B) have the same shape.

The CONTRIBUTION read took five round trips: the ride's own party read, the
up-front policy read, the CONTRIBUTION's audit, the versions it affected with
their facts, and the content identities its access record is classified by.
All five are needed (ITS-REST `ehr.md` GET CONTRIBUTION, the exact-reads
rule, EHDS Annex II 3.2). One statement now reads the audit, the versions,
the content identities and the policy revisions, and the read confirms its
policy copies after it ran (#7289): 5 to 2 round trips, 2,213 to 1,972 wire
bytes. The ride's own party read stays: selecting the party revisions on the
same statement saves one more round trip for one nested `party_door` call,
the trade #7212 waits on.

## Commits (composition create, update, delete, `CONTRIBUTION`)

```mermaid
sequenceDiagram
    participant C as Client
    participant S as FerroEHR
    participant D as Clinical store
    participant A as Audit store
    C->>S: POST .../composition (JSON, XML, FLAT or STRUCTURED)
    S->>S: authenticate, parse, validate against the template
    S->>D: gate read: writability, tip, policy revisions, party revisions through party_door
    S->>S: decompose into nodes, build version and audit
    S->>A: access-log entry held under reservation R
    S->>D: one guarded statement: contribution, audit, version, nodes, reservation R
    D-->>S: written, or a failed condition
    S->>A: release R (audit_intake_release)
    S-->>C: 201 Location, ETag
```

| Step | Round trips | Rows | WAL B (IPS) | Wire B | Verdict |
|---|---:|---:|---:|---|---|
| gate read: writability, restriction, tip, access and policy revisions, and the binding and grant revision through `party_door` (one nested statement) | 1 | 0 | 0 | 111 / 114 before #6838 | required: ITS-REST `ehr.md` (412 on a stale `If-Match`, 409 on an EHR that is not modifiable) and the exact-reads rule (#5891); done (#6838: the party read rides on the gate read, every commit 4 to 3 round trips); keep |
| parse and validate the body | 0 | 0 | 0 | 0 | required: RM `COMPOSITION` invariants and the template (ITS-REST 400 and 422); keep |
| the access-log entry, held under the write's reservation | 1 (audit) | 1 entry, 1 hold | 575, plus 141 for the hold and 136 for its two indexes | 893 / 32 | required: audit before domain (#5747, #5986); keep |
| one guarded statement: contribution, `commit_audit_facts`, version, `vo_head`, node rows, event outbox row, reservation | 1 | 2 contribution, 1 audit, 1 version, 1 head, 402 nodes, 1 outbox, 1 reservation | 176,585 in all: nodes 86,115, `node_hot_pkey` 32,000, the seven secondary node indexes 41,024, body TOAST 13,456, the version and its 11 indexes 1,191 | 199,263 / 143 | contribution, audit, version identity and signature are required (RM common §Committal and Audits, §Digital Signature); the node rows and their indexes are our own design, kept by measurement (#6210, #6229, #6393); the outbox row is written only while a reader is granted; keep |
| render the committer and description of `AUDIT_DETAILS` for `commit_audit_facts` (two `to_canonical_json`) | 0 | 0 | 0 | 0 | our own design: kept, a few microseconds each |
| release of the hold, `audit.audit_intake_release` once the guarded statement committed | 1 (audit) | the hold row deleted | counted in the release | 83 / 49 | our own design under the reservation rule (#5762): an entry stays unread and unsealed until its write commits; the chainer round releases what a request did not; keep |

A `CONTRIBUTION` of the IPS composition has the same three statements; the
guarded statement writes every version of the contribution. A delete reads
what it deletes on the gate read and writes 3,597 B. An update writes a new
version as a create does.

## `EHR_STATUS` and directory

```mermaid
sequenceDiagram
    participant S as FerroEHR
    participant D as Clinical store
    participant A as Audit store
    S->>D: gate read, party revisions through party_door
    S->>A: access-log entry held under R
    S->>D: guarded statement: version, head, subject columns, reservation R
    Note over S,D: EHR_STATUS notifies replicas only when its subject moved (#6298)
```

| Step | Round trips | WAL B | Verdict |
|---|---:|---:|---|
| the three statements of a commit | 3 | `EHR_STATUS` 4,170; directory create 5,197, update 4,139, delete 3,569 | as for commits; keep |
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
| guarded party statement, binding facts, the binding and grant revision and the policy revisions through `clinical_door`, in `BEGIN` … `COMMIT` (#6257, #6271) | 6 | required: RM demographic versioning and the exact-reads rule; keep |
| the access fences' look at `pg_stat_activity` for the clinical transactions a withdrawn grant may still land under (#6851) | 1 | our own design under the exact-reads rule (#5891): no write lands under a grant the store no longer holds; keep |
| system audit record in one statement: `audit.search_tokens_of` takes the token hold and resolves the tokens in two nested statements (#6633) | 1 | required: EHDS Annex II 3.2, IHE BALP; done (#6633: party read 6 to 3 round trips, party commit 9 to 6; the access fences of #6851 brought the commit to 7) |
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
    S->>D: the path's own statements, the policy and definition revisions on the first
    S->>A: access-log entry or system record
```

| Step | Round trips | Wire B | Verdict |
|---|---:|---|---|
| the confirm reads, `binding_grant_revision` (party) and `policy_revision`/`definition_revision` (clinical) | 1 or 2 | 47 / 66 and 39 / 61 | required: the exact-reads rule (#5891); the clinical read rides on the path's own statement where it has one (#6837: template example, stored query read and list), and the party read stays its own on the reads: no party statement to ride on, and a `party_door` call adds a nested statement. EHR create and stored query store ride (#7104): their gate read or their write selects the party revisions through `party_door`, one nested statement more and one party read fewer |
| EHR create: the gate read, the access-log entry held under its reservation, then one guarded statement with the `ehr`, `EHR_STATUS`, audit, outbox and reservation rows | 3 | 111 / 95, 1,015 / 32 and 4,000 / 158 | the EHR and its `EHR_STATUS` with their audit are required (ITS-REST `ehr.md`, RM common §Committal and Audits); done (#6836: 12 to 4 round trips; #7104: it rides, 4 to 3) |
| template read: served from the definitions cache | 0 | | required: ITS-REST `definition.md`, the OPT itself; done (#6840: one copy of the text, kept in the cache) |
| template example: `EXISTS` on `template_store` with the policy and definition revisions, the example built from the cached compiled template | 1 | 72 / 66 | required: the exact-reads rule, the template is still stored; keep |
| stored query store: one `INSERT … ON CONFLICT DO UPDATE` and the reservation in `BEGIN` … `COMMIT` | 4 | 143 / 32 and 123 / 32 | done (#6835: 7 to 6 round trips; #7104: it rides, 6 to 5) |
| stored query read and list: the rows with the policy and definition revisions | 1 | 78 / 184 | required: ITS-REST `definition.md`; keep (#6837) |
| stored query run: the stored text, the EHR's existence, the query with the served versions | 3 | 78 / 160, 83 / 57, 332 / 2,099 | required: ITS-REST `query.md` (404 on an unknown EHR); done (#6839: the served versions on the query's statement) |
| the system record of a template read, an access-log entry of a stored-query read | 1 (audit) | 2,725 to 2,741 and 898 sent | required: EHDS Annex II 3.2; keep (#6633) |

## AQL and ITI-81

```mermaid
sequenceDiagram
    participant S as FerroEHR
    participant D as Clinical store
    participant A as Audit store
    S->>D: the query, its revisions confirmed on its first row (#6320)
    D-->>S: rows, with the facts of the versions they name (#6839)
    S->>A: one access-log entry per EHR served (one INSERT)
```

| Step | Round trips | WAL B | Wire B | Verdict |
|---|---:|---:|---|---|
| the query with the access condition in its one statement; single-EHR also selects the served versions' origins and template ids for the access record | 1 | 0 | single-EHR 245 / 1,464; population 103 / 511 | required: AQL 1.1, EHDS Art 9 (the rows a caller may not read never leave the database) and EHDS Annex II 3.2 (categories and origin); done (#6839: the served versions on the query's statement) |
| access-log entries, one per EHR served | 1 (audit) | single-EHR 1,758 (2 entries), population 4,762 (6 entries) | 1,905 and 4,932 sent | required: EHDS Annex II 3.2 for each person whose data is accessed; keep, one statement for all |
| ITI-81: the page from `access_log_index` | 1 | 567 (its own entry) | 320 / 25,100 | required: IHE ITI-81 and the BALP AuditEvent; keep |

## Thread CPU by stage

The statement counts above say what a request sends; this table says what
the server's own code costs it. Each figure is the lower-quartile request
in µs of the thread CPU, from the nightly `cpu-budget` job of 2026-12-07 at
main `f1325fc1c8` (run 47735109293, round 1), as `statement_budget::cpu`
charges it (#6321). The stages are grouped: **caller and ride** is
authentication, verification, the binding, its lookup, the gates, the
committer, the ride's copies, scopes and checks and the stack below them;
**entry** is the access record from its event to its gathered write, or
the system record on the template and party paths. Runners differ by up
to about 1.8 times, so compare paths within one run.

| Path | Total | Caller and ride | Access | Decode | Handler | Encode | Entry | Rest |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| read JSON | 714 | 151 | 23 | 0 | 197 | 14 | 189 | 109 |
| read XML | 2,288 | 147 | 23 | 0 | 203 | 1,574 | 186 | 114 |
| read FLAT | 3,002 | 146 | 23 | 0 | 202 | 2,287 | 186 | 106 |
| EHR read | 622 | 139 | 26 | 0 | 141 | 9 | 171 | 99 |
| EHR_STATUS read | 585 | 124 | 24 | 0 | 140 | 6 | 164 | 89 |
| commit JSON | 5,739 | 219 | 43 | 836 | 4,203 | 12 | 248 | 150 |
| commit XML | 7,270 | 247 | 49 | 2,280 | 4,230 | 12 | 251 | 171 |
| commit FLAT | 8,307 | 235 | 44 | 3,414 | 4,117 | 12 | 248 | 154 |
| update JSON | 5,866 | 226 | 44 | 832 | 4,317 | 13 | 255 | 158 |
| delete | 1,261 | 240 | 45 | 0 | 491 | 0 | 257 | 164 |
| contribution commit | 6,588 | 229 | 45 | 581 | 5,313 | 0 | 247 | 150 |
| EHR_STATUS commit | 1,292 | 239 | 46 | 16 | 529 | 0 | 238 | 166 |
| directory create | 1,270 | 231 | 44 | 20 | 555 | 0 | 237 | 156 |
| EHR create | 1,198 | 230 | 46 | 0 | 525 | 0 | 235 | 148 |
| single-EHR AQL | 729 | 130 | 27 | 5 | 226 | 10 | 226 | 81 |
| population AQL | 830 | 130 | 27 | 3 | 191 | 9 | 357 | 82 |
| ITI-81 page | 2,410 | 129 | 15 | 0 | 2,007 | 0 | 157 | 90 |
| party read | 651 | 140 | 14 | 0 | 180 | 5 | 189 | 98 |
| party commit | 1,643 | 281 | 25 | 29 | 712 | 0 | 260 | 259 |
| template read | 697 | 184 | 18 | 0 | 92 | 1 | 204 | 169 |
| template example | 1,142 | 183 | 16 | 0 | 603 | 21 | 193 | 97 |
| stored query store | 1,338 | 265 | 29 | 0 | 584 | 0 | 242 | 178 |
| stored query read | 595 | 179 | 15 | 0 | 107 | 6 | 165 | 96 |
| stored query list | 585 | 177 | 15 | 0 | 102 | 6 | 162 | 92 |
| stored query run | 960 | 145 | 41 | 0 | 368 | 11 | 242 | 111 |

| Stage | Verdict |
|---|---|
| caller and ride | required: ITS-REST `overview.md` §Security, SMART App Launch 2.x and the exact-reads rule (#5891); the split and the merges are on #7104 and #7138. On the template read and example and the stored query read and list, the ride's own party read is 58 to 60 µs against 7 to 8 µs on a read that rides its statement: merge, #7212 |
| access | required: EHDS Art 9 and the access model; keep |
| decode, encode | required: ITS-REST §Simplified Formats and the canonical XML schema; canonical JSON is served from the stored text with no conversion, its gzip member as stored to a client that takes gzip and its inflated text, kept after a version's first such read, to any other (#7701). A repeated XML, FLAT or STRUCTURED read is served the version's kept rendering: in nightly run 49544321427 (EPYC 7763) read XML encode was 15 µs of a 695 µs total and read FLAT 18 µs of 698 µs (#7696) |
| handler | the operation's statements and its validation, per group above; a commit's handler is the IPS composition (128 KB, 402 nodes) |
| entry | required: EHDS Annex II 3.2 and audit completeness; how it is built is our own design, cut by #7103, #7111 and #7113 |
| rest | routing, the edge stack and the middleware outside every stage: the family's server contract (request id, panic catch, timeout, body ceiling, request log); keep |

## Work outside the request

The CPU table counts the request's own polls and what the gathered writer
runs for it. Two steps every operation causes run on other tasks, so
neither the statement budget nor the CPU budget sees them. Measured on main
`148ddf2e79` with the budget harness under a `pprof` sampler at 4,999 Hz,
over 15,000 EHR reads on a macOS host (sampled thread time, system calls
included):

| Step | Per request | Verdict |
|---|---:|---|
| the request itself | 160 µs | |
| sqlx's release ping: a `Sync` and its `ReadyForQuery` on every connection given back to a pool (`sqlx-core` 0.9.1 `Floating::return_to_pool`) | 194 µs | no specification or rule needs it for a connection released idle: delete, #7211 (an upstream sqlx change) |
| the frontier round: the entry's document written again, parsed, rendered as the BALP `AuditEvent` and walked for its search tokens | 29 µs, of which about 15 µs user CPU | the index is required (#6319); writing and parsing the whole document again is not: merge, #7213 |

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
into one (#6633). The steps the first map marked merge, each its own issue
under #6239, and where they stand at `d20b9af8aa`:

| Issue | Step | Paths | Round trips | State |
|---|---|---|---|---|
| #6835 | the stored query store's `DELETE` and `INSERT` | stored query store | 7 to 6 | done |
| #6836 | the EHR create's transaction | EHR create | 12 to 4 | done |
| #6837 | the confirm reads on the first statement of each pool | template example, stored query read and list | 4 to 3, 3 to 2, 3 to 2 | done; the party read stays its own on these paths |
| #6838 | the party revisions on the commit's gate read | every commit | 4 to 3, with one nested statement more | done |
| #6839 | `read_served` in the query's statement | single-EHR AQL, stored query run | 2 to 1, 4 to 3 | done |
| #6840 | the template text's copies | template read | 4 to 3, served from the cache | done |
| #6834 | the administrative EHR delete's plans, and its budget | EHR delete | 8 | done; budgeted in the harness |

Steps found by the CPU split and the sampler at `148ddf2e79`, each its own
issue under #6239:

| Issue | Step | Paths | State |
|---|---|---|---|
| #7211 | sqlx's release ping on an idle connection | every checkout of every path | open, waits on sqlx |
| #7212 | the ride's own party read on reads that have a clinical statement | template example, stored query read and list | open, its `nested` +1 needs the approval #6838 and #7104 had |
| #7213 | the frontier's second writing and parse of each entry | every path that writes an entry | done (#7218) |

Steps found when the rest of the mix joined the harness (#7288):

| Issue | Step | Paths | State |
|---|---|---|---|
| #7289 | the CONTRIBUTION read's five statements | contribution read | done: 5 to 2 round trips; to 1 with the ride, the trade #7212 waits on |
| #7290 | the JSON document between the simplified tree and STRUCTURED text | read STRUCTURED | done: 16,159 to 13,862 allocations |
| #7295 | the JSON document between STRUCTURED text and the simplified tree | commit STRUCTURED | done: 7 to 5 conversions |

No CPU ceiling comes down with this refresh: the shares of the two nightly
runs since #7138 (47713166802 and 47735109293), times 1.4, sit at or above
every ceiling #7161 set.

Every other step of our own design is kept with the measured reason in its
row.
