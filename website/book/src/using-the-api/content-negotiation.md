# Content negotiation & errors

A handful of HTTP mechanisms cut across every openEHR resource: choosing the
wire format (JSON or XML), controlling how much a write returns (the `Prefer`
header), versioned optimistic concurrency (`ETag` and `If-Match`), and the
request headers that enrich a commit (audit metadata and item tags). This
chapter explains them all, plus the shape of error responses, so the examples in
[Resource walkthroughs](resources.md) make sense in general.

<!-- toc -->

## JSON and XML

FerroEHR speaks **canonical JSON** and **canonical XML** for the RM-typed
resources. Choose with the standard HTTP headers:

- **Request body:** set `Content-Type: application/json` or `application/xml`
  (`text/xml` works the same as `application/xml`).
- **Response:** set `Accept: application/json` or `application/xml`. With no
  `Accept`, or with several acceptable formats at equal quality, JSON wins.

JSON is wired end to end for every operation. XML is supported for the
spec-typed RM objects whose canonical XML shape the openEHR ITS-XML schemas
define: a single composition, `EHR_STATUS`, `EHR`, `FOLDER`, the demographic
party types, and the version family (versioned objects and revision history).
Responses that are not a spec-typed RM value (collections, item tags, and the
query and terminology DTOs) are JSON-only, as is the CONTRIBUTION envelope.

```shell
# Commit a composition as XML, ask for XML back
curl -u ferroehr:ferroehr \
  -H 'Content-Type: application/xml' \
  -H 'Accept: application/xml' \
  --data-binary @composition.xml \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/composition
```

### Choosing the XML namespace

openEHR publishes its canonical XML schemas in two lineages, each declaring its
own namespace:

| Lineage | Root namespace | Status |
|---|---|---|
| v1 | `http://schemas.openehr.org/v1` | The schema release openEHR labels stable, frozen against an older Reference Model |
| v2 (**default**) | `http://schemas.openehr.org/v2` | The newer schema release, still marked *trial* by openEHR; the only one that models the current Reference Model |

Pick one per request with a `version` parameter on the XML media type:

```shell
# Read a composition in the v1 namespace
curl -u ferroehr:ferroehr \
  -H 'Accept: application/xml; version=1' \
  "http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/composition/$UID"

# Commit one whose payload already uses the v1 namespace
curl -u ferroehr:ferroehr \
  -H 'Content-Type: application/xml; version=1' \
  -H 'Accept: application/xml; version=1' \
  --data-binary @composition-v1.xml \
  "http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/composition"
```

What to expect:

- **No parameter (or `version=2`) means the v2 default**, and the response
  header stays `Content-Type: application/xml`.
- A v1 response says so: `Content-Type: application/xml; version=1`.
- **On requests the parameter is a courtesy, not a requirement.** The reader
  dispatches on element names and `xsi:type` and never inspects the root
  namespace, so both lineages parse identically whatever you declare; you only
  need the parameter when you want the declaration to be accurate.
- Asking for a lineage the server does not serve (`version=3`, say) is
  **406 Not Acceptable** on `Accept` and **415 Unsupported Media Type** on
  `Content-Type`. The refusal is deliberate: the parameter exists so you can be
  specific about the representation you can consume, and quietly substituting a
  different one would defeat that.
- **A resource whose text holds a character XML 1.0 cannot carry has no XML
  form.** XML forbids most C0 control characters, such as U+0001, even as a
  character reference, while JSON escapes them. Asking for such a resource as
  XML is **406 Not Acceptable**, naming the character; ask for it as
  `application/json`.
- **Operational templates are always v1.** `GET
  …/definition/template/adl1.4/{template_id}` returns OPT XML in the v1
  namespace and ignores the parameter; it is a template document, not a
  canonical RM resource.

The documents FerroEHR writes for the two lineages are byte-identical apart
from that root namespace: the same elements, the same order, the same `xsi:type`
dispatch. **The two schema bundles are a different story**, and that matters if
you intend to validate.

### If you validate responses against the published XSDs

The two published bundles describe different releases of the Reference Model, and
knowing which one you validate against saves a long debugging session.

**The v1 bundle is frozen at an older Reference Model**, so it does not describe
everything a current openEHR document may contain. It declares no schema at all
for EHR, EHR_STATUS, CONTRIBUTION or the demographic party types, and it omits
attributes that later RM releases added: `FOLDER.details`,
`ELEMENT.null_reason`, `DV_QUANTITY.units_system` and `units_display_name`,
`CODE_PHRASE.preferred_term`, and `ENTRY.workflow_id` among them. A perfectly
valid directory or blood-pressure response can therefore fail v1 validation.
FerroEHR does not drop clinical content to fit the older bundle. That content gap
is why **v2 is the default**: the lineage a schema-validating client receives
without asking has to be the one that models what the server actually emits.

**The v2 bundle compiles.** FerroEHR vendors it at the ITS-XML development
master, where the `archetypeNodeId` pattern is written in the XML Schema
pattern language. FerroEHR writes each member in the order that bundle declares it,
`ENTRY.workflow_id` and the `value` and `symbol` of a `DV_SCALE` included.

> [!NOTE]
> The `version` parameter is a FerroEHR extension: the openEHR REST
> specification predates the two schema lineages and says nothing about
> selecting one. It never changes the media type itself (responses are always
> `application/xml`), so a client that ignores it behaves exactly as the
> specification describes.

### Root elements no schema publishes

The published ITS-XML bundles declare a document element for only a few
documents: `composition`, `version`, `versioned_object` (typed as the EHR
Extract's versioned object), `items` (any other `LOCATABLE`), and the
template, archetype, extract and query documents. Six documents FerroEHR serves
as XML have no published root: `EHR`, `CONTRIBUTION`, `VERSIONED_COMPOSITION`,
`VERSIONED_EHR_STATUS`, `VERSIONED_PARTY` and `REVISION_HISTORY`. None of them
is a `LOCATABLE` and none is the Extract's versioned object, so no declared
element fits.

FerroEHR names each root after its class, with no `xsi:type` on it:

| Route | Root element |
|---|---|
| `GET /ehr/{ehr_id}`, and an EHR create with `Prefer: return=representation` | `<ehr>` |
| `GET …/contribution/{contribution_uid}` and `GET /demographic/contribution/{contribution_uid}`, and either create with `Prefer: return=representation` | `<contribution>` |
| `GET …/versioned_composition/{versioned_object_uid}` | `<versioned_composition>` |
| `GET …/versioned_ehr_status` | `<versioned_ehr_status>` |
| `GET /demographic/versioned_party/{versioned_object_uid}` | `<versioned_party>` |
| `GET …/versioned_composition/{versioned_object_uid}/revision_history`, `GET …/versioned_ehr_status/revision_history` and `GET /demographic/versioned_party/{versioned_object_uid}/revision_history` | `<revision_history>` |

No specification governs these six roots: they are FerroEHR's own design, and a
validator working from the published schemas has no element to check them
against. The gap is reported upstream in #4652; when openEHR publishes an
element, FerroEHR moves to it and says so here.

## Simplified formats (FLAT and STRUCTURED)

Beyond the canonical formats, the server implements the openEHR **Simplified
Formats**: template-driven JSON representations that use friendly field
identifiers (`vital_signs/body_temperature:0/any_event:0/temperature|magnitude`)
instead of full RM paths. Select them the same way as JSON/XML, with these media
types:

| Media type | Meaning |
|---|---|
| `application/openehr.wt.flat+json` | FLAT: one flat JSON object of `path: value` pairs |
| `application/openehr.wt.structured+json` | STRUCTURED: the same data as nested JSON |
| `application/openehr.wt+json` | A template rendered as Web Template JSON (template endpoints only) |

Where they work:

- **Compositions:** full round-trip. Commit with
  `Content-Type: application/openehr.wt.flat+json` (or `…structured…`) and read
  back with the matching `Accept`.
- **Template examples:** `GET …/definition/template/adl1.4/{id}/example` (and
  the ADL2 form) return the generated example in canonical JSON or XML, FLAT, or
  STRUCTURED, chosen via `Accept`. The example party of a demographic template
  comes in canonical JSON or XML only.
- **Template definitions:** `GET …/definition/template/adl1.4/{id}` with
  `Accept: application/openehr.wt+json` returns the Web Template document.
  `Accept: application/json` returns the same document (it is the only JSON
  representation of a template) under `Content-Type: application/json`: the
  response always carries the media type you asked for.
- **Contributions:** the CONTRIBUTION envelope itself stays canonical JSON; a
  simplified media type applies only to each composition payload inside
  `versions[].data`.

A composition read in a simplified format is not a complete copy. The Simplified
Formats have no key for a name the composition gives a node itself, the
hyperlink of a text, the time of a participation and the other details of a
feeder audit, so a FLAT or STRUCTURED read leaves them out. To change a stored
composition, read it as canonical JSON or XML, change that, and send it back.

Clinical content is never left out. A composition can hold an element, an entry
or a value that its Web Template has no path for: the cluster someone put in an
open archetype slot is the usual one, and the workflow details of an action are
another. A FLAT or STRUCTURED read of such a composition is answered with
**406 Not Acceptable**, and the problem names the RM path of each such content.
So is the read of an entry or a cluster with a name of its own, where the
template names one of that archetype and has an open slot for it beside: nothing
in the composition says which of the two it is. Where the template demands the
named one, none has its name, and the composition holds no more of that archetype
than it demands, it is taken for the named one, in a draft too. The read serves it
under the template's path, and a document written back gives it the template's
name. The same goes for what fills a slot beside an entry the template gives no
name.
Canonical JSON and XML hold the whole composition. [Upgrades](../upgrades.md#find-the-compositions-a-flat-read-will-refuse)
says how to find such compositions beforehand.

A write is held to the same: two values for one place are refused with **422**
and both paths are named. That is the case for two alternatives of one choice
element, for a second occurrence of a node that occurs once, and for a value
beside the `|raw` of the node that holds it.

The `ctx/` keys are defaults: they fill in what the document leaves out, and a
value stated at its own path stands. The `ctx/participation_…` keys are the default
of the composition's context and of every entry. That holds for a list too: a
context or an entry that states participations takes none from these keys. The
specification does not say whether such a default would add to a stated list, so
this is FerroEHR's own reading. A stated composer takes a name or an id it lacks from the
`ctx/composer_…` keys, unless these name somebody else.

Two rules to know when committing a composition in a simplified format:

- A FLAT/STRUCTURED payload cannot carry its own template id, so the
  **`openehr-template-id` request header is required**; the commit is rejected
  with **422** without it.
- **A document has a largest size**, beside the [body limit](#compressed-bodies):
  250,000 nodes, a key of 128 segments, and an instance index of 65,535. A node
  is one occurrence of one segment, and an index leaves an empty place for each
  occurrence before it that the document does not give, which counts as well.
  The documents of one CONTRIBUTION count together.
  Over it, the answer is **400** and names the key.
- **What a document copies has a largest size too:** the names and labels its
  template states for every instance of a node, and what `ctx/` states for every
  entry, take at most 16 MiB together. Over it, the answer is **400** and names
  the limit.
- There is **no `?format=` query parameter**: format selection is done
  exclusively through the standard `Accept` and `Content-Type` headers.

Requests naming a media type the endpoint does not support are answered with
**415 Unsupported Media Type** (request body) or **406 Not Acceptable** (response
format), with a body naming the formats that endpoint does support. EHR,
EHR_STATUS, directory, and demographic resources have no simplified
representation (the format is generated from an operational template, which
those resources do not have). They speak canonical JSON/XML only.

The query API is **JSON only**: it does not accept XML or the simplified media
types.

## Compressed bodies

The server compresses a response with gzip or Brotli when your client sends
`Accept-Encoding` naming one, for bodies of 1 KiB and more.

A COMPOSITION is stored as gzip. A canonical JSON read whose `Accept-Encoding`
admits gzip at a weight no other coding exceeds is sent those stored bytes
with `Content-Encoding: gzip`, so the server neither decompresses nor
compresses it. A client that takes no gzip is sent the decompressed JSON,
which the server keeps after the first such read of a version. Both codings
decode to the same bytes and carry the same weak `ETag`, so an
`If-None-Match` naming it answers `304 Not Modified` in either.

You can compress a request body too. Send it with `Content-Encoding: gzip`
(or `x-gzip`) or `Content-Encoding: br`, and the server decodes it before
any route reads it, so a compressed commit stores the same version as the
uncompressed one. An IPS composition commit of 128,474 bytes is 8,483 bytes
in gzip.

```shell
# Commit a composition compressed with gzip
gzip -c composition.json | curl -u ferroehr:ferroehr \
  -H 'Content-Type: application/json' \
  -H 'Content-Encoding: gzip' \
  --data-binary @- \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/$EHR_ID/composition
```

- Any other content coding, or more than one, is answered **415 Unsupported
  Media Type** with `Accept-Encoding: gzip, br` naming the codings the server
  decodes (RFC 9110 §15.5.16, RFC 7694 §3).
- The body limits hold the **decoded** size: a body that decodes past
  [`api.body_limit`](../installation/config-server.md#api) or
  `server.body_limit` is answered **413**, and the server stops decoding at
  the limit.
- A body that does not decode in the coding it names is answered **400**.

An operator turns this off with `server.request_decompression = false`
([the `[server]` section](../installation/config-server.md)).

## The `Prefer` header

Write operations (create/update) accept a `Prefer` header controlling the
response body. Its default is `return=minimal`:

| `Prefer` value | Effect |
|---|---|
| `return=minimal` (default) | Empty body; the identifier is in `ETag`/`Location`. Status **204** on update, **201** on create. |
| `return=representation` | The full created/updated resource in the body, status **200**/**201**. |
| `return=identifier` | Just the resource identifier object: `{"uid": "…"}` (templates: `{"template_id": "…"}`). Status **200**/**201**, never 204. |

Use `return=representation` when you want the server-completed object back (with
its assigned version id and any server-set audit fields); use `return=minimal`
for throughput when you only need the id.

`return=identifier` always comes back with a body, so it never uses 204: an
update that would answer 204 under `return=minimal` answers **200** with the
identifier object instead. Under an XML `Accept` the identifier body is the
equivalent single element, `<uid>…</uid>`.

Every write response names the preference the server actually applied in a
**`Preference-Applied`** header (`return=representation`, `return=identifier`, or
`return=minimal`), so a client can tell what it got without sniffing the body.
The header reports what the response *did*: a request with no `Prefer` gets
`return=minimal` (the default behaviour), and where an identifier cannot be
produced at all (an item-tag collection has no uid, for instance) the server
applies and reports `return=minimal` rather than claiming an identifier response
it did not send.

### `Prefer: resolve_refs`

Contribution reads return their `versions` as `OBJECT_REF`s by default. Add
`resolve_refs` to the `Prefer` header (it combines with the `return=…` token,
e.g. `Prefer: return=representation, resolve_refs`) and the response carries the
full VERSION objects instead: one round trip instead of one per version. A
version created here resolves to an `ORIGINAL_VERSION`; one this server received
from another system resolves to the `IMPORTED_VERSION` that wraps it (see
[Imported versions](#imported-versions)).

## `ETag` and `If-Match`: optimistic concurrency

openEHR objects are versioned, and updates use HTTP preconditions to prevent
lost updates:

- Every read and successful write returns an **`ETag`** header carrying the
  object or version identifier as a *weak* ETag, `W/"…"`.
- Updating or deleting a versioned object requires an **`If-Match`** header set
  to the **current** version id. Both the weak form and a bare quoted value are
  accepted; echoing the `ETag` you received works either way:

  ```text
  If-Match: W/"8849182c-82ad-4088-a07f-48ead4180515::your.system::2"
  If-Match: "8849182c-82ad-4088-a07f-48ead4180515::your.system::2"
  ```

  The value is one whole version id. A version number alone (`"2"`), a
  lower-case `w/` and a header sent twice are a **400**, and the write does not
  run.

- If the object has moved on since you read it, the write fails with **412
  Precondition Failed** and the *current* version id in the response `ETag`.
  Re-read, reconcile, and retry against the new version.

A **`Location`** header is emitted only when a resource is **created**. Reads
and deletes identify the version through `ETag` alone, so do not expect
`Location` on them; the `ETag` is the authoritative identifier.

## `Last-Modified`: when the version was committed

Alongside the `ETag`, versioned responses carry a **`Last-Modified`** header in
the standard HTTP-date form (`Wed, 22 Jul 2009 19:15:56 GMT`). Its value is the
commit time of the version being served (the audit `time_committed` of that
`VERSION`), so it changes exactly when the `ETag` does.

You get it on:

- every `VERSION` read (`…/versioned_composition/{uid}/version[/{version_uid}]`,
  `…/versioned_ehr_status/version[/{version_uid}]`) and revision history read;
- every COMPOSITION, `EHR_STATUS`, and DIRECTORY read, including the FLAT and
  STRUCTURED representations, which describe the same version;
- every write of those resources (create, update, and the delete `204`), and the
  EHR create `201`;
- every CONTRIBUTION, both the read and the commit `201`, where the value is
  the contribution audit's commit time. On a contribution commit you get the
  header under either `Prefer` setting; with `return=minimal` there is no
  response body, so the header is the only place the commit time appears.

Resources that are not versioned do not carry it: `GET /ehr/{ehr_id}` returns the
weak `ETag` (built from `EHR.ehr_id.value`) but no `Last-Modified`, because the
`EHR` root object has no commit audit of its own.

Template responses (ADL 1.4 and ADL2) carry a weak `ETag` keyed on the template
identifier; for ADL2 it is the **resolved** artefact id, so requesting a template
by a partial id or a major-version prefix still gives you an `ETag` that changes
when the served artefact changes.

> [!NOTE]
> Version ids normally end in a plain trunk number (`…::2`), but openEHR version
> trees can **branch**: when a version that was created on another system is
> modified locally, the server forks a branch and the new version id ends in a
> three-part tree id (`…::2.1.1`). Treat the version id as an opaque token
> (echo it back in `If-Match` exactly as received) and it works the same for
> trunk and branch versions. `ALL_VERSIONS` queries and version reads return
> branch versions alongside trunk ones. The *latest* version of an object is the
> one added last, on the trunk or a branch: a read by object id, a query, a list
> and `If-Match` all mean that one. The next change of `…::2.1.1` is `…::2.1.2`.

## Imported versions

Most versions are created here, and a `VERSION` read returns them as an
`ORIGINAL_VERSION`. A version that arrived from **another** system (through an
EHR Extract import) is a copy, and openEHR wraps a copy: the server commits it
as an **`IMPORTED_VERSION`** and the version resource serves that wrapper. Both
shapes appear at the same URLs
(`…/versioned_composition/{uid}/version[/{version_uid}]`,
`…/versioned_ehr_status/version[/{version_uid}]`) and in a `resolve_refs`
contribution read, so branch on `_type`:

```json
{
  "_type": "IMPORTED_VERSION",
  "contribution": { "_type": "OBJECT_REF", "type": "CONTRIBUTION", "…": "…" },
  "commit_audit": { "_type": "AUDIT_DETAILS", "…": "…" },
  "item": {
    "_type": "ORIGINAL_VERSION",
    "uid": { "_type": "OBJECT_VERSION_ID", "value": "…::source.example.org::1" },
    "contribution": { "_type": "OBJECT_REF", "type": "CONTRIBUTION", "…": "…" },
    "commit_audit": { "_type": "AUDIT_DETAILS", "…": "…" },
    "data": { "…": "…" }
  }
}
```

Two acts, kept apart on purpose:

- the **wrapper's** `contribution` and `commit_audit` are *this* server's act of
  importing: our system id, the importing user, the instant the import landed
  here, change type `249|creation|`;
- **`item`** is the received `ORIGINAL_VERSION`, byte-for-byte as it was sent,
  keeping the source system's contribution reference, commit audit and
  signature.

Three consequences worth designing for:

- **An `IMPORTED_VERSION` has no `uid` of its own.** It shares the wrapped
  version's identity, so read the version id from `item.uid.value`. The `ETag`
  still carries that id, so the `If-Match` round trip is unchanged.
- **Times are local.** `VERSIONED_OBJECT.time_created`, `Last-Modified`, the
  revision history and every as-of-instant read report when the version became
  available *here*, never the source system's earlier clock, so a query for the
  record's state at a past instant returns what this repository actually held
  then. The original committal is still there, inside `item.commit_audit`.
- **An export unwraps.** EHR Extracts carry `ORIGINAL_VERSION`s, so exporting an
  imported version ships the wrapped original verbatim; the receiving system
  creates its own wrapper. Wrappers never nest.

## Commit metadata headers

When you commit through the direct resource endpoints (EHR creation,
composition, EHR_STATUS, directory), the server builds the version's audit for
you. Two request headers let you set parts of it: **`openehr-version`** for the
version's own attributes and **`openehr-audit-details`** for the commit audit.
The value is a comma-separated list of `attribute.subkey="value"` pairs (quoted
values may contain commas; the header may repeat, and repeats are merged):

```text
# Commit a composition as a draft (lifecycle state "incomplete", code 553)
openehr-version: lifecycle_state.code_string="553"

# Name the committer, describe the change, and stamp the source system
openehr-audit-details: committer.name="John Doe",description.value="Corrected dosage",system_id="pas.example.org"
```

A draft may lack mandatory values, so an application can save a half-filled form
and finish it later: a composition in canonical JSON, FLAT or STRUCTURED, and a
directory, party or party relationship in canonical JSON. What a draft does hold
is still checked, and the `PUT` that completes it, with state `532` or no state,
is checked whole. Canonical XML demands every value its schema does, also of a
draft.

The attributes the server merges:

| Header | Attribute | Sub-keys |
|---|---|---|
| `openehr-version` | `lifecycle_state` | `code_string`, and `value` beside it |
| `openehr-audit-details` | `change_type` | `code_string`, and `value` beside it |
| `openehr-audit-details` | `description` | `value` (or a bare value) |
| `openehr-audit-details` | `committer` | `name`, `external_ref.id`, `external_ref.namespace` (defaults to `demographic`), `external_ref.type` (defaults to `PERSON`) |
| `openehr-audit-details` | `system_id` | (bare value) |

Anything else is refused with a **400** and nothing is committed: an attribute
the header does not have (a misspelt one, `time_committed`, which the server
sets), one given twice, a `value` without its `code_string`, a reference without
its `external_ref.id`, and a value that is not closed with a quote. A code that is
none of its openEHR group is a **422**, and so is a `value` that openEHR gives
another code of the group, such as "modification" beside `249`. Any other `value`
is kept and served as you sent it, in every read and format. A header takes ASCII
only, so state a text with other letters in a CONTRIBUTION. Without one the
version carries the English rubric the openEHR terminology gives the code.

A client-supplied `system_id` is merged into the commit audit, useful when a
gateway commits on behalf of a source system; when absent, the server stamps its
own system id. An empty `system_id=""` is refused with a **422**, as on a
CONTRIBUTION: leave the key out to get the server's.

Both EHR creates (`POST /ehr` and `PUT /ehr/{ehr_id}`) accept the headers too:
creating an EHR commits its EHR_STATUS and EHR_ACCESS in a contribution, so the
supplied description, committer, and system id land on that commit, and
`openehr-version` sets the new EHR_STATUS version's lifecycle state. The
`change_type` on a create is constrained to `249|creation|` (a create commits a
first version), so restating `249` is accepted while any other change type is
rejected. A `DELETE` accepts the headers as well: a logical delete commits a
`523|deleted|` version, and the audit metadata rides with it.

A `PUT` that updates a resource commits `251|modification|` unless the client
states `250|amendment|` or `253|unknown|`. A change type that contradicts the
method (`249|creation|` or `523|deleted|` on an update) is refused with a **400**.
So are `252|synthesis|`, `666|attestation|`, `816|restoration|` and
`817|format conversion|` on any direct method: commit such a version through the
CONTRIBUTION endpoint, whose audit states its change type explicitly.

> [!NOTE]
> openEHR itself deprecated an earlier spelling of these headers in
> Release-1.0.3: the attribute sat in the header *name*
> (`openEHR-VERSION.lifecycle_state: code_string="553"`,
> `openEHR-AUDIT_DETAILS.committer: name="John Doe"`, and the bare
> `openEHR-AUDIT_DETAILS`). The specification keeps them available for backward
> compatibility and so does this server, so an older client keeps working. The
> forms merge, and where both give one attribute the value-form header above wins.

## Item tags via headers

Item tags (small `key`/`value` annotations, optionally pointing at a node inside
the data via `target_path`) can ride the same request as a write, so tagging
does not need a second round trip (the dedicated endpoints are in
[Resource walkthroughs](resources.md#item_tag)). Two headers carry them:

- **`openehr-item-tag`:** tags targeting the versioned object;
- **`openehr-version-item-tag`:** tags targeting the version being committed.

The value is a `;`-separated list of tags, each a comma-separated set of
`key="…"`, `value="…"`, and optional `target_path="…"` pairs:

```text
openehr-version-item-tag: key="diagnosis",value="confirmed",target_path="/content[0]"; key="reviewed",value="true"
```

They are accepted on the EHR-group change-controlled writes (composition
create/update, EHR_STATUS update) and on demographic party writes. They do not
apply to a directory, which has no tag operations: a directory write neither
reads nor returns them, and tags an earlier release candidate stored on one stay
listed in `GET /ehr/{ehr_id}/tags`. Sending the header with an **empty value** removes all tags. The
content and its tags are stored together or not at all: a defective tag, or an
attribute other than these three, refuses the whole request. A tag is identified by its `key`
and `target_path` together, and a list with one tag twice is a **422**.

The two headers address **different targets**, so the response echo keeps them
apart: `openehr-item-tag` confirms the tags now stored on the versioned object,
`openehr-version-item-tag` those stored on the version just committed, and a
header you did not send is not echoed at all.

## Error responses

Errors use conventional HTTP status codes (see the summary in
[Resource walkthroughs](resources.md#status-code-summary)) with one body
shape on every openEHR and extension route: RFC 9457
[problem details](https://www.rfc-editor.org/rfc/rfc9457), media type
`application/problem+json`. The body is JSON, so a client that sends
`Accept: application/json` reads it as well. The FHIR routes under
`/ferroehr/rest/fhir/r4/` answer a FHIR `OperationOutcome` instead.

```json
{
  "type": "https://ferroehr.eu/docs/latest/using-the-api/problems.html#validation-failed",
  "title": "The content fails validation",
  "status": 422,
  "detail": "the content fails validation at 2 path(s); a request with `Prefer: return=representation` receives each path and its violation",
  "instance": "urn:uuid:0190a6f3-7c1e-7d7a-9f43-1c5b8a2e4d10"
}
```

- `type` names the problem. A refusal you can act on has a FerroEHR type,
  documented on [Problem types](problems.md); every other error is
  `about:blank`, whose `title` is the status phrase, such as `Not Found`.
- `title` is the same for every occurrence of a type; `detail` explains this
  occurrence.
- `status` repeats the HTTP status.
- `instance` is the server's request id, the one the `X-Request-Id` response
  header and the server log carry, so an operator can find the request.

The openEHR REST specification lets a server return additional error details
when the request carries `Prefer: return=representation`. FerroEHR does: with
that header, a problem carries its extension members, and the response says
`Preference-Applied: return=representation`.

- `validation-failed` lists every violation in `errors`, as
  `{"path": …, "detail": …}`, so a client can point the user at the exact
  offending node. Its `detail` then ends after the number of paths, without
  the advice to send the header:

  ```json
  "errors": [
    { "path": "/content[0]/data/events[0]/data/items[1]/value/magnitude", "detail": "value out of range" },
    { "path": "/content[0]/data/events[0]/data/items[2]/value/defining_code", "detail": "code not in group" }
  ]
  ```

  A refusal from the
  [data-minimisation rules](../installation/config-privacy.md) uses the same
  list, with one entry per finding, and deliberately never echoes the value
  that matched: repeating it would carry the identifier into the response
  body, the access log and the traces.
- `aql-invalid` gives the byte range of the AQL text it points at as
  `position`, `{"start": …, "end": …}`.
- `version-conflict` names the latest version as `current_version`, the same
  value its `ETag` carries.

No problem carries a stack trace, SQL, a server path or a value from the
store: a server fault is a `500` with a fixed detail.

Match on the HTTP status first, then on `type`; read `detail` for the
human-readable explanation.

### `405` always names the allowed methods

Every `405 Method Not Allowed` carries an `Allow` header listing the methods the
target resource currently supports, as
[RFC 9110 §15.5.6](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.5.6)
requires, so a client can discover the right method without guessing:

```http
HTTP/1.1 405 Method Not Allowed
Allow: GET,HEAD,PUT
Content-Type: application/problem+json

{ "type": "about:blank", "title": "Method Not Allowed", "status": 405, "detail": "the request method is not allowed on this resource" }
```

Whether a method is served depends on the resource, never on your credential.
With authentication on, an authenticated request with a method the resource
does not serve gets this `405` whatever its token grants; the role and SMART
scope checks apply only to a served method. A request without a credential is
still `401`.

When a resource is switched off by configuration (the
[admin API](../operations-admin-apis.md) with `FERROEHR__API__ADMIN=false`),
the header is present but **empty**, which
[RFC 9110 §10.2.1](https://www.rfc-editor.org/rfc/rfc9110.html#section-10.2.1)
defines as "the resource allows no methods": nothing you can send to that path
will be served until the gate is opened.

A method the server does not recognize at all is answered `405` as well (with
`Allow`), not `501`. The openEHR spec suggests `501` there, but the two rules it
states overlap for any method outside its own list, and a blanket `501` would
also mislabel requests to paths that simply do not exist and are owed a `404`.
`501 Not Implemented` remains reserved for a recognized operation this server
does not implement.
