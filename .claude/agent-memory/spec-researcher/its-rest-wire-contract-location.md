---
name: its-rest-wire-contract-location
description: Where ITS-REST 1.1.0 wire-level conformance facts live (status codes, headers, media types, error body, RESULT_SET) — decomposed OAS, not prose tables
metadata:
  type: reference
---

# ITS-REST 1.1.0 wire-contract location map

Root: `docs/specs/openehr/ITS-REST/` (the development master past Release-1.1.0; the pin is in docs/VERSIONS.md).

**Normative prose (Markdown, not adoc)** lives in
`specifications/docs/`:
- `overview/Requests_and_responses.md` — THE single normative HTTP-semantics
  doc: HTTP methods table, `Prefer` (minimal/identifier/representation +
  `Preference-Applied`, default=minimal), `If-Match`/`ETag` (W/ weak prefix
  MANDATORY in 1.1.0; 412 flow), `Location` (the prose scopes it to 201 and
  deprecates it on GET/DELETE, but the release itself also declares it on
  `200_StoredQuery_stored` — the #1565 instantiated contradiction),
  `openehr-version`/`openehr-audit-details`/`openehr-template-id`/
  `openehr-uri`/`openehr-item-tag` custom headers (lowercased in 1.1.0; old
  MixedCase deprecated), and **the ONE normative HTTP status-code table**
  (200/201/204/400/401/403/404/405/406/408/409/412/415/422/500/501). Error
  body example here = `{message, code, errors[DV_CODED_TEXT]}`.
- `overview/Resources.md` — content negotiation, canonical XML/JSON + Simplified
  Formats media types, datetime (extended ISO 8601), identifier forms.
- `query/{Request,Response,Query_types,Qualified_query_name}.md` — GET-vs-POST,
  ehr_id/offset/fetch/query_parameters, RESULT_SET, stored/adhoc/population.

## Path/operation census — quote these, never estimate (counted 2026-08-21)
`specifications/*.openapi.yaml` = EXACTLY SEVEN groups: overview, system, ehr,
demographic, query, definition, admin (and `specifications/docs/` has exactly
those seven sub-dirs). Simplified Formats + SMART are adoc sub-specs under
`ITS-REST/docs/`, with NO OAS. Path counts (`grep -c "^  '/"`):
**ehr 23 · demographic 27 · definition 9 (13 operations) · admin 2**.
`definition.openapi.yaml`'s nine are all under `/definition/template/{adl1.4,adl2}/**`
or `/definition/query/**` — no archetype path, and **no DELETE operation exists
anywhere in the whole vendored OAS for definitions** (`ls operations | grep delete`
= admin/party/composition/directory/tags only). The assembled
`computable/OAS/definition-validation.openapi.yaml` has the same nine.
**`overview/Resources.md` L3-L9 is the resource DEFINITION** ("a resource is an
instance object of a specific openEHR class") and its examples list
"definitions: TEMPLATE, **ARCHETYPE**, QUERY" — so the release NAMES archetype a
resource while publishing no archetype endpoint. Resources.md enumerates NO
endpoints, so it is NOT a citation for "path X does not exist" — cite the
`*.openapi.yaml` path list for that.

**Machine-readable contract (the real per-operation source of truth)** is a
DECOMPOSED OAS under `specifications/`:
- `operations/<operationId>.yaml` — per-op params + `responses:` status set.
- `responses/<code>_<name>.yaml` — per-response body+headers (e.g.
  `412_COMPOSITION.yaml` carries ETag; `409_EHR.yaml` vs `409_EHR_with_id.yaml`).
- `parameters/header/*.yaml` — media-type ENUMS: `Accept_LOCATABLE`/
  `ContentType_LOCATABLE` = json|xml|wt.flat+json|wt.structured+json;
  `Accept_Template` adds `application/openehr.wt+json`; `Accept_canonical` =
  json|xml only. `If-Match.yaml` required=true, `Prefer.yaml` enum+default.
- `schemas/query/ResultSet.yaml` (+ ResultSetColumn/Row/Metadata) — RESULT_SET
  shape: required `rows`; optional meta/name/q/columns; row = array of ANY.
- `schemas/others/Error.yaml` — the SCHEMA error body = `{message (req),
  validationErrors[string] (req)}` — DIVERGES from the overview prose example
  (`{message, code, errors[]}`). Flag this divergence.
- `computable/OAS/*.openapi.yaml` — assembled bundles (codegen/html/validation
  variants per API group).

**Key wire facts:** NO per-API status-code prose tables exist — per-API codes
are ONLY in each operation's `responses:` map. ETag = `W/"<version_uid>"`
(weak). If-Match required only when preceding_version_uid not in path; missing
when expected → SHOULD 400; mismatch → 412 + ETag. Simplified FLAT/STRUCTURED
are content-negotiated on the SAME EHR/composition routes (no separate
endpoints); path syntax rules in `docs/simplified_formats/master04` (see
[[flat-structured-format-location]]). Template upload dup → 409; template GET
XML vs `application/openehr.wt+json` web-template.

**Versioned-update ops (composition_update / ehr_status_update):** documented
status set for `operations/composition_update.yaml` = {200,204,400,404,412,422};
`operations/ehr_status_update.yaml` = {200,204,400,404,412} — **NO 422 branch
listed for ehr_status update** (OAS silence; overview general table still defines
422). **Neither update op lists 409** — 409 is NOT a documented branch for
versioned PUT updates (409 appears only on create/duplicate ops: 409_EHR,
409_*_with_uid_based_id, 409_template_already_exists). Branch conditions (verbatim
in `responses/*.yaml` descriptions): 400 = "could not be parsed or is invalid
(malformed URL, missing required header/param, syntactically invalid
header/param/content)"; 422 = "content type and syntax correct, could be converted
to a resource, but semantic validation errors, such as the underlying template is
not known or is not validating"; 412 = "If-Match doesn't match the latest version"
(+ ETag latest version_uid); 404 = unknown ehr_id or uid_based_id. Missing-If-Match-
when-expected → SHOULD 400 (overview §If-Match). If-Match `required:true` in
`parameters/header/If-Match.yaml`.

**ITEM_TAG surface IS in RELEASED 1.1.0** (STABLE EHR API): routes in
`ehr.openapi.yaml` L95-113 — `/ehr/{ehr_id}/tags` (get),
`.../composition/{uid_based_id}/tags` (get/put) + `/tags/{key}` (delete),
`.../ehr_status/{uid_based_id}/tags` (get/put) + `/tags/{key}` (delete); ops
`{composition,ehr_status,ehr}_tags_*.yaml`; also the `openehr-item-tag`/
`openehr-version-item-tag` request/response headers (overview
`Requests_and_responses.md` §openehr-item-tag). RM grounding =
`RM/docs/common/master07-tags.adoc` (Tags Package, ITEM_TAG class). Demographic
tags exist too but Demographic API is DEVELOPMENT-status.

## Artifact provenance + released-text defects in the OAS files (verified 2026-08-21)
- **Licence stanza:** every bundle carries `info.license` at **L11-13** =
  `name: Creative Commons Attribution-NoDerivs 3.0 Unported` /
  `url: https://creativecommons.org/licenses/by-nd/3.0/` (name and URL AGREE).
  Present in ALL 21 `computable/OAS/*.openapi.yaml` (7 groups x
  codegen/html/validation, mirrored at `crates/openehr-its/vendor/rest-oas/`)
  AND in all 7 source `specifications/*.openapi.yaml`. The repository grant is
  different: `docs/specs/openehr/ITS-REST/LICENSE` is the unmodified
  **Apache-2.0** boilerplate (201 lines, verbatim). The spec's own
  licence table — `specifications/docs/overview/Description.md` L18-20 (also
  embedded in the overview bundles' `description`) — declares the same
  CC-BY-ND-3.0, so the ND claim is deliberate document practice, not a stray
  copy. Upstream-report #2527; sibling family (TERM AGPL XSD / CNF scripts
  whose by-sa NAME links a by-nd URL) = #2291.
- **`operations/definition_template_adl1.4_example_get.yaml`**: the
  `description` value ends `"…for supported formats.tags:\n"` — a stray
  `tags:` token concatenated into the string (the real `tags: [ADL1.4]` key is
  two lines later, L23). Propagated verbatim into all three published
  `definition-{codegen,html,validation}.openapi.yaml` bundles (L247).
  Upstream-report #2525. Lesson: parse the YAML (`yaml.safe_load`) before
  trusting a description quote — the defect is invisible when reading the file
  as prose.
- **`schemas/base_types/ObjectRef.yaml`** types `type` as a bare `string`
  (no enum) and is preceded by a 4-line upstream `# Note:`/`# TODO:` comment
  about the `_type`-vs-`type` codegen collision — so the OAS never constrains
  `OBJECT_REF.type`; the constraint lives only in BASE (see
  [[locatable-uid-and-owner-id-landmarks]]).
- **The two CONTRIBUTION reads split their negotiation contract** (verified
  2026-08-22): `responses/200_CONTRIBUTION.yaml` is `$ref`d by EXACTLY two ops —
  `operations/contribution_get.yaml` (EHR side, L16 `Accept_LOCATABLE`) and
  `operations/demographic_contribution_get.yaml` (L9 `Accept_canonical`, json|xml
  only) — while that shared 200 promises Simplified serialization of
  `versions[i].data` (L4) and declares `headers/ContentType_LOCATABLE.yaml`.
  The demographic CREATE side does NOT share: it has its own
  `responses/201_demographic_CONTRIBUTION.yaml` (no Simplified paragraph,
  `ContentType_canonical`) + `404_demographic_CONTRIBUTION.yaml`, so the 200 is
  the one un-forked file. Amendment-record row for the Simplified addition:
  `docs/overview/Amendment_record.md` **L46** (SPECITS-84) — it says "CONTRIBUTION
  endpoints", unscoped. The ITS-REST **docs text is silent**: `docs/demographic/
  Description.md` is a 25-line stub with zero contribution/format prose, and
  `grep -rn subject docs/` = 0 hits, so the demographic contribution contract and
  the create-EHR subject conflict key (`responses/409_EHR.yaml`: "the same subject
  id, namespace pair, whenever EHR_STATUS is supplied", `$ref`d only by
  `ehr_create.yaml`; `409_EHR_with_id.yaml` names only an `ehr_id` clash) exist
  ONLY in the OAS. Media-type prose lives at `docs/overview/Resources.md`
  §Simplified Formats **L132-148** (406 on unfulfillable `Accept`).
