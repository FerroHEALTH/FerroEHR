# Licensing & legal

The licence policy of the FerroHEALTH products is written once, in the
FerroHEALTH book: what the Business Source License 1.1 allows without asking
anyone, when you need a commercial licence, the Change Date to the Apache
License 2.0, how to arrange a commercial licence, and the FerroHEALTH
trademarks. Read it at
[Licensing and trademarks](https://ferrohealth.eu/docs/licensing.html).
[`LICENSE`](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSE) in this
repository is the authority for FerroEHR and names the Licensor, the Licensed
Work, the Additional Use Grant and the Change Date.

This page keeps what is particular to FerroEHR: installing a commercial
licence in the server, which FerroEHR crates carry which licence, the
third-party material this repository and its images ship, the
machine-readable licensing, and FerroEHR's lineage. It is a summary for
evaluators and deployers, not legal advice.

<!-- toc -->

## Installing a commercial licence

A commercial licence is a signed token file the licensor issues to you. Place
it where the server can read it and point `[deployment] file` (or
`FERROEHR__DEPLOYMENT__LICENCE_FILE`) at it; `GET /management/status` then
reports `licence.use = "commercial"` with your organisation as `licensee`. Without a
token the same field reports the `non-commercial` grant every build embeds.
The server behaves identically under either; identifiers it mints carry a
few bits derived from the licence id in place of random bits, so a record
states which grant it was written under, and nothing else.

The token is a cleartext-signed licence (RFC 9580 §7) followed by the
certificate of the key that signed it. The server accepts it when that
certificate's primary key is one of the licensor's keys it embeds, the
primary key itself made the one text signature, and the signature verifies.
The licensor's keys are Ed25519 keys today. The server also verifies a token
signed by an ML-DSA-65+Ed25519 key (RFC 9980 algorithm ID 30), the
post-quantum composite: a version 6 key with a valid direct-key
self-signature (RFC 9580 §5.2.3.10), whose signature must name the key by its
fingerprint, hash with a digest of at least 256 bits (RFC 9980 §5.3.1) and
verify in both its Ed25519 and its ML-DSA-65 half (§3.2). A signature over
MD5, SHA-1 or RIPEMD-160 is refused for any key (RFC 9580 §9.5).

A commercial licence is arranged with Cadasto B.V., the Licensor: write to
[info@cadasto.com](mailto:info@cadasto.com) or use
<https://www.cadasto.com/contact/>. Technical questions go to the maintainer
named in
[`MAINTAINERS.md`](https://github.com/FerroHEALTH/FerroEHR/blob/main/MAINTAINERS.md).

## FerroEHR's own code: the Business Source License 1.1

Everything written for this project apart from the published `openehr-*`
crates (the server and application crates, the code generator and tooling,
and the viewer) is licensed under the
[Business Source License 1.1](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSE),
SPDX identifier `BUSL-1.1`. The Licensor is Cadasto B.V. The copyright
holder is stated as *Cadasto B.V.*, identically in `LICENSE`, in
`REUSE.toml`, and in every first-party file header; a CI gate compares those
sources with this page and with the `README.md` of `openehr-adl`,
`openehr-query` and `openehr-sdt`, so they cannot drift apart. Ruben Talstra
remains the maintainer, which is a credit rather than a holder statement.

FerroEHR is source-available. The Business Source License 1.1 is not an
OSI-approved open-source licence, and this project does not claim that it is.
Each version becomes available under the Apache License 2.0, its Change
License, four years after that version is published.

**What the change does not affect.** Releases v3.0.0 through v4.0.17 stay under
the MIT terms they were published with, and so do the `openehr-*` crate
versions 0.0.56 and earlier on crates.io (MIT AND Apache-2.0 for the crates
that embed openEHR-derived material); `openehr-query`, `openehr-adl` and
`openehr-its` 0.0.58 and 0.0.59 stay Apache-2.0, and `openehr-its` 0.0.60 to
0.0.67 stay `BUSL-1.1 AND Apache-2.0`, and `openehr-query` 0.0.60 to
0.0.115 stay `BUSL-1.1`. Relicensing changes future versions
only. `LICENSES/MIT.txt` reproduces that grant as those versions carry
it, Ruben Talstra's copyright line included, because a published grant is a
record of what was handed out and is not rewritten afterwards.

The conformance instrument is
[Veredictum](https://github.com/Vernum-Projecten/Veredictum), an independent
project under Apache-2.0, and the conformance pipeline here consumes it at a
pinned version. The vendored test corpora this repository still carries keep
their upstream terms exactly as the table below states.

## The published `openehr-*` crates

**All eleven published `openehr-*` crates are offered under `MIT OR
Apache-2.0`, at your option**, so any Rust project can use them, in
proprietary and hosted products included, with no commercial licence involved
(owner decision of 2026-12-12, from 0.14.2). Each crate ships `LICENSE-MIT`
and `LICENSE-APACHE` in its package. Versions 0.14.1 and earlier keep the
licence they were published under: `openehr-adl` and `openehr-sdt` stay
`BUSL-1.1`, `openehr-term` stays `Apache-2.0 AND CC-BY-SA-3.0`, and the other
eight stay `Apache-2.0`.

`openehr-base`, `openehr-rm`, `openehr-am`, `openehr-lang`, `openehr-term`,
`openehr-proc` and `openehr-cds` are the generated openEHR model. They embed
openEHR-derived material (specification documentation text in the generated
doc comments), which openEHR publishes under Apache-2.0; their files name the
openEHR Foundation as a second copyright holder. `openehr-term` also embeds the
official openEHR terminology XML, which is CC-BY-SA 3.0 (see the table below)
and is redistributed verbatim with attribution, so it declares
`(MIT OR Apache-2.0) AND CC-BY-SA-3.0` and ships the CC-BY-SA text as well.
`openehr-proc` and `openehr-cds` carry only the FerroHEALTH Task Planning
2.0.0 and Decision Modules 3.0.0 drafts, generated from the BMM schemas
FerroTASK publishes.

`openehr-its`, the ITS wire layer, generates its canonical XML codecs, `_type`
dispatch, REST contract and archetype XML codecs from the Apache-2.0 openEHR
XSD, OpenAPI and BMM artifacts, and its files name the openEHR Foundation as
the second copyright holder. The ITS-JSON schema it embeds is openEHR's own
file, redistributed verbatim under its Apache-2.0. `openehr-query`, the AQL
parser hand-written from openEHR's Apache-2.0 grammar, also names the openEHR
Foundation as the second copyright holder in every file.

The two hand-written engines, `openehr-adl` (the ADL engine) and
`openehr-sdt` (the Simplified Formats, RM-instance validation and the SMART
scope grammar), embed no openEHR material and name the project as the one
copyright holder. See [Rust crates](crates.md#licensing).

## Vendored third-party material

The repository vendors external material verbatim: machine-readable
specification artifacts the code generator consumes, the openEHR specification
text used as the conformance oracle, and real-world clinical models and fixtures
used as test corpora. Each family keeps its upstream license:

| Material | Source | License |
|---|---|---|
| openEHR machine-readable artifacts (BMM meta-models, XML Schemas, OpenAPI documents, JSON Schemas) | the openEHR `specifications-ITS-*` repositories | [Apache-2.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/Apache-2.0.txt) |
| The normative ADL, cADL, ODIN, BEL and Expression-Language ANTLR grammars | `openEHR/adl-antlr`, `openEHR/openEHR-antlr4` | [Apache-2.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/Apache-2.0.txt) |
| openEHR specification text (the conformance reference) | the openEHR `specifications-*` repositories | [CC-BY-SA 3.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-SA-3.0.txt) |
| The AQL grammar and the computable terminology assets (the terminology XML the server embeds, and its schemas) | `specifications-QUERY`, `specifications-TERM` | [CC-BY-SA 3.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-SA-3.0.txt) |
| Clinical models (archetypes and templates) from the openEHR Clinical Knowledge Manager | ckm.openehr.org | per-file `licence` metadata: a **mix** of [CC-BY-SA 4.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-SA-4.0.txt) and [CC-BY-SA 3.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-SA-3.0.txt) |
| The ADL 2 archetype library, with its ADL 1.4 twins (the shared corpus) | `openEHR/adl-archetypes` | **no stated licence**; see below |
| The ADL 2 validator-regression library (the `openehr-adl` corpus) | `openEHR/adl-archetypes`, a different subtree | mixed: mostly **unstated**, else [CC-BY-SA 3.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-SA-3.0.txt), [CC-BY 4.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-4.0.txt) or [CC-BY 3.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-3.0.txt) |
| Test corpora (archie fixtures and reference models, Better `web-template-tests`, EHRbase SDK canonical-JSON data) | Nedap, Better Ltd, vitasystems | Apache-2.0 |
| The FerroHEALTH Task Planning 2.0.0 and Decision Modules 3.0.0 drafts the code generator reads (BMM schemas, worked examples, a template and a public key; FerroTASK's record of each draft), under `tools/openehr-codegen/vendor/drafts/` | `FerroHEALTH/FerroTASK` | the computable artefacts [CC-BY-SA 3.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-SA-3.0.txt), the text [CC-BY-ND-3.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-ND-3.0.txt), as each draft's `SOURCES.md` states |
| Three ISO 13606 / rejected-extract BMM reference models inside the archie corpus | offered by their authors under MPL 1.1 / GPL 2.0 / LGPL 2.1 | taken under [MPL 1.1](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/MPL-1.1.txt); see the election below |
| One terminology schema file, `PropertyUnitData.xsd` | ADL Designer / ADL2-tools, via the openEHR TERM assets | [AGPL-3.0-only](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/AGPL-3.0-only.txt); see the contradiction below |
| The self-hosted KaTeX stylesheet and fonts this documentation site renders maths with | KaTeX contributors | MIT |
| The Mermaid bundle this documentation site draws its diagrams with, `website/book/theme/mermaid.min.js` | `mermaid-js/mermaid` 11.6.0, Knut Sveidqvist | [MIT](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/MIT.txt) |
| The diagram loader of the documentation site, `website/book/theme/mermaid-init.js` | `badboy/mdbook-mermaid`, Jan-Erik Rediger | [MPL 2.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/MPL-2.0.txt) |
| The Citation File Format 1.2.0 JSON Schema (validates `CITATION.cff` in CI) | `citation-file-format/citation-file-format` | [CC-BY 4.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-4.0.txt) |
| EU legal acts vendored for the compliance citations (GDPR, ePrivacy Directive, EHDS, NIS2, CRA, MDR), under `docs/law/eu/` | the EU Publications Office (EUR-Lex) | [`LicenseRef-EUR-Lex-Reuse`](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/LicenseRef-EUR-Lex-Reuse.txt) (Commission Decision 2011/833/EU); the consolidated texts additionally [CC-BY 4.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-4.0.txt) |
| EDPB Guidelines 01/2025 on pseudonymisation, 2/2023 on the technical scope of Art. 5(3) of the ePrivacy Directive, and the consultation versions of 02/2026 on anonymisation and 1/2026 on scientific research | European Data Protection Board | [`LicenseRef-EDPB-Reuse`](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/LicenseRef-EDPB-Reuse.txt) |
| Dutch acts and decrees (UAVG, Wabvpz, BW Boek 7, the Telecommunicatiewet, the logging-retention decree, Begz), under `docs/law/nl/` | wetten.overheid.nl | [`LicenseRef-Auteurswet-Art11-Public-Domain`](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/LicenseRef-Auteurswet-Art11-Public-Domain.txt): no copyright subsists in Dutch legislation |
| German federal law (BDSG, SGB V, GDNG, StGB; the DigiG as its Bundesgesetzblatt issue), under `docs/law/de/` | gesetze-im-internet.de and recht.bund.de | [`LicenseRef-UrhG-Para5-Amtliche-Werke`](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/LicenseRef-UrhG-Para5-Amtliche-Werke.txt): no copyright protection for German legislation (§ 5 Abs. 1 UrhG)
| Swiss federal law (DSG/FADP, DSV/DPO, EPDG, EPDV, EPDV-EDI; German, plus the non-binding English where Fedlex publishes it), under `docs/law/ch/` | Fedlex (the Federal Chancellery) | [`LicenseRef-URG-Art5-Nicht-Geschuetzte-Werke`](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/LicenseRef-URG-Art5-Nicht-Geschuetzte-Werke.txt): Swiss legislation and its official translations are not protected by copyright (Art. 5 URG)
| The IETF RFCs the party binding and SCIM provisioning cite (SCIM 2.0, OAuth 2.0, URNs, usernames, HTTP status codes), under `docs/specs/rfc/` | the RFC Editor | [`LicenseRef-IETF-Trust-Legal-Provisions`](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/LicenseRef-IETF-Trust-Legal-Provisions.txt): the IETF Trust's grant to copy and distribute a document in full and without modification |
| OpenID Connect Core 1.0 incorporating errata set 2, under `docs/specs/openid-connect-core/` | the OpenID Foundation | [`LicenseRef-OpenID-Foundation-Specification`](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/LicenseRef-OpenID-Foundation-Specification.txt): the specification's own notice, for implementing it with attribution |
| The Microsoft Entra ID provisioning articles and the identity platform claims and app manifest references, under `docs/specs/microsoft-entra/` | `MicrosoftDocs/entra-docs` | [CC-BY 4.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-4.0.txt) or [MIT](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/MIT.txt): the README grants the first, the `LICENSE` file it points at reads the second |
| Microsoft's Workload Identity Federation for SCIM Provisioning guide, under `docs/specs/scim-reference-code/` | `AzureAD/SCIMReferenceCode` | [MIT](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/MIT.txt) |
| The Keycloak 26.8.2 documentation sections the identity-provider examples cite, under `docs/specs/keycloak/` | `keycloak/keycloak` | [Apache-2.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/Apache-2.0.txt) |
| The eHDSI Interoperability Specifications 8.0.1 and the SAML, Audit Trail, Section I, Section II and XCA profiles the party binding cites, under `docs/specs/ehdsi-specifications/` | DG SANTE (MyHealth@EU), supplied by the owner from the eHDSI wiki | [`LicenseRef-eHDSI-Reuse`](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/LicenseRef-eHDSI-Reuse.txt): each cover authorises reuse provided the source is acknowledged |
| The Okta OAuth 2.0 and management OpenAPI documents, release 2026.44.0, under `docs/specs/okta/` | `okta/okta-management-openapi-spec` | [Apache-2.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/Apache-2.0.txt), as each document's `info.license` states |
| The OASIS SAML V2.0 Profiles, under `docs/specs/oasis-saml/` | OASIS Open | [`LicenseRef-OASIS-Copyright`](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/LicenseRef-OASIS-Copyright.txt): the document's own notice, a grant to copy and distribute it unmodified |
| The IHE IUA supplement, Revision 2.5, under `docs/specs/ihe-iua/` | `IHE/ITI.IUA` | [CC-BY 4.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-4.0.txt) |
| Nuts RFC021, VP Token Grant Type, under `docs/specs/nuts-rfc/` | `nuts-foundation/nuts-specification` | [CC-BY-SA 4.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-SA-4.0.txt) |
| The IHE Basic Audit Log Patterns implementation guide, Release 1.1.4, under `docs/specs/ihe-balp/` | `IHE/ITI.BasicAudit` | [CC-BY 4.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-4.0.txt) |
| The FHIR R4 and R5 `AuditEvent` pages, under `docs/specs/fhir-auditevent/` | HL7 International | [CC0 1.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC0-1.0.txt) |
| The HL7 Terminology resources FerroTERM serves in the shipped stacks (`hl7.terminology.r4` 7.5.0), under `docker/terminology/hl7/`, in the `ferroehr` image and in the Helm chart | HL7 International | [CC0 1.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC0-1.0.txt) |
| The FHIR R4 and R5 `Consent` resource pages, StructureDefinitions, value sets and examples, under `docs/specs/fhir-consent/` | HL7 International | [CC0 1.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC0-1.0.txt) |
| The SMART App Launch 2.2.0 Task launch profiles, their examples and the `smart-codes` CodeSystem, under `docs/specs/smart-app-launch/` | HL7 International / FHIR Infrastructure | [CC BY 4.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-4.0.txt) |
| IHE Basic Patient Privacy Consents (ITI Technical Framework) and the Advanced Patient Privacy Consents supplement, Rev. 1.4, under `docs/specs/ihe-consents/` | IHE International | [`LicenseRef-IHE-Technical-Framework-Copyright`](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/LicenseRef-IHE-Technical-Framework-Copyright.txt): the General Introduction's grant to reproduce and distribute IHE Technical Framework documents |
| The OASIS XACML 2.0 core specification, under `docs/specs/xacml/` | OASIS Open | [`LicenseRef-OASIS-Copyright`](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/LicenseRef-OASIS-Copyright.txt): the document's own notice, a grant to copy and distribute it unmodified |
| Logius's Logboek Dataverwerkingen NEN7513 Extensie, under `docs/specs/nen-7513-sources/logius/` | `Logius-standaarden/logboek-extensie-nen7513` | [CC-BY 4.0](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/CC-BY-4.0.txt) or [W3C-20150513](https://github.com/FerroHEALTH/FerroEHR/blob/main/LICENSES/W3C-20150513.txt): the publication states the first, the repository's `LICENSE` the second |

The NEN 7510, 7512 and 7513 standards the compliance pages cite are sold under
copyright and are not in the tree; `docs/law/nl/nen-75xx/` holds a record of the
clauses cited and why the text is absent.

Three documents the party binding cites are not in the tree either, because
their terms permit no copy: the MyHealth@EU Requirements Catalogue 10.0.0
states no reuse terms, the Okta "OpenID Connect & OAuth 2.0" API overview is
"All rights reserved", and the Mitz Implementatiehandleiding 3.8.2 states no
licence. Each is recorded by URL or version and sha256, in
`docs/specs/ehdsi-specifications/`, `docs/specs/okta/` and `docs/specs/mitz/`.

The openEHR access log design cites three more sources the tree does not
hold. DICOM PS3.15 grants no licence to redistribute it, and RFC 3881 and
RFC 8785, Independent Submissions, fall outside the IETF Trust's grant;
they are recorded by URL and sha256 in `docs/specs/dicom-ps3-15/` and
`docs/specs/rfc-independent/` and read from the git-ignored cache. ISO
27789 and ISO 22600 are sold under copyright, and `docs/specs/iso-health-informatics/` holds
a record of the editions cited.

Every vendored tree in the repository carries a provenance note naming its exact
upstream source and pinned revision, with the upstream `LICENSE` file vendored
alongside where the source publishes one; the specification and corpus trees
name their license there as well, and `REUSE.toml` below is the authority for
all of them. The fuzzing seed corpus is a copy of several of those trees, so it
is declared under the union of their licenses rather than guessing each seed's
origin from its filename.

**The CKM clinical-model corpus is mixed, and the table says so on purpose.** A
first-hand count over the vendored CKM material finds both CC-BY-SA 4.0 (the
majority) and CC-BY-SA 3.0 (several hundred files), so no single version is a
true statement about the tree. Each of those archetypes carries its own
`licence` field inside its `description` block, and that per-file metadata is
the authority for any individual file, which also means licensing for this
material already survives being copied out of the repository.

**The ADL 2 archetype library states no licence at all**, and this is the one
tree here that carries no grant. Measured on 2026-09-10 over the vendored copy
(`openEHR/adl-archetypes` at the pinned commit): of 652 archetypes, exactly one
states a licence (and it states CC-BY 4.0, not CC-BY-SA) while the other 651
carry `copyright = <"© openEHR Foundation">` and nothing more. Upstream states
nothing either: no `LICENSE` file at that commit, and a four-line `README.md`.

The validator-regression library from the same upstream repository is a
different subtree and measures differently: of its 302 archetypes, 111 state a
licence and 191 state none, and where one is stated it is predominantly
CC-BY-SA 3.0 (100 of the 111), with 10 CC-BY 4.0 and 1 CC-BY 3.0. **No file in
it states CC-BY-SA 4.0**, which is why its declaration names what is actually
there rather than inheriting the CKM expression.

An unstated licence is not a permissive one, so this material is declared
`LicenseRef-openEHR-unstated`, whose text in `LICENSES/` records the
measurement and says plainly that it is not a licence. If you lift a file out
of that tree, you are doing so without a stated permission from the copyright
holder, and that is your call to make rather than one this repository has made
for you. The tree is here because it is the only independent source of paired
ADL 1.4 and ADL 2 forms of the same archetype: generating the pairs with this
project's own converter would validate that converter against its own output.
Whether it stays committed is tracked on the issue this correction came from.

**Two positions worth stating explicitly**, because both are the kind of thing a
compliance review finds and a summary table hides:

- **The MPL election.** Three BMM reference models in the archie corpus
  (`cen_EN13606_0.95.bmm`, `cen_ts14796_0.90.bmm`,
  `openehr_ehr_extract_999.bmm`) are offered by their authors under a
  tri-license: MPL 1.1, GPL 2.0, or LGPL 2.1. This project **takes them under
  MPL 1.1**, a file-scoped weak copyleft. The election is recorded in that
  corpus's `PROVENANCE.md`, so **no GPL or LGPL obligation attaches to anything
  here**.
- **One upstream contradiction, not resolved by us.**
  `crates/openehr-term/assets/schema/PropertyUnitData.xsd` carries an ADL
  Designer / ADL2-tools header offering it under the GNU Affero General Public
  License, inside an upstream repository whose own `LICENSE` is CC-BY-SA 3.0.
  Both cannot be right, the contradiction is upstream's, and re-licensing
  someone else's file is not ours to do, so it is declared at the **more
  restrictive** of the two readings, the one the file's own text asserts. No
  obligation reaches a consumer: the terminology schemas are excluded from the
  published crate by that crate's `include` list, so the file ships in nothing.

## Machine-readable licensing (REUSE 3.3)

The `PROVENANCE.md` arrangement above is accurate, and it stays. What it does
not do is survive a file leaving this repository: someone who lifts a single
archetype out of a test corpus takes a CC-BY-SA file bearing no marking they
copied. People build on this project and redistribute it, so downstream
file-level redistribution is the expected case.

So licensing is **also** published in the machine-readable form the
[REUSE Specification 3.3](https://reuse.software/spec-3.3/) defines:

- **[`LICENSES/`](https://github.com/FerroHEALTH/FerroEHR/tree/main/LICENSES)**
  holds the full text of every license any file in the tree is offered under,
  named by SPDX identifier: `BUSL-1.1`, `MIT`, `Apache-2.0`, `CC-BY-SA-3.0`,
  `CC-BY-SA-4.0`, `CC-BY-4.0`, `CC-BY-3.0`, `MPL-1.1`, `MPL-2.0`, `AGPL-3.0-only`, plus
  `LicenseRef-openEHR-unstated`, which is not a licence but the record that
  one tree carries none.
- **[`REUSE.toml`](https://github.com/FerroHEALTH/FerroEHR/blob/main/REUSE.toml)**
  declares, by glob, which files are offered under which, including the two
  positions above, represented rather than flattened.
- **Every first-party source file carries the header inside itself:** an
  `SPDX-FileCopyrightText` line and an `SPDX-License-Identifier` line stating the
  same position `REUSE.toml` declares for it, so a file copied out of this
  repository takes its licensing along. The files of the eleven `openehr-*`
  crates state `MIT OR Apache-2.0`, and every other first-party Rust, shell,
  SQL and YAML file states `BUSL-1.1`. A copied migration or
  script arrives licensed, which is the whole point.

The vendored trees are glob-declared rather than headered for a reason that is
not convenience: **no vendored file may be edited**, so a header sweep over
third-party material was never available. `REUSE.toml` is the mechanism that
makes the declaration complete without touching one. The generated spec-crate
sources are the mirror case: a hand-written header there would be erased by the
next code-generation run, so they receive theirs from the code generator, which
stamps every file it writes.

All of it is gated in CI, and by more than one check, because each one can only
see part of the picture:

- `reuse lint` proves the declarations are **complete**: every file carries
  licensing information and no license text is orphaned.
- A second check fails the build if the set of licenses declared in `REUSE.toml`,
  the texts present in `LICENSES/`, and the licenses named **on this page** ever
  stop agreeing. A license cannot enter the tree without this chapter acquiring
  it.
- Two header checks fail the build if a first-party file loses its header or
  states a license other than the one declared for its path: one for Rust, one
  for shell, SQL and YAML.
- One check fails if the copyright holder is stated differently in `LICENSE`,
  `REUSE.toml`, the file headers, this page, or an engine crate's `README.md`.
- One check refuses copyleft license **text** inside this project's own source,
  which is a conflict no reviewer reliably catches by eye.

What none of them can check is whether the *prose* on this page is correct. No
tool can judge that, which is why any change to what the repository
redistributes updates this chapter in the same pull request.

The CC-BY-SA specification text and clinical models are redistributed
**verbatim, with attribution**: they are reference and test material, not part
of the compiled server. The FerroEHR binary you deploy is built from this
project's own BUSL-1.1 code, plus the `openehr-*` crates under MIT OR
Apache-2.0 with the Apache-2.0 machine-readable inputs the generated crates
carry, plus the CC-BY-SA 3.0 openEHR terminology bundle
`openehr-term` compiles in (five languages, the external-terminology index,
and the property/unit data). No
copyleft obligation beyond those attribution-and-share-alike terms on the
verbatim data attaches to anything shipped.

## Rust dependencies

All third-party Rust crates are pinned in the workspace manifest and
license-gated in CI with `cargo deny`, which checks licenses, security
advisories, bans, and sources on every change. The allow-list is permissive
(MIT, Apache-2.0, the BSD family, ISC, Zlib, BSL-1.0, Unicode-3.0, CC0-1.0,
MIT-0, CDLA-Permissive-2.0) and deliberately admits two **file-scoped weak
copyleft** licenses: MPL 2.0, and CDDL 1.0 as a single crate-scoped exception for
the flamegraph renderer the profiling instruments use. Obligations under both
attach to those crates' own files, which are consumed unmodified. No strong
copyleft (GPL, LGPL, AGPL, SSPL) is admitted, and a new dependency carrying one
fails the build.

## Trademarks and lineage

The trademarks of the FerroHEALTH family are on
[Licensing and trademarks](https://ferrohealth.eu/docs/licensing.html) in the
FerroHEALTH book.

- **openEHR®** is the registered trademark of the
  [openEHR Foundation](https://www.openehr.org/). FerroEHR is an independent
  implementation of the openEHR specifications and is **not affiliated with or
  endorsed by** the openEHR Foundation.
- FerroEHR began as a fork of **EHRbase**, developed by
  [vitasystems GmbH](https://www.vitagroup.ag/) and the
  [Peter L. Reichertz Institute](https://www.plri.de/), and records that lineage
  in the labelled import commit at the root of its history. EHRbase itself
  remains Apache-2.0; no code from it is present
  in this tree, and it is consulted as prior art only. FerroEHR is not affiliated
  with or endorsed by the EHRbase project.

## Questions

If you need a clarification for a compliance review, open a
[GitHub discussion or issue](https://github.com/FerroHEALTH/FerroEHR/issues);
provenance questions can usually be answered by pointing at the exact
`PROVENANCE.md` and upstream pin.
