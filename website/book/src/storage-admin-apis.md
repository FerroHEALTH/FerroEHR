# Storage integrity, dump and load

The commands that check and repair stored content and that dump and load a
repository, and the routes that export and import EHR Extracts. The admin routes
are on [Admin & messaging APIs](operations-admin-apis.md).

<!-- toc -->

Whoever runs the server runs these commands on a machine that holds its
configuration, with the same configuration file and environment as the server.
Each takes `--operator NAME`, whom the audit record names beside the
operating-system account, and each works beside a running server. Every option is
in the [command reference](reference/cli.md). In a container the binary is
`/usr/local/bin/ferroehr`:

```bash
docker compose exec ferroehr /usr/local/bin/ferroehr integrity verify --operator j.doe
```

## Storage integrity

Two commands check the stored data against itself and repair what they
find. FerroEHR stores every version's content twice: once as the
materialized document a point read serves, and once as the decomposed rows the
AQL engine queries. A commit writes both in the same transaction, so they
always agree; anything that changes one of them behind the server's back
breaks that agreement.

```bash
ferroehr integrity verify --operator j.doe
```

The sweep covers **both pseudonymisation domains**, clinical and demographic,
in one pass, and every finding names the domain it came from. It re-derives
every stored version from its decomposed rows and compares the result with the
stored document, then decomposes that document again and compares the rows it
would write, which is what catches rows an older release left in a shape this
one no longer produces. It reads the archived tier as well and takes
no lock, so it is safe to run beside a live server. It is also a full scan of
what it covers, so schedule it for a quiet hour.

Four options narrow the scan, and they compose. Both commands take the same set:

| Option | Effect |
|---|---|
| `--ehr-id` | cover only versions belonging to that EHR |
| `--vo-id` | cover only versions of that versioned object |
| `--sys-version` | cover only that version of it; the number is per object, so it needs `--vo-id` |
| `--committed-since` | cover only versions whose validity begins at or after that RFC 3339 instant |

Use them. Verifying one record after a support incident, or everything written
since a known point, costs a fraction of a full repository scan.

The command prints each version whose two copies disagree as it finds it, one
JSON object a line, says on stderr how many versions it read, and exits non-zero
when one differs:

```json
{"domain":"clinical","vo_id":"8849182c-82ad-4088-a07f-48ead4180515","sys_version":2,"kind":"COMPOSITION","defect":"content_differs"}
```

`domain` is `clinical` or `demographic`, naming the schema the damaged version
lives in.

`defect` is one of six values:

- `content_differs`: both copies exist and hold different content.
- `nodes_missing`: the version has a stored document but no decomposed rows.
- `nodes_unreadable`: the decomposed rows exist but no longer form one tree.
- `unexpected_nodes`: the version is a logical delete, which stores no
  document, yet decomposed rows exist for it.
- `stale_decomposition`: the rows hold exactly the stored document, but not in
  the shape this version of the server decomposes it into. An older release
  wrote them. The content is intact and every read serves it correctly; what is
  stale is the index over it, so a query that depends on the current shape does
  not reach this version until the repair below rewrites its rows.
- `orphan_nodes`: decomposed rows exist that no stored version reads, because
  their version is gone or lives in the other storage tier. `kind` names the
  class of the rows' root. The sweep reports them once it has read every
  version of a domain, and a sweep scoped by `--committed-since` leaves them out,
  since rows without a version have no commit time.

Every mismatch is logged at `warn` level too. The log line and the output carry
identifiers only, never content.

> [!NOTE]
> This is the companion check to [digest signing](signing/digest.md). A stored
> digest covers the document a point read serves; it says nothing about the
> decomposed rows, which no read-path check recomputes. Together the two cover
> both copies.

### Repairing what the sweep found

The sweep is the diagnosis. `ferroehr integrity rebuild-nodes` is the
repair: it re-derives the decomposed rows of every damaged version from that
version's stored document, one transaction per version.

```bash
ferroehr integrity rebuild-nodes --operator j.doe --ehr-id "$EHR_ID"
```

It runs the same sweep first and writes only the versions that sweep reports
damaged, so a run over healthy data writes nothing at all. The scope
options are the same four, so a repair can be as narrow as one version:

```bash
ferroehr integrity rebuild-nodes --operator j.doe --vo-id "$VO_ID" --sys-version 2
```

Which copy wins is not a choice the command makes. The stored document is the
version's canonical serialized form, the bytes a point read serves and the
bytes a digest was taken over; the decomposed rows are an index derived from
it. So the repair only ever runs in that direction, and a version whose
**document** is the damaged copy is refused rather than having the damage
copied into the index.

Each version is repaired inside one transaction: the document is read under a
row lock, decomposed, the old rows deleted, the new set inserted, and the
version re-derived from what was just written and compared with the document
before the commit. Anything that fails rolls that transaction back, so the
version's rows are left exactly as they were. One refusal never stops the run
that found it.

An archived object is thawed for the repair and re-archived in the same
transaction, marker and all, because a write to a versioned object always
happens in the primary tier.

A logically deleted version stores no document, so it rebuilds to no rows,
which is the repair for `unexpected_nodes`. Rows reported `orphan_nodes` have no
document to rebuild from, so the rebuild deletes them.

The same command is the upgrade step after a release that changes how content is
decomposed. Rows written by the older release hold the right content, so
nothing is damaged, but they are the wrong shape for the new one and the sweep
reports them `stale_decomposition`. Rebuilding writes them again from the
stored document, which is all the upgrade is. Run it unscoped once and the next
sweep is clean:

```bash
ferroehr integrity rebuild-nodes --operator j.doe
```

The changelog names the affected object type at each such release.

```json
{
  "versions_checked": 128,
  "versions_damaged": 2,
  "versions_rebuilt": 1,
  "versions_refused": 1,
  "records": [
    {
      "domain": "clinical",
      "vo_id": "8849182c-82ad-4088-a07f-48ead4180515",
      "sys_version": 2,
      "kind": "COMPOSITION",
      "defect": "content_differs",
      "outcome": "rebuilt",
      "node_rows": 41
    },
    {
      "domain": "demographic",
      "vo_id": "1f0b7d64-6b2a-4a1f-9f0e-6b1d2a3c4d5e",
      "sys_version": 1,
      "kind": "PERSON",
      "defect": "content_differs",
      "outcome": "refused",
      "reason": "the stored body does not decompose: ..."
    }
  ],
  "truncated": false,
  "elapsed_ms": 812
}
```

`defect` is the sweep verdict that selected the version, from the six values
above. `outcome` is `rebuilt`, carrying the `node_rows` the version now has, or
`refused`, carrying the `reason`. `records` is capped at 1000 entries with
`truncated` saying whether the cap was reached; every record is logged at
`info` level with its identifiers whatever the cap does.

The command exits non-zero when `versions_refused` is above zero: a stored
document is itself damaged, and that is a restore-from-backup question rather
than a rebuild one.

## Dump and load

Two commands move the whole repository to and from an archive on the file system
of the machine they run on.

### `ferroehr dump`

Writes an archive of every EHR **and of every standalone demographic
container**: the parties and party relationships that live outside any EHR.

```bash
ferroehr dump /srv/ferroehr/dump-2026-12-23 --operator j.doe --compression zip
```

In a container, dump into a folder of the host that is mounted into the
container and that user 65532, whom the image runs as, may write. Anything
written elsewhere in the container is lost when the container is replaced.

| Option | Values | Default |
|---|---|---|
| `--logical-format` | `openehr_canonical_json` or `openehr_canonical_xml` | canonical JSON |
| `--compression` | `zip` or `7z` (omit for loose files) | uncompressed |
| `--segment-split-size` | segment size in kB (a positive integer) | `1024` |

`--logical-format` chooses how the clinical **content** is serialized, not how
the archive is packaged:

- `openehr_canonical_json` (the default) keeps each version's content inline
  in the segment files, exactly as this server stores it.
- `openehr_canonical_xml` writes each version to its own
  `versions/<version_uid>.xml` entry instead: a complete `ORIGINAL_VERSION`
  document under the openEHR-published `<version>` root, ready to hand to any
  tool that reads canonical openEHR XML.

The archive is a directory holding a `manifest.json`, one or more
`segment-NNNN.json` files, and a `blobs/` subdirectory for any externalized
multimedia. When the repository holds standalone demographic containers, the
archive additionally carries a `demographic-commons.json` (their shared
audits and contributions) and one or more `demographic-NNNN.json` segments,
one record per party or relationship, in the same version-record shape the
EHR segments use. With `--compression` set, those same entries are
packed into a single `archive.zip` or `archive.7z` inside the location
instead. The
archive's own bookkeeping (the manifest and the segment skeleton) stays JSON
in both logical formats, because openEHR publishes no XML document form for
it.

The archive holds patient data, so protect the location as you protect the
database.

**A dump takes along what binds a record.** The archive holds of each EHR its restrictions of
processing (GDPR Art. 18), the holds that keep a result from the person (EHDS Art. 3(3)), the
objection to research with the ground that overrides it (GDPR Art. 21(6)), what its retention
period runs from, and the holds from disposal, of the EHR and of each document. Those that were
lifted or released come along too. A load puts each in force again in the transaction that stores the
EHR, with its own id and times. An EHR of which one would not be in force is reported and not
stored. A party carries none of these marks. A restriction that a
record in doubt has because of [a patient it can be of](installation/config-integrations.md#a-restriction-and-a-record-in-doubt)
is loaded as one of the record itself, and stays until somebody lifts it. Neither the dump nor the
load names these records, so read `ferroehr pmir list` at the source before the dump. Once the
patient it followed has theirs lifted, or the index has said whose the record is, look at each in
the register (`GET {ext}/admin/restriction`) and lift by hand what should have ended.

The dump ends with how many EHRs are under a restriction, have a result held from the person, or
have an objection to research. Of a restricted record GDPR Art. 18(2) leaves only the storage, so
a dump you keep is allowed. Handing it to somebody else needs the consent of the person or another
ground of that article, and Art. 19 has you tell the recipient of the restriction.

When a [replay after a restore](database-operations.md#a-record-the-replay-holds) left erased
records to you, `dump` waits until each act is closed. A record you have not erased again by then is
in the archive under its restriction, and the dump says how many there are. Erase them, remove the
archive, and dump again.

6.0.0-rc15 to rc21 know no marks and refuse an archive of this version as damaged: the message
names the missing field `segments`. Load it with this version or a later one.

The location must not hold an archive yet: a dump never writes over one, and a
second dump into a location is refused while the first runs. The
command gives the archive its name (`manifest.json`, `archive.zip` or
`archive.7z`) as its last step, so a dump that was cut off leaves nothing a
load would open. Clear such a location, or dump into it again.

A dump and a load run for as long as they need and say on stderr every ten
seconds how far they are. A dump holds one EHR and one segment in memory at a
time, whatever the number of
EHRs. A load that stopped keeps the EHRs it had finished; run it again, and it
reports those as present and loads the rest. Each EHR has its entry in the access
log as soon as it is written or stored, under the operator.

**A dump of a repository in use is not one moment of it.** Each EHR, and each
party, is read as it stands at one instant, so every version has its
contribution and its audit. The next one is read a little later. The archive's
`manifest.json` says between which two moments that was, `read_from` and
`read_until`, by the clock of the database. A record can therefore name a party
that was changed or removed in between, and an EHR created after the dump
passed its place is not in the archive. Neither is a restriction, a hold or an objection
that was set after its EHR was read: set it in the other repository too.
A load reports each record that names a party nobody holds. The archive also
holds no access log, no templates and no stored queries. Use it to move clinical
content. **It is no replacement for a backup of the
database**: to restore a server as it was, use [PostgreSQL's own backup with
point-in-time recovery](database-operations.md#backup-and-point-in-time-recovery).

#### A dump of everything as of one moment

Dump a restored copy, which nobody writes to:

1. Restore the database [to the moment you want](database-operations.md#backup-and-point-in-time-recovery)
   on a host of its own. A moment in the past brings back every record that was
   erased after it, in the copy and in the archive.
2. Start a server on the copy with the configuration of the server in use,
   changed as the table says. Do this before the first start: a copy holds the
   audit messages that still waited for delivery, and a server with these
   sections sends them a second time.
3. Run the dump there, and keep a note of it with the server in use. The copy
   records each read in its own access log, which goes when the copy goes.
4. Delete the copy with `dropdb`, and its files, once the archive is written.
   Until then it holds the clinical records and the identities together, so
   protect it as you protect both.

| Setting | On the copy | Why |
|---|---|---|
| `[audit.syslog]`, `[audit.fhir_feed]` | absent | They deliver the waiting audit messages again. |
| `[audit.access_log]` `publish_directory`, `witness` | absent | The copy's log goes its own way from the restored moment, and its checkpoints contradict the ones already published. |
| `[pix]` | absent | It subscribes to the Patient Identity Registry in the name of the server in use. |
| `[usage_report]` `enabled` | `false` | The copy reports as the same installation. |
| `[audit]` `enabled` | unchanged | The copy still records who read what. |

> [!WARNING]
> With `[record.multimedia]` enabled, the copy reads its blobs from the store
> the server in use writes to. Never run `ferroehr db sweep-blobs`,
> `ferroehr decommission` or a deletion on the copy: each deletes blobs the
> server in use still needs. Give the copy credentials that can only read the
> store.

### `ferroehr load`

Populates the repository from an archive. It takes the location and nothing
else: the container (loose files, a single `archive.zip`, or a single
`archive.7z`) is detected from what the location holds, and the logical format
is read from the archive's own manifest, so a load never has to be told how
the dump was written.

```bash
ferroehr load /srv/ferroehr/dump-2026-12-23 --operator j.doe
```

**A damaged archive is refused whole.** A mangled or truncated container,
manifest, segment or blob entry, a record that lost one of the members a
dump writes, a version that lost its content, or a manifest that names no known
format stops the load. The message names the entry, and nothing is loaded. So is
an archive with externalized multimedia this server has no store for. A second load of an archive is
refused while the first runs.

The repository being loaded into **need not be empty**. An EHR whose id is
already present is reported and skipped rather than failing the load, and so is a
standalone demographic container that already exists, under its own kind
(`PERSON`, `ORGANISATION`, `GROUP`, `AGENT`, `ROLE`, or `PARTY_RELATIONSHIP`) as
the `entity_type`. A single unreadable `versions/*.xml` entry belongs to one EHR,
so that EHR is reported and skipped whole while the rest loads. The command prints
the reports as a JSON array and exits non-zero when an entity did not load for another reason than its erasure here; an
empty array means that everything loaded:

```json
[ { "entity_type": "EHR",
    "entity_id": "7d44b88c-4199-4bad-97dc-d78268e01398",
    "dump_status": false,
    "error": "an EHR with this id already exists" } ]
```

**An archive that does not know the marks is refused.** An archive of 6.0.0-rc21 or an earlier
candidate does not say which EHRs are under a restriction, a hold or an objection. Dump the source
again with this version. When the source is gone, load the archive with `--marks-unknown`. Do it
while nobody can reach the server, since each EHR is open to every reader the moment it is stored.
Ask whoever ran the source which records were bound, and set the marks again before you let anybody
in. The command ends with how many EHRs it stored so. Which ones, the access log says, also when the
load stopped before its end or ran more than once:

```bash
curl -u admin "https://cdr.example.org/ferroehr/rest/fhir/r4/AuditEvent?entity.identifier=loaded-with-unknown-marks:ehr-wide"
```

The access settings of a record, an opt-out among them, are a version of it and are in every archive.

**A load mends nothing on an EHR that is there.** It leaves the EHR as it is and sets no mark on it.
The report names each mark that the archive has and this EHR lacks. Set those by hand
([restriction, objection and retention](compliance/retention.md),
[delay of access](access-control.md#delayed-access-by-the-person-ehds-art-33)), or load the archive
into an empty repository.

An archive of a newer version than the server knows is refused too.

**What was erased here stays erased.** A dump made before an erasure still holds the
erased record. The load leaves out every EHR, party and relationship that was
physically deleted from this repository, with its images. It lists each one in the
reports with the date, says at the end how many there were, and does not count them
as failures. To load one on purpose, name it. The access log then says that an erased
record was loaded:

```bash
ferroehr load /srv/ferroehr/dump-2026-12-23 --operator j.doe \
  --bring-back 7d44b88c-4199-4bad-97dc-d78268e01398
```

Repeat `--bring-back` for each id. An id that the archive does not hold, or that was not
erased here, is named at the end and the command exits non-zero. A party and each of its relationships have an id of
their own.

A document whose content was erased with the EHR it had been moved to stays out as well. Its
first EHR is loaded with the document as a deleted one, and the reports list it as a
`document`. `--bring-back` with the id of that EHR does not reach the document, and its own id
loads nothing: it was about another person. If the content cannot be left out, that one record is
not loaded, its report names the EHR and the document, and the load goes on.

> [!WARNING]
> The server knows by its id what was erased **here**. It cannot know that a dump of
> another repository holds a person who was erased here under another id, or one who
> was erased only there. A dump also keeps what you erase later, so delete the dumps
> you no longer need, and ask what was erased at the source before you load one
> (GDPR Art. 17).

A party that FerroEHR 6.0.0-rc20 or an earlier candidate erased is known when a journal of withdrawals
was kept or the notice of its erasure is still in the change feed. For any other one,
look into the access log before you load an older dump.

An EHR that comes back with `--bring-back` takes an EHR Extract as any other, when it was
created before its erasure. One created later takes none: `POST {ext}/message/import/{ehr_id}`
answers **409**. That is so for an EHR that was erased here, imported at another server after
that, and loaded from an archive of that server, and for one that an earlier release
candidate brought back by an import.

An entry with `"dump_status": true` is a remark on a record that did load. Its
`error` says what to look at:

- **A party nobody holds:** the record refers to a party that neither the archive
  nor this repository holds, as one that was removed while the dump ran. A
  reference into another namespace than `[authz.party_binding] namespace` names a
  party of another system and is not reported.
- **A code in the access settings:** they name a care role or an organisation type
  outside the value set the access policy binds, or one that could not be checked.
  The settings are restored as the archive holds them, and a directive naming such
  a code may match nobody. Codes in care relationships and representations are
  restored without a remark.

A dump and a load reproduce every version of every record and what binds it, whichever format
and container you choose. One thing stays behind: that a merge of two patients was undone, and which
documents wait for a decision after it ([#8843](https://github.com/FerroHEALTH/FerroEHR/issues/8843)).
Look at those before you dump.

> [!NOTE]
> The openEHR *service model* defines the archive, dump and load operations, and
> the released REST API surfaces no endpoint for them. The commands, the archive's
> layout and the restore from archival storage are our own design and gate no
> openEHR conformance claim; see [Conformance](conformance.md).

## EHR Extract export and import

Four routes under `{ext}/message` that move whole records between systems.
Unlike the admin routes, these are **not** admin-gated; see
[the gate table](operations-admin-apis.md#where-these-routes-live-and-what-gates-them).

- `GET {ext}/message/export/{ehr_id}`: export one whole EHR. **200** with one
  `EXTRACT` whose one entity chapter, keyed by the EHR id, carries every
  versioned object of the EHR, latest versions only. **400** if `ehr_id` is not a well-formed
  identifier, which is refused before any lookup; **404** if the EHR does not
  exist; **406** if `Accept` cannot be satisfied (the extract is JSON
  only).
- `POST {ext}/message/export` with an `EXTRACT_SPEC` body: export by
  specification. **200** with one `EXTRACT` holding an entity chapter per
  manifest entity, in manifest order, and one demographics chapter for the
  parties the content references. The manifest must name at least one entity, and each entity must
  name its record by `ehr_id` or `subject_id`, otherwise **400**; an
  identifier that names nothing is **404**. A `subject_id` carries no
  namespace, so one that two namespaces issued names two patients: that is
  **400**, and the entity has to name its `ehr_id`. `extract_type` must be one of the
  extract-content-type codes the openEHR Reference Model names
  (`openehr-ehr`, `openehr-demographic`, `openehr-synchronisation`,
  `openehr-generic`, `generic-emr`) or the catch-all `other`; anything else
  is **400**, as is a selection this service does not support (a criterion that is
  not AQL, an unsupported commit-time interval). To export the whole record, leave
  `item_list` and `criteria` out: an empty list is **400**, since it names nothing. This route is classified as
  a **read**: it selects over held versions and commits nothing, exactly like
  the ad-hoc AQL `POST`.
- Both exports put the parties the content references in the demographics chapter
  for a caller who may read the DEMOGRAPHIC API. Any other caller gets a content
  item with `is_masked` true and the `uid` of the party in its place, whether this
  server holds the party or not. RM EHR Extract has that attribute for content left
  out "due to insufficient access rights of requestor". A person who exports their own
  record gets their own `PERSON`. A party that only an administrator reads
  ([policy parties](operational-policy.md)) is masked for everybody else.
- `POST {ext}/message/import` with an `EXTRACT` body: clone a whole EHR. The
  body is the `EXTRACT` an export answers, unchanged; an extract carrying
  more than one entity chapter is **400**, since a clone lands in one EHR. Add
  `?ehr_id=<uuid>` to fix the identifier the clone lands under; leave it off
  and the source identifier the extract carries is re-used. **201** with
  `{"uid": "<ehr_id>"}`, so a caller that supplied no id still learns what was
  created. The extract must carry an `EHR_STATUS` (**400**), and the target
  must not already exist: **409**, which also covers an imported `EHR_STATUS`
  naming a subject another EHR already holds. The id of an EHR that was physically
  deleted here is refused with the same **409**, whether the extract or `ehr_id` names
  it: see [an erased EHR and its extract](#an-erased-ehr-and-its-extract).
  An extract that carries a party that was physically deleted here is refused with
  **409** too, also into an existing EHR: see
  [an erased party in an extract](#an-erased-party-in-an-extract).
- `POST {ext}/message/import/{ehr_id}` with an `EXTRACT` body: add the
  extract's content to an **existing** EHR as new versions. **204**. **404**
  if the EHR does not exist; **403** if the EHR holds a marking or exclusions
  of the controller, the extract changes them or the subject and the caller
  does not hold `admin_role`, or if the extract changes any other `EHR_ACCESS`
  setting and the caller may not write the settings, or if the token's scopes do not
  cover [what the extract does to the EHR](smart-app-launch.md#what-each-route-requires);
  **409** if the EHR already holds an `EHR_STATUS`
  or `EHR_ACCESS` under a different object id, or the imported status names
  another EHR's subject; **422** if a version in the extract is semantically
  invalid (template, RM-invariant or terminology validation).

An extract that carries parties is imported for a caller who may write
the DEMOGRAPHIC API alone; any other gets a **403**. Each party this server does not
hold is then judged as its own route judges it, every version of it. One that the caller
could not commit there, such as a `PERSON` with a login key or a `ROLE` that grants an
operation, refuses the whole import. Nearly every record written by professionals who log
in names such a `PERSON`, as its composer. An administrator who holds the import grant
imports it, an export by a client without `access_demographic` masks the parties so the
import carries none, and [`ferroehr load`](#ferroehr-load) stores an archive of the
source, its parties with their ids and its EHRs. An import leaves a party that is held as
it is.

An import into an existing EHR meets what a commit of the same content into that EHR
meets, for each version it brings. It is refused whole with **403** when the EHR or the
object is under a [restriction of processing](compliance/retention.md#restriction-of-processing),
or when the settings of the EHR or a [rule of the access policy](access-policy.md#controller-rules)
refuse the caller, with **404** for a version of an object the caller may not see, and
with **409** when `is_modifiable` is false and the extract writes content without an
`EHR_STATUS` that makes the EHR modifiable again. A clone makes its own
EHR, which has no mark and no settings yet, and is judged by none of these.

All four accept either `application/json` or `application/xml` bodies; any
other `Content-Type` is **415**.

> [!NOTE]
> The whole `{ext}/message` group is a FerroEHR extension: the openEHR service
> model defines a Message component, but the released REST API publishes no
> message or extract endpoint at all. These URLs are our own and gate no
> openEHR conformance claim; see [Conformance](conformance.md). For the
> workflow-level view (what an extract is good for and how to drive an
> import) see [EHR Extract & messaging](beyond-core/messaging.md).

### An erased EHR and its extract

An extract does not bring back an EHR that was
[physically deleted](operations-admin-apis.md) here. `POST {ext}/message/import`
answers **409** for its id. `PUT /ehr/{ehr_id}` may use the id again, as ITS-REST
has it, and `POST {ext}/message/import/{ehr_id}` then answers **409** for that new EHR.
Under another `ehr_id` the extract is refused too. The server reads whose it is from its manifest
(`EXTRACT_ENTITY_MANIFEST.ehr_id`, which may be left out) and from the `owner_id` of each versioned
object, which is mandatory. Where the two name different EHRs, the answer is **400** and says
what each names. An extract of a system whose EHR ids are no UUIDs names no EHR of this server
and is judged by the ids of its objects alone.

**A person who was erased and comes back to care gets a new record under a new id.** Create the
EHR as for any new patient and write in it what is recorded from then on. Nothing of the erased
record is needed for that, and its extracts stay refused.

A document is refused the same way when its content was erased with the EHR it had been
[moved to](operations-admin-apis.md#physical-deletion). The answer is **409** and nothing of the extract is
stored. Take that document out of the extract and send it again.

The answer is the one an extract of an EHR that is here gets, text included, because who was
erased is for the controller alone. A caller whose scope does not cover the change gets the same **403**
for both. The server's log and an access record `erased-ehr-id` or
`erased-document-id` say it, and an
administrator can ask the [existence check](operations-admin-apis.md#the-ehr-existence-check).
No openEHR specification governs an import after a physical deletion: this is our own
design. It holds for a deleted test record as well, and for a record that moved to
another system and is to come back.

### An erased party in an extract

An extract does not bring back a party that was physically deleted here either. An import
of a new EHR and one into an existing EHR answer **409**, name each such party and store
nothing. Take those parties out of the extract and send it again. The
rest is then judged as any other extract: settings in its `EHR_ACCESS` that name such a
party still refuse it.

This `409` has no other cause, so a caller who may import parties and sends the record of
one learns that it was erased here. The server's log and an access record
`erased-party-id` for each party say so too. To load a party on purpose, use an archive
and [`--bring-back`](#ferroehr-load).
