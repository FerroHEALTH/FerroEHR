# Demographics

Alongside clinical records, a CDR often needs to store the people and
organisations those records refer to: patients, clinicians, care teams,
institutions. FerroEHR provides a versioned demographic store for the openEHR
party types and the relationships between them, over a REST surface that mirrors
the EHR APIs.

The demographic endpoints are **always mounted** (there is no feature switch)
and are subject to the same authentication and authorization as the rest of the
API. See [Security](../security.md).

> [!NOTE]
> The party wire API is defined by the openEHR REST specification's
> **Demographic API**, which carries DEVELOPMENT lifecycle status inside the
> released specification. Party *relationships* are the one part with no
> specification at all: those routes are a FerroEHR extension realizing the
> service model's relationship interface, and no conformance claim covers them.

<!-- toc -->

## What is stored

The store holds the five openEHR party types (`PERSON`, `ORGANISATION`,
`GROUP`, `AGENT`, and `ROLE`) and `PARTY_RELATIONSHIP` between them.

Every party is a fully versioned object with no owning EHR: updates create new
versions, history is retained, and you can read a party as of a point in time or
by a specific version, exactly as for compositions and `EHR_STATUS`. The
`ETag` / `Location` / `Prefer` / `If-Match` conventions are the same ones the EHR
group uses (see [Using the API](../using-the-api/index.md)) and writes are
wrapped in contributions the same way clinical writes are.

Deletion is **logical**, as it is for clinical content: a delete commits a new
version in the deleted state rather than erasing history. A deleted party then
reads as absent, and deleting one twice is refused.

## Where a party is stored

Parties do not live in the clinical schema. They live in a `party` schema of
their own, with its own archival partitions and its own database roles, and the
database refuses the mix in both directions: a version with no owning EHR cannot
enter the clinical schema, and one that has an owner cannot enter `party`. Point `[database.party] url` at a role of its own
and the schema separation becomes a credential separation as well. See
[Operations → Database roles and least
privilege](../database-operations.md#database-roles-and-least-privilege) for the roles
and [the pseudonymisation boundary](../security.md#the-pseudonymisation-boundary)
for what the split is for.

The demographic side holds no national identifier either. A national
identifier belongs in the master patient index (FerroPIX, over IHE PIX/PDQ and
PIXm), and the CDR knows the subject only as a pseudonym. A party is stored,
signed and served exactly as it was committed, identifiers included, so keep
national identifiers out of the parties you write. See
[Privacy & data minimisation](../installation/config-privacy.md#national-identifiers-belong-in-the-master-patient-index).

## Party endpoints

All paths are relative to the API base path (`/ferroehr/rest/openehr/v1`), and
`{kind}` is one of `agent`, `group`, `organisation`, `person`, or `role`.

| Method | Path | Purpose |
|---|---|---|
| `POST` | `/demographic/{kind}` | create a party |
| `GET` | `/demographic/{kind}/{uid_based_id}` | read a party |
| `PUT` | `/demographic/{kind}/{uid_based_id}` | update a party |
| `DELETE` | `/demographic/{kind}/{uid_based_id}` | logically delete a party |
| `GET` | `/demographic/versioned_party/{versioned_object_uid}` | the versioned container |
| `GET` | `/demographic/versioned_party/{versioned_object_uid}/revision_history` | revision history |
| `GET` | `/demographic/versioned_party/{versioned_object_uid}/version` | version at a time (query parameter) |
| `GET` | `/demographic/versioned_party/{versioned_object_uid}/version/{version_uid}` | a specific version |

Each of these reads is served in canonical JSON or XML. A party is an
`<items>` document, a version a `<version>` document, the versioned container a
`<versioned_party>` and its history a `<revision_history>` (see
[Root elements no schema publishes](../using-the-api/content-negotiation.md#root-elements-no-schema-publishes)).

Party changes can also be committed and read as contributions
(`POST /demographic/contribution`,
`GET /demographic/contribution/{contribution_uid}`), and parties support item
tags (`GET /demographic/tags`, plus
`/demographic/{kind}/{uid_based_id}/tags` and
`DELETE …/tags/{key}` per party).

A demographic contribution follows the payload rules of the EHR one (see
[Resources → CONTRIBUTION](../using-the-api/resources.md#contribution)) and is
refused the same way. A contribution without an `audit`, an audit without
`change_type` or `committer`, an audit sent as an attestation, a plain-string
`description`, and a version without a `DV_CODED_TEXT` `lifecycle_state` are
each a **400**. A version whose object
is not a party or a `PARTY_RELATIONSHIP`, a lifecycle state outside the openEHR
*version lifecycle state* group, and content that fails validation are each a
**422**. The body is canonical JSON only: an XML or simplified-format
`Content-Type` is a **415**. The committed contribution is served in canonical
JSON or XML, as the EHR one is.

## Relationships

Party relationships are managed through a parallel set of routes (the FerroEHR
extension the note above describes) with the same versioned shape as parties.
ITS-REST defines no relationship routes, so they sit under the extensions root,
`/ferroehr/rest/extensions/v1`, beside the openEHR API, and every path below is
relative to it:

| Method | Path | Purpose |
|---|---|---|
| `POST` | `/demographic/party_relationship` | create a relationship |
| `PUT`/`DELETE` | `/demographic/party_relationship/{uid_based_id}` | update / delete |
| `GET` | `/demographic/versioned_party_relationship/{versioned_object_uid}/revision_history` | revision history |
| `GET` | `/demographic/versioned_party_relationship/{versioned_object_uid}/version/{version_uid}` | one version |

To read a relationship as it stands, read its revision history: the last item
names the current version, and the read by that id answers it as `data`. The
`Location` of a create or an update is the address of the version it wrote.
AQL finds the current relationships of a party by either end:
`SELECT r FROM PARTY_RELATIONSHIP r WHERE r/target/id/value = $party`.

A `PARTY_RELATIONSHIP` is a versioned object in its own right, not a party, so
it has its own versioned-container routes rather than appearing under
`/demographic/versioned_party`.

## What a submitted party must satisfy

A party body is validated against the Reference Model before anything is
committed: identities, contacts, and relationship references have to be
well-formed, a `ROLE`'s capabilities and performer have to be present where the
model requires them, and a party reference has to name a legal type and
namespace. A body that fails these is refused as unprocessable, with the
offending path named.

A relationship a party carries in its own `relationships` list is stored
under its source, so its `source` must name that party's version container
(the Reference Model's `PARTY.Relationships_validity`). This holds on every
write: `POST` and `PUT` on the party routes and each version of a demographic
CONTRIBUTION. The server assigns a new party's container id when it commits
the party, and ignores a `uid` you put in the body of a create, so a create
that carries a relationship is refused **422**: create the party first, then
add the relationship with a `PUT`. On a `PUT`, and on a CONTRIBUTION version
that modifies a party, a body `uid` that names another container than the one
you write to is refused **422** as well.

The references between parties name a party's version container, never one of
its versions, so a reference whose id is an `OBJECT_VERSION_ID`
(`<uuid>::<system>::<version>`) is refused **422**: a relationship's `source`
and `target`, inline or in a relationship container, a `ROLE`'s `performer`
and each of an actor's `roles`. A reference also has to name the right kind of
party. A `performer` names an actor (`PERSON`, `ORGANISATION`, `GROUP` or
`AGENT`) and a `roles` entry names a `ROLE`, and both, with the two ends of a
relationship container, must name a party this server holds when the write
commits; a party the same CONTRIBUTION creates counts. A logically deleted
party still counts. A refusal names the attribute's documentation and the path.

Two limits are worth knowing because they are deliberate rather than accidental:

- There is **no demographic archetype or template store**, so a party is checked
  against the Reference Model but not against an archetype. The service model's
  "definitions valid" precondition therefore does not apply here.
- `PARTY.reverse_relationships` is derived, never stored from a client's copy:
  it is the inverse of the `relationships` other parties carry. The next
  section says when a read serves it.

## The specification generation a body is read against

The server runs one openEHR specification generation set at a time, chosen by the
`deployment.spec_profile` setting (`development` by default, `stable` for the released
generations; see the
[configuration reference](../installation/configuration.md)). For demographics
this shows up at the door, because the two generations disagree about one
attribute:

- Under **`stable`**, a JSON party body may carry
  `PARTY.reverse_relationships`: the released generation defines it, so
  refusing a valid instance of the generation the server advertises would invent
  a prohibition. The value is accepted and then dropped, because the server
  derives that attribute itself. A party read lists, in
  `reverse_relationships`, one `LOCATABLE_REF` per relationship another party
  carries with this party as its target: the reference names that party's
  version container and the relationship's path in its data. The path names
  that one relationship: by its `uid` when no sibling shares it
  (`/relationships[<node> and uid='…']`), else by its archetype node id and
  name when no sibling shares both, else by its position
  (`/relationships[2]`), the three unique forms of BASE §Data Paths and
  Uniqueness. A relationship container whose `target` is this party is
  listed too, as a reference to the container itself, with no path. Canonical
  JSON and XML both carry it, and so do a `VERSION` read's `data` and the
  representation a create or update returns.
- Under **`development`**, the attribute is not part of the model and a body
  carrying it is refused as an undeclared field, like any other unknown key.
  RM 1.2.0 keeps `reverse_relationships()` as a function. In either profile
  you ask for the relationships that target a party with AQL, in two queries,
  because a relationship lives inside its source party or in a container of its
  own. `$party` is the party's container id:

  ```sql
  SELECT p FROM PARTY p WHERE p/relationships/target/id/value = $party
  ```

  ```sql
  SELECT r FROM PARTY_RELATIONSHIP r WHERE r/target/id/value = $party
  ```

  Both answer the relationships as they stand now.

Which relationships a read lists depends on what it addresses. A read by the
party's container id lists them as they stand now. A read of one version, by
its `OBJECT_VERSION_ID`, at a `version_at_time`, or through the
`versioned_party` routes, lists them as they stood when that version was
committed, so a version reads the same every time you fetch it. The
specification leaves this open; it is FerroEHR's own choice.

XML bodies need no such split: undeclared elements are skipped in either
profile.

This is an *acceptance* boundary, not a conversion: nothing is silently
translated between generations. If you feed a mixed estate, pick the profile that
matches what your clients actually send.
