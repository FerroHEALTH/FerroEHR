# Admin & messaging APIs

Two groups of routes sit beside the clinical API for operators rather than for
clinical clients: the **admin API**, which physically deletes
EHRs and holds the legal marks and the policy, and the **messaging API**, which exports and imports
whole records as openEHR EHR Extracts. This page is the operator's reference
for both: every path, what gates it, what it accepts, and every status code it
answers. Storage integrity, dump and load and the EHR Extract routes are on
[Storage integrity, dump and load](storage-admin-apis.md). What only whoever
runs the server does, such as archiving or deleting a party, is a command of
`ferroehr`, with every option in the [command reference](reference/cli.md).

<!-- toc -->

## Where these routes live, and what gates them

The routes ITS-REST defines (the two EHR deletes) sit under the openEHR base
path, `{base}`: with the default `api.base_path` it reads
`/ferroehr/rest/openehr/v1`. Every other route on this page is FerroEHR's own
extension and sits beside it under `{ext}`, which reads
`/ferroehr/rest/extensions/v1`; so `{ext}/admin/retention/due` is
`/ferroehr/rest/extensions/v1/admin/retention/due`. Nothing ITS-REST does not define is
served under the openEHR base path.

The two groups are gated differently, and the difference matters
operationally:

| Group | Switch | Authorization class | While switched off |
|---|---|---|---|
| `{base}/admin/…` and `{ext}/admin/…` | `api.admin` (`FERROEHR__API__ADMIN`), default `false` | admin: the configured `authz.rbac.admin_role` (`ADMIN` by default) | every route answers **405 Method Not Allowed** with an **empty** `Allow` header: the resource exists but currently serves no method |
| `{ext}/message/…` | none (always mounted) | ordinary clinical, exactly like the composition API | n/a |

Two consequences worth planning around:

- **The messaging routes are not admin-gated.** They read and write the same
  clinical content the composition API does, so they carry the same ordinary
  authentication and the same coarse clinical class. A principal holding the
  configured read-only role (`authz.rbac.readonly_role`, `READONLY` by
  default) is refused **403** on every messaging *import*, before the body is
  read; the exports stay available to it.
- **RBAC has to be on for the admin role to mean anything.** With
  `authz.rbac.enabled = false` (the posture the Compose quickstart ships)
  authentication is the only gate, so *any* authenticated caller reaches every
  enabled admin route. Turn RBAC on before enabling the admin API anywhere
  that is not a laptop.

While the admin API is enabled, the server also advertises `/admin` in the
`OPTIONS` conformance manifest it serves at the API base-path root; with the
API off, that entry is absent.

> [!WARNING]
> `DELETE {base}/admin/ehr/all` with no parameter empties the repository. There
> is no confirmation step and no undo. Keep `api.admin` off unless a
> workflow needs it, and gate the admin role tightly.

## Physical deletion

Normal openEHR deletes are *logical*: the version history is retained. The
admin API is the exception: **physical, irreversible** removal, for legal
erasure requests and test-data cleanup.

| Route | Success | Refusals |
|---|---|---|
| `DELETE {base}/admin/ehr/{ehr_id}` | **204**: the EHR and every resource it owns (compositions, `EHR_STATUS`, item tags, contributions, and all their historical versions) are physically gone | **400** malformed id (rejected before any deletion), **404** no EHR with that id, **409** a restriction of processing is in force in the EHR or on a document that was moved into it, or something the server stores still refers to the EHR: nothing is removed and the message names it |
| `DELETE {base}/admin/ehr/all` | **204**: bulk delete | **400** an id in the list is blank or no well-formed UUID, or the query string holds another parameter; the whole request is refused before anything is deleted, **409** a restriction of processing is in force on any of them: nothing is deleted and the message says how many. EHRs are deleted 128 at a time, so one that is set meanwhile stops the erasure at its batch, and the message says how many EHRs were erased before |

Three commands delete the rest, each with `--operator NAME`:

| Command | Deletes | Refused |
|---|---|---|
| `ferroehr party delete` | the demographic party whose id a file or standard input holds, every `PARTY_RELATIONSHIP` naming it as source or target, and all their versions, contributions and commit audits. Of a party that was deleted here before, the relationships that still name it; the command says how many | an id that names no party and none that was deleted here; a relationship's id is refused the same way |
| `ferroehr definitions delete-template TEMPLATE_ID` | an OPT 1.4 template | an unknown template, and one a committed version still references |
| `ferroehr definitions delete-query NAME VERSION` | one version of a stored query | an unknown name or version |

[Deleting a template](templates-validation.md#deleting-a-template) has the
archetypes and the ADL 2 artefacts.

Every route additionally answers **401** unauthenticated, **403** for an
authenticated caller outside the admin class, and **405** while the group is
switched off.

**What an EHR delete reaches**, in the order it runs: one clinical
transaction removes the EHR row and, through the foreign-key graph, its
versions over both storage tiers, their nodes, attestations, contributions,
commit audits, item tags, folder memberships, the restriction and retention
marks, the multimedia blob references and every pending change event of the
EHR; an erasure tombstone is appended to the change-event stream in the same
transaction, so a consumer that derived anything from the EHR is told to
delete it (GDPR Art. 19). The externalized multimedia blobs no
surviving version still references are removed from the object store.

**A document that was moved into the EHR** after an undone merge of two patients is
erased where it came from too. The other record keeps the place of each version as a
deleted one, and its audit says when the content was erased. It names neither the
erased record nor who wrote, sent or moved the document. The signature and the
attestations of these versions are removed, and so are the tags on the document. A hold or a
restriction on it keeps its dates and loses its note. An audit that also stands for a
document of the other patient stays as it is, with the committer and the description a
sender stated: that of a CONTRIBUTION which brought documents of both, and the one audit an
import has for all its versions. After an import, the deletion that follows the versions says
that the content was erased, and when.

That holds for every record the document passed when it was moved more than once, and for a
move that stopped half way. Such a document still stands in the other record: it is deleted
there with the erasure, and the change feed gets a tombstone that names the document and no
EHR. An `EHR_STATUS` that closes the other record to changes does not stop this, since an
administrator's deletion is no change of its contents. The access log of the other record names
each document as `moved-document-erase:<id>`, or as
`moved-document-erase-in-inactive-ehr:<id>` where that record is closed.

**A restriction of processing stops the erasure with `409`** until somebody lifts it, and nothing
is removed: who asked for it wants the data kept as they stand, and may need them for a legal
claim (GDPR Art. 18). That holds for one on the EHR, for one on an object in it, and for a
document that was moved into the EHR and is restricted in the record it came from, itself or with
that whole EHR. Decide with the person who asked, lift the restriction with
`POST {ext}/admin/restriction/lift`, and send the erasure again. A replay after a restore does not
ask again: it carries out an erasure that was done, whatever restriction the backup holds.

**A dump that is loaded into another repository cannot tell.** An archive says nothing of a move
between two patients, so an erasure there leaves the content in the record the document came
from. Load an archive that was made after the erasure, or erase the document in both records
there.

**A committer that a sender stated** is erased with the commit. FerroEHR 6.0.0-rc20
and earlier candidates kept it in a table that many commits share when the server did not
know the caller: an integration engine or a Basic account that names a patient or a
relative. An erasure takes the commits that point there and leaves the row. If you have such
a sender, look after an erasure for names that no commit uses any more, and delete those
rows while the servers are stopped:

```sql
SELECT s.id, s.committer FROM clinical.commit_audit_shared s
WHERE NOT EXISTS (SELECT FROM clinical.commit_audit_facts f WHERE f.shared = s.id);
```

**A party delete announces itself the same way.** `ferroehr party delete`
deletes a party physically. The released Admin API defines deletion for EHRs
only, so the command is our own design. It writes one
erasure tombstone on the party domain's own outbox before its transaction
commits, naming the party and every `PARTY_RELATIONSHIP` erased with it. For
a party that was deleted before, it names the relationships erased now. A
consumer of the party stream has no other way to learn the identity is gone.
The access log records it the way it records an EHR delete: action `D` under
the operation `admin_party_delete`, on the demographic resource, with the
party id as the resource and the operator as who did it.

**What it keeps:** the audit records naming the `ehr_id` or the party, and
for an EHR one row of the deletion register: its id, the instant of the
delete and the request id its access records carry, which the existence
check below reads. Art. 17(3)(b)
withholds erasure where processing is necessary for compliance with a legal
obligation, and the national access-logging periods are that obligation. Data
outside the running database (backups, replicas, exports) is reached by your
own rotation, not by this call.

Three more things stay after an erasure, and each can hold a name:

- **The decision to move a document** after an undone merge stays with the other record: the
  reason a person typed, who decided and when, and the name of the connected system that wrote
  the document. The review of that merge shows it. Write no name of a person in such a reason.
- **A professional who wrote in a record stays its author** when their own `PERSON` is
  deleted. The record of care has to say who wrote it, and Art. 17(3)(b) and (c) withhold
  erasure where a legal obligation or public health needs the data.
- **An audit that also stands for a document of another patient**, as above: the committer
  and the description a sender stated for the whole CONTRIBUTION or import.

The erasure does not find the first record in four cases: a backup from before the move was
restored, the document was moved twice, its move stopped half way, or the repository was
loaded from a dump. Look at the record a document was moved from by hand then.

Three parts of the records of other parties name a deleted party and stay:

- **A relationship another party holds within itself**, in its `relationships`: one whose
  name has no code FerroEHR stores apart. Its text and the id of the deleted party stay in
  the versions of that party.
- **The `ROLE` of a deleted `PERSON`**, with its `performer` and its credentials. It is a
  party of its own: delete it with its own id.
- **`covers_for` in a care relationship of others** that names the deleted professional.

**To find relationships that name a party the store does not hold,** run this on the
database of the party store. It reads every version, archived ones included:

```sql
WITH named AS (
  SELECT v.vo_id, e.ref ->> 'namespace' AS namespace,
         lower(split_part(e.ref #>> '{id,value}', '::', 1)) AS party
    FROM party.version v
   CROSS JOIN LATERAL (VALUES (v.body::jsonb -> 'source'),
                              (v.body::jsonb -> 'target')) e (ref)
   WHERE v.kind = 'PARTY_RELATIONSHIP'
)
SELECT d.vo_id IS NOT NULL AS deleted_here, n.party, n.namespace,
       count(DISTINCT n.vo_id) AS relationships
  FROM named n
  LEFT JOIN party.party_deletion d ON d.vo_id::text = n.party
 WHERE n.party IS NOT NULL
   AND NOT EXISTS (SELECT FROM party.vo_head h WHERE h.vo_id::text = n.party)
 GROUP BY 1, 2, 3
 ORDER BY 1 DESC, 2, 3;
```

- **`deleted_here` is true:** the party was deleted here. Give its id to
  `ferroehr party delete`, which deletes these relationships.
- **`deleted_here` is false:** the store has no record of a deletion of that party. A load
  or an import can bring a relationship whose other end was never here, also one of another
  system, which `namespace` can tell. That is no fault. A party deleted by a release before
  the register of deletions can be among them too, so compare the list with your own
  records of erasure requests.

**An erasure answers `503` when the database cancels it.** It is one transaction, so nothing
of the EHR is gone then, and the same request takes as long again. A very large record can need
longer than the limits: raise `[server] request_timeout` and `[database] statement_timeout`
both, restart the server, send the request again and set them back.

Details that decide behaviour:

- **The bulk delete's parameter is optional, and its absence means
  everything.** `DELETE {base}/admin/ehr/all` with no `ehr_id` deletes every
  EHR on the server. To delete a subset, pass `?ehr_id=<uuid>`, repeatable
  (`?ehr_id=a&ehr_id=b`) or comma-separated (`?ehr_id=a,b`); a blank entry,
  a malformed id or a parameter of another name is refused and nothing is
  deleted. A client that fills the URL template with an empty list sends no
  parameter at all, and that still means everything, since the server cannot
  tell the two apart: check that your list holds an id before you send it. An id that names no EHR deletes nothing and is not an error, so the
  bulk route has no `404`.
- **Deleting a template never orphans clinical data.** While any stored composition was committed against the
  template, the delete is refused and the message says how many committed
  versions still hold the reference. Delete those compositions first.
- **A stored-query delete removes exactly one `(name, version)` row.** The
  query's other versions survive.

> [!NOTE]
> The openEHR admin API defines only the two EHR deletes. The commands are our own
> design. `api.admin` and the admin role do not govern them: whoever can run
> `ferroehr` with the server's configuration can run each.

## Counting changes with AQL

No route counts what the repository holds: AQL does. This lists the
CONTRIBUTIONs of the EHRs, and `COUNT(DISTINCT v/contribution/id/value)`
counts them:

```sql
SELECT DISTINCT v/contribution/id/value FROM EHR e CONTAINS VERSION v[ALL_VERSIONS]
```

These count the versioned COMPOSITIONs and the versions of them:

```sql
SELECT COUNT(DISTINCT vo/uid/value)
FROM EHR e CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c
```

```sql
SELECT COUNT(v/uid/value)
FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c
```

A condition on `v/commit_audit/time_committed/value` counts a period. AQL
answers over the EHRs the caller may read whose `EHR_STATUS.is_queryable` is
true, and a version that deletes a COMPOSITION has no content, so it is not
counted.

## Archiving

Four commands move a selected set of records to the server's cold storage
tier and back. Archiving is **not** a delete:
the archived records stay fully readable through the normal API, with their
whole revision history intact.

| Command | Does |
|---|---|
| `ferroehr archive ehrs` | archives every named EHR and all its versioned content |
| `ferroehr archive parties` | archives every named demographic party |
| `ferroehr archive restore-ehrs` | brings every named EHR's archived content back to the primary tier |
| `ferroehr archive restore-parties` | brings every named party's archived content back to the primary tier |

Each reads the ids, one a line, from the file `--ids` names or from standard
input, so that no id stands on a command line:

```bash
ferroehr archive ehrs --operator j.doe --ids ehrs.txt
```

All four are **all-or-nothing and idempotent**: a line that is no id, or an id
that names nothing, refuses the whole list before anything is moved;
re-archiving an already-archived record, or restoring
one that is not archived, changes nothing. A
party that is currently archived is still found by its restore (the
existence check spans both tiers) so an archived party is never reported
missing. The access log of each EHR shows who archived or restored it.

A party's `PARTY_RELATIONSHIP`s are **not** carried along: each is an
independently addressable versioned object, archived in its own right.

What "cold storage tier" means here: the version, node and attestation tables
are each partitioned by tier, with a `hot` and a `cold` partition, and
archiving moves a record's rows from the hot partitions to the cold ones of
the same tables in the same database. The partitions and indexes that serve
everyday traffic shrink by exactly what was archived: no extra tablespace,
volume, or external service to operate. Reads
of unarchived records never touch the cold tier; a read that addresses an
archived record is served from it. Writing to an archived record brings it
back to the primary tier first, so a versioned object is never split across
tiers; a physical delete clears both tiers; and `ferroehr dump` still
exports archived content.

Two consequences to plan for:

- **AQL queries see the primary tier only**, so an archived record stops
  appearing in query results; that is exactly what shedding the query tables'
  rows and indexes buys you. Everything addressed by id (an EHR, a
  composition, a folder, a party, a version, a revision history) keeps working
  as before. Restoring puts the record back in query results.
  Anything built on AQL shows an archived record as an empty one, and the
  answer does not say why. The answers of `GET /ehr/{ehr_id}` and `GET
  /ehr/{ehr_id}/ehr_status` do, in the
  [header](using-the-api/resources.md#what-holds-of-the-whole-record)
  `ferroehr-notices: archived=<since>`. It is there from the archive until the
  restore, also when a write brought part of the record back.
  Do not archive a record that is still used for care.
- **There are three ways back, and only one of them is deliberate.** The
  restore commands above reverse a whole set on request; a write to an
  archived record thaws just that record as a side effect, whichever route the
  write came in on; and a physical delete removes it from both tiers. Query
  visibility is the effect to plan around, and the restore commands are how you
  get it back.

## Operational-policy registers

Three routes behind the same switch, for `admin_role` only, carry the
operational policy that is data rather than configuration: the audit category
map and the EHDS Art. 3(3) access delay. What each
register holds is on [Operational policy](access-policy.md#the-admin-registers).

| Route | Body or header | Success |
|---|---|---|
| `GET {ext}/admin/registers/{register}` | — | **200** `{"register", "version", "committer", "committed_at", "document"}`: the newest version, or version 0, the default; the `ETag` is the version |
| `PUT {ext}/admin/registers/{register}` | `If-Match: "<version>"` and the whole register document | **200**: the new version, as the read answers it, with its `ETag`; the next request on every replica runs under it |
| `GET {ext}/admin/registers/{register}/history` | — | **200** `{"register", "versions": [...]}`: every version, newest first, ending with version 0 |

`{register}` is `audit-categories` or `access-delay`, and any
other name is **404**. A write without `If-Match` is **400**, and one whose
`If-Match` is no longer the newest version is **412**: read the register again
and write over the version it answers. A document that does not hold is
**400** and leaves the version in force. Every read and write is an access
record of its own.

## The access policy

Three routes behind the same switch, for `admin_role` only, carry the
controller's access policy. What it holds is on
[Operational policy](access-policy.md#the-access-policy).

| Route | Body or header | Success |
|---|---|---|
| `GET {ext}/admin/access_policy` | — | **200**: the newest `ACCESS_POLICY`; the weak `ETag` is its version uid and `Last-Modified` its commit time. **404** while none is committed |
| `PUT {ext}/admin/access_policy` | `If-Match: <version uid>`, or `If-None-Match: *` for the first version, and the whole `ACCESS_POLICY` | **200** (**201** for the first): the new version with its `ETag`; the next request on every replica runs under it. Needs a policy grant of `write_access_policy` |
| `GET {ext}/admin/access_policy/history` | — | **200**: every `ORIGINAL_VERSION`, newest first, with its contribution and commit audit |

A write with neither condition is **400**, and one whose condition no longer
holds is **412**: read the policy again and write over the version it answers.
A body that is no canonical-JSON `ACCESS_POLICY` is **400**, a policy that reads but breaks a rule of the draft model or of its template is **422**, and both leave the version in force.

## Legal marks: restriction, objection and retention

These routes sit behind the same switch and role and carry the marks the law
asks a repository to hold beside its clinical content. None of them deletes
anything.

| Route | Body or parameter | Success |
|---|---|---|
| `POST {ext}/admin/restriction` | `{"ehr_id": "…", "vo_id": "…"?, "ground": "…", "note": "…"?}` | **204**: the restriction is recorded and in force. On a document that was moved to another record the header `ferroehr-notices` says [`document-moved`](installation/config-integrations.md#a-record-in-doubt): its copy there has none |
| `GET {ext}/admin/restriction` | `?ehr_id=…` | **200**: the register, newest request first, lifts included |
| `POST {ext}/admin/restriction/lift` | `{"ehr_id": "…", "vo_id": "…"?}` | **204**: every in-force restriction at that grain is lifted. **409**: a replay holds the EHR ([a record the replay holds](database-operations.md#a-record-the-replay-holds)) |
| `POST {ext}/admin/research-objection` | `{"ehr_id": "…", "objected": true, "ground": "…"?}` | **204**: the objection, its override, or its withdrawal is recorded |
| `GET {ext}/admin/research-objection` | `?ehr_id=…` | **200**: `{"objected": …, "objected_at": …, "ground": …}`, whether an objection stands unoverridden, when the subject objected and any override ground; `false` and nulls for an EHR with none |
| `PUT {ext}/admin/retention/policy` | `{"kind": "…", "jurisdiction": "…", "category": "…"?, "origin": "…"?, "period": "…", "anchor": "…", "source": "…"}` | **204**: the period is declared, keyed on one EHDS priority category when `category` is set and on one origin a `data_origin` grant in force names when `origin` is set |
| `GET {ext}/admin/retention/policy` | — | **200**: the whole retention register, each period with its `category` and `origin` (`null` for every object of the kind, or every origin) |
| `PUT {ext}/admin/retention/anchor` | `{"ehr_id": "…", "jurisdiction": "…", "anchored_at": "…"?, "hold_at": "…"?, "hold_ground": "…"?}` | **204**: the EHR's anchor and any whole-record hold |
| `GET {ext}/admin/retention/anchor` | `?ehr_id=…` | **200**: `{"anchor": {"jurisdiction": …, "anchored_at": …, "hold_at": …, "hold_ground": …}}`, or `{"anchor": null}` while none is recorded |
| `POST {ext}/admin/retention/hold` | `{"vo_id": "…", "held": true}` | **204**: the per-object exemption is placed or released. `document-moved` as for a restriction |
| `GET {ext}/admin/retention/hold` | `?ehr_id=…` | **200**: `{"holds": [{"vo_id": …, "held_at": …}]}`, the EHR's held objects, newest hold first |
| `GET {ext}/admin/retention/due` | `?limit=100` | **200**: what has run out, oldest first, per period and category, with the due and held object counts |
| `POST {ext}/admin/access-delay` | `{"ehr_id": "…", "vo_id": "…", "until": "…"?, "note": "…"}` | **204**: the composition is withheld from the person under EHDS Art. 3(3), for the reason `note` states, until `until` (an RFC 3339 instant) or for the access-delay register's `max_delay`, which counts from the first hold of its latest version; **400** without a reason, once that limit has passed, and while the [access-delay register](installation/config-auth.md#the-access-delay-register) is off. `document-moved` as for a restriction, and the copy is held until the same time |
| `GET {ext}/admin/access-delay` | `?ehr_id=…` | **200**: the access-delay register, newest hold first, each with its `basis` (`category` or `professional`), its end and its release |
| `POST {ext}/admin/access-delay/release` | `{"ehr_id": "…", "vo_id": "…"}` | **204**: every hold of the composition still in force is released, and the person reads it |
| `POST {ext}/ehr/{ehr_id}/versioned_composition/{versioned_object_uid}/access-delay/release` | none | **204**: the treating professional's release from the clinical surface, with the checks of a write to that EHR; **403** to a request that may be the person's |
| `POST {ext}/admin/ehr-access` | `{"ehr_id": "…", "preceding_version_uid": "…", "settings": {…} or null}` | **200** `{"ehr_id", "version_uid"}`: the `EHR_ACCESS` settings are committed on the person's instruction as a new version over `preceding_version_uid`; they hold the EHDS Art. 8 restriction and the Art. 10 opt-out as `restriction` and `opt_out` directives ([Security](access-control.md#restriction-of-access-by-health-professionals-ehds-art-8)); **400** for settings that do not parse; **422** for settings that break an invariant of the draft model, a restricted object id that names no versioned object, or an `opt_out` directive while `[authz.grants] allowed` does not allow `access_service`; **412** when `preceding_version_uid` is not the current version |
| `GET {ext}/admin/ehr-access` | `?ehr_id=…` | **200** `{"ehr_id", "versions": [{"version_uid", "settings"}]}`: every `EHR_ACCESS` version, newest first, so the person's lifted restrictions and reversed opt-outs stay readable |

**A restriction of a patient whose documents can stand in another record.** After two
patients were held for one person, nobody may know yet whose a record is. While it opens
for neither, a restriction of either one's whole record holds for it too. While it stays
with one of them, it stays open for that patient's care, and documents of the restricted
one can stand in it until a steward answers:
[a restriction and a record in doubt](installation/config-integrations.md#a-restriction-and-a-record-in-doubt).

Two acts on the same data are commands: `ferroehr ehr-access repair` gives an EHR
held closed by settings that do not parse new ones
([Security](access-control.md#per-ehr-access-control-ehr_access)), and `ferroehr
access-log erase` replaces an entry by its tombstone
([Retention, and who chooses it](ehds-logging.md#retention-and-who-chooses-it)).

A body of the wrong shape or a malformed id is **400**, an id that names nothing
is **404**, and a body without `Content-Type: application/json` is **415**, in
each case before anything is recorded. Setting or lifting a mark is an access
record of its own, and so is each read of one.

A `category` is named as the [audit category register](installation/config-audit.md#the-audit-category-register) names it (a priority category by
its code, `Patient-Summaries`, `Electronic-Prescriptions`,
`Electronic-Dispensations`, `Medical-Imaging`, `Laboratory-Reports` or
`Discharge-Reports`, or as `<system>|<code>`; a declared national category as
its `<system>|<code>`; or `none`; an unknown one is **400**) and stored as its
`<system>|<code>` token, which serves EHDS
Annex II 3.4: retention periods that take the categories of the data into
account. The server mirrors the map into the register at every boot and with
every write of the audit category register. A period
keyed on a category lists the objects the map places in it; an object the map
cannot classify is listed under the longest period configured for its kind,
and a category row with no object is left out of `due`. A period with no
category lists every object of its kind, as before.

Restricting a record changes what every other route answers: reads of a
restricted object become **403**, it leaves AQL results at every scope, exports
skip it and the event stream withholds it, and writes to it are refused. On a
write the restriction is the LAST gate: content validation answers **422** and
the preconditions that run before the commit transaction, a non-modifiable EHR
or a second directory, answer **409**, while the mark is read inside the
transaction. A malformed write to a restricted object therefore answers 422
rather than 403. Both refuse the write and neither changes what is stored, so
read the register itself to learn whether a restriction is in force. What
each mark means, which provision it serves and what the deploying organisation
still has to decide are on [Retention, restriction and
objection](compliance/retention.md).

An access restriction is not a restriction of processing: it limits what a
health professional reaches and nothing else, and it is invisible to them. What
it changes is on [restriction of access by health
professionals](access-control.md#restriction-of-access-by-health-professionals-ehds-art-8).

An access delay is the opposite direction: it withholds a composition from
the person, never from a professional. What it changes is on [delayed access
by the person](access-control.md#delayed-access-by-the-person-ehds-art-33).

## Re-keying a professional's binding key

A `PERSON`'s binding key, the login identifier it is bound to, is immutable
on every ordinary write (RFC 7643 §2.2). `ferroehr party-binding rekey`
is the one change. No openEHR specification
governs it; it is our own design. It reads the change as JSON from the file
`--input` names or from standard input, so that no key stands on a command line:

```bash
ferroehr party-binding rekey --operator j.doe --input - <<'JSON'
{"party_id": "0d6c…", "issuer": "https://login.example/tenant", "id": "5b0f…"}
JSON
```

The `PERSON` gets a new version carrying the new key, the old key stops
binding in the same commit, and one access record names the `PERSON`, the issuer
and the operator. A key can be a person's number, so neither key is in the record,
in a log or in what the command prints: the versions of the `PERSON` hold both.
The command is refused when the `PERSON` carries no key of that issuer, when the new
key is already bound to another party, and for an unknown or
deleted `PERSON`. The [party mapping](installation/config-authz.md#the-party-mapping)
says which parties are protected.

## The EHR existence check

Every route that names an EHR answers **404** for an unknown EHR and for one
the caller may not read alike (EHDS Art. 8), so a system that keeps data it
derived per EHR cannot tell a deletion from a restriction there. Your privacy
function asks here instead:

```text
GET {ext}/admin/ehr-existence?ehr_id=<uuid>&ehr_id=<uuid>
```

The parameter is repeated once per id, 1 to 100 ids. The answer holds one
entry per id, in the order asked:

```json
{ "ehrs": [
  { "ehr_id": "7d44b88c-4199-4bad-97dc-d78268e01398", "status": "exists" },
  { "ehr_id": "0196f1f4-8c3a-7d2e-9b1a-3c5d7e9f1a2b", "status": "deleted",
    "deleted_at": "2026-12-01T09:15:00.123456Z",
    "audit_reference": "0196f1f4-8c3b-7a10-8f2e-4d6c8b0a2e4f" },
  { "ehr_id": "3fa85f64-5717-4562-b3fc-2c963f66afa6", "status": "unknown" }
] }
```

- **`exists`:** the server holds the EHR, whatever its access settings. A
  restricted EHR is `exists`, and no answer names a restriction.
- **`deleted`:** a physical delete removed it. `deleted_at` is the instant,
  and `audit_reference` the request id the deletion's access records carry,
  absent for a delete run outside a request.
- **`unknown`:** the server holds no EHR and no deletion of that id.

No answer carries record content, and the check reads no access directive.
It needs the `__ferroehr.ehr_existence` scope, which the product scope does
not reach, and with `[authz.rbac]` on the admin role. Grant the scope only to
the controller's privacy function. Every call is one access record. A
malformed id, no id or more than 100 answer **400**.

## Other routes under `{base}/admin`

The outbox feed and the existence check share the `/admin` path prefix but
**not** the `api.admin` switch. The feed answers for the readers the
`read_change_feed` grants in force name, and **404** for any other name,
whatever `api.admin` says:

| Routes | Gate | Documented in |
|---|---|---|
| `{base}/admin/outbox/{reader}`, `{base}/admin/outbox/{reader}/ack` | the `__ferroehr.outbox` scope and the caller's own `read_change_feed` grant naming the reader | [Change events (outbox feed)](beyond-core/outbox-feed.md) |
| `{ext}/admin/ehr-existence` | the `__ferroehr.ehr_existence` scope | [The EHR existence check](#the-ehr-existence-check) |

An unauthenticated caller is **401**, and a caller without the scope or the
grant **403**.

For everything else an operator needs (migrations, health probes, the
management surface, observability and upgrades) see
[Operations](operations.md).
