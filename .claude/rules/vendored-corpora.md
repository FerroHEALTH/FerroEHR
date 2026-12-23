---
paths: ["scripts/vendor/*.sh", "corpus/**", "crates/openehr-adl/tests/corpus/**"]
---

# Vendoring external corpora (CKM, ADL libraries, upstream test material)

Every externally-sourced corpus in this repo is fetched by a **committed
`scripts/vendor/*.sh` script**, vendored **verbatim**, and stamped with a
`PROVENANCE.md` that records the source, the pin, **and the upstream
license** (with the upstream `LICENSE` file vendored alongside where the
source publishes one — issue #1883). Never hand-download into the tree,
never hand-edit a vendored file, never paste a corpus in from a chat
transcript. To refresh or extend a corpus: change the script, re-run it,
commit the result.

| corpus | script | destination |
|---|---|---|
| openEHR spec text + CNF schedule | `scripts/vendor/spec-docs.sh` | `docs/specs/openehr/` |
| openEHR codegen inputs (BMM + component overlays, ITS-JSON schemas, ITS-XML XSDs, ITS-REST OAS) | `scripts/vendor/codegen-inputs.sh` | `tools/openehr-codegen/vendor/bmm/`, `crates/openehr-its/{schemas,vendor/rest-oas}/` |
| FerroHEALTH PROC 2.0.0 and CDS 3.0.0 draft BMMs + the CDS worked example, each pinned by FerroTASK commit and sha256 | `scripts/vendor/ferrotask-drafts.sh` | `tools/openehr-codegen/vendor/drafts/` |
| CKM templates (OPT 1.4) — curated journey pack + full library | `scripts/vendor/ckm-templates.sh` | `corpus/templates/ckm/{,full/}` |
| CKM archetypes (**ADL 1.4**) | `scripts/vendor/ckm-archetypes.sh` | `corpus/archetypes/ckm/adl14/` |
| ADL **2** archetypes + their 1.4 twins | `scripts/vendor/adl2-archetypes.sh` | `crates/openehr-adl/tests/corpus/adl2-reference/`, `corpus/archetypes/adl2/` |
| CKM's **generated** ADL 2 export (its converter's output, never authored ADL 2; a measurement pack, #4973) | `scripts/vendor/ckm-adl2-export.sh` | `corpus/archetypes/ckm/adl2-generated/` |
| CKM example skeletons (generated once vs a composed SUT) | `scripts/generate-ckm-examples.sh` | `…/templates/ckm/*.example.json` |
| EU legal acts (GDPR, ePrivacy, EHDS + implementing acts 2026/2083 and 2026/2099, Recommendation 2019/243, NIS2 + its English corrigendum, CRA + its English corrigenda + implementing act 2025/2392 + delegated acts 2026/881 and 2025/1535, Regulations 2019/1020 and 765/2008, MDR) + the EDPB guidelines (01/2025 pseudonymisation, 2/2023 ePrivacy Art. 5(3); the compliance citations' referents) | `scripts/vendor/law-eu.sh` | `docs/law/eu/` |
| Dutch acts and decrees (+ the NEN 75xx records, text absent by copyright) | `scripts/vendor/law-nl.sh` | `docs/law/nl/` |
| German federal law (gesetze-im-internet XML, pinned by builddate; the DigiG as its BGBl. PDF) | `scripts/vendor/law-de.sh` | `docs/law/de/` |
| Swiss federal law (Fedlex filestore HTML, German + non-binding English where published at the same consolidation) | `scripts/vendor/law-ch.sh` | `docs/law/ch/` |
| FerroPULSE report v1 JSON Schemas + examples (the usage report contract) | `scripts/vendor/ferropulse-schemas.sh` | `corpus/ferropulse/` |
| IHE PIXm 3.1.0 package excerpt (the $ihe-pix OperationDefinition, the Manager CapabilityStatement, the example ITI-83 answers) | `scripts/vendor/ihe-pixm.sh` | `corpus/ihe-pixm/` |
| Veredictum catalogue ADL 2 content cases (the ADL 2 operational templates and the compositions committed against them) | `scripts/vendor/veredictum-adl2-content.sh` | `corpus/veredictum/adl2-content/` |
| openehr-sdk-go test corpus templates (the operational templates the example and validation gates read), each pinned by sha256 | `scripts/vendor/openehr-sdk-go-templates.sh` | `corpus/templates/openehr-sdk-go/` |
| IETF RFCs the party binding and SCIM provisioning cite (SCIM 2.0, OAuth 2.0, URNs, usernames, HTTP status codes), each pinned by sha256 | `scripts/vendor/rfcs.sh` | `docs/specs/rfc/` |
| OpenID Connect Core 1.0, errata set 2 | `scripts/vendor/openid-connect-core.sh` | `docs/specs/openid-connect-core/` |
| Microsoft Entra ID provisioning articles (develop a SCIM endpoint, customize attribute mappings) and the identity platform claims references and app manifest reference (access token claims, optional claims, `requestedAccessTokenVersion`), at a pinned `MicrosoftDocs/entra-docs` commit | `scripts/vendor/entra-scim-docs.sh` | `docs/specs/microsoft-entra/` |
| Workload Identity Federation for SCIM Provisioning, at a pinned `AzureAD/SCIMReferenceCode` commit | `scripts/vendor/scim-reference-code.sh` | `docs/specs/scim-reference-code/` |
| Keycloak 26.8.3 documentation sections (token exchange, SCIM, brokering, user profile, registration, audience) | `scripts/vendor/keycloak-docs.sh` | `docs/specs/keycloak/` |
| ZITADEL v4.23.2 documentation (OIDC claims, scopes, grants, introspection, service accounts, token exchange, Actions, SCIM, custom login, self-hosting), its setup steps, official compose file and the OIDC server files the token shape rests on, and two zitadel/oidc v3.47.5 files; Apache-2.0 docs, AGPL-3.0-only sources copied for citation | `scripts/vendor/zitadel-docs.sh` | `docs/specs/zitadel/` |
| eHDSI Interoperability Specifications 8.0.1 and the SAML, Audit Trail, Section I, Section II and XCA profiles, copied by sha256 from the owner's retrieval (`DIR` argument; the wiki is behind EU Login); the Requirements Catalogue 10.0.0 checked and recorded, never copied | `scripts/vendor/ehdsi-specifications.sh` | `docs/specs/ehdsi-specifications/` |
| Okta OAuth 2.0 and management OpenAPI documents (`okta/okta-management-openapi-spec`, newest `dist/` release); the OAuth 2.0 API overview page cache only | `scripts/vendor/okta.sh` | `docs/specs/okta/`, cache `.vendor-cache/okta/` |
| OASIS SAML V2.0 Profiles (OASIS Standard, 15 March 2005) | `scripts/vendor/oasis-saml.sh` | `docs/specs/oasis-saml/` |
| IHE IUA supplement, Revision 2.5, at the `IHE/ITI.IUA` tag | `scripts/vendor/ihe-iua.sh` | `docs/specs/ihe-iua/` |
| Nuts RFC021, VP Token Grant Type, at a pinned `nuts-foundation/nuts-specification` commit | `scripts/vendor/nuts-rfc.sh` | `docs/specs/nuts-rfc/` |
| Mitz Implementatiehandleiding Open en Gesloten Vraag 3.8.2, cache only (no licence stated) | `scripts/vendor/mitz.sh` | record `docs/specs/mitz/`, cache `.vendor-cache/mitz/` |
| IHE Basic Audit Log Patterns 1.1.4 (Volume 1, the content profiles, the `AuditEvent` profile sources), at the `IHE/ITI.BasicAudit` tag | `scripts/vendor/ihe-balp.sh` | `docs/specs/ihe-balp/` |
| FHIR R4 and R5 `AuditEvent` pages (resource, definitions, mappings, licence) | `scripts/vendor/fhir-auditevent.sh` | `docs/specs/fhir-auditevent/` |
| HL7 Terminology (THO), the value sets the viewer asks for by address with their code systems, from the pinned `hl7.terminology.r4` package | `scripts/vendor/hl7-terminology.sh` | `docker/terminology/hl7/`, the chart's copy in `deploy/helm/ferroehr/files/terminology/` |
| FHIR R4 and R5 `Consent` (resource, definitions, StructureDefinition, the bound value sets, the examples in JSON, licence) | `scripts/vendor/fhir-consent.sh` | `docs/specs/fhir-consent/` |
| SMART App Launch 2.2.0 Task launch profiles (the two StructureDefinitions, their examples, `smart-codes`) | `scripts/vendor/smart-app-launch.sh` | `docs/specs/smart-app-launch/` |
| IHE BPPC (ITI TF-1 ch. 19, ITI TF-3 §5.1, HTML Technical Framework) and the APPC supplement Rev. 1.4, with the General Introduction's copyright chapter | `scripts/vendor/ihe-consents.sh` | `docs/specs/ihe-consents/` |
| OASIS XACML 2.0 core specification (OASIS Standard, 1 Feb 2005) | `scripts/vendor/xacml.sh` | `docs/specs/xacml/` |
| DICOM PS3.15 2026c Annex A.5, cache only (NEMA copyright, no redistribution grant) | `scripts/vendor/dicom-ps3-15.sh` | record `docs/specs/dicom-ps3-15/`, cache `.vendor-cache/dicom-ps3-15/` |
| RFC 3881 and RFC 8785, cache only (Independent Submissions, outside the IETF Trust's grant) | `scripts/vendor/rfcs-independent.sh` | record `docs/specs/rfc-independent/`, cache `.vendor-cache/rfc-independent/` |
| Logius Logboek Dataverwerkingen NEN7513 Extensie (the NEN 7513:2024 record fields), at a pinned commit, and Kamerstuk 27529 nr. 228, cache only | `scripts/vendor/nen-7513-sources.sh` | `docs/specs/nen-7513-sources/`, cache `.vendor-cache/nen-7513-sources/` |
| ISO 27789:2021 and ISO 22600-1, -2, -3:2014, a record only (sold under copyright) | `scripts/vendor/iso-health-informatics.sh` | record `docs/specs/iso-health-informatics/` |
| ML-DSA-65+Ed25519 (RFC 9980 algorithm ID 30) signature vectors made with software test keys, and the RFC 9980 Appendix A.3 oracle, copied by sha256 from a supplied directory (`DIR` argument) | `scripts/vendor/openpgp-id30-vectors.sh` | `corpus/openpgp-id30/` |

**A document whose terms permit no copy is cache only.** Its script fetches it
into the git-ignored `.vendor-cache/<corpus>/` (`pinned_cache` in
`scripts/vendor/lib/pinned.sh`) and writes a `PROVENANCE.md` row of the form
``| `file` | `sha256` | cache only |``; a document the owner read under a
reading grant and may not redistribute is `not redistributed` and copied
nowhere. `scripts/checks/pinned-docs.sh` refuses either one in the tree.

**A FHIR package is kept as its tarball, never as an extracted manifest.** A
FHIR package manifest has the npm `package.json` shape, and the FHIR packages
it names as dependencies (`hl7.fhir.r4.core`) are squatted on npm with
malicious code (GHSA-qg8x-2hq5-hwf3, #5337). The vendor script keeps the
published `.tgz`, sha256-pinned, in `.vendor-cache/<corpus>/`, extracts its
members into a scratch directory, and commits only the resources it takes.
`scripts/checks/fhir-package-manifests.sh` refuses a committed `package.json`
that is a FHIR manifest or names a FHIR package.

## The openEHR CKM REST API — facts, verified 2026-08-01

Base: `https://ckm.openehr.org/ckm/rest/v1`. The API IS documented: an
OpenAPI document at `/rest/v1/openapi.json` ("CKM REST API" 1.8.0, verified
2026-11-12) with Swagger UI at `/ckm/rest-doc/`. The Swagger 2.0 document
`/rest/v1/swagger.json` the 2026-09-03 probe read now answers 404. Read the
contract first, then re-verify on the wire before trusting a guess.

- **The archetype list leaves out REJECTED and DEPRECATED by default.** The
  contract's `/archetypes` `resource-state` parameter "Defaults to all active
  (i.e., all except REJECTED and DEPRECATED)". Both archetype vendor scripts
  ask for every state the contract enumerates through
  `scripts/vendor/lib/ckm.sh` (1263 archetypes on 2026-11-12 against 946 by
  default) and refuse a list with no REJECTED or DEPRECATED row.

- **Pagination is `?size=M&offset=N` and nothing else** (corrected
  2026-09-03: the earlier `page` claim was wrong; `?page=0&size=10000` worked
  only because `size` did). `page`, `limit`, `pageSize`, `maxResults`, `count`,
  `rows`, `resultsPerPage`, `startIndex` are all silently IGNORED and you get a
  **20-row first page** — which reads exactly like "CKM only publishes 20
  resources". This has burned time twice. Every list fetch uses size/offset
  **and asserts the row count grew**
  (both vendor scripts fail loud on `<= 20` rows).
- Resource lists: `GET /templates`, `GET /archetypes`. Both return a flat JSON
  array of metadata (`cid`, `resourceType`, `resourceMainId`,
  `resourceMainDisplayName`, `status`, `modificationTime`,
  `versionAssetLatest`; archetypes also carry `revisionLatest`).
- Exports: `GET /templates/{cid}/opt` (OPT 1.4 XML),
  `GET /archetypes/{cid}/adl` (ADL text), `GET /archetypes/{cid}/xml`
  (AM 1.4 ARCHETYPE XML). `GET /{kind}/{cid}` returns the metadata.
- **ADL 2 exists only as Ocean's generated conversion.** `/rest/v1` has no
  ADL 2 export, but the legacy servlet
  `GET /ckm/retrieveArchetype?cid-archetype=<cid>&format=ADL2` returns an
  `.adls` whose header carries `generated` (verified 2026-09-03). It is a
  1.4->2 conversion, never an authored source, so the ADL 2 corpus stays
  `openEHR/adl-archetypes`. Since CKM Release 1.22.0 (2026-11-04) the
  conversion is Archie's (`adl_version=2.4.0; generated`); it answers `200`
  with an empty body where the conversion fails and `404` for a resource that
  is not public. `ckm-adl2-export.sh` vendors it as a measurement of CKM's
  converter (#4973), never as the ADL 2 corpus. Bulk: `GET /ckm/retrieveResources` with no
  parameters ships the whole published archetype library as one zip.
- **A 404 on an export is usually not a bug**: resources held in a private
  CKM incubator are only exportable by a signed-in account with access. Record
  them as unreachable in `PROVENANCE.md` — never silently skip, never drop the
  row from the count.
- Naming: archetypes have a stable HRID in `resourceMainId`
  (`openEHR-EHR-CLUSTER.device.v1`) — use it as the file name. Templates have
  a **UUID** there, so template file names are slugs derived from the display
  name; those slugs are NOT stable across a display-name change, which is why
  the curated journey pack keeps a hand-pinned slug per cid (a contract read
  by the conformance instrument's corpus manifest and journey definitions and
  by `generate-ckm-examples.sh` — never rename or drop one).

## ADL 1.4 vs ADL 2.4 — where each dialect comes from

We support **both** generations (`openehr-adl`; `am14`/`am24`), so the corpus
must carry both. They come from **different sources**, and the split is not
negotiable:

- **ADL 1.4 → the live CKM.** `GET /archetypes/{cid}/adl` answers
  `adl_version=1.4`. That is the only ADL CKM publishes.
- **ADL 2 → `github.com/openEHR/adl-archetypes`, pinned by commit.** CKM has
  **no ADL 2 export**: `/adl2`, `/adl14`, `/adl2.4`, `/opt2`, `/source` all
  404, and `?format=ADL2` / `?version=2` are silently ignored and return
  byte-identical 1.4 text. Never label a CKM export "ADL 2".
- **Never generate the ADL 2 side with our own 1.4→2 converter.**
  `openehr_adl::adl14::convert` has no spec basis (it is our own design —
  archie is prior art only), so feeding its output back as the ADL 2 corpus
  would validate the converter against itself. Upstream's own
  `Reference/CKM_2013_12_09` tree carries `*.adl`/`*.adls` **pairs** of the
  same archetypes — that pairing is the independent conversion reference.
- The `openehr-adl` ADL 2 regression library
  (`crates/openehr-adl/tests/corpus/adl2-reference/` — the crate's OWN corpus,
  a different tree from the shared `corpus/`) is vendored from the same
  pinned commit;
  `scripts/vendor/adl2-archetypes.sh --check` proves the script still
  reproduces the committed tree byte-for-byte. Its provenance record stays
  `crates/openehr-adl/tests/corpus/PROVENANCE.md`.

## A vendored corpus is not done until it is exercised

Vendoring is half a change. The standing owner rule (`.claude/rules/testing.md`
§CNF coverage) applies to every corpus here:

- **100% of a vendored corpus is exercised**, with a coverage gate that fails
  when a file is present but unreferenced — a big pack that nothing parses is
  decoration, and it silently overstates what the suite proves.
- **Adjudicated skips only.** Real-world CKM content contains genuinely
  invalid artefacts (e.g. CKM cid `1013.26.61`, whose OPT carries an
  `assumed_value` outside its constrained code list — AM 1.4
  `Assumed_value_valid`). A file our conformant reader rejects is either a
  spec-cited expected-rejection entry in the owning gate, or, where the
  specification is silent, an `upstream-report` issue — never a quiet
  exclusion and never a weakened gate. The valid/invalid twins rule holds (testing.md).
- The fixtures the conformance catalogue sends live with the instrument
  (Veredictum's `catalogue/`, each cited where a workflow uses it); the bulk breadth
  packs here record their inventory + adjudications in the pack's own
  `PROVENANCE.md` and are driven by a directory-walking gate.
- Size honesty: these packs are large (the full CKM template pack is ~100 MB
  of XML; the archetype packs ~25 MB). That is acceptable for text that git
  compresses well, but a pack is only worth its weight if a gate reads it.
- **The law corpus (`docs/law/`) is exercised by digest, not by a parser**
  (#3291/#3292): no reader consumes a legal text, so its gate is
  `scripts/checks/law-corpus.sh`, which reads every vendored byte against the
  recorded `SHA256SUMS`, refuses a file the record does not name (and a record
  naming a missing file), and requires every act directory to be indexed by
  `docs/law/README.md`, whose page-to-act table is the coverage record.

## EU and Dutch legal texts — fetch facts, verified 2026-09-12

- **The EUR-Lex `legal-content/…/TXT/HTML` page is not vendorable byte for
  byte**: it injects a bot-detection script with a per-request `agentId` and
  `rpid`, so two fetches of an unchanged act differ. Fetch the Publications
  Office CELEX URI instead, `https://publications.europa.eu/resource/celex/<celex>`
  with `Accept: application/xhtml+xml`, which serves the same bytes every time.
- **That URI answers `303` with an `http://` Location.** Resolve the header and
  re-issue over https (`resolve_celex()` in `law-eu.sh`); never widen
  `--proto-redir` to permit the plaintext hop.
- **wetten.overheid.nl stamps `Geraadpleegd op <date>` into the served markup**,
  so an NL re-run always changes the digests even when no act changed a word; a
  re-pin diff there is not evidence of an upstream change by itself.
- Only the OJ text has legal effect; a consolidation is vendored when EUR-Lex
  publishes one that folds in an amendment (GDPR, MDR, ePrivacy, 2019/1020,
  765/2008), and the OJ text otherwise (EHDS, NIS2, CRA, the implementing
  acts, Recommendation 2019/243). Where recitals or an amending act must be
  citable, the OJ text is vendored beside the consolidation (`oj.html`, e.g.
  the GDPR recitals, 2009/136/EC). A corrigendum the pinned text does not
  carry is vendored beside it from its own CELEX (the three English CRA
  corrigenda and the English NIS2 corrigendum; each act's initial
  consolidation folds them in but no amendment, so the OJ text stays the
  pin). Corrigenda CELEX numbers run `R(01)`,
  `R(02)`, ... and many exist in one or two languages only: find the English
  ones by asking the Cellar SPARQL endpoint
  (`publications.europa.eu/webapi/rdf/sparql`) for each corrigendum's
  `cdm:expression_uses_language`, never by probing numbers until one 404s.
  Each `PROVENANCE.md` records which and why.
