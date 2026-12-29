# Veredictum results

| | |
| --- | --- |
| **Server** | http://127.0.0.1:8080/ferroehr/rest/openehr/v1 |
| **Instrument** | veredictum 0.4.1, pre-approval: not yet approved by the openEHR SEC |
| **Document** | `catalogue` |
| **Specification** | development snapshot (AM master@15d7a3589d52, BASE master@93abaf9f656b, ITS-JSON master@14387ce9191f, ITS-REST master@9d25ea783f79, ITS-XML master@27c7a78b17c8, LANG master@46406fe57c60, QUERY master@28575a39d6cd, RM master@09e481e9f2ed) |

> [!WARNING]
> Judged against the pinned master of each openEHR repository, the newest text, not the release. This is never a released result: it builds no certificate and is never compared with or counted toward one.

## Summary

| Part | Passed | Failed | Warning | Errored | Skipped | Total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| BASE | 2582 | 3 | 1 | 1 | 3 | 2590 |
| OPTIONS | 363 | 2 | 0 | 0 | 119 | 484 |
| **Every row** | **2945** | **5** | **1** | **1** | **122** | **3074** |

> [!NOTE]
> A **failed** row counts against the server. A **warning** row is a SHOULD the server did not follow, and it never counts against the server. An **errored** row is inconclusive when its record names the instrument, which could not judge it, and counts against the server when its record names the server or no one. A **skipped** row was not run.

## BASE

What every claimant of a capability must do. A case no option arm names is BASE.

### EHR

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| EHR | 74 | 1 | 0 | 0 | 0 |
| EHR\_STATUS | 60 | 0 | 0 | 0 | 0 |
| COMPOSITION | 167 | 1 | 0 | 0 | 2 |
| DIRECTORY | 74 | 0 | 1 | 0 | 0 |
| CONTRIBUTION | 64 | 1 | 0 | 1 | 0 |
| Item tags | 78 | 0 | 0 | 0 | 0 |

#### EHR

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Create and read | 66 | 0 | 0 | 0 | 0 |
| Committal headers | 0 | 1 | 0 | 0 | 0 |
| Bulk load | 8 | 0 | 0 | 0 | 0 |

Rows to look at (open one for its explanation):

<details>
<summary><b>Failed</b>: <code>ehr_committal/create_ehr-committal_headers</code> row 0, BASE, Committal headers</summary>

| | |
| --- | --- |
| **Step** | `create` |
| **What was checked** | Create an EHR with a description and a committer in openehr-audit-details. |
| **Expected** | status 201 |
| **Received** | status 403 |
| **Exchange** | `POST http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr` answered 403, recording entry 7124 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |

**Why it is required:** [specs/openehr/ITS-REST/specifications/responses/201\_EHR.yaml, description](https://github.com/openEHR/specifications-ITS-REST/blob/9d25ea783f790512e05f908ef743626b4f7e8d2c/specifications/responses/201_EHR.yaml)

> \`201 Created\` is returned when the EHR has been successfully created,

</details>

#### EHR\_STATUS

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Read | 14 | 0 | 0 | 0 | 0 |
| Update | 24 | 0 | 0 | 0 | 0 |
| Versioning and history | 18 | 0 | 0 | 0 | 0 |
| Flags | 4 | 0 | 0 | 0 | 0 |

#### COMPOSITION

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Create | 27 | 0 | 0 | 0 | 0 |
| Read | 21 | 0 | 0 | 0 | 0 |
| Update | 32 | 0 | 0 | 0 | 0 |
| Delete | 17 | 1 | 0 | 0 | 1 |
| Committal headers | 6 | 0 | 0 | 0 | 0 |
| Versioning and history | 19 | 0 | 0 | 0 | 1 |
| Refusals | 45 | 0 | 0 | 0 | 0 |

Rows to look at (open one for its explanation):

<details>
<summary><b>Failed</b>: <code>composition_delete/delete_composition-audit_details</code> row 0, BASE, Delete</summary>

| | |
| --- | --- |
| **Step** | `delete` |
| **What was checked** | Delete the COMPOSITION with a description in openehr-audit-details. |
| **Expected** | status 204 |
| **Received** | status 403 |
| **Exchange** | `DELETE http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/93b5227e-365a-44e2-ac88-f7af0adff294/composition/01a2c006-a7f4-7501-a657-28357fa95616%3A%3Alocalhost%3A%3A1` answered 403, recording entry 277 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"93b5227e-365a-44e2-ac88-f7af0adff294"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/specifications/responses/204\_version\_deleted.yaml, description](https://github.com/openEHR/specifications-ITS-REST/blob/9d25ea783f790512e05f908ef743626b4f7e8d2c/specifications/responses/204_version_deleted.yaml)

> \`204 No Content\` is returned for a successful delete operation.

</details>

#### DIRECTORY

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Create | 12 | 0 | 0 | 0 | 0 |
| Read | 24 | 0 | 0 | 0 | 0 |
| Update | 18 | 0 | 0 | 0 | 0 |
| Delete | 8 | 0 | 0 | 0 | 0 |
| Refusals | 12 | 0 | 1 | 0 | 0 |

Rows to look at (open one for its explanation):

<details>
<summary><b>Warning</b>: <code>directory_create_refused/create_directory-folders_empty</code> row 0, BASE, Refusals</summary>

| | |
| --- | --- |
| **Step** | `create` |
| **What was checked** | Create the directory FOLDER whose folders list is empty. |
| **Expected** | status 400 |
| **Received** | status 201 |
| **Exchange** | `POST http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/1dec12b7-1e4c-4e37-bed3-883d6248399e/directory` answered 201, recording entry 6779 |
| **Whose problem** | Warning. The server did not follow a SHOULD, and the row never counts against it. |
| **Inputs** | `ehr_id` = `"1dec12b7-1e4c-4e37-bed3-883d6248399e"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/specifications/docs/overview/Resources.md, JSON Format](https://github.com/openEHR/specifications-ITS-REST/blob/9d25ea783f790512e05f908ef743626b4f7e8d2c/specifications/docs/overview/Resources.md)

> When resources are serialized as \*\*canonical JSON\*\*, the request payload as well as the result SHOULD be valid against \[published JSON-Schemas\](https://specifications.openehr.org/releases/ITS-JSON/latest).

</details>

#### CONTRIBUTION

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Create | 30 | 1 | 0 | 0 | 0 |
| Read | 11 | 0 | 0 | 0 | 0 |
| Refusals | 23 | 0 | 0 | 1 | 0 |

Rows to look at (open one for its explanation):

<details>
<summary><b>Failed</b>: <code>contribution_create/commit_contribution-committer_related</code> row 0, BASE, Create</summary>

| | |
| --- | --- |
| **Step** | `commit` |
| **What was checked** | Commit a CONTRIBUTION whose member committer is a PARTY\_RELATED, and keep its version\_uid. |
| **Expected** | status 201 |
| **Received** | status 403 |
| **Exchange** | `POST http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/4a680311-4a12-4180-8cba-189ed218a0f1/contribution` answered 403, recording entry 5525 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"4a680311-4a12-4180-8cba-189ed218a0f1"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/specifications/responses/201\_CONTRIBUTION.yaml, description](https://github.com/openEHR/specifications-ITS-REST/blob/9d25ea783f790512e05f908ef743626b4f7e8d2c/specifications/responses/201_CONTRIBUTION.yaml)

> \`201 Created\` is returned when the CONTRIBUTION is successfully created.

</details>

<details>
<summary><b>Errored</b>: <code>contribution_create_refused/commit_contribution-committer_related_out_of_group</code> row 0, BASE, Refusals</summary>

| | |
| --- | --- |
| **Step** | `control` |
| **What was checked** | The control \`contribution\_create/commit\_contribution-committer\_related\`, the same request without the defect, is accepted in the same run. |
| **Expected** | the control \`contribution\_create/commit\_contribution-committer\_related\` accepted |
| **Received** | not judged: the control \`contribution\_create/commit\_contribution-committer\_related\` ended FAILED |
| **Whose problem** | The instrument could not judge it. The row does not count against the server. |
| **Inputs** | `ehr_id` = `"ba387249-3ef3-49ea-a837-37f3ba823fe3"` (generated) |

**Why it is required:** no citation resolved.

</details>

#### Item tags

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| EHR tags | 10 | 0 | 0 | 0 | 0 |
| EHR\_STATUS tags | 22 | 0 | 0 | 0 | 0 |
| COMPOSITION tags | 46 | 0 | 0 | 0 | 0 |

### Definitions

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Templates | 42 | 0 | 0 | 0 | 0 |

#### Templates

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| ADL 1.4 templates | 31 | 0 | 0 | 0 | 0 |
| ADL 2 templates | 11 | 0 | 0 | 0 | 0 |

### Query

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| AQL and stored queries | 199 | 0 | 0 | 0 | 0 |

#### AQL and stored queries

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ad-hoc AQL execution | 12 | 0 | 0 | 0 | 0 |
| AQL semantics | 89 | 0 | 0 | 0 | 0 |
| AQL conformance corpus | 51 | 0 | 0 | 0 | 0 |
| Stored queries | 25 | 0 | 0 | 0 | 0 |
| Refusals | 22 | 0 | 0 | 0 | 0 |

### Demographic

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Demographic | 349 | 0 | 0 | 0 | 1 |

#### Demographic

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Parties | 180 | 0 | 0 | 0 | 1 |
| Versioned party | 12 | 0 | 0 | 0 | 0 |
| Demographic CONTRIBUTION | 13 | 0 | 0 | 0 | 0 |
| Item tags | 83 | 0 | 0 | 0 | 0 |
| Refusals | 61 | 0 | 0 | 0 | 0 |

### Content validation

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Content validation | 1465 | 0 | 0 | 0 | 0 |

#### Content validation

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Structure and cardinality (ADL 1.4) | 367 | 0 | 0 | 0 | 0 |
| Structure and cardinality (ADL 2) | 2 | 0 | 0 | 0 | 0 |
| Data types | 822 | 0 | 0 | 0 | 0 |
| Interval data types | 274 | 0 | 0 | 0 | 0 |

### Simplified formats

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Simplified formats | 0 | 0 | 0 | 0 | 0 |

### Admin

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Admin | 1 | 0 | 0 | 0 | 0 |

#### Admin

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Refusals | 1 | 0 | 0 | 0 | 0 |

### Security and privacy

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Security | 1 | 0 | 0 | 0 | 0 |

#### Security

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Anonymous EHRs | 1 | 0 | 0 | 0 | 0 |

### SMART on openEHR

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| SMART | 5 | 0 | 0 | 0 | 0 |

#### SMART

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Discovery | 1 | 0 | 0 | 0 | 0 |
| Resource scopes | 4 | 0 | 0 | 0 | 0 |

### System

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| System | 3 | 0 | 0 | 0 | 0 |

#### System

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| OPTIONS | 3 | 0 | 0 | 0 | 0 |

## OPTIONS

What the statement selected. Each option is labelled with its kind: **Recommended (SHOULD)**, which a server may decline with a warning row; **Optional (MAY)**, behaviour the release leaves to the implementation; or **Spec defect**, an option only because the released text is defective. The statement selects one arm of each, and the other arms are skipped.

### EHR

#### EHR

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `ehr-xml-read` | Optional (MAY) | `ehr-xml-supported` | 4 | 0 | 0 | 0 | 4 |
| `ehr-xml-write` | Optional (MAY) | `ehr-xml-write-accepted` | 2 | 0 | 0 | 0 | 1 |
| `ehr-status-flat-write` | `@SpecDiverge` | `ehr-status-flat-write-refused` | 1 | 0 | 0 | 0 | 0 |
| `ehr-status-structured-write` | `@SpecDiverge` | `ehr-status-structured-write-refused` | 1 | 0 | 0 | 0 | 0 |

<details>
<summary>What these options decide</summary>

- **`ehr-xml-read`** (Canonical XML): Whether the service serves the EHR resource in canonical XML, on a read and as the representation of a create, when a client asks for it with Accept application/xml.
- **`ehr-xml-write`** (Canonical XML): Whether the service processes an EHR\_STATUS sent as canonical XML on the EHR creates. No published document schema reaches EHR\_STATUS: the global \`items\` element (LOCATABLE) of documents/Structure.xsd does not include Ehr.xsd, which only the 2.0.0 lineage publishes, and no released sentence names the root a service accepts (upstream report \#759). The accepting arm sends an \`items\` root typed EHR\_STATUS in that lineage's namespace, so its workflows rest on that report.
- **`ehr-status-flat-write`** (Simplified Formats and Web Template): Whether the service processes an EHR\_STATUS sent with Content-Type application/openehr.wt.flat+json on the EHR creates and the EHR\_STATUS update. The release defines no EHR\_STATUS form in the Simplified Flat JSON format (upstream report \#352), so the accepting arm has no document. Upstream report [#352](https://github.com/Vernum-Projecten/Veredictum/issues/352): ITS-REST declares the Simplified Formats for EHR\_STATUS, FOLDER and the PARTY kinds, which the Simplified Formats specification never maps (open).
- **`ehr-status-structured-write`** (Simplified Formats and Web Template): Whether the service processes an EHR\_STATUS sent with Content-Type application/openehr.wt.structured+json on the EHR creates and the EHR\_STATUS update. The release defines no EHR\_STATUS form in the Simplified Structured JSON format (upstream report \#352), so the accepting arm has no document. Upstream report [#352](https://github.com/Vernum-Projecten/Veredictum/issues/352): ITS-REST declares the Simplified Formats for EHR\_STATUS, FOLDER and the PARTY kinds, which the Simplified Formats specification never maps (open).

</details>

#### EHR\_STATUS

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `ehr-status-xml-read` | Optional (MAY) | `ehr-status-xml-supported` | 7 | 0 | 0 | 0 | 7 |
| `ehr-status-xml-write` | Optional (MAY) | `ehr-status-xml-write-accepted` | 1 | 0 | 0 | 0 | 1 |
| `ehr-status-flat-read` | `@SpecDiverge` | `ehr-status-flat-unsupported` | 3 | 0 | 0 | 0 | 0 |
| `ehr-status-flat-write` | `@SpecDiverge` | `ehr-status-flat-write-refused` | 1 | 0 | 0 | 0 | 0 |
| `ehr-status-structured-read` | `@SpecDiverge` | `ehr-status-structured-unsupported` | 3 | 0 | 0 | 0 | 0 |
| `ehr-status-structured-write` | `@SpecDiverge` | `ehr-status-structured-write-refused` | 1 | 0 | 0 | 0 | 0 |

<details>
<summary>What these options decide</summary>

- **`ehr-status-xml-read`** (Canonical XML): Whether the service serves the EHR\_STATUS resource family (the EHR\_STATUS, its VERSIONED\_EHR\_STATUS, their versions and the revision history) in canonical XML when a client asks for it with Accept application/xml.
- **`ehr-status-xml-write`** (Canonical XML): Whether the service processes an EHR\_STATUS sent as canonical XML on the EHR\_STATUS update. No published document schema reaches EHR\_STATUS: the global \`items\` element (LOCATABLE) of documents/Structure.xsd does not include Ehr.xsd, which only the 2.0.0 lineage publishes, and no released sentence names the root a service accepts (upstream report \#759). The accepting arm sends an \`items\` root typed EHR\_STATUS in that lineage's namespace, so its workflow rests on that report.
- **`ehr-status-flat-read`** (Simplified Formats and Web Template): Whether the service serves an EHR\_STATUS, on a read and as the representation of an update, when a client asks for it with Accept application/openehr.wt.flat+json. The release defines no EHR\_STATUS form in the Simplified Flat JSON format (upstream report \#352), so the serving arm has no document. Upstream report [#352](https://github.com/Vernum-Projecten/Veredictum/issues/352): ITS-REST declares the Simplified Formats for EHR\_STATUS, FOLDER and the PARTY kinds, which the Simplified Formats specification never maps (open).
- **`ehr-status-flat-write`** (Simplified Formats and Web Template): Whether the service processes an EHR\_STATUS sent with Content-Type application/openehr.wt.flat+json on the EHR creates and the EHR\_STATUS update. The release defines no EHR\_STATUS form in the Simplified Flat JSON format (upstream report \#352), so the accepting arm has no document. Upstream report [#352](https://github.com/Vernum-Projecten/Veredictum/issues/352): ITS-REST declares the Simplified Formats for EHR\_STATUS, FOLDER and the PARTY kinds, which the Simplified Formats specification never maps (open).
- **`ehr-status-structured-read`** (Simplified Formats and Web Template): Whether the service serves an EHR\_STATUS, on a read and as the representation of an update, when a client asks for it with Accept application/openehr.wt.structured+json. The release defines no EHR\_STATUS form in the Simplified Structured JSON format (upstream report \#352), so the serving arm has no document. Upstream report [#352](https://github.com/Vernum-Projecten/Veredictum/issues/352): ITS-REST declares the Simplified Formats for EHR\_STATUS, FOLDER and the PARTY kinds, which the Simplified Formats specification never maps (open).
- **`ehr-status-structured-write`** (Simplified Formats and Web Template): Whether the service processes an EHR\_STATUS sent with Content-Type application/openehr.wt.structured+json on the EHR creates and the EHR\_STATUS update. The release defines no EHR\_STATUS form in the Simplified Structured JSON format (upstream report \#352), so the accepting arm has no document. Upstream report [#352](https://github.com/Vernum-Projecten/Veredictum/issues/352): ITS-REST declares the Simplified Formats for EHR\_STATUS, FOLDER and the PARTY kinds, which the Simplified Formats specification never maps (open).

</details>

#### COMPOSITION

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `composition-flat-read` | Recommended (SHOULD) | `composition-flat-supported` | 5 | 0 | 0 | 0 | 6 |
| `composition-flat-write` | Recommended (SHOULD) | `composition-flat-write-accepted` | 2 | 0 | 0 | 0 | 3 |
| `composition-structured-read` | Recommended (SHOULD) | `composition-structured-supported` | 5 | 0 | 0 | 0 | 6 |
| `composition-structured-write` | Recommended (SHOULD) | `composition-structured-write-accepted` | 2 | 0 | 0 | 0 | 3 |
| `composition-xml-read` | Optional (MAY) | `composition-xml-supported` | 9 | 0 | 0 | 0 | 9 |
| `composition-xml-write` | Optional (MAY) | `composition-xml-write-accepted` | 3 | 0 | 0 | 0 | 2 |

<details>
<summary>What these options decide</summary>

- **`composition-flat-read`** (Simplified Formats and Web Template): Whether the service serves a COMPOSITION in the Simplified Flat JSON format when a client asks for it with Accept. The release recommends the Simplified Formats, so a service that does not serve this one answers 406.
- **`composition-flat-write`** (Simplified Formats and Web Template): Whether the service processes a COMPOSITION sent in the Simplified Flat JSON format on the COMPOSITION create and update. The release recommends the Simplified Formats, so a service that does not process this one answers 415.
- **`composition-structured-read`** (Simplified Formats and Web Template): Whether the service serves a COMPOSITION in the Simplified Structured JSON format when a client asks for it with Accept. The release recommends the Simplified Formats, so a service that does not serve this one answers 406.
- **`composition-structured-write`** (Simplified Formats and Web Template): Whether the service processes a COMPOSITION sent in the Simplified Structured JSON format on the COMPOSITION create and update. The release recommends the Simplified Formats, so a service that does not process this one answers 415.
- **`composition-xml-read`** (Canonical XML): Whether the service serves the COMPOSITION resource family (the COMPOSITION, its VERSIONED\_COMPOSITION, their versions and the revision history) in canonical XML when a client asks for it with Accept application/xml.
- **`composition-xml-write`** (Canonical XML): Whether the service processes a COMPOSITION sent as canonical XML on the COMPOSITION create and update, an instance of the composition element the published ITS-XML schema declares.

</details>

#### DIRECTORY

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `directory-xml-read` | Optional (MAY) | `directory-xml-supported` | 4 | 0 | 0 | 0 | 4 |
| `directory-xml-write` | Optional (MAY) | `directory-xml-write-accepted` | 2 | 0 | 0 | 0 | 2 |

<details>
<summary>What these options decide</summary>

- **`directory-xml-read`** (Canonical XML): Whether the service serves the directory FOLDER in canonical XML when a client asks for it with Accept application/xml: on a read, latest and by version\_uid, and in the answer of a create and of an update.
- **`directory-xml-write`** (Canonical XML): Whether the service processes a directory FOLDER sent as canonical XML on the directory create and update. The global \`items\` element (LOCATABLE) of documents/Structure.xsd gives a FOLDER a conforming root, but no released sentence requires a service to accept that root (upstream report \#759), so the accepting arm's workflows rest on that report.

</details>

#### CONTRIBUTION

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `contribution-xml-read` | Optional (MAY) | `contribution-xml-supported` | 2 | 0 | 0 | 0 | 2 |
| `contribution-xml-write` | Optional (MAY) | `contribution-xml-write-refused` | 1 | 0 | 0 | 0 | 0 |

<details>
<summary>What these options decide</summary>

- **`contribution-xml-read`** (Canonical XML): Whether the service serves a CONTRIBUTION in canonical XML when a client asks for it with Accept application/xml, on a read and in the answer of a create.
- **`contribution-xml-write`** (Canonical XML): Whether the service processes a CONTRIBUTION sent as canonical XML on the CONTRIBUTION create. No published XSD declares an element or a type for the commit envelope (upstream report \#759), so the accepting arm has no document yet.

</details>

### Definitions

#### Templates

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `template-example-flat-read` | Recommended (SHOULD) | not selected |  | | | |  |
| `template-example-structured-read` | Recommended (SHOULD) | not selected |  | | | |  |
| `template-web-template` | Recommended (SHOULD) | `template-web-template-supported` | 2 | 0 | 0 | 0 | 3 |
| `template-example-xml-read` | Optional (MAY) | not selected |  | | | |  |
| `adl2-id-coded` | Optional (MAY) | `adl2-id-coded-supported` | 22 | 0 | 0 | 0 | 9 |
| `xml-namespace` | `@SpecDiverge` | `xml-namespace-v2` | 2 | 0 | 0 | 0 | 0 |

<details>
<summary>What these options decide</summary>

- **`template-example-flat-read`** (Simplified Formats and Web Template): Whether the service serves the example data instance of a stored ADL 1.4 or ADL 2 operational template in the Simplified Flat JSON format when a client asks for it with Accept. The release recommends the Simplified Formats, so a service that does not serve this one answers 406.
- **`template-example-structured-read`** (Simplified Formats and Web Template): Whether the service serves the example data instance of a stored ADL 1.4 or ADL 2 operational template in the Simplified Structured JSON format when a client asks for it with Accept. The release recommends the Simplified Formats, so a service that does not serve this one answers 406.
- **`template-web-template`** (Simplified Formats and Web Template): Whether the service serves an ADL 1.4 operational template in the Web Template format when a client asks for it with Accept, on the template read and as the representation of an upload. The release recommends the Simplified Formats, so a service that does not serve this one answers 406.
- **`template-example-xml-read`** (Canonical XML): Whether the service serves the example data instance of a stored ADL 1.4 or ADL 2 operational template in canonical XML when a client asks for it with Accept application/xml.
- **`adl2-id-coded`** (Behaviour the release leaves open): Whether the service accepts id-coded ADL 2 material: id-coded operational templates on upload, and compositions whose node ids are id-codes against them. The development text makes the at-code system the one an openEHR system must support ("The \*\*at-code coding system\*\* must be used for systems that need to be conformant to the \_openEHR Reference Model (RM)\_", ADL2 master02-overview.adoc §An Example) and requires id-coded support of no server, nor its refusal. The option exists under the development profile alone: the release shows no other ADL 2 coding, so a released run reads these documents as BASE. The unsupported arm has no document, since no sentence requires a refusal.
- **`xml-namespace`** (Canonical XML): Whether the service also accepts canonical XML request payloads in the TRIAL Release-2.0.0 lineage, namespace http://schemas.openehr.org/v2. The release requires conformance to "the published XSDs" and names no lineage, while ITS-XML marks Release-1.0.2 (namespace http://schemas.openehr.org/v1) STABLE and Release-2.0.0 TRIAL, and the operation examples are v1. Acceptance of v1 is therefore BASE, and this option asks only about v2. The xml-namespace-v1 arm is the service that accepts v1 alone and has no document, since no sentence requires a refusal of v2. The xml-namespace-v2 arm's documents are development-only, because they rest on the development AM 1.4 schemas. Upstream report [#759](https://github.com/Vernum-Projecten/Veredictum/issues/759): ITS-REST: the Simplified Formats and canonical XML chapters require what they leave undefined (open).

</details>

### Query

#### AQL and stored queries

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `aql-terminology` | Optional (MAY) | `aql-terminology-supported` | 1 | 0 | 0 | 0 | 0 |
| `query-ehr-scope` | Optional (MAY) | `query-ehr-scope-filters` | 6 | 0 | 0 | 0 | 0 |
| TRIAL text | BASE on TRIAL text | | 7 | 0 | 0 | 0 | 0 |

<details>
<summary>What these options decide</summary>

- **`aql-terminology`** (Behaviour the release leaves open): Whether the service resolves a TERMINOLOGY() call against an external terminology server. Which servers a service reaches is its own configuration, so a service that reaches none declares the other arm, which has no document.
- **`query-ehr-scope`** (Behaviour the release leaves open): Whether the service restricts a query to the EHR the ehr\_id query parameter or the openehr-ehr-id request header names. The release lets the backend use the scope for routing and optimisation, so a service that treats it as a hint declares the other arm, which has no document.
- **TRIAL text**: BASE cases whose cited text the release marks TRIAL. They are read with the options and never count in the BASE tally.

</details>

### Demographic

#### Demographic

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `demographic-contribution-xml-read` | Optional (MAY) | `demographic-contribution-xml-supported` | 2 | 0 | 0 | 0 | 2 |
| `demographic-contribution-xml-write` | Optional (MAY) | `demographic-contribution-xml-write-refused` | 1 | 0 | 0 | 0 | 0 |
| `party-xml-read` | Optional (MAY) | `party-xml-supported` | 15 | 0 | 0 | 0 | 15 |
| `party-xml-write` | Optional (MAY) | `party-xml-write-accepted` | 10 | 0 | 0 | 0 | 10 |
| `versioned-party-xml-read` | Optional (MAY) | `versioned-party-xml-supported` | 4 | 0 | 0 | 0 | 4 |

<details>
<summary>What these options decide</summary>

- **`demographic-contribution-xml-read`** (Canonical XML): Whether the service serves a CONTRIBUTION of the Demographic API in canonical XML when a client asks for it with Accept application/xml, on the read and as the answer of the commit.
- **`demographic-contribution-xml-write`** (Canonical XML): Whether the service processes a CONTRIBUTION sent as canonical XML on the commit of the Demographic API. No published XSD declares a document element or a type for the commit envelope (upstream report \#759), so the accepting arm has no document yet.
- **`party-xml-read`** (Canonical XML): Whether the service serves each of the five PARTY kinds of the Demographic API (PERSON, AGENT, GROUP, ORGANISATION and ROLE) in canonical XML when a client asks for it with Accept application/xml, on a read and as the answer of a create or update.
- **`party-xml-write`** (Canonical XML): Whether the service processes a PARTY sent as canonical XML on the create and update of each PARTY kind. The one published global element of a type a PARTY extends is \`items\` (LOCATABLE) in documents/Structure.xsd, and that schema does not include Demographic.xsd, where the PARTY types are defined, so no published document schema reaches the PARTY types (upstream report \#759). The accepting arm sends an \`items\` root typed with each PARTY kind in the 2.0.0 lineage's namespace, so its workflows rest on that report.
- **`versioned-party-xml-read`** (Canonical XML): Whether the service serves the VERSIONED\_PARTY family of the Demographic API (the VERSIONED\_PARTY, its versions and its revision history) in canonical XML when a client asks for it with Accept application/xml.

</details>

### Content validation

#### Content validation

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `adl2-id-coded` | Optional (MAY) | `adl2-id-coded-supported` | 85 | 0 | 0 | 0 | 0 |
| `terminology-binding-unresolvable` | Optional (MAY) | `terminology-binding-unresolvable-accepted` | 1 | 0 | 0 | 0 | 0 |
| `content-unmatched-member` | `@SpecDiverge` | `content-unmatched-member-refused` | 2 | 0 | 0 | 0 | 1 |

<details>
<summary>What these options decide</summary>

- **`adl2-id-coded`** (Behaviour the release leaves open): Whether the service accepts id-coded ADL 2 material: id-coded operational templates on upload, and compositions whose node ids are id-codes against them. The development text makes the at-code system the one an openEHR system must support ("The \*\*at-code coding system\*\* must be used for systems that need to be conformant to the \_openEHR Reference Model (RM)\_", ADL2 master02-overview.adoc §An Example) and requires id-coded support of no server, nor its refusal. The option exists under the development profile alone: the release shows no other ADL 2 coding, so a released run reads these documents as BASE. The unsupported arm has no document, since no sentence requires a refusal.
- **`terminology-binding-unresolvable`** (Behaviour the release leaves open): What the service does with a committed coded value whose archetype constraint binding it cannot resolve, because the terminology query server is unreachable or does not know the value set: refuse the commit, or accept it. Which terminology servers a service reaches is its own configuration. The accepted arm carries the accepted twin of the DV\_CODED\_TEXT external-term refusals; the refused arm has no document, since a refusal of a complete term proves no acceptance.
- **`content-unmatched-member`** (Behaviour the release leaves open): Whether the service refuses a committed member of a container attribute that matches none of the attribute's object constraints. The released AM states the alternative-matching rule for single-valued attributes only, so both postures stay open until upstream report \#307 is settled. Upstream report [#307](https://github.com/Vernum-Projecten/Veredictum/issues/307): AM never states whether a data node matching no constraint node is invalid (open).

</details>

### Simplified formats

#### Simplified formats

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `composition-flat-read` | Recommended (SHOULD) | `composition-flat-supported` | 3 | 1 | 0 | 0 | 0 |
| `composition-flat-write` | Recommended (SHOULD) | `composition-flat-write-accepted` | 108 | 1 | 0 | 0 | 0 |
| `composition-structured-read` | Recommended (SHOULD) | `composition-structured-supported` | 1 | 1 | 0 | 0 | 0 |
| `composition-structured-write` | Recommended (SHOULD) | `composition-structured-write-accepted` | 3 | 1 | 0 | 0 | 0 |
| `contribution-flat-read` | Recommended (SHOULD) | `contribution-flat-supported` | 2 | 0 | 0 | 0 | 3 |
| `contribution-flat-write` | Recommended (SHOULD) | `contribution-flat-write-accepted` | 1 | 0 | 0 | 0 | 2 |
| `contribution-structured-read` | Recommended (SHOULD) | `contribution-structured-supported` | 2 | 0 | 0 | 0 | 3 |
| `contribution-structured-write` | Recommended (SHOULD) | `contribution-structured-write-accepted` | 1 | 0 | 0 | 0 | 2 |
| `simplified-deprecated-read` | Optional (MAY) | `simplified-deprecated-unsupported` | 2 | 0 | 0 | 0 | 2 |
| `simplified-deprecated-write` | Optional (MAY) | `simplified-deprecated-write-refused` | 2 | 0 | 0 | 0 | 2 |
| `simplified-legacy-read` | Optional (MAY) | `simplified-legacy-unsupported` | 1 | 0 | 0 | 0 | 0 |
| `simplified-legacy-write` | Optional (MAY) | `simplified-legacy-write-refused` | 1 | 0 | 0 | 0 | 0 |
| `adl2-id-coded` | Optional (MAY) | `adl2-id-coded-supported` | 2 | 0 | 0 | 0 | 0 |

<details>
<summary>What these options decide</summary>

- **`composition-flat-read`** (Simplified Formats and Web Template): Whether the service serves a COMPOSITION in the Simplified Flat JSON format when a client asks for it with Accept. The release recommends the Simplified Formats, so a service that does not serve this one answers 406.
- **`composition-flat-write`** (Simplified Formats and Web Template): Whether the service processes a COMPOSITION sent in the Simplified Flat JSON format on the COMPOSITION create and update. The release recommends the Simplified Formats, so a service that does not process this one answers 415.
- **`composition-structured-read`** (Simplified Formats and Web Template): Whether the service serves a COMPOSITION in the Simplified Structured JSON format when a client asks for it with Accept. The release recommends the Simplified Formats, so a service that does not serve this one answers 406.
- **`composition-structured-write`** (Simplified Formats and Web Template): Whether the service processes a COMPOSITION sent in the Simplified Structured JSON format on the COMPOSITION create and update. The release recommends the Simplified Formats, so a service that does not process this one answers 415.
- **`contribution-flat-read`** (Simplified Formats and Web Template): Whether the service serves a CONTRIBUTION when a client asks for it with Accept application/openehr.wt.flat+json, on a read and in the answer of a create. The release recommends the Simplified Formats, so a service that does not serve this one answers 406.
- **`contribution-flat-write`** (Simplified Formats and Web Template): Whether the service processes a CONTRIBUTION sent with Content-Type application/openehr.wt.flat+json, whose canonical envelope carries its members' data in the Simplified Flat JSON format. The release recommends the Simplified Formats, so a service that does not process this one answers 415.
- **`contribution-structured-read`** (Simplified Formats and Web Template): Whether the service serves a CONTRIBUTION when a client asks for it with Accept application/openehr.wt.structured+json, on a read and in the answer of a create. The release recommends the Simplified Formats, so a service that does not serve this one answers 406.
- **`contribution-structured-write`** (Simplified Formats and Web Template): Whether the service processes a CONTRIBUTION sent with Content-Type application/openehr.wt.structured+json, whose canonical envelope carries its members' data in the Simplified Structured JSON format. The release recommends the Simplified Formats, so a service that does not process this one answers 415.
- **`simplified-deprecated-read`** (Simplified Formats and Web Template): Whether the service still serves a template example when a client asks for it with the deprecated media types application/openehr.wt.flat.schema+json and application/openehr.wt.structured.schema+json. A service that has dropped them answers 406.
- **`simplified-deprecated-write`** (Simplified Formats and Web Template): Whether the service still processes a COMPOSITION sent with the deprecated media types application/openehr.wt.flat.schema+json and application/openehr.wt.structured.schema+json. The release deprecates them in favour of their current equivalents, so a service may have dropped them and then answers 415.
- **`simplified-legacy-read`** (Simplified Formats and Web Template): Whether the service serves a template example when a client asks for it with the legacy ECISFLAT media type application/openehr.nc.flat+json. The release names the format and does not define it, so the serving arm has no document; a service that does not serve it answers 406.
- **`simplified-legacy-write`** (Simplified Formats and Web Template): Whether the service processes a COMPOSITION sent with the legacy ECISFLAT media type application/openehr.nc.flat+json. The release names the format and does not define it, so the accepting arm has no document; a service that does not process it answers 415.
- **`adl2-id-coded`** (Behaviour the release leaves open): Whether the service accepts id-coded ADL 2 material: id-coded operational templates on upload, and compositions whose node ids are id-codes against them. The development text makes the at-code system the one an openEHR system must support ("The \*\*at-code coding system\*\* must be used for systems that need to be conformant to the \_openEHR Reference Model (RM)\_", ADL2 master02-overview.adoc §An Example) and requires id-coded support of no server, nor its refusal. The option exists under the development profile alone: the release shows no other ADL 2 coding, so a released run reads these documents as BASE. The unsupported arm has no document, since no sentence requires a refusal.

</details>

Rows to look at (open one for its explanation):

<details>
<summary><b>Failed</b>: <code>flat_read/get_composition-flat-leaf_keys</code> row 0, option composition-flat-read</summary>

| | |
| --- | --- |
| **Step** | `read` |
| **What was checked** | Retrieve the COMPOSITION by its version\_uid in the Flat format. |
| **Expected** | $response.body\#/vitals\~1body\_temperature:0\~1any\_event:0\~1temperature\|unit matches /^Cel$/ |
| **Received** | $response.body\#/vitals\~1body\_temperature:0\~1any\_event:0\~1temperature\|unit is absent |
| **Exchange** | `GET http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/4a5876c8-53d9-4a14-9f5f-6790d16faaf7/composition/01a2c007-50b1-7206-a717-2f2f0f4b58b1%3A%3Alocalhost%3A%3A1` answered 200, recording entry 9359 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"4a5876c8-53d9-4a14-9f5f-6790d16faaf7"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/docs/simplified\_formats/master04-basic\_concepts.adoc, Flat format](https://github.com/openEHR/specifications-ITS-REST/blob/9d25ea783f790512e05f908ef743626b4f7e8d2c/docs/simplified_formats/master04-basic_concepts.adoc)

> Attribute suffixes MUST be separated by pipe (\`\|\`)

</details>

<details>
<summary><b>Failed</b>: <code>flat_read/get_composition-flat-leaf_keys</code> row 0, option composition-flat-write</summary>

| | |
| --- | --- |
| **Step** | `read` |
| **What was checked** | Retrieve the COMPOSITION by its version\_uid in the Flat format. |
| **Expected** | $response.body\#/vitals\~1body\_temperature:0\~1any\_event:0\~1temperature\|unit matches /^Cel$/ |
| **Received** | $response.body\#/vitals\~1body\_temperature:0\~1any\_event:0\~1temperature\|unit is absent |
| **Exchange** | `GET http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/4a5876c8-53d9-4a14-9f5f-6790d16faaf7/composition/01a2c007-50b1-7206-a717-2f2f0f4b58b1%3A%3Alocalhost%3A%3A1` answered 200, recording entry 9359 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"4a5876c8-53d9-4a14-9f5f-6790d16faaf7"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/docs/simplified\_formats/master04-basic\_concepts.adoc, Flat format](https://github.com/openEHR/specifications-ITS-REST/blob/9d25ea783f790512e05f908ef743626b4f7e8d2c/docs/simplified_formats/master04-basic_concepts.adoc)

> Attribute suffixes MUST be separated by pipe (\`\|\`)

</details>

<details>
<summary><b>Failed</b>: <code>structured_read/get_composition-structured-nested_arrays</code> row 0, option composition-structured-read</summary>

| | |
| --- | --- |
| **Step** | `read` |
| **What was checked** | Retrieve the COMPOSITION by its version\_uid in the Structured format. |
| **Expected** | $response.body selects at least one node by $.vitals.body\_temperature\[\*\].any\_event\[\*\].temperature\[?@\['\|unit'\] == 'Cel'\] |
| **Received** | $.vitals.body\_temperature\[\*\].any\_event\[\*\].temperature\[?@\['\|unit'\] == 'Cel'\] selects no node of $response.body |
| **Exchange** | `GET http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/e615e354-2da8-4f6c-8333-9beba5912d64/composition/01a2c007-52e5-70f2-9cc5-7600f3a24584%3A%3Alocalhost%3A%3A1` answered 200, recording entry 9496 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"e615e354-2da8-4f6c-8333-9beba5912d64"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/docs/simplified\_formats/master04-basic\_concepts.adoc, Structured format](https://github.com/openEHR/specifications-ITS-REST/blob/9d25ea783f790512e05f908ef743626b4f7e8d2c/docs/simplified_formats/master04-basic_concepts.adoc)

> Attribute suffixes MUST use pipe prefix

</details>

<details>
<summary><b>Failed</b>: <code>structured_read/get_composition-structured-nested_arrays</code> row 0, option composition-structured-write</summary>

| | |
| --- | --- |
| **Step** | `read` |
| **What was checked** | Retrieve the COMPOSITION by its version\_uid in the Structured format. |
| **Expected** | $response.body selects at least one node by $.vitals.body\_temperature\[\*\].any\_event\[\*\].temperature\[?@\['\|unit'\] == 'Cel'\] |
| **Received** | $.vitals.body\_temperature\[\*\].any\_event\[\*\].temperature\[?@\['\|unit'\] == 'Cel'\] selects no node of $response.body |
| **Exchange** | `GET http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/e615e354-2da8-4f6c-8333-9beba5912d64/composition/01a2c007-52e5-70f2-9cc5-7600f3a24584%3A%3Alocalhost%3A%3A1` answered 200, recording entry 9496 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"e615e354-2da8-4f6c-8333-9beba5912d64"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/docs/simplified\_formats/master04-basic\_concepts.adoc, Structured format](https://github.com/openEHR/specifications-ITS-REST/blob/9d25ea783f790512e05f908ef743626b4f7e8d2c/docs/simplified_formats/master04-basic_concepts.adoc)

> Attribute suffixes MUST use pipe prefix

</details>

### Admin

#### Admin

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `admin-ehr-delete-all` | Optional (MAY) | `admin-delete-all-enabled` | 7 | 0 | 0 | 0 | 3 |
| `admin-ehr-delete-processing` | Optional (MAY) | `admin-delete-synchronous` | 11 | 0 | 0 | 0 | 3 |

<details>
<summary>What these options decide</summary>

- **`admin-ehr-delete-all`** (Behaviour the release leaves open): Whether the service serves the bulk EHR delete of the Admin API or has it disabled and answers 405.
- **`admin-ehr-delete-processing`** (Behaviour the release leaves open): Whether the service processes an EHR delete of the Admin API synchronously, answering 204 once the EHR is physically deleted, or asynchronously, answering 202 once the delete is accepted. The Admin API is in the DEVELOPMENT state in Release-1.1.0; a service that does not serve it selects neither arm.

</details>

### Security and privacy

#### Security

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `authentication` | Recommended (SHOULD) | `authentication-required` | 5 | 0 | 0 | 0 | 1 |
| `version-signing` | Optional (MAY) | `version-signed` | 4 | 0 | 0 | 0 | 0 |

<details>
<summary>What these options decide</summary>

- **`authentication`** (Behaviour the release leaves open): Whether the service requires authentication. The release recommends an HTTP authentication framework and mandates no scheme, so a service that requires none has no refusal to test.
- **`version-signing`** (Behaviour the release leaves open): Whether the service makes a digital signature of each VERSION at committal and stores it in ORIGINAL\_VERSION.signature. RM common makes the signature optional and leaves its serialisation to be determined, so the signing arm judges the presence of the signature only, and a service that signs nothing has no document.

</details>

### Options no document tests yet

| Option | Kind | Selected arm | Passed | Failed | Warning | Errored | Skipped |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `aql-nonnumeric-aggregate` | `@SpecDiverge` | `aql-nonnumeric-aggregate-refused`, nothing to run | 0 | 0 | 0 | 0 | 0 |
| `aql-undefined-containment` | `@SpecDiverge` | `aql-undefined-containment-refused`, nothing to run | 0 | 0 | 0 | 0 | 0 |

<details>
<summary>What these options decide</summary>

- **`aql-nonnumeric-aggregate`** (Behaviour the release leaves open): Whether the service refuses a SUM or AVG over an input type outside the function's declared types, or executes it. AQL names the types and assigns no outcome to another, so both arms are open until upstream report \#229 is settled, and neither arm has a document yet. Upstream report [#229](https://github.com/Vernum-Projecten/Veredictum/issues/229): AQL leaves SUM and AVG over an input type outside their declared set unassigned (closed, standing record).
- **`aql-undefined-containment`** (Behaviour the release leaves open): Whether the service refuses a query whose CONTAINS names a pair of classes the RM defines no containment for, or executes it to an empty result. AQL assigns neither, so both arms are open until upstream report \#161 is settled, and neither arm has a document yet. Upstream report [#161](https://github.com/Vernum-Projecten/Veredictum/issues/161): AQL never assigns a behaviour to a containment pair the RM defines no relationship for (confirmed).

</details>

## Warning rows

Each is a SHOULD the server did not follow. None counts against the server.

| Row | Step | SHOULD cited |
| --- | --- | --- |
| `directory_create_refused/create_directory-folders_empty row 0` | `create` | specs/openehr/ITS-REST/specifications/docs/overview/Resources.md, JSON Format |

## Skipped rows

A skipped row was not run, for the reason given. It never counts for or against the server.

| Reason | Citation | Rows |
| --- | --- | ---: |
| cited-text-absent | specs/openehr/AM/docs/Identification/master07-referencing.adoc, Reconstitutability | 3 |
| cited-text-absent | specs/openehr/RM/docs/demographic/master02-demographic\_package.adoc, Party Relationships | 1 |
| contested-in-development | specs/openehr/RM/docs/common/master06-change\_control\_package.adoc, Logical Deletion | 2 |
| option-not-selected | specs/openehr/AM/docs/ADL1.4/master05-cadl.adoc, Single-valued Attributes | 1 |
| option-not-selected | specs/openehr/ITS-REST/specifications/docs/overview/Requests\_and\_responses.md, Authentication and authorization | 1 |
| option-not-selected | specs/openehr/ITS-REST/specifications/docs/overview/Resources.md, Data representation | 80 |
| option-not-selected | specs/openehr/ITS-REST/specifications/docs/overview/Resources.md, Simplified Formats | 14 |
| option-not-selected | specs/openehr/ITS-REST/specifications/docs/overview/Resources.md, XML Format | 16 |
| option-not-selected | specs/openehr/ITS-REST/specifications/operations/admin\_ehr\_delete.yaml, description | 3 |
| option-not-selected | specs/openehr/ITS-REST/specifications/operations/admin\_ehr\_delete\_all.yaml, description | 1 |

<details>
<summary>Every skipped row (122)</summary>

| Row | Reason |
| --- | --- |
| `admin_ehr_delete_all_async/delete_all-accepted row 0` | option-not-selected |
| `admin_ehr_delete_all_disabled/delete_all-disabled row 0` | option-not-selected |
| `admin_ehr_delete_async/delete_ehr-accepted row 0` | option-not-selected |
| `composition_delete/delete_composition-lifecycle_deleted row 0` | contested-in-development |
| `composition_read_flat_not_acceptable/get_composition-flat_not_acceptable row 0` | option-not-selected |
| `composition_read_flat_not_acceptable/get_composition-latest-flat_not_acceptable row 0` | option-not-selected |
| `composition_read_flat_not_acceptable/get_composition-at_time-flat_not_acceptable row 0` | option-not-selected |
| `composition_read_flat_not_acceptable/get_composition-flat_warning row 0` | option-not-selected |
| `composition_read_structured_not_acceptable/get_composition-structured_not_acceptable row 0` | option-not-selected |
| `composition_read_structured_not_acceptable/get_composition-latest-structured_not_acceptable row 0` | option-not-selected |
| `composition_read_structured_not_acceptable/get_composition-at_time-structured_not_acceptable row 0` | option-not-selected |
| `composition_read_structured_not_acceptable/get_composition-structured_warning row 0` | option-not-selected |
| `composition_read_xml_not_acceptable/get_composition-xml_not_acceptable row 0` | option-not-selected |
| `composition_read_xml_not_acceptable/get_composition-latest-xml_not_acceptable row 0` | option-not-selected |
| `composition_read_xml_not_acceptable/get_composition-at_time-xml_not_acceptable row 0` | option-not-selected |
| `composition_update_xml_write_refused/update_composition-xml_unsupported_media row 0` | option-not-selected |
| `composition_versioned/get_versioned_composition_version-by_id-deleted row 0` | contested-in-development |
| `composition_versioned_read_xml_not_acceptable/get_versioned_composition-xml_not_acceptable row 0` | option-not-selected |
| `composition_versioned_read_xml_not_acceptable/get_versioned_composition_version-xml_not_acceptable row 0` | option-not-selected |
| `composition_versioned_read_xml_not_acceptable/get_versioned_composition_version-by_id-xml_not_acceptable row 0` | option-not-selected |
| `composition_versioned_read_xml_not_acceptable/get_versioned_composition-revision_history-xml_not_acceptable row 0` | option-not-selected |
| `composition_write_flat_not_acceptable/create_composition-accept_flat row 0` | option-not-selected |
| `composition_write_flat_not_acceptable/update_composition-accept_flat row 0` | option-not-selected |
| `composition_write_flat_unsupported/create_composition-flat_unsupported_media row 0` | option-not-selected |
| `composition_write_flat_unsupported/update_composition-flat_unsupported_media row 0` | option-not-selected |
| `composition_write_flat_unsupported/create_composition-flat_warning row 0` | option-not-selected |
| `composition_write_structured_not_acceptable/create_composition-accept_structured row 0` | option-not-selected |
| `composition_write_structured_not_acceptable/update_composition-accept_structured row 0` | option-not-selected |
| `composition_write_structured_unsupported/create_composition-structured_unsupported_media row 0` | option-not-selected |
| `composition_write_structured_unsupported/update_composition-structured_unsupported_media row 0` | option-not-selected |
| `composition_write_structured_unsupported/create_composition-structured_warning row 0` | option-not-selected |
| `composition_write_xml_not_acceptable/create_composition-accept_xml row 0` | option-not-selected |
| `composition_write_xml_not_acceptable/update_composition-accept_xml row 0` | option-not-selected |
| `composition_xml_write_refused/create_composition-xml_unsupported_media row 0` | option-not-selected |
| `content_item_unmatched_accepted/item-unmatched_member_accepted-accepted row 0` | option-not-selected |
| `contribution_read_xml_not_acceptable/get_contribution-xml_not_acceptable row 0` | option-not-selected |
| `contribution_write_xml_not_acceptable/commit_contribution-accept_xml row 0` | option-not-selected |
| `template_adl14_web_template_not_acceptable/upload_template-web_template_not_acceptable row 0` | option-not-selected |
| `template_adl14_web_template_not_acceptable/get_template-web_template_not_acceptable row 0` | option-not-selected |
| `template_adl14_web_template_not_acceptable/get_template-web_template_warning row 0` | option-not-selected |
| `template_adl2/get_template_adl2_example row 0` | cited-text-absent |
| `template_adl2/get_template_adl2_example-invalid_type row 0` | cited-text-absent |
| `template_adl2/get_template_adl2_example-invalid_detail_level row 0` | cited-text-absent |
| `template_example_flat/get_template_adl14_example-flat row 0` | option-not-selected |
| `template_example_flat_adl2/get_template_adl2_example-flat row 0` | option-not-selected |
| `template_example_flat_not_acceptable/get_template_adl14_example-flat_not_acceptable row 0` | option-not-selected |
| `template_example_flat_not_acceptable_adl2/get_template_adl2_example-flat_not_acceptable row 0` | option-not-selected |
| `template_example_structured/get_template_adl14_example-structured row 0` | option-not-selected |
| `template_example_structured_adl2/get_template_adl2_example-structured row 0` | option-not-selected |
| `template_example_structured_not_acceptable/get_template_adl14_example-structured_not_acceptable row 0` | option-not-selected |
| `template_example_structured_not_acceptable_adl2/get_template_adl2_example-structured_not_acceptable row 0` | option-not-selected |
| `template_example_xml/get_template_adl14_example-xml row 0` | option-not-selected |
| `template_example_xml_adl2/get_template_adl2_example-xml row 0` | option-not-selected |
| `template_example_xml_not_acceptable/get_template_adl14_example-xml_not_acceptable row 0` | option-not-selected |
| `template_example_xml_not_acceptable_adl2/get_template_adl2_example-xml_not_acceptable row 0` | option-not-selected |
| `demographic_contribution_read_xml_not_acceptable/commit_demographic_contribution-accept_xml row 0` | option-not-selected |
| `demographic_contribution_read_xml_not_acceptable/get_demographic_contribution-accept_xml row 0` | option-not-selected |
| `party_read_xml_not_acceptable/get_person-xml_not_acceptable row 0` | option-not-selected |
| `party_read_xml_not_acceptable/get_agent-xml_not_acceptable row 0` | option-not-selected |
| `party_read_xml_not_acceptable/get_group-xml_not_acceptable row 0` | option-not-selected |
| `party_read_xml_not_acceptable/get_organisation-xml_not_acceptable row 0` | option-not-selected |
| `party_read_xml_not_acceptable/get_role-xml_not_acceptable row 0` | option-not-selected |
| `party_write_xml_not_acceptable/create_person-accept_xml row 0` | option-not-selected |
| `party_write_xml_not_acceptable/update_person-accept_xml row 0` | option-not-selected |
| `party_write_xml_not_acceptable/create_agent-accept_xml row 0` | option-not-selected |
| `party_write_xml_not_acceptable/update_agent-accept_xml row 0` | option-not-selected |
| `party_write_xml_not_acceptable/create_group-accept_xml row 0` | option-not-selected |
| `party_write_xml_not_acceptable/update_group-accept_xml row 0` | option-not-selected |
| `party_write_xml_not_acceptable/create_organisation-accept_xml row 0` | option-not-selected |
| `party_write_xml_not_acceptable/update_organisation-accept_xml row 0` | option-not-selected |
| `party_write_xml_not_acceptable/create_role-accept_xml row 0` | option-not-selected |
| `party_write_xml_not_acceptable/update_role-accept_xml row 0` | option-not-selected |
| `party_xml_create_refused/create_person-xml_refused row 0` | option-not-selected |
| `party_xml_create_refused/create_agent-xml_refused row 0` | option-not-selected |
| `party_xml_create_refused/create_group-xml_refused row 0` | option-not-selected |
| `party_xml_create_refused/create_organisation-xml_refused row 0` | option-not-selected |
| `party_xml_write_refused/update_person-xml_refused row 0` | option-not-selected |
| `party_xml_write_refused/update_agent-xml_refused row 0` | option-not-selected |
| `party_xml_write_refused/update_group-xml_refused row 0` | option-not-selected |
| `party_xml_write_refused/update_organisation-xml_refused row 0` | option-not-selected |
| `party_xml_write_refused/create_role-xml_refused row 0` | option-not-selected |
| `party_xml_write_refused/update_role-xml_refused row 0` | option-not-selected |
| `person/update_person-relationship_target_reverse row 0` | cited-text-absent |
| `versioned_party_read_xml_not_acceptable/get_versioned_party-xml_not_acceptable row 0` | option-not-selected |
| `versioned_party_read_xml_not_acceptable/get_versioned_party_version-xml_not_acceptable row 0` | option-not-selected |
| `versioned_party_read_xml_not_acceptable/get_versioned_party_version_by_id-xml_not_acceptable row 0` | option-not-selected |
| `versioned_party_read_xml_not_acceptable/get_versioned_party_revision_history-xml_not_acceptable row 0` | option-not-selected |
| `directory_read_xml_not_acceptable/get_directory-xml_not_acceptable row 0` | option-not-selected |
| `directory_read_xml_not_acceptable/get_directory_version-xml_not_acceptable row 0` | option-not-selected |
| `directory_write_xml_not_acceptable/create_directory-accept_xml row 0` | option-not-selected |
| `directory_write_xml_not_acceptable/update_directory-accept_xml row 0` | option-not-selected |
| `directory_xml_write_refused/create_directory-xml_refused row 0` | option-not-selected |
| `directory_xml_write_refused/update_directory-xml_refused row 0` | option-not-selected |
| `ehr_xml_not_acceptable/get_ehr-xml_not_acceptable row 0` | option-not-selected |
| `ehr_xml_not_acceptable/create_ehr-xml_not_acceptable row 0` | option-not-selected |
| `ehr_xml_not_acceptable/create_ehr-xml_not_acceptable-with_id row 0` | option-not-selected |
| `ehr_xml_not_acceptable_json_setup/get_ehr-by_subject-xml_not_acceptable row 0` | option-not-selected |
| `ehr_xml_write_refused/create_ehr-xml_unsupported_media row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable/get_ehr_status-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable/get_versioned_ehr_status-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable/get_versioned_ehr_status_version-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable/get_versioned_ehr_status-revision_history-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable_json_setup/get_ehr_status-by_version_id-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable_json_setup/get_versioned_ehr_status_version-by_id-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable_json_setup/update-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_write_refused/update-xml_unsupported_media row 0` | option-not-selected |
| `authentication_not_required/ehr_create-invalid_credentials_warning row 0` | option-not-selected |
| `contribution_read_flat_not_acceptable/get_contribution-flat_not_acceptable row 0` | option-not-selected |
| `contribution_read_flat_not_acceptable/get_contribution-flat_warning row 0` | option-not-selected |
| `contribution_read_structured_not_acceptable/get_contribution-structured_not_acceptable row 0` | option-not-selected |
| `contribution_read_structured_not_acceptable/get_contribution-structured_warning row 0` | option-not-selected |
| `contribution_write_flat_not_acceptable/commit_contribution-accept_flat row 0` | option-not-selected |
| `contribution_write_flat_unsupported/commit_contribution-flat_unsupported_media row 0` | option-not-selected |
| `contribution_write_flat_unsupported/commit_contribution-flat_warning row 0` | option-not-selected |
| `contribution_write_structured_not_acceptable/commit_contribution-accept_structured row 0` | option-not-selected |
| `contribution_write_structured_unsupported/commit_contribution-structured_unsupported_media row 0` | option-not-selected |
| `contribution_write_structured_unsupported/commit_contribution-structured_warning row 0` | option-not-selected |
| `deprecated_example/get_template_example-flat_deprecated_media row 0` | option-not-selected |
| `deprecated_example/get_template_example-structured_deprecated_media row 0` | option-not-selected |
| `deprecated_write/create_composition-flat_deprecated_media row 0` | option-not-selected |
| `deprecated_write/create_composition-structured_deprecated_media row 0` | option-not-selected |
| `admin_ehr_delete_all_unfiltered_async/delete_all-unfiltered_accepted row 0` | option-not-selected |

</details>

---

Spec divergence: 156 case(s) rest on released text that is unclear or contradictory, and are tagged @SpecDiverge. Until the specification resolves it, Veredictum judges them as the linked upstream reports describe: [#240](https://github.com/Vernum-Projecten/Veredictum/issues/240), [#307](https://github.com/Vernum-Projecten/Veredictum/issues/307), [#352](https://github.com/Vernum-Projecten/Veredictum/issues/352), [#353](https://github.com/Vernum-Projecten/Veredictum/issues/353), [#673](https://github.com/Vernum-Projecten/Veredictum/issues/673), [#721](https://github.com/Vernum-Projecten/Veredictum/issues/721), [#724](https://github.com/Vernum-Projecten/Veredictum/issues/724), [#735](https://github.com/Vernum-Projecten/Veredictum/issues/735), [#750](https://github.com/Vernum-Projecten/Veredictum/issues/750), [#752](https://github.com/Vernum-Projecten/Veredictum/issues/752), [#758](https://github.com/Vernum-Projecten/Veredictum/issues/758), [#759](https://github.com/Vernum-Projecten/Veredictum/issues/759), [#771](https://github.com/Vernum-Projecten/Veredictum/issues/771), [#939](https://github.com/Vernum-Projecten/Veredictum/issues/939), [#945](https://github.com/Vernum-Projecten/Veredictum/issues/945), [#946](https://github.com/Vernum-Projecten/Veredictum/issues/946), [#984](https://github.com/Vernum-Projecten/Veredictum/issues/984), [#1053](https://github.com/Vernum-Projecten/Veredictum/issues/1053).
