# Technical documentation of the FerroEHR part of the EHR system

The technical documentation Cadasto B.V., the manufacturer of each tagged
FerroEHR release, keeps under Regulation (EU) 2025/327 (the EHDS,
`docs/law/eu/ehds/text.html`) Art. 37 and Annex III, and, from 11 December
2027, under Regulation (EU) 2024/2847 (the CRA, `docs/law/eu/cra/text.html`)
Art. 31 and Annex VII. EHDS Art. 104(2) replaces CRA Art. 31(3) so that a
product classified as an EHR system draws up "a single set of technical
documentation" for both acts, and EHDS Art. 104(3) inserts CRA Art. 32(5a),
which routes the CRA's Annex I conformity through the EHDS Chapter III
procedure. The position is recorded in
[`docs/architecture.md`](../architecture.md#regulatory-position-ehds-and-cra).

The EHDS Annex III elements describe the EHR system FerroEHR forms with
FerroBRIDGE, so they live in the FerroHEALTH book
(<https://ferrohealth.eu/docs/ehds/technical-documentation.html>, one page per
element), and each FerroEHR release relies on the revision of those pages that
[`docs/ehds/system-documents.env`](../ehds/system-documents.env) pins, named
by the FerroHEALTH commit and the date on each page. This tree keeps
FerroEHR's own CRA Annex VII points and this index. The tree and the pin as
they stand at a release tag are the documentation of that release. No
conformity assessment has been carried out and no EU declaration of
conformity exists; several elements below are incomplete, and each file says
what is missing.

## Scope

The EHR system Cadasto B.V. declares is FerroEHR and FerroBRIDGE together
(EHDS Art. 2(2)(k), Art. 25(1)). This tree covers FerroEHR's part:

- the European logging software component (EHDS Art. 2(2)(o), Annex II 3),
  which in the code is the FerroHEALTH products' shared logging crate
  `ehds-logging` and audit crate `ihe-atna`, both 0.50.1 from FerroAUDIT
  (<https://github.com/FerroHEALTH/FerroAUDIT>, pinned exactly in the root
  `Cargo.toml`), and `ferroehr::system_log` (with
  `system_log::chain_check`, the scheduled verification of the hash chain),
  the audit schema migrations in `app/ferroehr/migrations/audit/`,
  `ferroehr-rest::system_log`, the ITI-81 `GET /fhir/r4/AuditEvent` route
  with its search by `POST` and the FHIR read of one record,
  `GET /fhir/r4/AuditEvent/{id}`, in
  `ferroehr-rest::extensions::fhir`, and the retention register in
  `ferroehr::storage::marks`;
- the requirements of EHDS Annex II 1 that the system as a whole carries;
- FerroEHR as a product with digital elements under the CRA.

FerroBRIDGE keeps the documentation of the European interoperability software
component (EHDS Art. 2(2)(n), Annex II 2.1 to 2.3) with its own releases, and,
from FerroBRIDGE 0.0.16, of the logging component's recording of its FHIR
facade's accesses (FerroHEALTH/FerroBRIDGE#1377). The openEHR REST API carries
no end-user identity on a read, so FerroEHR's record of a facade read names
the bridge's credential, except a read with the person's own token that
FerroSMART exchanges for the bridge, which FerroEHR records naming the person
([`xshare-yellow-button.md`](xshare-yellow-button.md)); the bridge writes the Annex II 3.2 record with the
natural person behind the access through `ehds-logging` and sends it as an IHE
BALP `AuditEvent` through `ihe-atna` to an Audit Record Repository the
operator configures. FerroEHR's part of the logging component is the recording
of its own API's accesses, the store, the review tools and the ITI-81
retrieval. The two harmonised components stay independent of each other (EHDS
Art. 2(2)(n) and (o), Art. 30(1)(b)): FerroEHR meets FerroBRIDGE only over the
openEHR REST API, and inside FerroBRIDGE only its server crate links the two
logging crates, never its interoperability crates.

The access log is planned to become a shared FerroHEALTH service in FerroSYS
(#3661). From the release that ships it, the declared EHR system is FerroEHR,
FerroBRIDGE and FerroSYS, and the logging component is split: FerroEHR keeps
the recording at the moment of access (Annex II 3.2), the classification from
its own data and the local spool that refuses an access whose record cannot
be written, and forwards each record to FerroSYS; FerroSYS holds the central
store, the review and analysis tools (Annex II 3.3), the retention per origin
and category (Annex II 3.4), the natural person's access-log route (EHDS Art.
9) and the ITI-81 retrieval. This tree then documents FerroEHR's part, the
documentation of FerroSYS's part covers the rest, and the scope above and the
list in `scripts/checks/technical-documentation.sh` change in the same
release. The central store and the review stay outside FerroBRIDGE, whose
facade recorder is kept out of its interoperability crates, so the two
harmonised components remain independent ([`docs/architecture.md`](../architecture.md#regulatory-position-ehds-and-cra)).

## Contents

The EHDS Annex III elements, with CRA Annex VII 1(a), (b) and (d), 6 and 7,
which they answer, are pages of the FerroHEALTH book, at the revision the pin
names:

| Requirement | Page |
|---|---|
| EHDS Annex III 1(a) to (j); CRA Annex VII 1(a), (b), (d) | [Annex III 1](https://ferrohealth.eu/docs/ehds/annex-iii-1-description.html) |
| EHDS Annex III 2 | [Annex III 2](https://ferrohealth.eu/docs/ehds/annex-iii-2-performance-evaluation.html) |
| EHDS Annex III 3 | [Annex III 3](https://ferrohealth.eu/docs/ehds/annex-iii-3-common-specifications.html) |
| EHDS Annex III 4; EHDS Art. 37(2), the testing-environment results; CRA Annex VII 6 | [Annex III 4](https://ferrohealth.eu/docs/ehds/annex-iii-4-verification-and-validation.html) |
| EHDS Annex III 5 | [Annex III 5](https://ferrohealth.eu/docs/ehds/annex-iii-5-information-sheet.html) |
| EHDS Annex III 6; CRA Annex VII 7 | [Annex III 6](https://ferrohealth.eu/docs/ehds/annex-iii-6-declaration-of-conformity.html) |

The files of this tree:

| Requirement | File |
|---|---|
| CRA Annex VII 2 and 8 | [`cra-annex-vii-2-design-and-vulnerability-handling.md`](cra-annex-vii-2-design-and-vulnerability-handling.md) |
| CRA Annex VII 3 | [`cra-annex-vii-3-risk-assessment.md`](cra-annex-vii-3-risk-assessment.md) |
| CRA Annex VII 4 | [`cra-annex-vii-4-support-period.md`](cra-annex-vii-4-support-period.md) |
| CRA Annex VII 5 | [`cra-annex-vii-5-standards-and-solutions.md`](cra-annex-vii-5-standards-and-solutions.md) |
| EHDS Art. 3, Art. 7 and Annex III 1(a); the xShare Yellow Button Bronze declaration | [`xshare-yellow-button.md`](xshare-yellow-button.md) |

CRA Annex VII 1(c), photographs of a hardware product, does not apply:
FerroEHR is software.

`scripts/checks/technical-documentation.sh` checks that every file in this
table exists and that every relative link in the tree resolves.

## Keeping it up to date (EHDS Art. 30(2), Art. 37(1); CRA Art. 31(2))

EHDS Art. 30(2): "Changes in EHR system design or characteristics with regard
to the harmonised software components of an EHR system shall be adequately
taken into account and reflected in the technical documentation." A release
whose diff since the previous release touches a module of the logging
component (the paths in `docs/architecture.md`, and the same list in
`scripts/checks/technical-documentation.sh`) updates, in the same release, the
file of this tree the change affects or the FerroHEALTH page it affects (and
moves the pin to that revision), and adds a row to the revision table below.
`scripts/checks/technical-documentation.sh --since <previous tag>` refuses a
release that changes those paths and leaves both the tree and the pin
untouched; the release procedure in `.claude/rules/changelog.md` runs it.

## Keeping it for ten years (EHDS Art. 30(3); CRA Art. 13(13))

EHDS Art. 30(3) has the manufacturer keep the technical documentation and the
EU declaration of conformity "for 10 years after the EHR system covered by the
EU declaration of conformity has been placed on the market". CRA Art. 13(13)
asks for "at least 10 years after the product with digital elements has been
placed on the market or for the support period, whichever is longer". Each
release's documentation is kept in three places, none of which is rewritten:

- the signed release tag `vX.Y.Z`, which the `release-tags` ruleset protects
  against deletion and against being moved (`SECURITY.md`, repository
  settings);
- the release's archive on Zenodo, which receives the source tree of each
  published release (the concept DOI is in `README.md` and `CITATION.cff`);
- the book frozen for each release at `https://ferroehr.eu/docs/vX.Y.Z/`, on
  the `docs-dist` branch, which carries the pages this tree cites at that
  release.

The FerroHEALTH book keeps every revision of the Annex III pages in its
history, and a release names the revision it relies on in
`docs/ehds/system-documents.env` and in its notes. The information sheet and
the instructions for use of each release are attached to its GitHub release
as assets, with that release's facts appended, and GitHub releases are
immutable.

## Translation on request (EHDS Art. 37(3) and (4))

The documentation is written in English. EHDS Art. 37(3) has the manufacturer
provide, "following a reasoned request from the market surveillance authority
of a Member State", a translation of the relevant parts into an official
language of that Member State, and Art. 37(4) sets 30 days from the request,
"unless a shorter deadline is justified because of a serious and immediate
risk". The request goes to Cadasto B.V.'s single point of contact,
info@cadasto.com. Cadasto B.V. commissions the translation of the parts the
request names, sends it within the deadline, and keeps the request and the
answer outside the repository, as for any request from an authority
(<https://ferrohealth.eu/docs/post-market.html>). EHDS
Art. 30(3) second subparagraph adds the source code on a reasoned request: the
source of every release is public at its tag.

## Open owner facts

- **The certified scope.** Cadasto B.V. holds ISO 9001, ISO/IEC 27001 and
  NEN 7510 certification. A certificate covers Cadasto B.V.'s management
  system within its certified scope; it never covers the product, and nothing
  in this tree calls FerroEHR certified. Whether the scope covers the
  development and release of FerroEHR and a FerroEHR service Cadasto B.V.
  hosts is not confirmed, so no file here relies on the certificates
  ([`docs/post-market.md`](../post-market.md#facts-only-the-owner-supplies),
  item 9).
- **A minimum hardware specification** for
  [Annex III 1(f)](https://ferrohealth.eu/docs/ehds/annex-iii-1-description.html#1f-the-hardware-it-is-intended-to-run-on).

## Revisions

| Date | Release | Change |
|---|---|---|
| 2026-10-06 | before 4.3.5 | First version of the tree (#3616) |
| 2026-10-08 | 4.3.6 | The access record gains the acting mode, the assurance level and the professional behind a client (#3622, audit migration 0009) and the emergency mark (#3624, audit migration 0010), rendered as the [hazard log](../../website/book/src/compliance/hazard-log.md) H2 and H9 state; every record carries its request id (#3665). The hazard log, cited by Annex III 4, names the tests |
| 2026-10-08 | 4.3.6 | The in-tree FHIR connector is removed (#3080); the ITI-81 `GET /fhir/r4/AuditEvent` route is unchanged and is now the only route in `ferroehr-rest::extensions::fhir` |
| 2026-10-08 | 4.3.6 | The family-level documentation moved to the FerroHEALTH book at <https://ferrohealth.eu/docs/> (#3701): the statement of intended purpose for the EHR system, the shared responsibility, the post-market procedure and the manufacturer side of the CRA; 1(a) and the vulnerability-handling policy of CRA Annex VII 2 now cite it beside FerroEHR's own pages |
| 2026-10-15 | 4.3.9 | The tamper chain's digest version 2 covers every column of an access record (#3686, audit migration 0011); records written before keep verifying under version 1, and a record moved back to it is reported. The DICOM and FHIR renderings give the client and the server one data-flow role (#3687), and a FHIR delete record carries the BALP `Delete` agent types (#3750). The physical party delete is classified and names its party (#3683). The audit store and the retention register take every connection through the typed acquire, so a connect failure is an `audit store unavailable` error (#3749). [Annex III 4](https://ferrohealth.eu/docs/ehds/annex-iii-4-verification-and-validation.html) names the new tests, and the [hazard log](../../website/book/src/compliance/hazard-log.md) H1, H2 and H7 state the changes; [Annex III 2](https://ferrohealth.eu/docs/ehds/annex-iii-2-performance-evaluation.html) names `GET /management/status` for the deployment posture |
| 2026-10-19 | 4.3.11 | The scope names the planned split of the logging component with FerroSYS and the three-product EHR system that follows (#3662); 1(a) and Annex III 6 name FerroSYS as the third product from that release |
| 2026-10-20 | 5.1.0 | The audit FHIR feed authenticates with an OAuth 2.0 client-credentials token, renewed before it expires and fetched again once on a `401`; an unreachable token endpoint leaves the records pending as an unreachable feed does (#3829). The assurance and professional rules the access record reads move under `[authz]` with the move to the shared authentication crate (#3872). [CRA Annex VII 5](cra-annex-vii-5-standards-and-solutions.md) names RFC 9068, RFC 8414, the client-credentials grant and the SMART on openEHR scopes; the [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed and every test it names still exists |
| 2026-10-20 | after 5.2.0 | The logging component takes its access record, its categories and their classification, the Art. 9(2) retention floor and the emergency mark from the shared crate `ehds-logging` 0.1.1, and its BALP and DICOM renderings and its ATNA sender from `ihe-atna` 0.1.1 (FerroAUDIT, #3887); FerroEHR's own copies are removed. A record stores each category as its HL7 Europe `<system>\|<code>` token and says what its classification was read from (audit migration 0012, clinical migration 0016); the syslog feed sends over RFC 5425 TLS only. The [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed and names the moved tests; [Annex III 4](https://ferrohealth.eu/docs/ehds/annex-iii-4-verification-and-validation.html) names where the crates' own tests run |
| 2026-10-20 | 5.2.0 | The access log gains the records of two new reads: a read of a party's protected national identifiers, one record per scheme naming the reader, the party and the scheme (#3776), and the restriction register's own acts (#3682). The access context carries whether a request enforces the EHDS Art. 8 restriction, and an emergency access that overrides it carries the emergency mark (#3682). The [hazard log](../../website/book/src/compliance/hazard-log.md) H9 names the restriction and its test |
| 2026-10-22 | 5.3.2 | The logging component moves to FerroAUDIT 0.2.4 (`ehds-logging` and `ihe-atna`, #3902): the record writes again the token's `jti`, the ITS-REST operation id as a second `subtype`, `outcomeDesc`, `source.type` and the optional DICOM elements; a Basic user is recorded with no issuer and no client; a retention without end or counted in days is stated as such; the category map takes every archetype id openEHR BASE 1.3.0 admits and keeps each id as the access named it, a stored composition's root archetype in the node table's comparison form (#3908). The ITI-81 search form-decodes its query string, so a `+` is a space (#3891). The component description names the 0.2.4 pins, and the [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed and every test it names still exists |
| 2026-10-24 | 5.4.0 | The logging component moves to FerroAUDIT 0.2.5 (`ehds-logging` and `ihe-atna`, #3959): when the audit drain exits it closes its syslog connection with a TLS `close_notify` (RFC 5425 §4.4), so the records it sent last are no longer lost to a connection reset, and it logs and counts a close that fails; the syslog connection sends each record at once. The component description names the 0.2.5 pins, and the [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed, H5 names the close test and every test it names still exists |
| 2026-10-26 | after 5.4.2 | The EHDS Annex III elements, the information sheet, the instructions for use and the readiness record move to the FerroHEALTH book as the EHR system's documents (#3705); this tree keeps FerroEHR's CRA Annex VII points, and `docs/ehds/system-documents.env` pins the revision of the family pages each release relies on |
| 2026-10-28 | 5.6.0-rc1 | The audit store keeps each record's facts in columns and renders its `AuditEvent` from them when the record is read over ITI-81 or fed, under the render policy the record names (`audit.audit_render_policy`); the chain digest covers every column in one version, and audit migration 0017 refuses a store holding records of an earlier release (#4300). The three `recorded_at` indexes ascend (#4302), and every ITI-81 parameter answers through indexed search tokens the chain covers (#4313). The ITI-81 retrieval moves to `/ferroehr/rest/fhir/r4/AuditEvent` (#4330). A deployment that declares no `[audit.categories]` template or archetype classifies through the category map FerroEHR ships for the published CKM templates and archetypes of one priority category (#4298). The component description names the 0.3.1 pins, and the [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed, H3 names the shipped map's test, H7 the render-policy and search-token tests, and every test it names exists |
| 2026-10-29 | 5.6.0-rc2 | 5.6.0-rc1 was tagged and not published, so 5.6.0-rc2 carries its row above. Since then: a body without `FEEDER_AUDIT` committed directly by a client the `[origins]` register names records that client's origin, and the retention register in `ferroehr::storage::marks` keys a period on a registered origin beside the category (clinical migration 0020, #4299). The FHIR rendering of an access record `ehds-logging` does not classify carries the IHE BALP 1.1.4 `entity:data` slice its profile requires (#4353). The component's intended performance is stated as checkable claims and measured (#4293), and its ATNA transactions are exercised against independent implementations (#4296). The [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed, H4 names the origin of a direct commit and its test, and every test it names exists |
| 2026-10-29 | 5.6.0-rc3 | The component moves to FerroAUDIT 0.3.2 (`ehds-logging` and `ihe-atna`): the FHIR `AuditEvent` of an access record names the object it touched by its openEHR object id as `entity.what.identifier` in `urn:openehr:object-id`, and ITI-81 finds it by `entity.identifier` (#4366). The audit store writes a drained batch, its search tokens and its token sets in one transaction on one connection, and the GIN index on `search_tokens` collects new entries in a 512 kB fast-update list (GIN `fastupdate`); audit migration 0019 sets it, while 0017 keeps its 5.6.0-rc2 text, so an audit store that 5.6.0-rc2 migrated upgrades in place (#4375, #4424). The ITI-81 route answers an authentication refusal as an `OperationOutcome` like its other errors, and the fail-closed `503` of the access-record middleware is RFC 9457 problem details (#4342). The component description names the 0.3.2 pins, and the [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed, H2 names the object identifier and its test, and every test it names exists |
| 2026-11-01 | 5.6.0-rc6 | The logging component is unchanged in 5.6.0-rc4 and 5.6.0-rc5. Since then: the component moves to FerroAUDIT 0.3.3 (`ehds-logging` and `ihe-atna`), and where a deployment turns on the EHDS Art. 3(3) delay (`[access_delay]`) the subject-scoped ITI-81 read leaves out the records about a held composition through `system_log::withheld` until it is released or expires, then serves them with their original times; placing, releasing and expiry of a hold are access records (#4351). The syslog and FHIR feeds and the event stream carry those records unfiltered as controller feeds (#4521). ITI-81 `entity.identifier` finds a request id or a created version uid from the record's own columns through a hash index on `request_id`, and retention deletes the search tokens no remaining record names (audit migration 0020, #4524). The scope names the 0.3.3 pins, and the [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed, H6 names the hold, its remainder and its tests, and every test it names exists |
| 2026-11-01 | 5.6.0-rc7 | The syslog form of an EHR-level access record names its object beside the patient as a URI participant object, so the record of placing, releasing or expiring an EHDS Art. 3(3) hold names the held composition (`access-delay:<vo>`) as its FHIR `AuditEvent` does (#4569). The EHDS Art. 10 opt-out from the access services lands, off until `[authz.rbac] access_service_roles` declares the access-service roles: the access context carries whether a request enforces it, recording, reversing and reading the register are access records, and an access-service caller's read under the Art. 10(2) override carries the emergency mark, and on a route that names the EHR adds an `access-opt-out-override` record (#4516, clinical migration 0029). The FerroAUDIT pins stay at 0.3.3, and the [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed, H2 names the syslog object and its test, H9 the override's mark and its test, and every test it names exists |
| 2026-11-02 | 5.6.0-rc8 | The access classification reads one operation table, with every operation's audit class unchanged (#4721). The ADL 1.4 to ADL 2 conversion routes are access records, the template conversion naming the template it reads (#4655). A rejected access record refuses the request with `503` through the one service error type (#4657). The audit store's batch insert takes one batch-column struct, and functions no path called are deleted from the store and the chain check (#4746, #4747). Audit migration 0021 drops the empty linkage domain, its schema, its role and the `btree_gist` extension, while the subject crossings keep their `linkage`-domain access records (#4684). A COMPOSITION tag read's access record names the tagged COMPOSITION (#4768), and under `spec_profile = "stable"` a party read records one access to each party it discloses through `reverse_relationships` (#4775). The FerroAUDIT pins stay at 0.3.3, and the [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed, and every test it names exists |
| 2026-11-02 | 5.6.0-rc9 | 5.6.0-rc8 was tagged and not published, so 5.6.0-rc9 carries its row above. Since then: audit migration 0022 drops `audit.reap_audit_events`, `audit.reap_audit_events_years` and `audit.reap_audit_events_before` with their `EXECUTE` grants, and the unused store method that called `audit.reap_audit_events` is deleted; the trail is reaped only through `audit.reap_audit_events_due`, which honours each record's own retention end (#4770). The FerroAUDIT pins stay at 0.3.3, and the [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed, and every test it names exists |
| 2026-11-02 | 5.6.0-rc10 | 5.6.0-rc9 was tagged and not published, so 5.6.0-rc10 carries its row above. The logging component's modules are unchanged since then. Outside them, the access record of a VERSION read names the content it served and the origins of a COMPOSITION's data, with the parsed EHR id (#4660), and every read of the outbox feed is an access record (#4786). The FerroAUDIT pins stay at 0.3.3, and the [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed, and every test it names exists |
| 2026-11-03 | 5.6.0 | The scope names FerroBRIDGE's recording of its FHIR facade's accesses as part of the logging component, from FerroBRIDGE 0.0.16 (FerroHEALTH/FerroBRIDGE#1377), and how the two harmonised components stay independent with it (#4822); FerroEHR's modules of the component are unchanged |
| 2026-11-10 | 5.7.0-rc1 | The logging component moves to FerroAUDIT 0.9.1 (`ehds-logging` and `ihe-atna`), so 1(a) names that pin in place of 0.3.3 (#5003, #5209, #5331). The access record carries the outcome of the party binding with its fields, and the FHIR, DICOM and syslog renderings carry them (#5043, #5118, audit migration 0023); a delegated access records `acting_mode = "delegated"` (#5118); every refused request is an access record with its `refused-*` code, and refusals of tokens that failed verification are budgeted by source network (#5119, #5139, #5140, audit migrations 0024 and 0025); the recorded client is the one the issuer profile admitted (#5194). The syslog feed reads its TLS from `[audit.syslog.tls]` (#5217), the FHIR feed reads `[audit.fhir_feed.endpoint]` and tries a delivery again as its `retry` states (#5331), and the audit keys take the 5.7.0 configuration tree (#5259) |
| 2026-11-11 | 5.7.0-rc3 | 5.7.0-rc2 changed no module of the logging component. Since then the component moves to FerroAUDIT 0.12.0 (`ehds-logging` and `ihe-atna`), so 1(a) names that pin in place of 0.9.1 (#5320). The access record takes the purposes of use and the professional roles an IHE IUA access token states, in the `token_attributes` column with chain digest version 3, renders them in the EHDS access record and the BALP `AuditEvent`, and refuses and records a request whose declared purpose the token contradicts (#5323, audit migration 0026); a purpose the token states marks an emergency access. A contact point's request message id is recorded (#5011). `[audit.syslog] url` is a secret URL that renders with its credentials masked (#5322). The [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed, H9 names the token-stated purpose and its test, and every test it names exists |
| 2026-11-13 | 5.7.1-rc1 | The logging component moves to FerroAUDIT 0.18.0 (`ehds-logging` and `ihe-atna`), so 1(a) names that pin in place of 0.12.0: 0.16.0 came with the family releases of #5417, #5422 and #5465, and 0.18.0 with `ferrohealth-smart` 0.24.1 (#5437, #5438). The category map every access is classified through is the audit category register, an admin register `[authz.rbac] admin_role` writes through `{ext}/admin/registers/audit-categories`, and `[audit.categories]` is removed from `ferroehr.toml` (#5442, clinical migration 0036): each version is kept with its committer, every read and write is an access record, and a new version classifies the next access on every replica. The audit sender classifies under the register version in force (`system_log::sender::categories`), the audit store renders each record under the map that classified it (`system_log::store::writers`), and the mirror of the map in `ferroehr::storage::marks` is replaced inside the register's own transaction. Under `deployment.profile = "production"` a register write that leaves the map classifying nothing is refused unless `no_category_map` is accepted by name, where 5.7.0 refused such a configuration at boot. The recorded client is the one the policy grants in the CDR admitted, in place of `[[authz.system_client]]` (#5436). The ITI-81 retrieval reads one subject's log for a caller holding a `read_subject_audit` grant in the CDR, and an access-service caller is one holding an `access_service` grant, in place of `[authz.rbac] subject_audit_role` and `access_service_roles`, which are removed (#5521). Outside the component's modules, every access of a representative in the patient portal is recorded bound to the representative's `PERSON`, naming the represented subject and the relationship (#5446), and a login that holds or ever held a representation of the subject is judged only as a representative, so a former representative is refused and never recorded as the patient (#5532, party migration 0038). The v5.7.0 removal aids of the audit keys are deleted (#5463), and every audit key carries its configuration class (#5455). The [hazard log](../../website/book/src/compliance/hazard-log.md) is reviewed: H3 states the register and names its production test, H4 names the renamed origin test, H6 the `read_subject_audit` grant and its test, H7 the shipped verification interval, and every test it names exists |
| 2026-11-23 | before 6.0.0 | The xShare Yellow Button page records the Download and One-time Share flow across FerroSMART, FerroBRIDGE and FerroEHR, its data protection facts and the evidence of each Bronze statement, with the self-assessment answers in English and Dutch (#6421). FerroEHR records a read with the person's own exchanged token naming the person, FerroBRIDGE and the level of assurance (#6420); the logging component's modules are unchanged |
| 2026-11-28 | 6.0.0-rc1 | The logging component moves to FerroAUDIT 0.32.0 (`ehds-logging` and `ihe-atna`), so 1(a) names that pin in place of 0.18.0 (#6788, #6817). Since 5.7.1-rc1: every record is written before its response and `[audit] fail_mode` is removed (#5747); a write reserves its records in its own commit and the reconciler resolves a stopped replica's reservations (#5762); each access-log entry and system audit record is written once and sealed in signed windows, verified by `system_log::chain_check`, and each sink reads by its own cursor (#6242); the log retention comes from the access policy (#5660); a justified or emergency access records its purpose and reason (#6587); the guest is gone from the record (#6490); the legal basis is `[audit.regulatory]` (#6770); the audit migrations are one baseline (#6139); the ITI-20 syslog connection verifies by root, with a revocation check under `trust_roots_file` (#6814). |
| 2026-11-28 | 6.0.0-rc2 | 6.0.0-rc1 was tagged and not published, so 6.0.0-rc2 carries its row above. The logging component's modules are unchanged since then. |
| 2026-11-29 | 6.0.0-rc3 | 6.0.0-rc2 was tagged and not published, so 6.0.0-rc3 carries the rows above. Since then the access-log intake takes an entry's text columns in one array, with the stored entry unchanged (#6862), and the release run's logging performance evaluation runs on the keys 6.0.0 reads (#6866). |
| 2026-12-06 | 6.0.0-rc4 | The logging component moves to FerroAUDIT 0.43.0 (`ehds-logging` and `ihe-atna`), so 1(a) names that pin in place of 0.32.0 (#7095). Since 6.0.0-rc3: `[audit.access_log.witness]` deposits each access-log checkpoint with an external append-only witness (#7059); a read that runs again on its party copies writes its access records once (#7012); the ITI-20 `AuditEvent` codes the assurance level as the eIDAS level's URI (#7027); audit migration 0009 sets the analyze thresholds of the append-only audit tables (#6932); the index catch-up counts a round once it has indexed its entries and a token search waiting for it keeps no audit connection (#6981, #7031); an access-log entry's digests are sent as bytes and its parts are cut in one pass, with the stored entry unchanged (#7079, #7111). |
| 2026-12-08 | 6.0.0-rc5 | The logging component moves to FerroAUDIT 0.44.1 (`ehds-logging` and `ihe-atna`), so 1(a) names that pin in place of 0.43.0 (#7274). Since 6.0.0-rc4: every served subject keeps its access record when two writers mark one response (#7232); an access-log batch writes in time that grows with its entries (#7154); the search index follows the log every tenth of a second under load and rests at once a second while the logs are idle, and an ITI-81 page reads a bounded tail by key, with audit migration 0010 (#7166, #7200, #7307); the index derives an entry's search tokens once per batch and holds its lock only for the copy (#7213, #7235); new search tokens are stored in one order, with audit migration 0011 (#7268, #7272); the request's caller is carried in one task-local scope (#7138). |
| 2026-12-08 | 6.0.0-rc6 | 6.0.0-rc5 was tagged and not published, so 6.0.0-rc6 carries its row above. The logging component's modules are unchanged since then. |
| 2026-12-08 | 6.0.0-rc7 | 6.0.0-rc5 and 6.0.0-rc6 were tagged and not published, so 6.0.0-rc7 carries the rows above. The logging component's modules are unchanged since then. |
| 2026-12-10 | 6.0.0-rc8 | The logging component moves to FerroAUDIT 0.45.0 (`ehds-logging` and `ihe-atna`), which 1(a) names (#7335). Since 6.0.0-rc7: the access record names the RFC 8693 actor chain of every token that carries `act` (#7364); a strong system client's record names its assurance exemption (#7366); audit migration 0012 runs the search-token function on PostgreSQL 18 (#7435). |
| 2026-12-10 | 6.0.0-rc9 | 6.0.0-rc8 was tagged and not published, so 6.0.0-rc9 carries its row above. The logging component's modules are unchanged since then. |
| 2026-12-12 | 6.0.0-rc10 | The logging component moves to FerroAUDIT 0.48.0 (`ehds-logging` and `ihe-atna`), so 1(a) names that pin in place of 0.45.0 (#7524, #7526). Since 6.0.0-rc9: the chainer and the reservation reconciler rest while the logs are idle and wake on this replica's writes, and a stopped replica's held records are resolved within two and a half minutes of their write (#7478); a change-feed read that serves no event discloses no personal electronic health data and writes no access record, while a read that serves an event and a refused read are recorded as before (#7478). |
| 2026-12-17 | 6.0.0-rc11 | The logging component moves to FerroAUDIT 0.49.0 (`ehds-logging` and `ihe-atna`), so 1(a) names that pin in place of 0.48.0, by way of 0.48.3 (#7552, #7698). Since 6.0.0-rc10: each access-log entry is written once with its ITI-81 search tokens and search indexes on its own row, and the index copy `audit.access_log_index` with its cursor and catch-up is removed (audit migration 0013, #7552); an entry keeps no column another column decides (audit migration 0014, #7634); the cache of shared parts hashes every fact of its key (#7573); a clinical write and an EHR create whose audit store shares the clinical database write their entries in their own statement and commit once, with no reservation (#7557, #7611); `[audit.store] gather_writers` sets the gathered writes in flight, 1 to 8 with the default 2 (#7154), and a population request's entries go to a gathered writer of their own (#7659); an AQL statement that served several EHRs writes one entry with one member per EHR, each member carrying only its own EHR's categories, origins and counts (#7667); storing, listing and reading a stored query's definition is a system record (resource class `query_definition`) and writes no access-log entry, since a definition holds no personal electronic health data (#7677); a system record's write names only the columns it sets and its render policy by id (#7710); and the intake checks its writers' search token ids against the token epoch and inserts an action and result coding only when the store lacks it (audit migration 0017, #7721). Each entry is still written once and durably before its response, and the stored columns, content digests and search tokens the verifier reads are unchanged. |
| 2026-12-21 | 6.0.0-rc12 | The logging component moves to FerroAUDIT 0.50.0 (`ehds-logging` and `ihe-atna`), so 1(a) names that pin in place of 0.49.0; 0.50.0 builds the feature `proof-rfc9980` on `ferrohealth-openpgp-pq` 0.2, and what the witness holds and refuses does not change. Since 6.0.0-rc11: a clinical write whose guarded statement writes its own access-log entries takes no audit connection it sends nothing on, and a write whose records need the audit pool takes its connection when it needs it, with every record still written durably before its response (`system_log::reservation`, `system_log::sender::inline`, #7743); an ITI-81 `AuditEvent` page reads its records' render policy and each shared part once per page, with audit migration 0018 adding `render_policy_id` to the two keyed views, and every page serves the same records and fields (`system_log::store::search_page`, #7722); FerroEHR builds on rustls 0.23.49, and the tests of the ITI-20 syslog connection assert the key exchange groups it offers, X25519MLKEM768 first, with the connection unchanged (`system_log::syslog`, #7933). |
| 2026-12-23 | 6.0.0-rc13 | Since 6.0.0-rc12: every `AuditEvent` the ITI-81 search serves carries its logical `id`, the record's chain and its position in that chain, and `GET /fhir/r4/AuditEvent/{id}` reads that one record (FHIR R4 `read`), under the admin role and written to the access log as a read of the log naming the record and its EHR, so 1(a) names the route beside the search (`system_log::store::record_read`, `ferroehr-rest::extensions::fhir`, #7876). The purpose-of-use check reads its term with an empty attribute list, which changes nothing it decides (`system_log::purposes`, #7805). No stored column, digest or search token changes, and the pins of `ehds-logging` and `ihe-atna` stay 0.50.0. |
| 2026-12-23 | 6.0.0-rc14 | 6.0.0-rc13 was tagged and not published, so 6.0.0-rc14 carries its row above. The logging component's modules are unchanged since then. |
| 2026-12-23 | 6.0.0-rc15 | The logging component's modules are unchanged since 6.0.0-rc14. The directory's writes record a client signature that is not stored, as an event of the kind the log already holds. |
| 2026-12-24 | 6.0.0-rc16 | The logging component moves to FerroAUDIT 0.50.1 (`ehds-logging` and `ihe-atna`), so 1(a) names that pin in place of 0.50.0. Since 6.0.0-rc15: each audit repository's cursor keeps what it accepted last, how many records that day and the class of its last failure, with no record content, and the delivery view reads them (`system_log::store::delivery`, `system_log::destination`, audit migration 0019, #7882); the ITI-81 search takes its parameters in a `POST` body too, under the access rules and with the access record of the `GET` (`ferroehr-rest::extensions::fhir`, #8006); the verifier reads the time of a tombstone as PostgreSQL casts it, and an erasure writes that time in whole microseconds, so a tombstone reported as modified by mistake verifies again (`system_log::store::chain_walk`, #8304); on PostgreSQL 18 an audit write keeps the plan of its search-token lookup (audit migration 0020, #8080). No digest, chain or stored record changes. |
| 2026-12-26 | 6.0.0-rc17 | Since 6.0.0-rc16: a record names what the operation addressed where the response does not, as in a refusal (`ferroehr-rest::system_log::middleware`, `written`), and work that outlives its request, such as a streamed dump or load, writes its records with that request's caller, origin, purpose, permit and reason and with its own outcome (`system_log::access_context`, `system_log::recorder`, #8162). The pins of `ehds-logging` and `ihe-atna` stay 0.50.1, and no stored column, digest or chain changes. Known fault, found by reading the code and not new in this release: the record of an AQL query over parties names no party, and that of a `SELECT DISTINCT` names no EHR but one the query names itself; each holds who asked, when and how many rows were served. The [audit page](../../website/book/src/audit.md#what-a-querys-record-does-not-name) says so. |
| 2026-12-28 | 6.0.0-rc18 | Since 6.0.0-rc17: the record of an AQL query over parties names each party it served, as one entry with a member per party (`ferroehr-rest::system_log::served`, `system_log::sender::records`, audit migration 0022, #8429), and a `SELECT DISTINCT` names whom it served by the ids it selects or says in `summary` that it does not (#8430). A party member has a digest of its own form; the members stored before keep theirs and verify. The records a refused write had reserved are all removed at once (`system_log::reservation`, audit migration 0021, #8418), where some stayed held and stopped the seal and the delivery of that log. Sealing, verifying and erasing are commands of `ferroehr` and no operation of the API (#8418). The person's view of an entry leaves out the reason and the description of a refusal (#8527). The pins of `ehds-logging` and `ihe-atna` stay 0.50.1. |
| 2026-12-29 | 6.0.0-rc19 | Since 6.0.0-rc18: the record of an administrative act names the EHR and the patient it changed, in the column a classified access names its own in (`system_log::fhir`, audit migration 0023, a comment alone, #8365), and every record of a request carries the request id as an entity (#8435). A record whose parts are all stored is written by one shorter statement (`access_log::intake::lean`, #8471); its checks and the rule that it is durable before the answer stay. Writes to both logs take their tokens in one order (`system_log::store::batch`, #8550). The ids of search tokens a server remembers count only for the database server start and the token table they were learned from, so a restored store is noticed at the first write (`search_token_epoch`, #8571). A request that a changed policy decides anew leaves one record, which names that policy (#8594). The pins of `ehds-logging` and `ihe-atna` stay 0.50.1, and no stored column, digest or chain changes. |
| 2026-12-29 | 6.0.0-rc20 | Since 6.0.0-rc19: the subject view of the access log (`access_log::view`) serves a representative no entry about an object they may not read, about the `EHR_ACCESS`, or about an access that was not granted and names no object, and shows them no authorisations and no counts (#8555). Where the access-delay register is on, the person reads an entry that covers several documents without counts, categories, origins and its retention date at all times, and ITI-81 follows the same rules for a subject (`system_log::withheld`, #8555). The record of a request for a composition or a contribution names it from its path, whether or not it succeeded, except where a person's own request failed (`system_log::middleware::addressed`, #8555). The access record of a `SELECT DISTINCT` names the versions its values came from (#8646). A withdrawal is written to a sealed journal outside the database, and a restored one is not served before it is in force again (#8361). The pins of `ehds-logging` and `ihe-atna` stay 0.50.1, and no audit migration is added, so no stored column, digest or chain changes. |
| 2026-12-31 | 6.0.0-rc21 | Since 6.0.0-rc20: the access record of an AQL query over several EHRs or parties is written with a shorter statement when nothing in it is new, with the same fields, and the query still answers only once its record is durable (#8471). A load that brings an erased record back on purpose is recorded (#8695), and a refused import of an erased party names each party (#8719). No audit migration is added, so no stored column, digest or chain changes. |
| 2027-01-01 | 6.0.0-rc22 | Since 6.0.0-rc21: an import that takes references out of a directory writes the record `directory-references-dropped` (#8603), and one that names images writes their number (#8712). No audit migration is added, so no stored column, digest or chain changes. |
| 2027-01-01 | 6.0.0-rc23 | Since 6.0.0-rc22: the erasure of a `PERSON` whose merge waits records a read of each EHR it names (#8877), and a move of a document out of a record in doubt is stated in the audits of both versions (#8847). The viewer's page of the access log shows the names of the parties the reader may read (#8891). No audit migration is added, so no stored column, digest or chain changes. |
