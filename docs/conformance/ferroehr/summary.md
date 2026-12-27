# Veredictum results

| | |
| --- | --- |
| **Server** | http://127.0.0.1:8080/ferroehr/rest/openehr/v1 |
| **Instrument** | veredictum 0.4.1, pre-approval: not yet approved by the openEHR SEC |
| **Document** | `catalogue` |

## Summary

| Part | Passed | Failed | Warning | Errored | Skipped | Total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| BASE | 2614 | 4 | 0 | 1 | 81 | 2700 |
| OPTIONS | 254 | 2 | 0 | 0 | 118 | 374 |
| **Every row** | **2868** | **6** | **0** | **1** | **199** | **3074** |

> [!NOTE]
> A **failed** row counts against the server. A **warning** row is a SHOULD the server did not follow, and it never counts against the server. An **errored** row is inconclusive when its record names the instrument, which could not judge it, and counts against the server when its record names the server or no one. A **skipped** row was not run.

## BASE

What every claimant of a capability must do. A case no option arm names is BASE.

### EHR

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| EHR | 74 | 1 | 0 | 0 | 0 |
| EHR\_STATUS | 57 | 0 | 0 | 0 | 3 |
| COMPOSITION | 155 | 1 | 0 | 0 | 14 |
| DIRECTORY | 75 | 0 | 0 | 0 | 0 |
| CONTRIBUTION | 61 | 2 | 0 | 1 | 2 |
| Item tags | 71 | 0 | 0 | 0 | 7 |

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
| **Exchange** | `POST http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr` answered 403, recording entry 6937 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |

**Why it is required:** [specs/openehr/ITS-REST/specifications/responses/201\_EHR.yaml, description](https://github.com/openEHR/specifications-ITS-REST/blob/24058992d5fa96e8dfbd855d9c133f328387fc09/specifications/responses/201_EHR.yaml)

> \`201 Created\` is returned when the EHR has been successfully created,

</details>

#### EHR\_STATUS

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Read | 14 | 0 | 0 | 0 | 0 |
| Update | 21 | 0 | 0 | 0 | 3 |
| Versioning and history | 18 | 0 | 0 | 0 | 0 |
| Flags | 4 | 0 | 0 | 0 | 0 |

#### COMPOSITION

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Create | 27 | 0 | 0 | 0 | 0 |
| Read | 21 | 0 | 0 | 0 | 0 |
| Update | 25 | 0 | 0 | 0 | 7 |
| Delete | 18 | 1 | 0 | 0 | 0 |
| Committal headers | 0 | 0 | 0 | 0 | 6 |
| Versioning and history | 20 | 0 | 0 | 0 | 0 |
| Refusals | 44 | 0 | 0 | 0 | 1 |

Rows to look at (open one for its explanation):

<details>
<summary><b>Failed</b>: <code>composition_delete/delete_composition-audit_details</code> row 0, BASE, Delete</summary>

| | |
| --- | --- |
| **Step** | `delete` |
| **What was checked** | Delete the COMPOSITION with a description in openehr-audit-details. |
| **Expected** | status 204 |
| **Received** | status 403 |
| **Exchange** | `DELETE http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/78c08bfa-2b6f-429e-8a24-0b5335449add/composition/01a2b96b-9919-70f8-aff7-d97c532381ef%3A%3Alocalhost%3A%3A1` answered 403, recording entry 282 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"78c08bfa-2b6f-429e-8a24-0b5335449add"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/specifications/responses/204\_version\_deleted.yaml, description](https://github.com/openEHR/specifications-ITS-REST/blob/24058992d5fa96e8dfbd855d9c133f328387fc09/specifications/responses/204_version_deleted.yaml)

> \`204 No Content\` is returned for a successful delete operation.

</details>

#### DIRECTORY

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Create | 12 | 0 | 0 | 0 | 0 |
| Read | 24 | 0 | 0 | 0 | 0 |
| Update | 18 | 0 | 0 | 0 | 0 |
| Delete | 8 | 0 | 0 | 0 | 0 |
| Refusals | 13 | 0 | 0 | 0 | 0 |

#### CONTRIBUTION

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Create | 27 | 2 | 0 | 0 | 2 |
| Read | 11 | 0 | 0 | 0 | 0 |
| Refusals | 23 | 0 | 0 | 1 | 0 |

Rows to look at (open one for its explanation):

<details>
<summary><b>Failed</b>: <code>contribution_create/commit_contribution-two_persistent_compositions</code> row 0, BASE, Create</summary>

| | |
| --- | --- |
| **Step** | `commit` |
| **What was checked** | Commit one CONTRIBUTION whose two members each create a persistent COMPOSITION. |
| **Expected** | status 201 |
| **Received** | status 409 |
| **Exchange** | `POST http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/fd590827-54c9-4de0-9a6e-f9a1616c190c/contribution` answered 409, recording entry 5443 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"fd590827-54c9-4de0-9a6e-f9a1616c190c"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/specifications/responses/201\_CONTRIBUTION.yaml, description](https://github.com/openEHR/specifications-ITS-REST/blob/24058992d5fa96e8dfbd855d9c133f328387fc09/specifications/responses/201_CONTRIBUTION.yaml)

> \`201 Created\` is returned when the CONTRIBUTION is successfully created.

</details>

<details>
<summary><b>Failed</b>: <code>contribution_create/commit_contribution-committer_related</code> row 0, BASE, Create</summary>

| | |
| --- | --- |
| **Step** | `commit` |
| **What was checked** | Commit a CONTRIBUTION whose member committer is a PARTY\_RELATED, and keep its version\_uid. |
| **Expected** | status 201 |
| **Received** | status 403 |
| **Exchange** | `POST http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/2540cfb8-3f8b-4d36-afba-abc835cca23d/contribution` answered 403, recording entry 5460 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"2540cfb8-3f8b-4d36-afba-abc835cca23d"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/specifications/responses/201\_CONTRIBUTION.yaml, description](https://github.com/openEHR/specifications-ITS-REST/blob/24058992d5fa96e8dfbd855d9c133f328387fc09/specifications/responses/201_CONTRIBUTION.yaml)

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
| **Inputs** | `ehr_id` = `"50826605-be28-402a-af20-f4724ddfbe01"` (generated) |

**Why it is required:** no citation resolved.

</details>

#### Item tags

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| EHR tags | 10 | 0 | 0 | 0 | 0 |
| EHR\_STATUS tags | 22 | 0 | 0 | 0 | 0 |
| COMPOSITION tags | 39 | 0 | 0 | 0 | 7 |

### Definitions

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Templates | 61 | 0 | 0 | 0 | 6 |

#### Templates

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| ADL 1.4 templates | 31 | 0 | 0 | 0 | 0 |
| ADL 2 templates | 30 | 0 | 0 | 0 | 6 |

### Query

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| AQL and stored queries | 192 | 0 | 0 | 0 | 7 |

#### AQL and stored queries

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ad-hoc AQL execution | 12 | 0 | 0 | 0 | 0 |
| AQL semantics | 82 | 0 | 0 | 0 | 7 |
| AQL conformance corpus | 51 | 0 | 0 | 0 | 0 |
| Stored queries | 25 | 0 | 0 | 0 | 0 |
| Refusals | 22 | 0 | 0 | 0 | 0 |

### Demographic

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Demographic | 310 | 0 | 0 | 0 | 40 |

#### Demographic

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Parties | 141 | 0 | 0 | 0 | 40 |
| Versioned party | 12 | 0 | 0 | 0 | 0 |
| Demographic CONTRIBUTION | 13 | 0 | 0 | 0 | 0 |
| Item tags | 83 | 0 | 0 | 0 | 0 |
| Refusals | 61 | 0 | 0 | 0 | 0 |

### Content validation

| Band | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Content validation | 1548 | 0 | 0 | 0 | 2 |

#### Content validation

| Section | Passed | Failed | Warning | Errored | Skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Structure and cardinality (ADL 1.4) | 367 | 0 | 0 | 0 | 0 |
| Structure and cardinality (ADL 2) | 2 | 0 | 0 | 0 | 2 |
| Data types (ADL 1.4) | 822 | 0 | 0 | 0 | 0 |
| Data types (ADL 2) | 58 | 0 | 0 | 0 | 0 |
| Interval data types (ADL 1.4) | 274 | 0 | 0 | 0 | 0 |
| Interval data types (ADL 2) | 25 | 0 | 0 | 0 | 0 |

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
| `xml-namespace` | `@SpecDiverge` | `xml-namespace-v2` | 0 | 0 | 0 | 0 | 2 |

<details>
<summary>What these options decide</summary>

- **`template-example-flat-read`** (Simplified Formats and Web Template): Whether the service serves the example data instance of a stored ADL 1.4 or ADL 2 operational template in the Simplified Flat JSON format when a client asks for it with Accept. The release recommends the Simplified Formats, so a service that does not serve this one answers 406.
- **`template-example-structured-read`** (Simplified Formats and Web Template): Whether the service serves the example data instance of a stored ADL 1.4 or ADL 2 operational template in the Simplified Structured JSON format when a client asks for it with Accept. The release recommends the Simplified Formats, so a service that does not serve this one answers 406.
- **`template-web-template`** (Simplified Formats and Web Template): Whether the service serves an ADL 1.4 operational template in the Web Template format when a client asks for it with Accept, on the template read and as the representation of an upload. The release recommends the Simplified Formats, so a service that does not serve this one answers 406.
- **`template-example-xml-read`** (Canonical XML): Whether the service serves the example data instance of a stored ADL 1.4 or ADL 2 operational template in canonical XML when a client asks for it with Accept application/xml.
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
| `terminology-binding-unresolvable` | Optional (MAY) | `terminology-binding-unresolvable-accepted` | 1 | 0 | 0 | 0 | 0 |
| `content-unmatched-member` | `@SpecDiverge` | `content-unmatched-member-refused` | 2 | 0 | 0 | 0 | 1 |

<details>
<summary>What these options decide</summary>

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
| **Exchange** | `GET http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/38ff09d9-6520-4697-b11f-c10d1f92db08/composition/01a2b96c-1a93-7720-86af-c0d2defd6057%3A%3Alocalhost%3A%3A1` answered 200, recording entry 9091 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"38ff09d9-6520-4697-b11f-c10d1f92db08"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/docs/simplified\_formats/master04-basic\_concepts.adoc, Flat format](https://github.com/openEHR/specifications-ITS-REST/blob/24058992d5fa96e8dfbd855d9c133f328387fc09/docs/simplified_formats/master04-basic_concepts.adoc)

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
| **Exchange** | `GET http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/38ff09d9-6520-4697-b11f-c10d1f92db08/composition/01a2b96c-1a93-7720-86af-c0d2defd6057%3A%3Alocalhost%3A%3A1` answered 200, recording entry 9091 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"38ff09d9-6520-4697-b11f-c10d1f92db08"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/docs/simplified\_formats/master04-basic\_concepts.adoc, Flat format](https://github.com/openEHR/specifications-ITS-REST/blob/24058992d5fa96e8dfbd855d9c133f328387fc09/docs/simplified_formats/master04-basic_concepts.adoc)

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
| **Exchange** | `GET http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/b9f67912-50c9-492b-8009-917b42c0e940/composition/01a2b96c-1c55-7062-8252-34c7abf33994%3A%3Alocalhost%3A%3A1` answered 200, recording entry 9228 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"b9f67912-50c9-492b-8009-917b42c0e940"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/docs/simplified\_formats/master04-basic\_concepts.adoc, Structured format](https://github.com/openEHR/specifications-ITS-REST/blob/24058992d5fa96e8dfbd855d9c133f328387fc09/docs/simplified_formats/master04-basic_concepts.adoc)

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
| **Exchange** | `GET http://127.0.0.1:8080/ferroehr/rest/openehr/v1/ehr/b9f67912-50c9-492b-8009-917b42c0e940/composition/01a2b96c-1c55-7062-8252-34c7abf33994%3A%3Alocalhost%3A%3A1` answered 200, recording entry 9228 |
| **Whose problem** | The server. A failed row counts against the claimed capability. |
| **Inputs** | `ehr_id` = `"b9f67912-50c9-492b-8009-917b42c0e940"` (generated) |

**Why it is required:** [specs/openehr/ITS-REST/docs/simplified\_formats/master04-basic\_concepts.adoc, Structured format](https://github.com/openEHR/specifications-ITS-REST/blob/24058992d5fa96e8dfbd855d9c133f328387fc09/docs/simplified_formats/master04-basic_concepts.adoc)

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

## Skipped rows

A skipped row was not run, for the reason given. It never counts for or against the server.

| Reason | Citation | Rows |
| --- | --- | ---: |
| development-only | specs/openehr-development/specifications-AM/docs/UML/classes/org.openehr.am.aom2.adl\_code\_definitions.adoc, ADL\_CODE\_DEFINITIONS Class | 6 |
| development-only | specs/openehr-development/specifications-BASE/docs/UML/classes/org.openehr.base.resource.resource\_description.adoc, RESOURCE\_DESCRIPTION Class | 2 |
| development-only | specs/openehr-development/specifications-ITS-REST/specifications/docs/overview/Requests\_and\_responses.md, openehr-version and openehr-audit-details | 49 |
| development-only | specs/openehr-development/specifications-ITS-XML/components/AM/Release-1.4/OpenehrProfile.xsd, complexType C\_DV\_ORDINAL | 1 |
| development-only | specs/openehr-development/specifications-ITS-XML/components/AM/Release-1.4/README.adoc, Ordinal and scale constraints | 1 |
| development-only | specs/openehr-development/specifications-QUERY/docs/AQL/master03-syntax.adoc, Version predicate | 7 |
| development-only | specs/openehr-development/specifications-RM/docs/UML/classes/org.openehr.rm.common.item\_tag.adoc, ITEM\_TAG Class | 5 |
| development-only | specs/openehr-development/specifications-RM/docs/UML/classes/org.openehr.rm.data\_types.dv\_text.adoc, DV\_TEXT Class | 1 |
| development-only | specs/openehr-development/specifications-RM/docs/common/master06-change\_control\_package.adoc, Abandoned and Inactive States | 9 |
| development-only | specs/openehr-development/specifications-RM/docs/ehr/master04-ehr\_package.adoc, Tags | 2 |
| option-not-selected | specs/openehr/AM/docs/ADL1.4/master05-cadl.adoc, Single-valued Attributes | 1 |
| option-not-selected | specs/openehr/ITS-REST/specifications/docs/overview/Requests\_and\_responses.md, Authentication and authorization | 1 |
| option-not-selected | specs/openehr/ITS-REST/specifications/docs/overview/Resources.md, Data representation | 80 |
| option-not-selected | specs/openehr/ITS-REST/specifications/docs/overview/Resources.md, Simplified Formats | 14 |
| option-not-selected | specs/openehr/ITS-REST/specifications/docs/overview/Resources.md, XML Format | 16 |
| option-not-selected | specs/openehr/ITS-REST/specifications/operations/admin\_ehr\_delete.yaml, description | 3 |
| option-not-selected | specs/openehr/ITS-REST/specifications/operations/admin\_ehr\_delete\_all.yaml, description | 1 |

<details>
<summary>Every skipped row (199)</summary>

| Row | Reason |
| --- | --- |
| `admin_ehr_delete_all_async/delete_all-accepted row 0` | option-not-selected |
| `admin_ehr_delete_all_disabled/delete_all-disabled row 0` | option-not-selected |
| `admin_ehr_delete_async/delete_ehr-accepted row 0` | option-not-selected |
| `composition_direct_commit/create_composition-lifecycle_complete_default row 0` | development-only |
| `composition_direct_commit/update_composition-lifecycle_complete_default row 0` | development-only |
| `composition_direct_commit/update_composition-change_type_creation_refused row 0` | development-only |
| `composition_direct_commit/create_composition-change_type_creation_supplied row 0` | development-only |
| `composition_direct_commit/create_composition-change_type_deleted_refused row 0` | development-only |
| `composition_direct_commit/delete_composition-change_type_creation_refused row 0` | development-only |
| `composition_lifecycle/update_composition-lifecycle_deactivate row 0` | development-only |
| `composition_lifecycle/update_composition-lifecycle_abandon row 0` | development-only |
| `composition_lifecycle/update_composition-lifecycle_reactivate row 0` | development-only |
| `composition_lifecycle/update_composition-lifecycle_retrieve_inactive row 0` | development-only |
| `composition_lifecycle/update_composition-lifecycle_retrieve_abandoned row 0` | development-only |
| `composition_lifecycle/delete_composition-lifecycle_inactive row 0` | development-only |
| `composition_lifecycle/delete_composition-lifecycle_abandoned row 0` | development-only |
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
| `composition_text_value_refused/create_composition-text_value_empty row 0` | development-only |
| `composition_update_xml_write_refused/update_composition-xml_unsupported_media row 0` | option-not-selected |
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
| `adl2_at_coded/adl2-at_coded-accepted row 0` | development-only |
| `adl2_at_coded/adl2-at_coded-read_back row 0` | development-only |
| `content_item_unmatched_accepted/item-unmatched_member_accepted-accepted row 0` | option-not-selected |
| `contribution_lifecycle/commit_contribution-lifecycle_deactivate row 0` | development-only |
| `contribution_lifecycle/commit_contribution-lifecycle_abandon row 0` | development-only |
| `contribution_read_xml_not_acceptable/get_contribution-xml_not_acceptable row 0` | option-not-selected |
| `contribution_write_xml_not_acceptable/commit_contribution-accept_xml row 0` | option-not-selected |
| `template_adl14_web_template_not_acceptable/upload_template-web_template_not_acceptable row 0` | option-not-selected |
| `template_adl14_web_template_not_acceptable/get_template-web_template_not_acceptable row 0` | option-not-selected |
| `template_adl14_web_template_not_acceptable/get_template-web_template_warning row 0` | option-not-selected |
| `template_adl14_xml_v2/upload_template-v2_ordinal row 0` | development-only |
| `template_adl14_xml_v2/upload_template-v2_ordinal_old_shape row 0` | development-only |
| `template_adl2_at_coded/upload_template_adl2-at_coded row 0` | development-only |
| `template_adl2_at_coded/get_template_adl2-at_coded row 0` | development-only |
| `template_adl2_at_coded/upload_template_adl2-at_coded-empty_body row 0` | development-only |
| `template_adl2_at_coded/upload_template_adl2-at_coded-unparseable row 0` | development-only |
| `template_adl2_at_coded/upload_template_adl2-at_coded-original_author_empty row 0` | development-only |
| `template_adl2_at_coded/upload_template_adl2-at_coded-lifecycle_state_empty row 0` | development-only |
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
| `agent_direct_commit/create_agent-lifecycle_complete_default row 0` | development-only |
| `agent_direct_commit/update_agent-lifecycle_complete_default row 0` | development-only |
| `agent_direct_commit/update_agent-change_type_amendment row 0` | development-only |
| `agent_direct_commit/update_agent-change_type_creation_refused row 0` | development-only |
| `agent_direct_commit/create_agent-change_type_creation_supplied row 0` | development-only |
| `agent_direct_commit/create_agent-change_type_deleted_refused row 0` | development-only |
| `agent_direct_commit/delete_agent-change_type_deleted_default row 0` | development-only |
| `agent_direct_commit/delete_agent-change_type_creation_refused row 0` | development-only |
| `demographic_contribution_read_xml_not_acceptable/commit_demographic_contribution-accept_xml row 0` | option-not-selected |
| `demographic_contribution_read_xml_not_acceptable/get_demographic_contribution-accept_xml row 0` | option-not-selected |
| `group_direct_commit/create_group-lifecycle_complete_default row 0` | development-only |
| `group_direct_commit/update_group-lifecycle_complete_default row 0` | development-only |
| `group_direct_commit/update_group-change_type_amendment row 0` | development-only |
| `group_direct_commit/update_group-change_type_creation_refused row 0` | development-only |
| `group_direct_commit/create_group-change_type_creation_supplied row 0` | development-only |
| `group_direct_commit/create_group-change_type_deleted_refused row 0` | development-only |
| `group_direct_commit/delete_group-change_type_deleted_default row 0` | development-only |
| `group_direct_commit/delete_group-change_type_creation_refused row 0` | development-only |
| `organisation_direct_commit/create_organisation-lifecycle_complete_default row 0` | development-only |
| `organisation_direct_commit/update_organisation-lifecycle_complete_default row 0` | development-only |
| `organisation_direct_commit/update_organisation-change_type_amendment row 0` | development-only |
| `organisation_direct_commit/update_organisation-change_type_creation_refused row 0` | development-only |
| `organisation_direct_commit/create_organisation-change_type_creation_supplied row 0` | development-only |
| `organisation_direct_commit/create_organisation-change_type_deleted_refused row 0` | development-only |
| `organisation_direct_commit/delete_organisation-change_type_deleted_default row 0` | development-only |
| `organisation_direct_commit/delete_organisation-change_type_creation_refused row 0` | development-only |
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
| `person_direct_commit/create_person-lifecycle_complete_default row 0` | development-only |
| `person_direct_commit/update_person-lifecycle_complete_default row 0` | development-only |
| `person_direct_commit/update_person-change_type_amendment row 0` | development-only |
| `person_direct_commit/update_person-change_type_creation_refused row 0` | development-only |
| `person_direct_commit/create_person-change_type_creation_supplied row 0` | development-only |
| `person_direct_commit/create_person-change_type_deleted_refused row 0` | development-only |
| `person_direct_commit/delete_person-change_type_deleted_default row 0` | development-only |
| `person_direct_commit/delete_person-change_type_creation_refused row 0` | development-only |
| `role_direct_commit/create_role-lifecycle_complete_default row 0` | development-only |
| `role_direct_commit/update_role-lifecycle_complete_default row 0` | development-only |
| `role_direct_commit/update_role-change_type_amendment row 0` | development-only |
| `role_direct_commit/update_role-change_type_creation_refused row 0` | development-only |
| `role_direct_commit/create_role-change_type_creation_supplied row 0` | development-only |
| `role_direct_commit/create_role-change_type_deleted_refused row 0` | development-only |
| `role_direct_commit/delete_role-change_type_deleted_default row 0` | development-only |
| `role_direct_commit/delete_role-change_type_creation_refused row 0` | development-only |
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
| `ehr_status_direct_commit/update-lifecycle_complete_default row 0` | development-only |
| `ehr_status_direct_commit/update-change_type_amendment row 0` | development-only |
| `ehr_status_direct_commit/update-change_type_creation_refused row 0` | development-only |
| `ehr_status_xml_not_acceptable/get_ehr_status-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable/get_versioned_ehr_status-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable/get_versioned_ehr_status_version-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable/get_versioned_ehr_status-revision_history-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable_json_setup/get_ehr_status-by_version_id-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable_json_setup/get_versioned_ehr_status_version-by_id-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_not_acceptable_json_setup/update-xml_not_acceptable row 0` | option-not-selected |
| `ehr_status_xml_write_refused/update-xml_unsupported_media row 0` | option-not-selected |
| `composition_tags_semantics/composition_tags_update-key_value_valid row 0` | development-only |
| `composition_tags_semantics/composition_tags_update-key_leading_space row 0` | development-only |
| `composition_tags_semantics/composition_tags_update-key_trailing_space row 0` | development-only |
| `composition_tags_semantics/composition_tags_update-key_empty row 0` | development-only |
| `composition_tags_semantics/composition_tags_update-value_empty row 0` | development-only |
| `composition_tags_semantics/composition_tags_update-no_reversioning row 0` | development-only |
| `composition_tags_semantics/composition_tags_delete-other_target_kept row 0` | development-only |
| `aql_version_predicate/version-no_version_class row 0` | development-only |
| `aql_version_predicate/version-without_predicate row 0` | development-only |
| `aql_version_predicate/version-latest_version row 0` | development-only |
| `aql_version_predicate/version-all_versions row 0` | development-only |
| `aql_version_predicate/version-predicate_on_composition_refused row 0` | development-only |
| `aql_version_predicate/version-standard_predicate-uid row 0` | development-only |
| `aql_version_predicate/version-standard_predicate-change_type row 0` | development-only |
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
