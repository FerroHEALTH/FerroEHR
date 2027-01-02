# Templates & validation

A template is what tells FerroEHR what clinical data to accept. Before you can
commit a composition, you upload the **Operational Template (OPT)** it conforms
to; from that template the server derives everything it needs to validate
incoming data and to describe the data's shape to client applications. This
chapter covers uploading and retrieving templates in both ADL generations, the
derived WebTemplate, the convenience FLAT and STRUCTURED composition formats, and
how validation behaves on commit. If templates and archetypes are new to you,
read the [openEHR primer](concepts/openehr-primer.md) first.

<!-- toc -->

## Uploading an OPT 1.4 template

FerroEHR ingests templates in the **OPT 1.4** XML format. Upload one with
`Content-Type: application/xml`:

```shell
curl -u ferroehr:ferroehr -i \
  -H 'Content-Type: application/xml' \
  --data-binary @vital_signs.opt \
  http://localhost:8080/ferroehr/rest/openehr/v1/definition/template/adl1.4
```

The upload takes OPT XML and nothing else: a request declaring another payload
type (`Content-Type: application/json`, say) is refused with **415 Unsupported
Media Type** before the template is parsed. `text/xml` works the same as
`application/xml`, and omitting the header altogether is fine; the endpoint has
only one body format.

A successful upload returns **201 Created** with the id in `ETag` and
`Location`. Add `Prefer: return=identifier` when you only need the id back; the
response body is then the JSON identifier object:

```json
{ "template_id": "vital_signs" }
```

(`return=representation` returns the stored OPT XML; the default is an empty
body.) Uploading a template whose id already exists returns **409 Conflict**;
templates are immutable once loaded. Template ids are compared
**case-insensitively** (the stored casing is preserved), so uploading a
case-variant of an existing id (`Vital_Signs` against a stored `vital_signs`)
is also a **409 Conflict**, not a second template.

### What "invalid template" means, and which status you get

The upload runs two distinct gates. Both answer **400 Bad Request**, the only
refusal ITS-REST 1.1.0 declares for the upload besides the 409 duplicate:

- **A payload that is not well-formed XML:** the server could not read it as
  XML at all.
- **A well-formed document that is not a valid operational template.** This
  covers both the structural check (foreign or
  duplicated top-level elements, a decoded OPT with an empty `template_id` or
  `concept`) and the full archetype-model artefact-validity catalogue:
  reference-model conformance of every constrained type and attribute,
  occurrence/cardinality consistency, terminology code definedness and language
  consistency, archetype-identifier well-formedness, and constraint pattern
  validity (temporal and duration patterns, boolean satisfiability, assumed
  values inside their own constraints). The response body lists the offending
  archetype-model rule codes (`VCARM`, `VATID`, `VCORM`, `Pattern_validity`, …)
  in the problem's `errors`, each with a human-readable `detail`; a request
  with `Prefer: return=representation` receives them
  ([Problem types](using-the-api/problems.md#validation-failed)).

The second gate also validates the template's **own meta-data** against the RM
resource-package invariants: the template's `language` (and every description
detail's) must be in the openEHR `languages` code set, `is_controlled` must
agree with the presence of a `revision_history`, and a `description` needs a
non-empty `original_author`, `lifecycle_state`, and at least one detail with a
non-empty `purpose`, with details keyed by distinct languages. Those refusals
carry the RM invariant name (for example
`RESOURCE_DESCRIPTION.Lifecycle_state_valid`) in `errors`. ADL 1.4
archetype source uploads enforce the same family; there, an empty
`purpose`/`use`/`misuse` string is reported as a named warning rather than
refused, because the empty string is how real-world 1.4 authoring spells
absence.

**A refusal lists everything it found, not the first thing.** `errors`
carries one entry per violation, so a template with an empty `use` and an empty
`misuse` reports both, and a code list with several duplicated codes names each
one. Fix the list, upload once. Two things are worth knowing about the shape of
that list:

- A constrained type the reference model does not have, or an attribute its
  parent type does not declare, makes every rule below it meaningless. Those
  violations say that the tree under them went unchecked, so a short list is
  never a claim that nothing else is wrong. Fix them and upload again.
- A template with more than 200 violations reports the first 200 and a final
  `TRUNCATED` entry saying so.

### What an OPT 1.4 export may carry

FerroEHR reads an OPT 1.4 as the AM Release-1.4 schemas of the ITS-XML
development master define it, so exports from different modelling tools load as
they are:

- **Ordinal and scale symbols.** The `symbol` of a `C_DV_ORDINAL` or
  `C_DV_SCALE` entry is a code. It is written with a `defining_code`, whose
  `<value>` text may be filled, empty or absent, or as a bare `terminology_id`
  and `code_string`. Without a text, the label a user sees comes from the
  template's `term_definitions`.
- **Scales.** `C_DV_SCALE` pairs each symbol with a decimal number, and a
  committed `DV_SCALE` must match one of the pairs.
- **Units.** A quantity's unit may name its `units_system` and
  `units_display_name`; the Web Template labels the unit with the display name.
- **Timezones.** `timezone_validity` is a word (`mandatory`, `optional`,
  `prohibited`, `disallowed`) or one of the codes `1001`, `1002` and `1003`.
- **`match_negated`.** Some tools still write this legacy element. `false` is
  read past, and `true` is refused, because AOM 1.4 cannot express a negated
  match.

A template is judged by the schema of its own namespace. Two rules hold only for
a template in the `http://schemas.openehr.org/v2` namespace, and an upload that
breaks one is refused with **400**, naming the element:

- Under the `development` profile, a `C_PRIMITIVE_OBJECT` must hold its `item`.
- An ordinal or scale symbol must not carry an empty `formatting`.

The upload makes these checks. A template that is already stored keeps working.

## Uploading ADL 2 artefacts

ADL 2 artefacts (archetypes, templates and operational templates) are accepted
as `text/plain` source on `…/definition/template/adl2` and validated by the full
ADL 2 engine: the source is parsed, then checked against the AOM2 validity
catalogue (phase-1 basic integrity, reference-model conformance, and, for a
specialised artefact whose parent is already loaded, specialisation
conformance).

Every failure mode answers **400 Bad Request**, the only refusal ITS-REST 1.1.0
declares for the upload besides the 409 duplicate:

- **A source that does not parse** carries the ADL syntax (`S`-prefixed) error
  codes.
- **A source that parses but fails validation** lists the AOM2 validity
  (`V`-prefixed) rule codes in its `errors`: `VARD`, `VCORM`, `VCARM`, `VACSD`
  and friends.
- **A template that grows too large when it is compiled** is refused by its size,
  as the table below says.

A template has a largest size once it is compiled, whatever the size of its source:

| What | At most | Over it |
|---|---|---|
| What one ADL 2 template copies: each `use_node` reference, each archetype that fills a node and each second redefinition of a node, as canonical JSON, with the path of each node and of each removed attribute | 32 MiB | **400** at the upload of a template, **422** at the upload of an archetype and at each use of a stored template that a newer archetype made too large |
| The Web Template of any template: its nodes, with the paths, ids and texts they repeat | 128 MiB | **400** at the upload of a template, **422** at the upload of an ADL 2 archetype and where a stored template is used |
| Empty SECTIONs in the generated example | 1,000 | **422** |
| The generated example as a FLAT document | 64 MiB, 250,000 nodes and 128 segments in one key | **422** |
| The steps that make the generated example: one for each child of each instance of a node, more where the node limits how many children it has or their paths are long | 4,000,000 | **422** |
| The texts that one COMPOSITION in FLAT or STRUCTURED, all those of one CONTRIBUTION together, or one generated example copies: the names, ids and labels the template states once for all instances of a node, and what `ctx/` states once for all entries | 16 MiB | **400** at a commit, **422** for an example |
| The FLAT or STRUCTURED form of a stored composition, or of all the compositions of one CONTRIBUTION together | 64 MiB | **406**; canonical JSON and XML have no such limit and still serve it |

By our estimate a composition with names of a usual length reaches the last limit where its
canonical JSON takes about half as much, or more. Read one that is refused as canonical JSON or XML.

A refusal names the limit it met. A source of kind `operational_template` holds its
copies already, so only the last six rows apply to it.
[Upgrades](upgrades.md#find-the-templates-that-are-too-large) says how to find a stored
template that is over a limit.

An **operational template** is accepted with and without a `specialize` clause. OPT2
defines the form without one ("there is no specialisation statement"), although
the root code of the text is still specialised, such as `id1.1`; the example of
ITS-REST 1.1.0 names the parent. The parent need not be stored. A stated one is
held to the rules: of another class it is `VSONCT`, and of another depth, once it
is stored, `VACSD`. Name the parent if you query by it: AQL finds the compositions
of a template by the archetype it specialises only through that clause.
- **A constraint on `property` under `DV_QUANTITY`** fails `VCARM`: no RM
  release defines that attribute, and AOM 2 has no `C_DV_QUANTITY`. It is the
  ADL 1.4 archetype-profile attribute `C_DV_QUANTITY.property`, which some
  1.4 to 2 converters copy into ADL 2. The error names the path and points you
  to the archetype's ADL 1.4 source: upload that as an
  [archetype source](#archetype-sources-a-ferroehr-extension), and its
  conversion to ADL 2 drops the property.
- **A description without an author or a lifecycle state** fails validation
  under the default `development` profile, and the `errors` name
  `RESOURCE_DESCRIPTION.Original_author_valid` or
  `RESOURCE_DESCRIPTION.Lifecycle_state_valid`. BASE 1.3.0 states both; the
  `stable` profile's BASE 1.2.0 states neither, so it accepts such a source.

Every archetype a template or archetype fills a slot with or references
through `use_archetype` must already be loaded (AOM2 rule `VARXR`), so upload
the archetypes before the templates built on them. A template naming one the
CDR does not hold is refused with a 400 whose `errors` carry one `VARXR` entry
per missing archetype id.

A reference may name its archetype down to the major version only
(`openEHR-EHR-OBSERVATION.bp.v1`). With several releases of that archetype
loaded, it resolves to the newest release of that major version (`v1.10.0`
before `v1.9.0`, and never `v2.0.0`), a release before a release candidate. A
reference with a minor or patch version (`.v1.2`, `.v1.2.3`) narrows the match
to it, and an alpha or beta version is matched only by its full id. A
reference to a major version no loaded release carries is a missing archetype.
Two major versions of one archetype are two archetypes, so one template may
reference both (`.v1` and `.v2`), each resolving to its own release. A
reference resolves within one namespace: the one it names, or, when it names
none, the namespace of the archetype or template that makes it.

A duplicate artefact id returns **409 Conflict**.

A loaded ADL 2 template is retrieved in either of two representations, chosen by
`Accept`: the stored ADL 2 **source** (`text/plain`, the default) or the
**operational template as JSON** (`application/json`). `Accept: application/xml`
has no declared body here and is a **406**. A template whose constituent
archetype was deleted after its upload cannot be compiled: its JSON form and
its example answer **422**, and with `Prefer: return=representation` the
`errors` list one `VARXR` entry per missing archetype, its `detail` the
archetype id. Upload the archetype again to restore it. A partial `template_id` resolves to
the latest matching version, and a separate route addresses a version
explicitly:

```shell
# The ADL 2 source, verbatim
curl -u ferroehr:ferroehr -H 'Accept: text/plain' \
  http://localhost:8080/ferroehr/rest/openehr/v1/definition/template/adl2/openEHR-EHR-COMPOSITION.t_vitals.v1.0.0

# The operational template as JSON, latest version matching the partial id
curl -u ferroehr:ferroehr -H 'Accept: application/json' \
  http://localhost:8080/ferroehr/rest/openehr/v1/definition/template/adl2/openEHR-EHR-COMPOSITION.t_vitals.v1

# Resolved inside one SemVer version (exact, or a `{major}` / `{major}.{minor}` prefix)
curl -u ferroehr:ferroehr -H 'Accept: text/plain' \
  http://localhost:8080/ferroehr/rest/openehr/v1/definition/template/adl2/openEHR-EHR-COMPOSITION.t_vitals/1.0
```

A version on that route that is no SemVer and no `{major}` or `{major}.{minor}`
prefix (`v1.x`, `01`) is a **400**; a well-formed version that is not stored is
a **404**.

> [!NOTE]
> The Basic-authenticated examples on this page run against the quickstart,
> whose user holds `user/template-*.cruds`. The template family is
> scope-governed on every deployment: a caller, Basic or bearer, whose scopes
> grant no `template-` access answers `403`. See
> [SMART App Launch](smart-app-launch.md#what-each-route-requires).

## Listing templates

```shell
# List all templates
curl -u ferroehr:ferroehr \
  http://localhost:8080/ferroehr/rest/openehr/v1/definition/template/adl1.4

# Filter and page the list
curl -u ferroehr:ferroehr \
  'http://localhost:8080/ferroehr/rest/openehr/v1/definition/template/adl1.4?template_id=vital*&offset=0&fetch=20'

# Get the canonical OPT XML for one template
curl -u ferroehr:ferroehr -H 'Accept: application/xml' \
  http://localhost:8080/ferroehr/rest/openehr/v1/definition/template/adl1.4/vital_signs
```

Both list endpoints (ADL 1.4 and ADL 2) accept the same three filters
(`template_id`, `concept`, and `version`, each a glob pattern with `*` wildcards)
plus `offset` (rows to skip, default 0) and `fetch` (maximum rows; absent or 0 =
all). The filters AND together. An offset past the end of the match set is an
empty list, not an error.

> [!NOTE]
> When the `version` parameter is absent, the list collapses to the **latest
> version** of each template (the highest `.vN` axis of its `template_id`). Pass
> `version=*` to list every stored version, or a partial glob (`version=*.v1*`)
> to select specific ones.

## Deleting a template

Deletes are deliberately not part of the openEHR definition API, and FerroEHR
serves no route for them. A command does each:

- `ferroehr definitions delete-template TEMPLATE_ID` removes an **OPT 1.4**
  template;
- `ferroehr definitions delete-artefact ARTEFACT_ID` removes an **ADL 2**
  archetype, template or operational template;
- `ferroehr definitions delete-archetype ARCHETYPE_ID` removes an **ADL 1.4**
  archetype.

Whoever runs the server runs them, each with `--operator NAME`, whom the audit
record names.

A template is not deleted while any committed version still references
it, and the message names how many versions still hold the reference.
A physical delete can never orphan committed clinical data. The count spans
archived content too, so an archived composition's template cannot be deleted out
from under it. Delete the compositions first.

An ADL 2 artefact is not deleted either while another stored
artefact still needs it, and the message names every one of
them. An artefact needs another when it does not compile without it: a
template or archetype that fills a slot with it or references it through
`use_archetype`, a specialised archetype whose parent it is, and every
artefact built on one of those. So an archetype a stored template uses is not
deleted, and a specialised archetype keeps its parent. Delete the dependents
first; an archetype nothing uses deletes at once. A stored
operational template inlines its archetypes and needs none of them.

### Repairing a stored ADL 2 artefact

FerroEHR stores the id and the specialisation parent of an ADL 2 artefact beside its source.
When one of them is damaged in the database, a query on an archetype the artefact may
specialise is refused, since its answer could lack data. The log of the start, the
`archetype_lineage` health check and the refused query name the artefact, and

```shell
ferroehr definitions repair-artefact ARTEFACT_ID --operator NAME
```

derives both from the stored source again. It works while other artefacts and committed
versions use the artefact, because the source stays as it is. An artefact that is stored as
its source says is refused, and so is one whose source does not read either: that one comes
back from a backup only.

## Archetype sources (a FerroEHR extension)

An ADL 2 archetype is stored with the templates built on it: [`ferroehr definitions
load`](installation/config-cli.md#ferroehr-definitions-load) takes it as a file, and
`POST /definition/template/adl2` in a request.

An **ADL 1.4 archetype** is stored to be converted to ADL 2. ITS-REST defines no archetype
routes, so the upload is our own, under the extensions root
`/ferroehr/rest/extensions/v1`: `POST /definition/archetype/adl1.4` with the source as
`text/plain`.

- **The archetype id is the client's, never assigned.** The upload reads it out of the
  source's own `archetype` header, and a re-upload of the same id **replaces** it, which a
  SMART token needs `template-*.cu` for. Success is **201** with the id in the body.
- **Writes respect the read-only role.** A principal carrying the configured
  read-only role is refused **403** before the store is touched. An upload that does
  not parse or fails the phase-1 validity catalogue is **422**.
- **No route lists the archetypes or answers a source.** Keep the sources where you
  author them.

### Converting ADL 1.4 to ADL 2 (a FerroEHR extension)

A read-only route, also under the extensions root, converts a stored ADL 1.4
archetype to ADL 2: `GET /definition/archetype/adl1.4/{archetype_id}/adl2`.
For a template, read its OPT with `GET /definition/template/adl1.4/{template_id}`
(`Accept: application/xml`) and convert it with `convert_opt_to_adl2` of the
`openehr-adl` crate, which answers one ADL 2 source per archetype root.

```bash
curl -s -H "Authorization: Bearer $TOKEN" \
  "$FERROEHR/ferroehr/rest/extensions/v1/definition/archetype/adl1.4/openEHR-EHR-OBSERVATION.blood_pressure.v1/adl2"
```

The answer is `application/json`:

- `roots`: one entry per converted archetype. For a template, the top root
  comes first and the embedded roots follow in document order. Each entry
  carries:
  - `archetype_id`;
  - the ADL 2 source in `adl2`;
  - the conversion `log`: the at-codes minted for external terms, the
    value-set codes and the notes;
  - `conversion_details`: the record of the conversion, under
    `source_model` (the converted archetype id, or the template id for a
    template's roots), `tool` (the converter's name and version) and `time`,
    plus everything the conversion dropped or changed, such as a term binding
    outside the root's codes or an occurrences cap.
- `structure`: the slot fills that joined the roots in the template. An ADL
  1.4 template embeds each archetype, and the converted roots replace the
  embedded child with a slot, so this list keeps which archetype filled
  which slot. It is empty for an archetype.

An id nothing is stored under answers **404**. A stored source that no
longer converts answers **422**, the status an archetype upload answers
for a source it cannot accept. ADL 1.4 writes a specialised archetype in
flat form and ADL 2 in differential form, so the route reduces a specialised
archetype against the conversion of its stored parent. Upload the parent
first: without it the route answers **422** and names the parent. A
specialised archetype whose stored parent
lacks a term code the archetype introduces without its specialisation dots
(`at0006` where depth 1 needs `at0.1`) also answers **422**: AOM 1.4 requires
the dots on every code a specialisation adds. The routes only read, so the
read-only role may call them.

Each converted archetype is at-coded ADL 2.4: it keeps every ADL 1.4 node
and value code as written, so a composition recorded against the ADL 1.4
archetype validates unchanged against a template built over the conversion.
The ADL 2 specification makes the at-coded system the openEHR primary code
system and states that at-coded ADL 2.4 is fully backwards compatible with
RM data created from ADL 1.4 archetypes. A converted archetype carries the
full version its ADL 1.4 `revision` item states, so
`openEHR-EHR-EVALUATION.device_summary.v0` with revision `0.0.1-alpha`
converts to `openEHR-EHR-EVALUATION.device_summary.v0.0.1-alpha`. A template
names a pre-release such as this one by that full identifier, since a
major-version reference never reaches an alpha or beta version.

The description meta-data follows the conversion rules of the AOM 2
specification (Release 2.3 changes): each line of a translation's
`other_contributors` detail becomes one entry of that translation's
`other_contributors`, and the original language's copyright becomes the
archetype's copyright. A translation's copyright that differs from it stays
with that translation, and an identical one is dropped.

**No openEHR specification defines the rest of the conversion.** The ADL 2
specification says ADL 1.4 archetypes must be convertible, and the AOM 2
specification sets the meta-data rules above, but no text sets the
constraint algorithm or a route for it. Both routes and the rest of the
conversion are FerroEHR's own design, and they are excluded from openEHR wire
conformance.

## The WebTemplate

The **WebTemplate** is a JSON description of a template that is far easier for
application code to consume than raw OPT XML: it lists every field with its
path, type, cardinality, allowed values, and labels, which is exactly what you
need to render a form or map data. Request it with the WebTemplate media type:

```shell
curl -u ferroehr:ferroehr \
  -H 'Accept: application/openehr.wt+json' \
  http://localhost:8080/ferroehr/rest/openehr/v1/definition/template/adl1.4/vital_signs
```

The WebTemplate is part of openEHR's own **Simplified Formats**
sub-specification of ITS-REST 1.1.0, and FerroEHR emits its metadata format
version `2.3` as that specification defines it, so tooling written against the
standard model works unchanged.

`Accept: application/json` on the same URL returns that identical WebTemplate
document (it is the only JSON representation of a template) but labelled
`Content-Type: application/json`, the type you asked for. Use
`Accept: application/xml` for the canonical OPT instead.

You can also fetch an **example composition** for a template (a skeleton
instance you can fill in) from
`GET /definition/template/adl1.4/{template_id}/example`. The same endpoint exists
for ADL 2 templates at `GET /definition/template/adl2/{template_id}/example`: the
stored operational template is turned into a WebTemplate and walked into an
example composition. Both serve any of canonical JSON/XML, FLAT, or STRUCTURED
(via `Accept`) and take the same two query parameters: `type`
(`input`/`output`) and `detail_level` (`required`/`medium`/`complete`).

The example carries every attribute and node the template makes mandatory, so
it passes the server's own validation. A template whose mandatory content
only an archetype slot admits cannot be filled by any example.

A demographic template (one rooted at `PERSON`, `ORGANISATION`, `GROUP`,
`AGENT` or `ROLE`) gets an example party of that class instead, in canonical
JSON or XML. An example `ROLE` carries a placeholder `performer`, which the
reference model makes mandatory. Every example party carries one identity,
even at `required` when the template marks its identity optional, because the
reference model admits no party without one; a party template that
constrains no identity at all answers `400 Bad Request`. The Simplified Formats map no party class,
so `Accept: application/openehr.wt.flat+json` or `…structured+json` on a party
example answers `406 Not Acceptable`.

A template whose root is neither a `COMPOSITION` nor a party class (an
OBSERVATION or a SECTION, for example) has no example: the endpoint answers
`400 Bad Request` naming the root, because the example the specification
defines is an instance of a versioned-object class such as `COMPOSITION`,
which such a template does not describe.

## Composition formats

When committing or retrieving a composition, the canonical openEHR JSON (or XML)
is always available, but two flatter formats are offered for convenience, keyed
to a template:

- **FLAT (simSDT):** `application/openehr.wt.flat+json`. The whole composition
  as a single flat map of `path|attribute → value`, which is compact and easy to
  produce from a form. For example:

  ```json
  {
    "vital_signs/blood_pressure/any_event:0/systolic|magnitude": 120,
    "vital_signs/blood_pressure/any_event:0/systolic|units": "mm[Hg]",
    "vital_signs/blood_pressure/any_event:0/diastolic|magnitude": 80,
    "vital_signs/blood_pressure/any_event:0/diastolic|units": "mm[Hg]",
    "vital_signs/language|code": "en",
    "vital_signs/language|terminology": "ISO_639-1"
  }
  ```

- **STRUCTURED (structSDT):** `application/openehr.wt.structured+json`. The
  same data as a nested JSON tree that mirrors the template structure, rather
  than a flat map.

Send the matching `Content-Type` when committing, or the matching `Accept` when
retrieving, and the server converts between the flat/structured form and the
canonical composition. Both are defined by openEHR's **Simplified Formats**
sub-specification of ITS-REST, at the development master FerroEHR pins. That
specification text is the only authority the server follows here, and there is
no vendor-compatibility mode. A `DV_QUANTITY` carries its unit as `|units`; the
server still accepts the deprecated `|unit`, as the specification requires, and
logs a warning naming each key that uses it. The
canonical JSON and XML remain the full-fidelity wire format. They work against
both ADL 1.4 and ADL 2 templates: a FLAT or STRUCTURED commit keyed to an
ADL 2-registered template resolves and is validated against that template's
archetype constraints exactly as an ADL 1.4 commit is.

> [!NOTE]
> The FLAT and STRUCTURED formats are always relative to a template: the paths
> are template paths, and the target template comes from the
> `openehr-template-id` request header, without which a commit is a **400**. Use
> them for form-driven capture; use canonical JSON/XML for full-fidelity
> exchange and archival.

### Optional RM attributes (`_`-prefixed keys)

Beyond the template's own fields, FLAT and STRUCTURED carry the optional
reference-model attributes as `_`-prefixed path segments, round-tripping in both
directions. Indexed families take an `:n` suffix; sub-fields ride the usual
`|attribute` pipes:

```json
{
  "vital_signs/blood_pressure/_uid": "9fcc1c70-…",
  "vital_signs/blood_pressure/_link:0|type": "problem",
  "vital_signs/blood_pressure/_link:0|target": "ehr://…",
  "vital_signs/blood_pressure/any_event:0/systolic/_null_flavour|code": "253",
  "vital_signs/blood_pressure/any_event:0/systolic/_normal_range/lower|magnitude": 90,
  "vital_signs/blood_pressure/_other_participation:0|function": "witness",
  "vital_signs/blood_pressure/_other_participation:0|name": "Dr. Marcus Johnson"
}
```

Which families apply depends on the node they hang off:

| Host | Families |
|---|---|
| Any locatable node | `_uid`, `_link:n`, `_feeder_audit` |
| Any entry (observation, evaluation, instruction, action, admin entry) | `_work_flow_id`, `_guideline_id`, `_provider`, `_other_participation:n` |
| An instruction | `_expiry_time`, `_wf_definition` |
| An action | `_instruction_details`, and `_reason:n` on its state transition |
| An element | `_null_flavour`, `_null_reason` |
| A data value | `_mapping:n`, `_normal_range`, `_other_reference_ranges:n`, `_accuracy`, `_language`, `_encoding`, `_charset`, `_thumbnail` |
| Any party reference (a provider, a participation, the subject) | `_identifier:n` |
| The composition's event context | `_health_care_facility`, `_participation:n` |

An ACTION's `_instruction_details` carries exactly three suffixes on the field
itself: the instruction's path within its composition, that composition's uid,
and the activity id:

```json
{
  "encounter/procedure/_instruction_details|path": "/content[openEHR-EHR-INSTRUCTION.request.v1]",
  "encounter/procedure/_instruction_details|composition_uid": "4cdc3017-d8c5-4cd3-9900-f3bb7171d006",
  "encounter/procedure/_instruction_details|activity_id": "activities[at0001]"
}
```

An interval event additionally carries `|sample_count` (the number of samples the
interval summarises) alongside its `/width` and `/math_function` fields.

An element that records *why* a value is missing carries `_null_flavour` (and
optionally `_null_reason`) **instead of** a value (the reference model makes the
two mutually exclusive), and both directions preserve it:

```json
{
  "vital_signs/blood_pressure/any_event:0/systolic/_null_flavour|code": "253",
  "vital_signs/blood_pressure/any_event:0/systolic/_null_flavour|value": "unknown",
  "vital_signs/blood_pressure/any_event:0/systolic/_null_flavour|terminology": "openehr",
  "vital_signs/blood_pressure/any_event:0/systolic/_null_reason": "not asked"
}
```

The `_null_flavour` key holds even when the template constrains the null flavour,
for example to the four openEHR codes 253, 271, 272 and 273. That constraint
never adds a value alternative to the element: an element with one value type
keeps its own key (`…/systolic`, not `…/systolic/quantity_value`), and a
null flavour outside the template's list is refused on commit.

An element whose template allows several value types has one key per type
(`…/choice/quantity_value|magnitude`, `…/choice/coded_text_value|code`). A value
given on the element key itself (`…/choice: 5`) is refused with `422`, and the
problem names the alternatives. The same holds for any other node that takes no
value of its own, such as a cluster or an observation.

### Who the entry is about: `subject`

Every entry (observation, evaluation, instruction, action, admin entry) records a
subject. It defaults to the owner of the EHR, and while it stays the default it
does not appear on the wire at all. When an entry is about someone else (a
relative, a donor, a fetus) spell it out with the party suffixes:

```json
{
  "family_history/family_history/subject|name": "Susan Doe",
  "family_history/family_history/subject|id": "199",
  "family_history/family_history/subject|id_scheme": "HOSPITAL-NS",
  "family_history/family_history/subject|id_namespace": "HOSPITAL-NS",
  "family_history/family_history/subject/relationship|code": "10",
  "family_history/family_history/subject/relationship|value": "mother",
  "family_history/family_history/subject/relationship|terminology": "openehr"
}
```

A `/relationship` sub-path makes the subject a *related party*; additional
identifiers ride the `/_identifier:n` family; `|_type: "PARTY_SELF"` marks a
subject that is the EHR owner yet still carries an external reference.

### Context fields: `ctx/` shortcut or full path

The composition's event context is normally set through the `ctx/` shortcuts
(`ctx/time`, `ctx/setting`, `ctx/language`, …). The equivalent full paths are
accepted on input too, and take precedence over the shortcut defaults:
`…/context/start_time`, `…/context/setting`, the `_end_time` and `_location`
forms, and an entry's `…/language` and `…/encoding`. A bare
`…/context/setting|code` is resolved against the openEHR *setting* value set,
exactly as `ctx/setting` is. A full path also feeds the defaults its shortcut
feeds: `…/context/start_time` sets the default history origin of every
observation and the time of every event that gives none, exactly as `ctx/time`
does. When you give both spellings, the full path sets the stored field and the
`ctx/` key sets the defaults. Output always uses the `ctx/` form for these, so a
round trip through FLAT is stable. A path the Simplified Formats specification
does not define is rejected with an error, never silently dropped.

### Embedding canonical JSON with `|raw`

When one node needs full fidelity inside an otherwise-FLAT commit, write the
node's canonical JSON verbatim under the `|raw` suffix:

```json
{
  "vital_signs/blood_pressure/any_event:0/systolic|raw": {
    "_type": "DV_QUANTITY", "magnitude": 120, "units": "mm[Hg]"
  }
}
```

The embedded object **must** carry `_type` (without it, the key is treated as a
normal leaf). Retrieval decomposes a value into regular FLAT keys wherever the
Simplified Formats define them, and returns `|raw` only for a value they cannot
express: a stored value whose type differs from the template's, or a
`DV_STATE`.

### `DV_STATE` has no FLAT form

The Simplified Formats RM mapping chapter has a table for each data value type
it maps, and none for `DV_STATE` (RM `value: DV_CODED_TEXT`, `is_terminal:
Boolean`). No specification governs a FLAT or STRUCTURED spelling for it, and
FerroEHR invents none: a write that decomposes a `DV_STATE` node (`|code`,
`|value`, a bare value) is refused with an error that names the node, and
the node is sent and returned as `|raw` canonical JSON instead:

```json
{
  "my_template/my_observation:0/process_state|raw": {
    "_type": "DV_STATE",
    "value": {
      "_type": "DV_CODED_TEXT", "value": "completed",
      "defining_code": {
        "_type": "CODE_PHRASE",
        "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "local"},
        "code_string": "at0012"
      }
    },
    "is_terminal": true
  }
}
```

The FLAT and STRUCTURED examples leave a `DV_STATE` node out, and an element
whose value the template leaves open does not offer `DV_STATE` among its
alternatives. The gap is reported upstream in #3936.

### What a refusal of a value looks like

FerroEHR stores what a FLAT or STRUCTURED document says and makes up nothing. A
key it cannot place, a value of another type than the mapping tables give and a
required part that is missing each answer `422`, and the answer names the key and
never the value. The parts most often left out are `|terminology` beside a code
that is not one of the template's, `|formalism` of a parsable value, `|size` and
`|mediatype` of a multimedia value, and the name or id of a participation.

These values are filled in when the document gives none:

| Value | Filled in with |
|---|---|
| `ctx/time` | the time of the server |
| `ctx/setting` | `238`, other care |
| the origin of a history | `ctx/history_origin`, else its earliest event, else `ctx/time` |
| the time of an event | the origin of its history |
| the subject of an entry | the patient |
| an activity's `action_archetype_id` | `/.*/` |
| an interval event's `math_function` | `640`, actual |
| the composition's `category` | the one code of the template, else `433`, event |
| the text and terminology of a template's code | those of the template |
| a side of a range without a limit | unbounded |

### One value for one place

A key without an index names the first instance, as `:0` does:
`report/context/status` and `report/context/status:0` are one place. A document
that gives a value there under both keys answers `400` and names the key, because
keeping either value would lose the other. Two parts of one value may stand under
the two spellings, such as `value|magnitude` beside `value:0|units`. The same
holds in STRUCTURED, where an index may stay in a property name.

### Coded text and open value sets

A coded field whose template value set is **open** accepts free text under the
`|other` suffix. `|other` may not be combined with `|code`, `|value`,
`|terminology`, or `|preferred_term` on the same leaf, and is rejected when the
value set is closed.

### Duplicate node names

When a template contains sibling nodes with the same name, the generated
WebTemplate/FLAT path ids are disambiguated with underscore suffixes counted from
1 (`blood_pressure`, `blood_pressure_1`, `blood_pressure_2`) as the
specification prescribes. There is no vendor-compatibility mode: the
specification's numbering is the only numbering, and vendor-only DV_QUANTITY
suffixes such as `|unit_system` and `|unit_display_name` are not accepted. If
your tooling was written against another server's path ids, map them on the
client side.

## Validation on commit

Every composition is validated against its template at commit time. This is
where the template earns its keep. The server checks:

- **structure:** required sections and fields are present, and cardinality and
  occurrence constraints are respected. A mandatory node is asked for where
  the container that holds it is there; whether the container may be absent is
  said by its own existence. A container whose cardinality is `unique` refuses
  two members that are equal by value; their names and `uid`s do not count;
- **leaf values:** data types, units, value ranges, string patterns, decimal
  precision, and date/time constraints match the template;
- **terminology:** coded values are members of the value sets the template
  binds, using the bundled openEHR terminology or a configured external FHIR
  terminology server (see [Terminology servers](beyond-core/terminology.md)).

A second pass runs beside it and refuses the same way: the clinical side's
data-minimisation rules read the subject reference, the party proxies and every
string leaf of the body, and a finding is a `422` naming the RM path and the
rule that matched, never the offending value. That pass is configured
independently of the template, and the shipped default already refuses a
national identifier anywhere in clinical content. See
[Privacy & data minimisation](installation/config-privacy.md).

### Archetype slots

What fills a slot is checked against the reference model and the slot's lists,
but not against its own archetype, also where the server holds that archetype.
The `include` and `exclude` lists are read by the language the slot's archetype
was written in:

| The slot | ADL 1.4 archetype | ADL 2 archetype |
|---|---|---|
| no lists | admits any filler of the slot's type | admits any filler of the slot's type |
| only an `include` list | admits only a filler the list names | a recommendation: admits any filler of the slot's type |
| only an `exclude` list | refuses a filler the list names | a recommendation: admits any filler of the slot's type |
| an `include` list and `exclude {/.*/}` | admits only a filler the include names | admits only a filler the include names |
| `include {/.*/}` and an `exclude` list | refuses a filler the exclude names | refuses a filler the exclude names |

ADL 1.4 binds each list on its own (ADL 1.4 §Archetype Slots). ADL 2 binds a
list only beside the open opposite list (ADL 2 §Formal Semantics of include
and exclude Constraints). An ADL 1.4 slot keeps its binding inside an ADL 2
template or OPT2: it gains the open opposite list when the 1.4 archetype is
used in ADL 2, which is ADL 2's own form for a hard constraint. A slot an ADL 2
archetype restates follows ADL 2. FerroEHR raises no warning for a
recommendation.

A template can name an entry, such as an observation "Seated", and have an open
slot beside it that takes the same archetype. An entry under another name is then
the named one renamed or a filler of the slot, and nothing in it says which:

- **No more renamed entries than the template allows of the named one:** each is
  held to the rules of the named one, a filler of the slot too. This is
  FerroEHR's own choice, since a renamed "Seated" would go in unchecked otherwise.
- **More of them:** the slots that take the archetype take the rest, each within
  its own occurrences. As many as the template demands of the named one, and as
  many as the slots have no room for, have to meet its rules.
- **Beside "Seated" itself, where the template allows more than one of it:** the
  renamed ones fill the slots, and as many as these have no room for have to meet
  the rules of "Seated".
- **More than all allow together:** the composition is refused with `422`, also
  where "Seated" itself is there and only the slot is over its limit.

Where the template gives the entry no name, the same holds for every entry of its
archetype, whatever it is named. Of several slots that take an entry, none is
preferred: the composition is refused only where no way to share the entries out
keeps each slot within its occurrences.

A template can also give several nodes of one id a fixed name each. The name then says
which of them a node is, so one under any other name is refused with `422`, unless an open
slot beside them takes it. "X #2" is another name than "X". This holds for a list of nodes
and for an attribute of one value, as the data of an event. A coded name in other
words, such as those of another language, is judged by the archetype's own term it states. Where only one node has the
id, its name is free, and a node whose list of names the template leaves open takes the names
no sibling has.

### Date and time patterns

A template can constrain which parts of a date, time or date-time value must be
present. The pattern takes the form `yyyy-mm-ddTHH:MM:SS`, and each part is
written one of four ways:

| In the pattern | Meaning |
|---|---|
| a letter field (`yyyy`, `mm`, `dd`, `HH`, `MM`, `SS`) | the part is required |
| `??` | the part is optional |
| `XX` | the part is not allowed |
| a number, as in `1995-??-XX` | the part is required and has that number |

So `yyyy-mm-ddTXX:XX:XX` accepts `2022-02-03` and refuses
`2022-02-03T04:05:06`, and `HH:MM:??` accepts both `10:30` and `10:30:15`.
A time in a pattern can end in the zone it requires: `±hh` for the hours only, `±hh:mm` or
`±hhmm` for the hours and the minutes, `Z` for UTC written as `Z`. The first three take a `Z`
too. Without a zone in the pattern, a time is accepted with and without one. The same holds
for the compact form, such as `103000-0500`.

A refusal names the parts in words and repeats the pattern with this key:

```text
the temporal value does not satisfy the pattern 'yyyy-mm-ddTXX:XX:XX': the
template allows a date only; a time is not allowed here. Pattern key: a letter
field (yyyy, mm, dd, HH, MM, SS) is required, ?? is optional, XX is not allowed,
a number is that number only.
```

If a composition is well-formed but breaks its template, the commit fails with
**422 Unprocessable Entity**, a `validation-failed` problem whose `errors`, sent
when the request carries `Prefer: return=representation`, hold one
`{"path": …, "detail": …}` per offending node, so a client can show the user
exactly what to fix. A syntactically malformed request instead gets **400 Bad Request**.
The error shapes are described in
[Content negotiation & errors](using-the-api/content-negotiation.md#error-responses).

A version committed as `553|incomplete|` relaxes what must be *present* while
still checking everything that is; see the lifecycle notes in
[Resource walkthroughs](using-the-api/resources.md#composition).

### Demographic parties

A party is validated against a template only when the shared party mapping
names that template. SCIM provisioning, just-in-time creation and the login
binding write their parties through this mapping, and it names three kinds of
definition:

- the templates a professional's `PERSON` may use;
- the template of a provisioned `GROUP`;
- the archetype of a group membership `PARTY_RELATIONSHIP`.

Each one is resolved in the definition store, so it is an OPT 1.4 template you
uploaded, or an ADL 2 template or archetype, which the store compiles to its
OPT2. A `PERSON` or `GROUP` is validated when its
`archetype_details.template_id` names a mapped template, and a
`PARTY_RELATIONSHIP` when its `archetype_details.archetype_id` is the mapped
membership archetype. This holds on every demographic write: the party and
relationship routes, and a demographic CONTRIBUTION.

Every other party keeps the reference-model checks alone. A party you create
through the Demographic API under any other template, or under none, is
accepted exactly as before, and its template id is never looked up.

A validated party is judged the way a composition is, under the version's
lifecycle state (RM common, Change Control, Incomplete Content):

| The body | `532\|complete\|` | `553\|incomplete\|` |
|---|---|---|
| meets every template constraint | committed | committed |
| misses a mandatory node, slot filler or list member | `422` naming each missing path | committed |
| breaks any other constraint (a type, a value, an upper limit) | `422` naming the path | `422` naming the path |
| is a different class from the template's root | `422` at `/` | `422` at `/` |

To complete an incomplete party, commit a new version as `532|complete|` with
the missing nodes filled in. A logical delete carries no data, so it is never
template-checked. A demographic write answers one `422` whose detail lists
each `path: message` pair, separated by `; `.

## Next

- [Using the API → Resource walkthroughs](using-the-api/resources.md): the full
  composition create/update/delete lifecycle.
- [Querying with AQL](querying-aql.md): reading the data back out by path.
