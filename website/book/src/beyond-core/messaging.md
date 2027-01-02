# EHR Extract & messaging

Moving a patient's record between openEHR systems (migrating to another CDR,
replicating an EHR to a downstream repository, or importing an externally
produced document) is what openEHR's EHR Extract and messaging services are
for. FerroEHR implements whole-EHR export, import into a new or an existing EHR
(including cross-system cloning that preserves version identity).

> [!NOTE]
> The openEHR **service model** defines a Message component, but the released
> REST API publishes no extract or message endpoint at all. FerroEHR
> therefore serves these operations under a `/message` group of its own design,
> beside the openEHR API at `/ferroehr/rest/extensions/v1/message`;
> the routes are ours, not the standard's, and they gate no openEHR conformance
> claim. Unlike the admin extensions, they are **not** admin-gated: they carry
> the same ordinary authentication as the clinical API. The four routes, with
> their bodies, parameters, and status codes, are in
> [Admin & messaging APIs](../storage-admin-apis.md#ehr-extract-export-and-import).

<!-- toc -->

## Exporting an EHR

An export produces an openEHR EXTRACT: a self-contained package of an EHR's
versioned objects. There are two ways to ask for one.

**Whole-EHR export** takes every versioned object in one EHR at its latest
version and assembles them into a single extract. This is the simplest way to
snapshot or hand off a complete record, and it needs nothing but the EHR's
identifier.

**Export by specification** takes an `EXTRACT_SPEC`: a manifest naming which
entities to include (each by EHR id or by subject id, optionally narrowed to
specific version containers) plus the extract type. It produces one extract
with a chapter per manifest entity, in manifest order, keyed by the entity's
`extract_id_key`. Use it for selective or policy-controlled export.

> [!TIP]
> The manifest must name at least one entity: `EXTRACT_MANIFEST.entities` is
> mandatory and non-empty in the Reference Model, so an empty manifest does not
> even decode: the request is refused as malformed rather than answered with an
> empty result. If you want "everything", that is whole-EHR export, not an empty
> spec.

Not every selector the Reference Model allows is supported: search criteria and
some commit-time intervals are refused explicitly rather than silently ignored,
so an export never quietly returns a different set than you asked for.

**Parties.** The extract carries the parties its content refers to only for a caller
who may read the DEMOGRAPHIC API. For any other caller it names each of them in an
item with `is_masked` true, so the receiver sees that something was left out. A person
who exports their own record gets their own `PERSON`. An import stores a party only for a
caller who may commit it on its own route.

## Importing and cloning across systems

Import is the inverse, and it is where openEHR's distributed version identity
matters. When a record produced on one system is imported into another, the
imported versions keep their original identity while being recorded as having
arrived from elsewhere.

**Cloning a whole EHR** takes an extract and materializes it into a new EHR.
There are exactly two outcomes, and you choose between them with one optional
parameter:

- **Supply a target EHR id** and the clone lands under that identifier; the
  "same patient, other EHR service" case.
- **Supply nothing** and the source EHR id the extract carries is re-used, which
  makes it a true clone. The server does not invent a fresh identifier; if the
  extract names no source id and you named no target, the request is refused.

Either way, the response names the EHR that was created, so a caller that
supplied no id still learns what it got. An EHR that already exists under the
target id is a conflict, not a merge, and so is an imported `EHR_STATUS` naming
a subject some other EHR already holds.

Each original version in the extract is committed wrapped in an
`IMPORTED_VERSION`, so the record shows both the original authorship and the
fact of import: version identity is preserved, not regenerated.

**Before you import.** An import replays each original version as it
was committed (RM common, change control, "The Copy Operation"), so it stores a
composition whose template this CDR does not hold, or that its template refuses.
Upload the templates first: compare the `template_id`s the extract names with `GET
/definition/template/adl1.4` and `GET /definition/template/adl2`. `GET /ehr/{ehr_id}`
says whether the CDR holds the EHR already, and `GET /ehr` with `subject_id` and
`subject_namespace` whether it holds one of the subject.

**What an import holds from the person.** With the [access-delay
register](../installation/config-auth.md#the-access-delay-register) on, a composition of a
listed category whose content this CDR did not have is held from the person, until
`max_delay` after the source committed it ([delayed access by the
person](../access-control.md#delayed-access-by-the-person-ehds-art-33)). That counts also
for a result a professional already explained at the source, so release it here.

The sender states that time (`commit_audit.time_committed`), and nothing here can check
it. A result stated as older than `max_delay`, or longer than that on its way, is open to
the person at once, explained or not. A professional can still hold it by hand.

**A professional's hold goes with the extract.** With the register on, an extract lists the
compositions in it that a professional holds from the person, each with the end of its hold.
The list is an `ITEM_TREE` of the archetype
`openEHR-EHR-ITEM_TREE.person_access_holds.v1` in
`specification.other_details`. Each `CLUSTER` (`id11`) has the id of the
object in the `ELEMENT` `id12`, a `DV_TEXT`, and the end of the hold in the `ELEMENT` `id13`,
a `DV_DATE_TIME`. The list has no note and does not say who placed the hold. A hold
that a category placed is not listed, because the receiver's own register decides which
categories are delayed there. A list that an `EXTRACT_SPEC` request brings is never passed on.

An import stores a listed hold when it brings a version with content, which is then the
latest of the composition, also when somebody here wrote one before. The hold ends when it
ends at the sender, and no later than this server's `max_delay` after the import. A
composition that a professional here has released stays readable, and so does what the
person or a representative wrote. An import by the person stores no hold either.

With the register off, the hold is stored and withholds nothing. The answer then counts it
(`ferroehr-notices: holds-not-in-force=1`), and `GET
/ferroehr/rest/extensions/v1/admin/access-delay?ehr_id=…` lists it.

The import is refused with **400**, and stores nothing, when the list is malformed, names a
composition twice, or names one of which the extract carries no version. Otherwise the person
could read at once what the list meant to hold. An extract without this list, or with another
archetype in `other_details`, is imported as it is.

The extract tells of the holds at the moment it was made. A hold you place or release later
does not reach the receiver, so tell them. No openEHR specification governs the list: it is
FerroEHR's own design.

**What an import says of them.** The import checks each composition against its
template and refuses nothing for it. Its answer counts what it found, and leaves the header out when
there is nothing:

```
ferroehr-notices: template-missing=2, template-refused=1, not-checked=1
```

| Kind | What was stored |
|---|---|
| `template-missing` | a composition whose operational template this CDR does not hold |
| `template-refused` | a composition a commit would refuse; its list names each violation |
| `not-checked` | a code [nobody could check](../using-the-api/resources.md#codes-nobody-could-check), or one whose value set only your terminology server knows |
| `image-missing` | an image the version names by a `uri` of this server's own bucket, which its [object store](s3-multimedia.md) does not hold; its list names the `uri` |
| `holds-not-in-force` | a professional's hold that came with the extract and withholds nothing, because the access-delay register is off |

**Images come by name.** An extract of FerroEHR names each stored image by its `uri` and
does not hold its bytes, so copy the bucket too when you move records to another server.
An import never refuses a document for an image: it stores the document and counts the
images the object store does not hold (`image-missing`). It asks the object store for each
image, and answers `503` with a `Retry-After` of 30 seconds when that gives no answer.
Whenever an extract names images, the EHR's access log has a record
`import-images-named` with their number, held or not.

**A directory can lose references.** A `FOLDER` names compositions by reference, and an
import stores the version as the source wrote it. When that version replaces one this EHR
holds, a reference that only this EHR had is no longer in the latest version. The
composition itself and the earlier version of the directory stay.

An import into an existing EHR (`204`) therefore counts two more things:

| Kind | What it counts |
|---|---|
| `references-dropped` | the references that went and that you may read. A `Link` with `rel="https://ferroehr.eu/rel/former-directory"` leads to the version of the directory that still has them |
| `references-not-judged` | the directories that got a new latest version, on a server that decides what each caller may read. The server does not say whether such a directory also lost references that you may not read |

On a server that decides what each caller may read, `references-not-judged` is there on
every such import, whether something you may not read went or not, so do not read it as a
sign that something is hidden. A server that decides nothing per caller never sends it. To put references back,
read the linked version, compare it with the current one and `PUT` the directory with what
you want in it. The EHR's access log has a record `directory-references-dropped` with the
id of the directory whenever a reference went, so somebody who may read the log finds the
others. No openEHR specification says what an import does here: it is FerroEHR's own design.

**The import asks no terminology server.** It stores everything in one transaction, and
a slow server would hold that open. So a code of a value set that only the server knows
gets the reason `server-not-asked`.

The check runs beside the import and uses at most half the processor cores, for all
imports together. The answer waits until it is done.

The finding is kept with the version. Whoever reads the version finds it at
`GET {ext}/ehr/{ehr_id}/composition/{version_uid}/notices`, later too, and in an
archive of the EHR. It says what was true at the import: uploading the template
afterwards does not change it. An archive names its templates, and an EHR of it
that uses one this CDR does not hold is refused and reported.

**Importing into an existing EHR** merges an extract's versions into an EHR that
is already there, following the openEHR change-control copying rules. The
extract's content items become new versions of that EHR's versioned objects.
It meets the restriction of processing, the active status, the settings and the access
rules a commit into that EHR meets.

Together these are the mechanism behind cross-system migration: export from the
source, import into the destination, and the destination's history faithfully
reflects where each version came from.

**An import takes the data-minimisation pass too.** Extract import stores what
it receives, so it cannot rewrite a body; instead it refuses one whose content
carries a national identifier, a subject reference that is not a declared
pseudonym, or an identified party the deployment does not permit, with the same
`422` and the same RM path the ordinary commit path reports. The rules are on
[Privacy & data minimisation](../installation/config-privacy.md), and they
apply to the admin archive load for the same reason.

A party travels in an extract as it was committed, identifiers included. A
national identifier belongs in the master patient index, never in the CDR
([Privacy & data minimisation](../installation/config-privacy.md#national-identifiers-belong-in-the-master-patient-index)),
so an extract between two CDRs carries pseudonyms, and each organisation
resolves them through its own master patient index.

When ATNA auditing is enabled (it is on by default, see
[Security](../security.md#atna-audit-trail)) each completed
export and import emits a security-audit event under the ATNA `Extract` object
class, so records moving between systems are captured in the audit trail with
their direction.

## Divergent copies and version branches

openEHR's version tree branches when a version created on another system is
modified locally, and FerroEHR implements that: the local write forks a branch at
the imported version's fork point, and the new version id carries a three-part
tree id (`…::2.1.1`) rather than a plain trunk number.

Branch versions are served at the same URLs as trunk ones and appear in the
revision history and in `ALL_VERSIONS` queries. The *latest* version of an object
is the one added last, on the trunk or a branch, so a correction made here is what
every read answers. A version of the trunk that is imported later is the latest
from then on, and it does not hold the change made here until somebody merges the
two. The versions one import brings are added in the order they were committed
where they come from. An extract that asks for the latest version carries, with a
branch version, the versions before it on the branch and the trunk version it
starts from. See
[Content negotiation & errors](../using-the-api/content-negotiation.md) for how
version ids read on the wire. So importing a copy of a record that has diverged
on two systems is supported, and the divergence stays visible in the version tree
instead of being flattened away.
