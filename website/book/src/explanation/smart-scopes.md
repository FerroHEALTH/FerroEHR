<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# SMART scopes and openEHR access control

**For:** integrators writing a SMART app against FerroEHR, and anyone who
has to explain how a SMART token turns into access to openEHR data. This
page shows how the scopes in a token and FerroEHR's own access control fit
together. The scope grammar and the route table are on [SMART App
Launch](../smart-app-launch.md); the access evaluator is on [How FerroEHR
decides access](access-model.md).

<!-- toc -->

## Two questions, two answers

FerroEHR asks two separate questions of every request, and both must say
yes:

1. **What kind of resource may this token touch?** The SMART on openEHR
   scopes in the token answer it: compositions of which templates, which
   template definitions, which stored queries, and with which permissions.
   The authorization server decides the scopes when it issues the token.
2. **May this caller reach this record?** FerroEHR's access evaluator
   answers it from the facts the CDR holds: the patient's settings in each
   EHR's `EHR_ACCESS`, the controller's `ACCESS_POLICY`, the caller's
   demographic party, roles and care relationships, the declared purpose of
   use, and the legal marks on single records.

A scope only narrows. A token with `user/composition-*.crud` still reaches
only the EHRs and compositions the access evaluator admits for that person,
and a policy that admits a person still refuses a request their token's
scopes do not cover.

```mermaid
flowchart LR
    t["Access token<br/>scope, ehrId, acr"] --> s{"Scopes cover<br/>the route?"}
    s -- no --> r1["403 insufficient_scope"]
    s -- yes --> e{"Access evaluator<br/>admits each EHR?"}
    e -- no --> r2["403 or 404<br/>refusal code"]
    e -- yes --> c{"Composition:<br/>template in scope?"}
    c -- no --> r1
    c -- yes --> ok["Answer, and<br/>one access record"]
```

## What a scope admits

A SMART on openEHR resource scope is
`<compartment>/<resource>.<permissions>`, with three resource families
(SMART on openEHR, [Scopes, Resource Scopes][openehr-scopes]).
The draft names the families; which openEHR resource each route belongs to
is FerroEHR's mapping:

| The request | The scope it needs |
|---|---|
| Create, read, update or delete a COMPOSITION | `composition-<template>` with `c`, `r`, `u` or `d`, the template read from the body or the stored version. An update that names another template than the version it follows needs both |
| The EHR itself, `EHR_STATUS`, `DIRECTORY`, a read of a `CONTRIBUTION`, item tags, an EHR extract | `composition-*` (or `**`) with the operation's permission: these are the EHR's data, and the draft gives them no family of their own |
| Commit a `CONTRIBUTION` | `composition-*` (or `**`) with `c`, and `u` for each member that modifies or attests and `d` for each that deletes, on the template of a COMPOSITION and on `*` for the EHR's other data. One member without its scope refuses the whole set |
| Import an EHR extract into an EHR | As a `CONTRIBUTION`: `composition-*` with `c`, and `u` or `d` for what it adds to an object the EHR holds |
| The parties an extract carries | What the DEMOGRAPHIC API needs. Without it an import is refused and an export masks them, but for a person's own `PERSON` in their own record |
| Operational templates and archetypes | `template-<template>` with the operation's permission. To replace a stored ADL 1.4 archetype, `u` beside `c` |
| Run a stored query | `aql-<qualified name>` with `s` |
| Run an ad-hoc query | `aql-*` (or `**`) with `s`: an ad-hoc query has no name a narrower pattern could match |
| Stored-query definitions | `aql-<qualified name>` with the operation's permission |
| The DEMOGRAPHIC API, the ADMIN API | no SMART on openEHR scope: a client grant the CDR holds, or the `[auth] product_scope` |

A route the table does not know is refused, so no route answers to a token
that carries no scope for it. The full table, the wildcard rules and the
discovery document are on [SMART App
Launch](../smart-app-launch.md#what-each-route-requires).

**The `aql-` scope decides whether a query runs, and the `composition-`
scopes and the access evaluator together decide which rows it returns.** A
query returns a composition only when a `composition-` scope with read
permission covers its template and the evaluator admits it. Both go into the
query's one SQL statement, so `COUNT`, `LIMIT` and paging see only those
rows. The EHR's own data in a query, an `EHR_STATUS`, a `DIRECTORY`
folder, an `EHR_ACCESS` or an `EHR` row no contained composition decides,
needs `composition-*` (or `**`) read, as its routes do. A query of which the
scopes can admit no row, such as one with `user/aql-*.s` and no
`composition-` read scope, answers `403` and names the missing scope: no rows
would read as a record that holds nothing. The details are on [SMART App
Launch](../smart-app-launch.md#what-a-query-returns).

## What the compartment means

The compartment decides whose data the scope speaks for:

- **`patient/`** is confined to one EHR, the one the token's `ehrId` claim
  names (SMART on openEHR, Context Selection). A caller whose grants for an
  operation are `patient/` grants alone gets `403` `refused-not-subject` on
  any other EHR, and on a query that names no EHR or another one. A token
  with no `ehrId` reaches no EHR through a `patient/` grant.
- **`user/`** acts for the signed-in person, so the access evaluator judges
  that person: their bound `PERSON`, the `ROLE`s they perform, their care
  teams and the policy rules that name them. A professional's token also
  needs at least one token role to pass the coarse role gate.
- **`system/`** belongs to a backend client acting for no person. A token
  whose openEHR scopes are all `system/` needs no token role: its scopes
  and the grants the CDR holds for its `AGENT` decide. A `system/aql-*`
  scope counts only for a client the CDR grants `query_system_wide`, and an
  app-only token that also carries a `user/` or `patient/` scope is refused.
  A restriction the patient sets binds a system caller's reads too, which
  the discovery document advertises as `ferroehr-restriction-binds-system`.

## The order of the checks

For one request, FerroEHR runs:

1. **Authentication and binding.** The token is checked against its issuer,
   and the caller is bound to a demographic `PERSON` or `AGENT`. An unbound
   person is refused.
2. **The assurance level**, when `[authz.assurance] minimum` is set. A
   patient-data request whose `acr` maps below the minimum is refused with
   `401`. A client-credentials token names no person and carries no `acr`,
   so a backend client reads patient data under a minimum only when
   [`[[authz.strong_clients]]`](../installation/config-authz.md#authzstrong_clients-system-clients-outside-the-assurance-minimum)
   lists it.
3. **The coarse role gate** from the token's `roles` claim.
4. **The SMART scopes** for the route, from the table above.
5. **The access evaluator**, for every EHR the request reaches: a named
   read, each EHR of a query, an export, a write. For a query the decision
   goes into its one SQL statement, so `COUNT`, `LIMIT` and paging see only
   rows the caller may read.
6. **The `composition-` scope** once more, now that the composition's
   template is known. For a query, the templates the `composition-` read
   scopes cover go into the same SQL statement as the evaluator's decision.
7. **The access record**, written before the answer. An access whose record
   cannot be written is refused with `503`.

The evaluator's steps, their refusal codes and their order are in [How one
request is decided](access-model.md#how-one-request-is-decided).

## Examples

### A patient's own app

The patient launches an app that FerroSMART grants
`launch/patient openid fhirUser patient/composition-*.r patient/aql-*.s`,
with `ehrId` naming their EHR in the token.

- `GET /ehr/{their ehr_id}/composition/{uid}` answers: the party binding
  binds the caller to the subject of that EHR, and a patient on their own
  EHR skips the evaluator's steps (EHDS Art. 3).
  A composition held back by an [access
  delay](../access-control.md#delayed-access-by-the-person-ehds-art-33) still
  reads as absent until a professional releases it.
- An ad-hoc query with `ehr_id` set to their EHR runs. The same query with
  no `ehr_id` is refused, since a `patient/` grant reaches one EHR.
- `GET /ehr/{another ehr_id}` answers `403` `refused-not-subject`.
- A composition the patient commits under these grants is marked as
  information they inserted ([EHDS
  Art. 5](../access-control.md#information-a-person-inserts-ehds-art-5)).
  With only `.r` scopes, as here, the commit is refused by the scope check
  first.
- To set who may see their record, the patient commits a new version of its
  `EHR_ACCESS`. That needs `patient/composition-*.cu` in a CONTRIBUTION and
  `patient/composition-*.u` with `PUT /ehr/{ehr_id}/ehr_access`.

### A clinician's app

A nurse signs in at FerroSMART and the app receives
`user/composition-org.example::vital_signs.v1.cru user/aql-*.s`. The
controller's access policy sets `care_relationship_required`.

- Committing a `org.example::vital_signs.v1` composition to the EHR of a
  patient in the care of the nurse's team answers `201`.
- Committing a lab report composition to the same EHR answers `403`: no
  scope covers that template, whatever the policy allows.
- Reading vital signs of a patient in nobody's care on the nurse's team
  answers `403` `refused-no-care-relationship`: the scope allows the
  template, the policy refuses the record.
- A patient who has restricted access to their record under EHDS Art. 8
  answers `404`, the same answer as an EHR that does not exist, so the
  nurse cannot tell that a restriction is there.
- An AQL query over all patients returns vital signs rows only, and only
  from the EHRs the evaluator admits for the nurse. A lab report the nurse
  could reach under the policy is left out of the rows and the count: no
  scope covers its template.

### A backend client

A reporting job holds a client-credentials token with
`system/aql-org.example::bp_over.s system/composition-org.example::vital_signs.v1.r`.

- `GET /query/org.example::bp_over` runs that stored query and returns rows
  of vital signs compositions only. Any other query, stored or ad-hoc,
  answers `403`. Without the `composition-` scope the query runs and returns
  no compositions.
- Compositions a patient's restriction covers are left out of the result:
  a restriction binds a system caller too.
- With `[authz.assurance] minimum` set, the job is refused on patient data
  unless `[[authz.strong_clients]]` names it.

## Where the scopes come from

FerroEHR checks tokens and never issues them. FerroSMART, the family's
SMART App Launch 2.x authorization server, decides which scopes a token
carries: it narrows the app's request to the client's registered ceiling,
the person's roles and the launch context, and asks the patient's consent
where an app of another party reads their data. It puts `ehrId` and the
person's assurance level (`acr`) in the token. How it decides is on [How
FerroSMART decides a token][ferrosmart-decision], and
FerroEHR's side of the setup is on [Behind
FerroSMART](../behind-ferrosmart.md). Any other SMART authorization server
whose tokens follow RFC 9068 works the same way from FerroEHR's side.

## What the specifications leave to FerroEHR

SMART on openEHR is a draft of the openEHR ITS-REST specification, at
DEVELOPMENT status. It fixes the scope grammar and the `ehrId` launch
context, and leaves the platform's access policy to the platform. openEHR
publishes no access control model of its own (BASE Architecture Overview,
§Access Control). These parts are therefore FerroEHR's own design: the
mapping of the EHR, `EHR_STATUS`, `DIRECTORY` and `CONTRIBUTION` routes to
the `composition-` family, the bound the `composition-` scopes put on a
query's rows, the confinement of a `patient/` grant by the access evaluator, the client grants behind `system/aql-*` and the
DEMOGRAPHIC API, and the access evaluator itself.

[openehr-scopes]: https://specifications.openehr.org/releases/ITS-REST/Release-1.1.0/smart_app_launch.html#_resource_scopes
[ferrosmart-decision]: https://ferrosmart.eu/docs/explanation/token-decision.html
