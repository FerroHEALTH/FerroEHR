# Resource walkthroughs

This chapter walks through the core openEHR resources (**EHR**, **EHR_STATUS**,
**COMPOSITION**, **DIRECTORY**, **CONTRIBUTION** and **ITEM_TAG**) with real
`curl` examples you can adapt. For each resource it shows the operations, the
headers they need, and the status codes they return. Paths are relative to the
base `/ferroehr/rest/openehr/v1` (see [Using the API](index.md)); examples use
Basic auth (`-u ferroehr:ferroehr`) and JSON. Content negotiation, the `Prefer`
header, and `ETag`/`If-Match` versioning are cross-cutting and get their own
chapter, [Content negotiation & errors](content-negotiation.md); this chapter
uses them in context.

**Datetime parameters.** Several operations below take a point in time
(`version_at_time`, the CONTRIBUTION `time_range` bounds). Write it in the
_extended_ ISO 8601 form: `YYYY-MM-DDThh:mm:ss.sss[Z|±hh:mm]`, e.g.
`2016-06-23T13:42:16.117+02:00`. The timezone is optional: leave it off
(`2016-06-23T13:42:16`) and the value is read in the **server's** local
timezone, so supply `Z` or an explicit offset whenever the client's timezone may
differ from the server's. The time itself is required: a bare date
(`2016-06-23`), the compact "basic" ISO form (`20160623T134216Z`), a
zone-annotated form (`2016-06-23T13:42:16[Europe/Amsterdam]`), and anything
unparseable all return **400 Bad Request**.

<!-- toc -->

## EHR

An **EHR** is the top-level container for one subject's health record.

### Create an EHR

```shell
curl -u ferroehr:ferroehr -X POST -i \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr
```

`POST /ehr`: the body is optional; you may supply an `EHR_STATUS` to set the
subject and flags at creation. Returns **201 Created** with the new EHR id in
`ETag` and a `Location` header. With `Prefer: return=representation` the body is
the full `EHR`; otherwise it is empty. Supplying an `EHR_STATUS` whose subject
already has an EHR returns **409 Conflict**.

With no body the server mints the spec's default `EHR_STATUS`
(`is_queryable: true`, `is_modifiable: true`, a `PARTY_SELF` subject, and an
`archetype_details` block naming `openEHR-EHR-EHR_STATUS.generic.v1`). A
supplied `EHR_STATUS` must be a complete, RM-valid instance, unless its
lifecycle state is a draft's ([below](#ehr_status)): `EHR_STATUS` is
always an archetype root, so `archetype_details` (with its `archetype_id`) is
mandatory, and a body without it is refused with **422** naming the violated
invariant. Some servers accept such a partial status and fill the gap
silently; FerroEHR validates the supplied resource exactly as the Reference
Model defines it, so either send the complete status or omit the body and let
the server mint the default.

To create with a specific id, use `PUT /ehr/{ehr_id}` (also 201; 409 if that id
is already used).

Once the deployment declares `[privacy] subject_namespaces`, a supplied
`EHR_STATUS.subject.external_ref` must name one of those namespaces and carry a
UUID; anything else is a **422** naming the RM path and never echoing the value.
Left undeclared, that rule is out of force and whatever you send is stored. See
[Privacy & data minimisation](../installation/config-privacy.md).

### Retrieve an EHR

```shell
curl -u ferroehr:ferroehr \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID
```

`GET /ehr/{ehr_id}` returns **200** with the `EHR`, or **404** if unknown. You
can also look one up by subject: `GET /ehr?subject_id=…&subject_namespace=…`
(both parameters required). A look-up by subject is judged like a read of the
record: a caller the record is refused gets **403** with the `refusal` code, and
no id of the record ([What a refused caller
sees](../access-control.md)).

The `EHR` root object is not itself versioned, so its reads carry a weak `ETag`
built from `EHR.ehr_id.value` but no `Last-Modified`.

## EHR_STATUS

**EHR_STATUS** holds the record's metadata: the link to the subject, and the
`is_queryable` / `is_modifiable` flags. It is itself versioned.

Setting `is_modifiable` to `false` **deactivates** the EHR: any attempt to
create, update, or delete its content (a composition, the directory, or a
folder) is refused with **409 Conflict**, through *every* write path including a
CONTRIBUTION commit. The EHR_STATUS itself stays writable (so you can set the
flag back to `true` to reactivate), and reads and queries are unaffected.

A status committed as `553|incomplete|` or `801|abandoned|` may leave out either
flag and the `subject`. The EHR then keeps what it has, so a draft never opens an
EHR that was closed, and the patient's record is still found by its subject. AQL
finds it by `e/ehr_status/subject/external_ref/id/value` too, while the draft itself
shows no subject. A `subject` sent without an `external_ref` does end the
reference. A new EHR starts with both flags `true` and no subject.

### Read the current status

```shell
curl -u ferroehr:ferroehr \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/ehr_status
```

`GET /ehr/{ehr_id}/ehr_status` returns the current `EHR_STATUS`, its version id
in `ETag`. Add `?version_at_time=<ISO 8601>` to read it as of a point in time.
`GET …/ehr_status/{version_uid}` reads a specific version.

### Update the status

Updates require the current version id in an `If-Match` header (optimistic
concurrency):

```shell
curl -u ferroehr:ferroehr -X PUT \
  -H 'Content-Type: application/json' \
  -H 'If-Match: "<current-version-uid>"' \
  -H 'Prefer: return=representation' \
  --data-binary @ehr-status.json \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/ehr_status
```

`PUT /ehr/{ehr_id}/ehr_status` returns **200** (with representation) or **204**
(minimal), plus the new `ETag`. A stale or wrong `If-Match` returns **412
Precondition Failed** with the current version id in `ETag`.

### Whom the record is about

`EHR_STATUS` names the subject by a reference, an id in a namespace, and holds no
name. When the reference is one of a `PERSON` of this server, AQL answers that
`PERSON`. The reference is the `PERSON`'s own id, or an identifier the `PERSON`
carries, whose `issuer` is the namespace:

```sql
SELECT p FROM PERSON p WHERE p/uid/value LIKE $person
SELECT p FROM PERSON p
WHERE p/details/items/value/id = $subject_id
  AND p/details/items/value/issuer = $subject_namespace
```

`$person` is the id followed by `::*`.

Always compare the issuer. Hospital number 1234567 of one issuer and
1234567 of another are two persons, and a query on the number alone shows the name of
the wrong one. The two conditions of the query can also be met by two identifiers of one
person, so check in the answer that one identifier holds both. If two persons are
left, the reference tells neither: show no name.

The names are in `PERSON.identities`, and the archetype of the `PERSON` says where a
date of birth and a sex are. A person can hold several names, each with its
purpose: show the legal one, or say that there are several.

### What holds of the whole record

The two answers that open a record, `GET /ehr/{ehr_id}` and `GET
/ehr/{ehr_id}/ehr_status`, tell in the header `ferroehr-notices` what an
application has to show on every page of it, each with since when:

```http
ferroehr-notices: archived=2026-12-20T08:30:00Z, undone-merge=2026-12-21T10:15:00Z
```

- `archived`: the EHR is [archived](../operations-admin-apis.md#archiving), whole or
  in part. A query leaves archived content out, so an empty answer does not mean
  an empty record.
- `undone-merge`: a merge of this patient with another person was undone, and
  nobody has decided yet whose the documents written meanwhile are. Tell a
  clinician who opens the record: "This record was joined with another patient's for
  a while. Documents from that time may belong to someone else. Check them with
  the patient before you rely on them."
- `record-in-doubt`, a date: some documents here can be another patient's, and documents of
  this patient can be missing. One of the two can hold alone. There are three causes, and the
  header does not say which:
  - This patient and another one were held for one person, and nobody knows yet whose the
    documents of that time are. The date is the day the question was asked, or was settled
    for good without an answer. The documents are older than that.
  - The patient index states one number for this patient and another one, and the number
    opens the record of one of the two. The date is the day FerroEHR learnt it. **New
    documents are the likelier ones to be in the wrong record**, since whoever looks up
    either patient by that number gets the same record, until the index is corrected.
  - The patient index holds this patient and another one for one person, or states a second
    pseudonym for this patient, and [an administrator has to approve it](../installation/config-integrations.md#a-patient-with-a-sign-in-or-a-representative)
    first. The date is the day that began. The documents here are this patient's. **Documents
    of the same person can stand in another record**, which the number this one was found by
    does not find.

  Tell a clinician who opens the record: "Documents of this patient can be missing here, and
  some documents here, new ones as well as older ones, can be another patient's."
  `GET /ehr?subject_id=…` tells it too when it answers `404` because the patient has no
  other record yet. Whoever may read the record is told, a caller in an emergency too.

  What to do: keep to an allergy or a medicine recorded here until it is checked, and ask who
  administers the patient index for the other record. Tell a patient in a portal: "Some of your
  documents may be missing here. Ask your care provider."

**A query tells it too when the request names the one EHR**: send its id as the parameter `ehr_id`
or in the header `openehr-ehr-id`, beside the query.

```http
GET /query/aql?q=SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c&ehr_id=7d44b88c-4199-4bad-97dc-d78268e01398
```

The answer carries the same `ferroehr-notices`, with no row too. A query that names its EHR only in
the AQL text (`EHR e[ehr_id/value=$ehr_id]`), one over several EHRs, and one over the access log
carry none.

**A token whose `composition-` scopes cover only some templates hears it from the query alone**:
`GET /ehr/{ehr_id}` answers it `403`. The query shows it documents of that record, which can be
another patient's. A token that may read no template is refused the query as well, and is told
nothing.

The header is absent when none holds. Whoever may read the answer gets it, and it
names nobody. An application in a browser on another origin sees it only when `expose_headers` of
[`[api.cors]`](../installation/config-server.md) lists `ferroehr-notices`.

The record nobody can place either stays with the patient who has it, or opens by neither
one's number until the patient index says whose it is. The one that stays takes new
documents, and the one that opens for nobody takes none: a `409` says so and why. A
document that stands in either can be changed and deleted. The answer of each such write,
an import among them, has `record-in-doubt` too. The path, the body and the statuses are
those of ITS-REST; the header is our own design.

### The other records of a person

A person can have more than one EHR, as after a merge at the patient index. `GET
/ehr?subject_id=…&subject_namespace=…` answers the one EHR whose `EHR_STATUS` names
the reference, and names each other one the caller may read in a header:

```http
Link: </ferroehr/rest/openehr/v1/ehr/2f0a9f0e-6f0b-4b43-8a55-3c6b1c0f7d11>; rel="related"
```

A `403` and a `404` carry the header too, when the person has another EHR that the caller
may read. FerroEHR knows that two EHRs are of one person by the `PERSON` that
declares both references as its `record_subject`s, so a store without that
`PERSON` names none. ITS-REST has no text on this: it is our own design.

### Status version history

The `versioned_ehr_status` sub-resource exposes the full version history:

- `GET …/versioned_ehr_status`: the `VERSIONED_EHR_STATUS` object,
- `GET …/versioned_ehr_status/revision_history`: the revision history,
- `GET …/versioned_ehr_status/version` (optionally `?version_at_time=`) and
  `…/version/{version_uid}`: a specific version.

## EHR_ACCESS

**EHR_ACCESS** holds the record's access directives: who may reach which data,
for what, until when (the [access directives](../access-control.md#access-directives)
scheme). An EHR holds exactly one, versioned like `EHR_STATUS`. The openEHR
REST API defines no `EHR_ACCESS` endpoint, so FerroEHR reads it
through its own extension under the extensions root, with the paths,
`version_at_time` addressing, `ETag` and `Last-Modified` of
the `EHR_STATUS` operations:

```shell
curl -u ferroehr:ferroehr \
  http://localhost:8080/ferroehr/rest/extensions/v1/ehr/$EHR_ID/ehr_access
```

- `GET …/ehr_access` (optionally `?version_at_time=`): the `EHR_ACCESS` with its settings,
- `GET …/versioned_ehr_access/revision_history`: the revision history.

A CONTRIBUTION with one `EHR_ACCESS` version replaces it
(`POST /ehr/{ehr_id}/contribution`), its `preceding_version_uid` the current
version.

AQL reads every version with its settings and its commit audit:

```sql
SELECT v/uid/value, a/settings, v/commit_audit/change_type/defining_code/code_string, v/commit_audit/committer
FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS EHR_ACCESS a
ORDER BY v/commit_audit/time_committed DESC
```

AQL applies the access decision, so an EHR that a restriction hides from an
administrator answers no row. `GET /ferroehr/rest/extensions/v1/admin/ehr-access?ehr_id=…` reads the
versions of such an EHR
([the routes](../operations-admin-apis.md#legal-marks-restriction-objection-and-retention)).

The access evaluator judges these reads as it judges any read of the EHR, and
each writes an access-log entry. Only the administrator, the record's person
and the gate-keepers read the settings; to anyone else the EHR reads as one
without an `EHR_ACCESS` (`404`), so a restriction stays invisible. A read that
carries the settings is `application/json` only: canonical XML has no class
for them, so an XML `Accept` gets `406` and an XML body `415`. A new version
is written with a CONTRIBUTION, which meets this check: only
the administrator and the gate-keepers write the settings (`403` for anyone
else), a stale `preceding_version_uid` is `412`, and a directive
that names a party the demographic service does not hold is refused with
`422` naming the directive and the party.

## COMPOSITION

A **COMPOSITION** is a committed clinical document, validated against its
template.

### Create a composition

```shell
curl -u ferroehr:ferroehr \
  -H 'Content-Type: application/json' \
  -H 'Prefer: return=representation' \
  --data-binary @composition.json \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/composition
```

`POST /ehr/{ehr_id}/composition` returns **201 Created** with the version id in
`ETag`. A body that cannot be **constructed** as a COMPOSITION (malformed JSON,
an undeclared or repeated member, a missing mandatory attribute, an empty list
the model requires non-empty, a `_type` foreign to its slot) is **400 Bad
Request**: parsing is the shape check, so structural defects never reach
validation. A body that constructs but fails **semantic** validation (template
constraints, RM invariants, terminology bindings) returns **422 Unprocessable
Entity** with the errors; an unknown EHR, **404**.

#### Codes nobody could check

A template can constrain a code to a terminology by name. The name is compared
without its case and version, so `SNOMED-CT(2026-07-31)` is `SNOMED-CT`. openEHR
defines `local` and `openehr` itself, so a code of either where the template
names another terminology is a **422**, and the other way round. Between two
other names nothing is certain: `SNOMED-CT` and `SNOMED_CT` mean one terminology,
`LOINC` and `SNOMED-CT` do not (BASE base types, "Equivalence"). FerroEHR then
stores the composition and says that nobody checked the code:

```
ferroehr-notices: not-checked=1
Link: </ferroehr/rest/extensions/v1/ehr/{ehr_id}/composition/{version_uid}/notices>; rel="https://ferroehr.eu/rel/notices"
```

The answers of a `POST` and a `PUT` of a composition and of a `POST` of a
contribution carry them, a contribution with one link per version that has such
codes. Without any, both headers are absent. The linked list gives for each code
its archetype path, the code, its terminology and the terminologies the template
names. It needs the same rights as the version itself, and it is kept with the
version, in an [archive](../storage-admin-apis.md) too. No openEHR
specification governs the header or the list: both are FerroEHR's own.

A template can also bind a code to a value set that only a
[terminology server](../beyond-core/terminology.md) knows. When none is configured, or it
gives no answer, or it does not know the value set, the composition is stored and the
answer says so in the same way, unless `terminology.on_error` is `refuse`. The list then
names the value set in `constrained_to`, and the `reason` is `no-terminology-server`,
`unreachable` or `unknown-to-server`. A code the server says is not in the value set is a
**422** under either setting.

A template can name an entry and have an open slot beside it that takes the same archetype.
An entry of that archetype under another name can be the named one or fill the slot. As many
as the template demands, or as no slot has room for, are the named one, and their codes
are asked. Where more of them meet its rules, nothing says which of them the value set is for: their codes are
stored without asking, under either setting, and the list gives them the `reason`
`may-fill-slot`.

The header counts other things a client is to know as well. `image-missing` counts the images
a new version carries on that the [object store](../beyond-core/s3-multimedia.md) has lost,
and the list names the `uri` of each. The answer of a `PUT` of an `EHR_STATUS` and of a
directory has the header too, without a list. A read with `expand_multimedia=true` counts the
images of the document that the store has lost now.

In an ADL 2 template a value set marked `extensible`, `preferred` or `example`
admits any code, so nothing is refused or reported there.

### Retrieve a composition

```shell
curl -u ferroehr:ferroehr \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/composition/$UID
```

`GET /ehr/{ehr_id}/composition/{uid_based_id}` accepts either a full version id
(`<uuid>::<system>::<n>`) or a bare object uuid (in which case add
`?version_at_time=` to pick a point in time). It returns **200** with the
composition, **204** if the composition was (logically) deleted at that time, or
**404**.

### Update and delete

```shell
# Update — If-Match is the CURRENT version id; the URL uses the bare object uuid
curl -u ferroehr:ferroehr -X PUT \
  -H 'Content-Type: application/json' \
  -H 'If-Match: "<current-version-uid>"' \
  --data-binary @composition.json \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/composition/$OBJECT_UUID

# Delete — the URL uses the FULL version id
curl -u ferroehr:ferroehr -X DELETE \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/composition/$VERSION_UID
```

`PUT` returns **200**/**204** (per `Prefer`) with the new version id, **412** on
an `If-Match` mismatch, **422** on validation failure. A `PUT` whose content
equals the current version's still creates a version, with its own commit
audit, contribution and id, and stores the content once (the new version
reads its predecessor's rows); a deployment that prefers Cadasto's answer to
a repeated send turns on `[record.versioning] idempotent_resend`
([Authentication & access](../installation/config-auth.md#recordversioning)), and
the server then answers with the existing version's id and commits nothing. A
`PUT` that changes the lifecycle state, such as a draft completed as it stands,
is a new version either way. `DELETE` is a *logical*
delete (the history is retained), returning **204** with the new deleted
version's `ETag`; deleting something already deleted returns **400**, and a
version id that is not the latest returns **409**.

> [!WARNING]
> Watch the id you pass. `PUT` takes the **object uuid** (the versioned object),
> while `DELETE` takes the **full version id** (the version you are
> superseding). `GET` accepts either.

> [!NOTE]
> A version's lifecycle state (set through the `openehr-version:
> lifecycle_state.code_string` header; see
> [Content negotiation & errors](content-negotiation.md); the default on a
> commit is `532|complete|`) must follow the openEHR version-lifecycle state
> machine. An illegal transition is rejected with **422 Unprocessable Entity**
> naming the states. In particular, a version left in the `801|abandoned|`
> state cannot be updated straight to `complete`: you must first retrieve it
> back to `553|incomplete|`, then complete it.
>
> Two further rules apply to the state a commit may claim:
>
> - **`523|deleted|` belongs to `DELETE` alone.** Deleting is one act (a new
>   version whose data is removed and whose state is `deleted`), so a `PUT`
>   or `POST` that carries content may not claim it. Such a request is
>   rejected **422**. Conversely, a `DELETE` that supplies a lifecycle other
>   than `523|deleted|` is rejected **400**: the value would have to be
>   discarded, and the server tells you rather than pretending to honour it.
>   A `DELETE` with no lifecycle header at all is the normal case and is
>   unaffected.
> - **`553|incomplete|` relaxes what a commit must contain.** Content
>   committed as `incomplete` may leave mandatory attributes absent and
>   `1..*` containers empty, for compositions, folders, the `EHR_STATUS`, and
>   demographic parties and relationships alike. An XML body
>   may not. Everything else is still checked: types, terminology codes,
>   patterns and archetype constraints. Missing content is allowed here;
>   *wrong* content is still rejected **422**.

### Composition version history

`GET …/versioned_composition/{versioned_object_uid}` and its `revision_history`,
`version`, and `version/{version_uid}` sub-resources mirror the EHR_STATUS
history endpoints.

## DIRECTORY

The **DIRECTORY** is an optional `FOLDER` tree for organising compositions
within an EHR. The `/directory` endpoints manage the EHR's primary hierarchy
(the openEHR `EHR.directory`, which is always the first member of
`EHR.folders`).

An EHR can also index **additional folder hierarchies** beyond the directory:
commit further root `FOLDER`s through the CONTRIBUTION endpoint (the openEHR
REST API defines no dedicated endpoint for them). The EHR resource then lists
every live hierarchy in its `folders` attribute, in creation order, with
`directory` always equal to the first member; deleting the directory promotes
the next live hierarchy.

```shell
# Create the directory
curl -u ferroehr:ferroehr \
  -H 'Content-Type: application/json' \
  --data-binary @folder.json \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/directory

# Read it (optionally at a time, or a sub-path)
curl -u ferroehr:ferroehr \
  'http://localhost:8080/ferroehr/rest/openehr/v1/ehr/'$EHR_ID'/directory?path=episodes/2024'
```

- `POST /ehr/{ehr_id}/directory`: create the root folder; **201**.
- `PUT /ehr/{ehr_id}/directory`: update it; requires `If-Match`; **200**/**204**.
- `DELETE /ehr/{ehr_id}/directory`: logical delete; requires `If-Match`;
  **204**.
- `GET /ehr/{ehr_id}/directory`: the current folder tree, optionally filtered
  by `?version_at_time=` and `?path=` (slash-separated folder names). **204** if
  deleted at that time.
  A `path` names one folder: **404** when there is none, and **400** when it has
  an empty segment (`a//b`, `a/`) or fits more than one folder because folders
  beside each other share a name. Read the tree without `path` then.
- `GET /ehr/{ehr_id}/directory/{version_uid}`: a specific version, optionally
  `?path=`.

The openEHR REST API serves no versioned directory. AQL lists its versions, a
deletion among them, by the id of the versioned object, the part of a version
id before the first `::`:

```sql
SELECT v/uid/value, v/commit_audit/time_committed/value,
       v/commit_audit/committer, v/commit_audit/change_type/value,
       v/commit_audit/description/value
FROM EHR e CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v[ALL_VERSIONS]
WHERE vo/uid/value = $directory
ORDER BY v/commit_audit/time_committed/value
```

A folder tree names in `items` only the objects you may read, on every route
that serves one and in AQL. An update never removes a reference its writer may
not read: when you read a tree, change it and write it back, the server keeps
each such reference in its folder, also in one you moved or renamed when the
folder has a `uid`. That of a folder you removed, or renamed without a `uid`,
goes to the nearest folder above it that is left. Deleting the directory deletes it whole, and its
earlier versions keep every reference. Naming an object you may not read is
refused with **422**, as naming one that does not exist is.

A signature covers the whole tree. A folder version served to a caller who may
not read everything it names carries no `signature`. A signature a client sends
with a version is stored only when the server commits exactly the tree that was
signed. When it is not stored, the access log of the EHR holds a record
`directory-signature-not-stored` naming the directory.

Folder `items` are `OBJECT_REF`s, and the server validates the ones that claim
**this system**: a reference whose `namespace` is `local` (or the server's
configured system id) must resolve to a versioned object in that EHR, or the
commit is refused with **422** naming each unresolvable reference at its tree
path. References into other namespaces (another system's id, or `unknown`)
are stored verbatim without a resolvability check, since openEHR object
references are explicitly allowed to point outside the current system. The
same rule applies to folder hierarchies committed through the CONTRIBUTION
endpoint.

## CONTRIBUTION

A **CONTRIBUTION** is an atomic change-set: a group of versioned-object changes
(compositions, statuses, folders) committed together with one shared audit. Use
it when several changes must land as a unit.

```shell
curl -u ferroehr:ferroehr \
  -H 'Content-Type: application/json' \
  --data-binary @contribution.json \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/contribution
```

`POST /ehr/{ehr_id}/contribution` takes a contribution whose `versions` array
each describe a change (the RM object, its `lifecycle_state`, and a
per-version `commit_audit` with its `change_type`) plus a shared `audit`. The
body is read through the released `NewContribution` schema, and a body that
does not match it is refused with a **400**. It returns **201** with the
contribution id in `ETag`, or **400**/**404**/**409**/**422** on invalid input,
unknown EHR, a uid conflict, or a change set that is well-formed but cannot be
followed.

A minimal entry that creates a composition looks like this:

```json
{
  "versions": [
    {
      "lifecycle_state": {
        "value": "complete",
        "defining_code": { "terminology_id": { "value": "openehr" }, "code_string": "532" }
      },
      "commit_audit": {
        "_type": "UPDATE_AUDIT",
        "change_type": {
          "value": "creation",
          "defining_code": { "terminology_id": { "value": "openehr" }, "code_string": "249" }
        },
        "description": { "_type": "DV_TEXT", "value": "first draft" },
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "Dr Jones" }
      },
      "data": { "_type": "COMPOSITION", "…": "…" }
    }
  ],
  "audit": {
    "change_type": {
      "value": "creation",
      "defining_code": { "terminology_id": { "value": "openehr" }, "code_string": "249" }
    },
    "committer": { "_type": "PARTY_IDENTIFIED", "name": "Dr Jones" }
  }
}
```

These things about the payload are worth calling out:

- **Every audit carries its own `change_type` and `committer`**, the shared
  `audit` and each `commit_audit` alike. They are your account of the change
  and are never derived or invented by the server: a contribution without an
  `audit`, or an audit that omits either one, is refused with a **400**. The
  `change_type` is a `DV_CODED_TEXT` naming a code of the openEHR *audit change
  type* group, such as `249` (creation), `251` (modification), `523` (deleted)
  or `666` (attestation); a code outside the group, a code of another
  terminology, a rubric in the place of the code, a mapped code and a text that
  openEHR gives another code of the group ("modification" beside `249`) are a
  **422**. Any other text is kept and served as you sent it, "aanmaak" beside
  `249` too: the server translates nothing, whatever language a reader asks
  for. A text with a control character is a **422**. The same holds for
  `lifecycle_state`. The server fills in `time_committed`, and `system_id` when
  you do not supply one. A `system_id` that is not a string is a **400**, and an
  empty one a **422**.
- **An audit is sent as `UPDATE_AUDIT`**, `AUDIT_DETAILS` or with no `_type`.
  An `ATTESTATION` or `UPDATE_ATTESTATION` audit is a **400**: attestations go
  in the version's `attestations` list (see below).
- **Every `commit_audit` names its own `committer`.** The server never copies
  the shared audit's committer into a version that leaves it out: that version
  is refused with a **400**. A committer that is not a `PARTY_PROXY` object at
  all, such as a bare string, is a **400** too; one that is a `PARTY_PROXY` but
  breaks its own rules, such as a `PARTY_IDENTIFIED` with no name, identifiers
  or reference, is a **422**. A version's committer is stored as you send it,
  even when it differs from the shared audit's. A version that omits
  `system_id` gets the shared audit's, and every audit in the contribution
  carries the same `time_committed`.
- **A committer that names a login must name you.** On every write, a
  contribution or a direct write of a composition, EHR status, directory,
  EHR or demographic object, the server compares the committer with the
  login that authenticated the request where it can. A committer whose
  `identifiers` hold a `DV_IDENTIFIER` with the `issuer` of your token (or
  `ferroehr`, for a login this server holds), or whose `external_ref` is a
  `GENERIC_ID` in that `scheme`, must carry your own login, or the write is
  refused with a **403**. A `PARTY_SELF` committer states that the record's
  person committed, so it is a **403** unless the request comes from the
  person, whose writes the server records as `PARTY_SELF` itself. A committer
  the server cannot compare with a login, such as a name only or an
  identifier from a professional register, is stored as you send it when your
  login is bound to no party. The access record of the write names the login
  that made it. With authentication off, nothing is compared. The committer's
  own rules (the **422** above) apply on the direct writes as well.
- **For a caller it knows, the server writes the committer.** When your login
  is bound to a demographic `PERSON` (see
  [`[authz.party_binding]`](../installation/config-authz.md#authzparty_binding)),
  every commit, attestation and CONTRIBUTION records a `PARTY_IDENTIFIED` with
  the `PERSON`'s name, your login identifier (`DV_IDENTIFIER{issuer = token
  iss, id = <the token's sub>, type = "oauth2"}`, or
  `{issuer = <[api] basic_issuer>, id = <user>, type = "basic"}` for a Basic
  user, the issuer defaulting to `[api] system_id`), the
  provider (`type = "healthcare-provider"`) and an `external_ref` to the
  `PERSON`. A patient writing in their own EHR is recorded as `PARTY_SELF`
  with no `external_ref`, and a representative as a `PARTY_RELATED` naming
  their own `PERSON` and the coded relationship. Send no committer, or the
  placeholder `{"_type": "PARTY_IDENTIFIED", "identifiers": [{"_type":
  "DV_IDENTIFIER", "issuer": "<token iss or the Basic issuer>", "id": "<sub or user
  name>"}]}` where ITS-REST requires one; the server replaces it. A
  placeholder naming anyone else, and a stated committer with another name,
  another identifier or another `external_ref`, is a **403**, as is a stated
  `PARTY_RELATED`. This deviates from the ITS-REST rule that a stated
  committer is merged: the record has to identify who acted (EHDS Art.
  13(4)). A patient-context token commits no demographic version (**403**).
  [Who is the committer](../security/committer.md) has the committer for
  every kind of caller.
- **Importing needs an import grant.** `POST /message/import…` needs an
  `import_ehr` or `import_ehr_extract` policy grant covering the EHR's
  subject namespace. A wrapped
  `commit_audit` or attestation of an imported version is kept as received,
  but one whose committer names a party of this server, or carries a login
  identifier of its issuers, is a **403** unless the version was created by a
  system a `creating_system` element of the caller's import grant names
  ([Operational policy](../operational-policy.md#what-the-grants-decide)).
- **A `description` is a `DV_TEXT` or `DV_CODED_TEXT` object that names its
  `_type`.** A plain string, or an object without `_type`, is a **400**. A
  coded description keeps its `defining_code`. The same holds for an
  attestation's `reason` and `description`.
- **Members an audit or the contribution does not declare are accepted and
  ignored.** The released schemas leave both objects open, so a `reason` or
  `is_pending` on a plain audit, or an extra top-level member, changes nothing.
- **`lifecycle_state` is required on every version** and is a
  `DV_CODED_TEXT`, as in the example. Omitting it, or sending it as a plain
  string or as `{"terminology_id": …, "code_string": …}`, is a **400**, on an
  attestation entry (see below) as well, even though an attestation commits no
  new version. A code outside the openEHR *version lifecycle state* group is a
  **422**, under the same rules as a `change_type`.
- **A version entry may carry members the schema does not declare.** The
  released `UPDATE_VERSION` schema leaves the object open, so an extra member
  that means nothing on a locally created `ORIGINAL_VERSION`, such as `item`
  (an imported version's attribute) or an extension of your own, is accepted
  and ignored. An imported version comes only through the import route.
- **A version entry records its merge inputs.** When the version merges other
  versions, list them in `other_input_version_uids` as `OBJECT_VERSION_ID`
  objects (`{"value": "…::…::…"}`, `_type` optional). The committed
  `ORIGINAL_VERSION` stores them as given and serves them on every read and in
  the signed form. They may name versions this server does not hold. An empty
  list, an entry that is not an `OBJECT_VERSION_ID`, or the list on an
  attestation entry is a **422**.
- **A version entry never states what the server assigns.** The server assigns
  the identity of every version it commits and links it to the contribution
  being created, so a `uid` or a `contribution` on a version entry is a
  **400** naming `versions[i]/uid` or `versions[i]/contribution`. The optional
  `_type` self-tag is `UPDATE_VERSION` or `ORIGINAL_VERSION`; any other class
  is a **400**.

A version's `attestations` list carries `UPDATE_ATTESTATION` objects, each with
its own `change_type`, `committer`, `reason` (required) and `is_pending`
(required), and optionally `proof`, `items`, `attested_view` and `system_id`.
On an entry that commits content, this is how content is committed already
signed, or marked as awaiting signature (`is_pending: true`); the attestations
are part of the version the server signs, and are read back on the version
envelope, in the revision history, and in exports. A coded `reason` must be a
member of the openEHR *attestation reason* group, `items`, when present, must
be non-empty, and the committer follows the same rules as an audit's. An
attestation without `system_id` gets its version audit's. Its `change_type` is
`666`; any other is a **422**.

An **attestation entry** signs or reviews a version that is already stored,
without committing a new one. Give its `commit_audit` the change type `666`
(*attestation*), name the attested version in `preceding_version_uid`, leave
`data` out, and put one or more `UPDATE_ATTESTATION`s in its `attestations`; an
attestation entry without any is a **400**. The entry still needs a
`lifecycle_state`, which the server checks against the *version lifecycle
state* group (a **422** when it is outside it) but does not store, because no
new version carries it.

What the entry's own `commit_audit` states is kept in its attestations or in the
contribution's audit, since no version keeps it. The text beside the entry's own
`666` is the exception: it is checked and not kept, so state it on the
attestation. An attestation without a `description` takes the entry's. A
`committer`, `description` or `system_id` that is in neither is a **422**, and
so is a `signature`.

`GET /ehr/{ehr_id}/contribution/{contribution_uid}` returns **200** with the
contribution, or **404**. Add `Prefer: resolve_refs` to get full VERSION objects
instead of `OBJECT_REF`s (see
[Content negotiation & errors](content-negotiation.md#prefer-resolve_refs)).

AQL lists the EHR's contributions, through the versions they committed, newest
first. Send the `ehr_id` as the `openehr-ehr-id` header:

```sql
SELECT v/contribution/id/value, v/commit_audit/time_committed/value,
       v/commit_audit/committer, v/commit_audit/change_type/value
FROM EHR e CONTAINS VERSION v[ALL_VERSIONS]
WHERE e/ehr_id/value = $ehr_id
ORDER BY v/commit_audit/time_committed/value DESC
```

A contribution that committed several versions answers a row for each, and
`COUNT(DISTINCT v/contribution/id/value)` counts them. AQL answers the versions
you may read, so a contribution of which you may read no version is not listed,
and opening it answers **404**. A contribution that only signed a version
committed none, so it is found in the version's `attestations`.

> [!NOTE]
> A contribution is committed as **canonical JSON only**: no released schema
> defines the XML of the commit body, so an XML `Content-Type` is a **415**. The
> committed contribution is served in canonical JSON or XML: the by-uid read and
> the answer of a create with `Prefer: return=representation` honour an XML
> `Accept` under a `<contribution>` root of the ITS-XML `CONTRIBUTION` type (see
> [Root elements no schema publishes](content-negotiation.md#root-elements-no-schema-publishes)).
> A read with `Prefer: resolve_refs` stays JSON only and refuses an XML `Accept`
> with a **406**, because its versions are no `OBJECT_REF`s. The FLAT and
> STRUCTURED formats, when used, apply only to the inner composition `data` of
> each version, never to the envelope.

## A list of parties

The Demographic API of ITS-REST reads one party by its id and publishes no
list. An application lists and searches the parties you may read with
[AQL](../querying-aql.md), the newest first:

```sql
SELECT p FROM PARTY p ORDER BY p/uid/value DESC LIMIT 25 OFFSET 0
SELECT COUNT(p/uid/value) FROM PARTY p
```

`FROM PERSON p`, or another RM class, keeps one kind. A search compares the
texts of the identities and the identifiers of the details, as parameters:

```sql
SELECT p FROM PARTY p
WHERE p/identities/details/items/value/value LIKE $name
   OR p/details/items/value/id = $identifier
   OR p/details/items/items/value/id = $identifier
ORDER BY p/uid/value DESC LIMIT 25
```

The two identifier paths read an identifier held by itself and one held in a
cluster. `LIKE` compares the case of letters, so send each spelling you accept. The
parties a row points to, such as `ROLE.performer`, are read by their ids. A
party that grants something or names a client is answered to an administrator
only, as its own read is. AQL answers identifiers whole: mask what your user
need not see. The access log
names each party the query answered.

## A list of patients

ITS-REST reads one EHR by its id or its subject and publishes no list. An
application lists the records you may read with AQL, the newest first, each with
the subject its `EHR_STATUS` names:

```sql
SELECT e/ehr_id/value, e/time_created/value,
       e/ehr_status/is_queryable, e/ehr_status/is_modifiable,
       e/ehr_status/subject/external_ref/id/value,
       e/ehr_status/subject/external_ref/namespace
FROM EHR e
ORDER BY e/time_created/value DESC LIMIT 25 OFFSET 0

SELECT COUNT(e/ehr_id/value) FROM EHR e
```

A second query reads the `PERSON`s of the page. A subject id in the namespace
`demographic` is the id of a `PERSON`, so compare it with the version ids, as
`$p0 = "{id}::*"`; a pseudonym or a number of another namespace is an identifier
the `PERSON` holds:

```sql
SELECT p FROM PERSON p WHERE p/uid/value LIKE $p0 OR p/uid/value LIKE $p1
SELECT p FROM PERSON p WHERE p/details/items/value/id matches {$i0, $i1}
```

Check that the `issuer` of the identifier is the namespace of the subject: two
issuers may give the same number. A search asks the other way. Find the persons
by name or date of birth, then the records whose subject is one of them:

```sql
SELECT p FROM PERSON p
WHERE p/identities/details/items/value/value LIKE $name
ORDER BY p/uid/value DESC LIMIT 51

SELECT p FROM PERSON p
WHERE p/details/items/value/value = $born
ORDER BY p/uid/value DESC LIMIT 51

SELECT e/ehr_id/value FROM EHR e
WHERE e/ehr_status/subject/external_ref/id/value = $s0
   OR (e/ehr_status/subject/external_ref/id/value = $s1
       AND e/ehr_status/subject/external_ref/namespace = $n1)
```

These paths name no archetype, so they read a `PERSON` of your own templates
too. Name the nodes of your archetype to compare the date of birth alone. The
server enters by an index for an equality that stands on its own and reads far
more for equalities under an `OR`, so send a query for each path you compare. A
part of a name is found by an index when it has three characters or more, also
when an `OR` holds each spelling and path; a shorter part can read the name of
every person. Fetch one person more than you go on with, and say so when a search
finds more.

A query over the population leaves out a record that is archived, that is under
a restriction or that is not queryable, and so does its count. Tell your users
so, and let them open such a record by its EHR id: `GET /ehr/{ehr_id}/ehr_status`
answers for an archived one, which it
[says it is](#what-holds-of-the-whole-record), and for one that is not queryable.

## ITEM_TAG

**ITEM_TAG**s are small `key`/`value` annotations on a versioned object or on
one specific version, optionally pointing at a node inside the data through
`target_path`. They carry no clinical meaning and do not create a new version.
Use them for workflow state, review flags, and integration bookkeeping.

```shell
# Every tag in an EHR, optionally filtered
curl -u ferroehr:ferroehr \
  'http://localhost:8080/ferroehr/rest/openehr/v1/ehr/'$EHR_ID'/tags?tag_key=flag'

# Replace the tag list of one composition (container-wide, by object uuid)
curl -u ferroehr:ferroehr -X PUT \
  -H 'Content-Type: application/json' \
  -H 'Prefer: return=representation' \
  --data-binary '[{"key":"flag","value":"follow-up"}]' \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/composition/$OBJECT_UUID/tags

# Delete every tag under one key
curl -u ferroehr:ferroehr -X DELETE \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/composition/$OBJECT_UUID/tags/flag
```

The `PUT` replaces the whole list, so two clients that each add a tag at the
same time can overwrite each other. To prevent that, send the `ETag` of the
`GET` you started from as `If-Match`:

```shell
curl -u ferroehr:ferroehr -X PUT \
  -H 'Content-Type: application/json' \
  -H 'If-Match: W/"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"' \
  --data-binary '[{"key":"flag","value":"follow-up"},{"key":"reviewed"}]' \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/composition/$OBJECT_UUID/tags
```

If the list changed in the meantime, the server writes nothing and answers
**412 Precondition Failed**: read the list again and repeat your change. Without
`If-Match` the write is unconditional. This `ETag` is FerroEHR's own: ITS-REST
defines none for a tag list, and it names the list only, never a version of the
tagged object. The `ETag` works the same way on the tags of an EHR_STATUS and of
a demographic party.

- `GET /ehr/{ehr_id}/tags`: every tag in the EHR on a target you may read. The
  optional `tag_key`, `tag_value` and `tag_target_path` filters are exact,
  case-sensitive, and AND-combined; an omitted filter constrains nothing. An EHR
  with no matching tag answers **200** with `[]`, never 404.
- `GET|PUT /ehr/{ehr_id}/composition/{uid_based_id}/tags` and the same pair
  under `…/ehr_status/{uid_based_id}/tags`: read or **replace** the addressed
  collection. The `PUT` body is a bare JSON array of tags (`key` required,
  `value` and `target_path` optional; `target` and `owner_id` come from the
  route, and a body that supplies them, or any other undeclared member, is a
  **400**). An empty array `[]` is the clear-all form, never an error. `PUT`
  answers **204** by default, **200** with the resulting list under
  `Prefer: return=representation`.
- `DELETE …/tags/{key}`: delete every tag under one key on the addressed
  collection; **204**.

Two properties shape how you address them:

- **The id you pass selects *which* collection.** A full version id
  (`OBJECT_VERSION_ID`) addresses that one version's tags; a bare object uuid
  (`HIER_OBJECT_ID`) addresses the versioned-object container's tags.
- **The two collections are disjoint.** A tag has exactly one target, so
  replacing the container's list never touches any version's list, and
  replacing one version's list never touches the container's or a sibling
  version's.

Every returned tag carries a server-assigned `target` (the bare uid of what it
tags) and `owner_id` (an `OBJECT_REF` to the owning EHR). Tags can also ride
along with a content write instead of taking a second round trip; see
[Item tags via headers](content-negotiation.md#item-tags-via-headers).

## Status-code summary

| Code | Meaning across these resources |
|---|---|
| 200 | Retrieved, or updated with `Prefer: return=representation` / `return=identifier`. |
| 201 | Created (EHR, composition, directory, contribution). |
| 204 | Success with no body (`return=minimal`), or deleted / deleted-at-time. |
| 400 | Malformed request, missing required header/parameter, an undeclared payload member, or already-deleted. |
| 404 | Unknown EHR, object, version, or no version at the requested time. |
| 405 | Method not allowed on this resource (always with an `Allow` header), or the resource is switched off by configuration. |
| 406 | The `Accept` header names no representation this resource has. |
| 409 | Conflict: a duplicate subject or id, a version that is not the latest, or a content write to a deactivated (`is_modifiable = false`) EHR. The deactivation check runs before any content is validated, so a defective body on a deactivated record reports the state conflict rather than a `422`. |
| 412 | `If-Match` did not match the latest version (current id returned in `ETag`). |
| 415 | The request `Content-Type` names a format this resource cannot process. |
| 422 | Well-formed but unfollowable: failed template or semantic validation, a body the [data-minimisation rules](../installation/config-privacy.md) refuse, an illegal version-lifecycle transition, or a change set the server cannot apply. |
| 429 | Too many requests, with `Retry-After` and the `x-ratelimit-*` headers the limiter computed. |
| 503 | The server cannot decide or cannot serve right now, with `Retry-After`: the admission cap is full, the token issuer is unreachable, or the access record could not be written. Retry; none of these is a statement about your request. |

The [Content negotiation & errors](content-negotiation.md) chapter covers the
error body shape and the headers referenced above in full.
