# Getting started

This chapter takes you from nothing to a running server with a template loaded,
a clinical composition stored, and an AQL query returning results in a few
minutes, using Docker Compose. It is the fastest way to see FerroEHR work end to
end and to get a feel for the API before reading the reference chapters.
Everything here uses the built-in development credentials; do not use them
outside local evaluation.

> [!WARNING]
> The steps below enable Basic auth with the throwaway user `ferroehr` /
> `ferroehr`, leave role-based access control **off** (so that one user reaches
> every enabled surface, admin API included), and use a permissive CORS policy.
> This is a development configuration only. See
> [Security](security.md) and the
> [configuration reference](installation/configuration.md) before exposing a
> server.

## 1. Start the stack

You need Docker with the Compose plugin (2.23.1 or newer). Download
`docker-compose.yml` (attached to every
[release](https://github.com/FerroHEALTH/FerroEHR/releases/latest), and
pulling that release's images) into an empty directory and start it. The copy
in the repository pulls the `:main` images built from `main` and carries
`main`'s configuration, for running `main`. The second file is a folder with the
template and the document the steps below store:

<!-- smoke:start -->
```shell
curl -fsSLO https://github.com/FerroHEALTH/FerroEHR/releases/latest/download/docker-compose.yml
curl -fsSLO https://github.com/FerroHEALTH/FerroEHR/releases/latest/download/quickstart-examples.tar.gz
tar -xzf quickstart-examples.tar.gz
docker compose up --wait
```

`latest` is the newest full release. For a release candidate, write its tag in
the address: `releases/download/v6.0.0-rc22/docker-compose.yml`.

This pulls and starts the server (`ferroehr`) on port **8080**, a preconfigured
**PostgreSQL 19** database, and the patient index
[FerroPIX](installation/compose.md#the-patient-identity-source-ferropix) with
its own database and a test token issuer. The server runs its schema
migrations automatically on first boot, so the database is ready as soon as it
reports healthy. Nothing else is needed: the server's configuration travels
inside the Compose file, which also ships one Basic-auth user (`ferroehr` /
`ferroehr`, holding both the `ADMIN` and `USER` roles) so the API authenticates
out of the box.

Published ports bind `127.0.0.1` by default, so the stack is reachable from
this machine and not from the network. Three things are optional and stay down
until you ask for them: the [viewer](viewer/index.md)
(set the [key it needs](viewer/index.md), run
`docker compose --profile viewer up`, then open <http://localhost:3000>), a
SeaweedFS S3 gateway for multimedia (`--profile s3`), and a ready-made Keycloak
identity provider for bearer-token auth (a second downloadable overlay,
`docker-compose.keycloak.yml`). See [Docker Compose](installation/compose.md)
for all of them.

## 2. Probe the status endpoint

The status endpoint is public and confirms the server is up:

<!-- smoke:status -->
```shell
curl http://localhost:8080/ferroehr/rest/status
```

It answers a small JSON document: `status`, `server_version`,
`openehr_rest_api_version`, a `timestamp` and the declared `deployment`
profile. The licence in force is on `GET /management/status`. All clinical API routes live under
the base path `/ferroehr/rest/openehr/v1`. Interactive OpenAPI documentation is
served at <http://localhost:8080/ferroehr/rest/swagger-ui>; sign in with the
API credential when the browser asks (the UI is served to authenticated users by
default, see [`api.openapi_ui`](installation/config-server.md#server)). If you have no
server yet, use the hosted sandbox: <https://sandbox.ferroehr.eu> opens the
viewer over a live CDR, and the same server's Swagger UI is at
<https://sandbox.ferroehr.eu/ferroehr/rest/swagger-ui>. Both take the public
demo credentials `ferroehr` / `ferroehr`. The sandbox is a shared demo server
that resets every night, so treat anything you write there as temporary and
expect it to slow down under heavy use.

### What is already in the sandbox

The nightly reset reloads a fixed demo dataset, so the server always answers
with something to look at. Every record, party, policy and log entry in it is
synthetic: it was made up for the demo and names no real person. The seed
writes it through the public API alone (`scripts/sandbox/reseed.sh`), as the
three demo logins, each with the password `ferroehr`:

| Login | Who it is |
|---|---|
| `ferroehr` | the administrator, who reaches every surface, the admin API included |
| `ferroehr-clinician` | a professional, who reads two records outside a care relationship (a justified and an emergency access, each with its reason) and attests two versions |
| `ferroehr-proxy` | Ruud de Vries, the representative of the demo patient Isa de Vries, whose scopes are to read and query her record and who reads the subject view of her access log |

The dataset holds:

- **25 EHRs**, each with its own patient. Patients 01 to 24 have an invented
  record that fits together: vital signs over some months, problems, allergies,
  medicines with a dose and a route, laboratory reports and letters. Patient 25,
  "Template Examples (generated values)", holds the generated example of every
  template. The sandbox
  resolves patients through FerroPIX, the FerroHEALTH patient identity
  source, as the compose quickstart does: the patients are
  `sandbox-patient-01` … `-25` in the synthetic hospital domain
  `urn:oid:2.999.1.1`, and each `EHR_STATUS` names its patient by the
  pseudonym FerroPIX minted in the clinical domain `urn:oid:2.999.7.1`.
  `POST /query/cohort` with `subjects` named in the hospital domain finds
  their EHRs through FerroPIX. Two of them carry a second `EHR_STATUS`
  version: patient 07 is not queryable and so never appears in AQL results,
  patient 08 is not modifiable and refuses writes with a `409`. Patients 09
  to 24 carry the edge cases an app meets: a newborn, an infant, a teenager,
  two patients over 95, a birth date of 29 February, a hyphenated name, a
  name with diacritics, two given names, a maiden name, a very long name, no
  patient identifier, no recorded sex, and three deceased patients whose
  deaths are compositions with a death summary and a cause of death. Patient
  22 died long ago and its EHR ends not modifiable. The launch set in the
  hosted sandbox's `deploy/hosted/README.md` lists each with its `ehr_id`.
- **Compositions across 19 ADL 1.4 templates**: sixteen from the openEHR CKM
  (vital signs, problem and medicines lists, lab results, referrals, an
  International Patient Summary, several statutory case-report forms), one
  terminology-binding template whose coded text resolves against the
  terminology server running beside the CDR, FerroEHR's demo death template
  built from the CKM death summary and cause of death archetypes, and the
  viewer's minimal evaluation template, three of whose compositions were
  sent in the Simplified Flat format with measured values. Seven compositions have more
  than one version, so `LATEST_VERSION` and `ALL_VERSIONS` differ on real
  data, and two carry an attestation, one signed and one pending. One
  composition and one person carry tags.
- **More than 230 ADL 2 archetypes and 3 ADL 2 templates**, the templates listed at
  `openehr/v1/definition/template/adl2`. Two of them are ADL 2 source
  templates whose slots the server flattens against
  that archetype library, and the compositions committed from them came out of
  the server's own `…/example` generator.
- **Five ADL 1.4 archetypes** from the openEHR CKM, each converted to ADL 2 at
  `extensions/v1/definition/archetype/adl1.4/{archetype_id}/adl2`.
- **Demographic parties**: persons, a patient `PERSON` for six of the EHRs
  with its identifiers and the record subject it stands for, the healthcare
  provider `ORGANISATION` the sandbox acts for (in two versions), a second
  organisation, two care-team `GROUP`s, a system client's `AGENT` that acts
  for the provider, the
  `ROLE`s that grant (a privacy officer's access-control writes, the lab
  feed's commits), party relationships and two representations. The parties
  list and search find them all.
- **Access control**: the controller's access policy in two versions (the
  first requires a care relationship and admits a justified and an emergency
  access, the second lifts that requirement and withholds the accessor's
  roles from the subject view of the access log and answers a refused
  record of very restricted confidentiality as absent), three care
  relationships (one renewed and one ended in its second version), and the
  EHR access settings of two
  EHRs: a restriction of a named professional with a consent, and an opt-out
  from the access services.
- **Legal marks**: a restriction of processing on one composition, a research
  objection, the access-delay register with one composition held from the
  person, and retention periods, two of whose EHRs are past their period,
  with a whole-record hold and an object hold.
- **Logs**: an access-log entry for every request the seed made, across all
  25 EHRs, the system records ITI-81 reads, and the access log's sealed
  windows.
- A **FOLDER directory** in every EHR whose items reference real compositions.
- **6 stored AQL queries** under `eu.ferroehr.sandbox`, all of which return
  rows: `composition_index`, `blood_pressure`, `case_reports`,
  `composition_versions`, `patient_record` (takes an `$ehr_id` parameter) and
  `cohort_compositions`, which the seed also runs through
  `POST /query/cohort` over six patients named by identifier.
  Run one with
  `GET /query/eu.ferroehr.sandbox::composition_index`, or open the viewer's
  query screen.

There are also three always-on, unauthenticated health endpoints: `/health`,
`/health/liveness` and `/health/readiness`; the last one reports each
dependency it checked. See [Operations → Health probes](operations.md#health-probes).

## 3. Create an EHR

An **EHR** is the container for one subject's records. Create one with a `POST`
(no body needed) and keep its identifier:

<!-- smoke:ehr -->
```shell
EHR_ID=$(curl --fail-with-body -sS -u ferroehr:ferroehr -X POST \
  -o /dev/null -w '%header{etag}' \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr | cut -d '"' -f 2)
echo "$EHR_ID"
```

The server answers `201 Created`. The new EHR's identifier is in the `ETag`
header (as the weak form `W/"<ehr_id>"`), and `Location` points at the created
resource; add `-i` to see both. The examples below use the identifier as
`EHR_ID`.

By default the response body is empty. Add `-H 'Prefer: return=representation'`
to have the server return the full `EHR` object instead, or
`-H 'Prefer: return=identifier'` for just the `uid`; either way
`Preference-Applied` echoes what the server honoured.

## 4. Upload a template

Before you can store a composition, the server needs the **Operational Template
(OPT 1.4)** that the composition conforms to. Templates are XML documents;
upload one with `Content-Type: application/xml`. This is the "Vital signs" template of the
openEHR Clinical Knowledge Manager:

<!-- smoke:template -->
```shell
curl --fail-with-body -u ferroehr:ferroehr \
  -H 'Content-Type: application/xml' \
  --data-binary @quickstart-examples/vital-signs.opt \
  http://localhost:8080/ferroehr/rest/openehr/v1/definition/template/adl1.4
```

A successful upload returns `201 Created`. More templates, and the archetypes
they are built from, are in the international
[Clinical Knowledge Manager](https://ckm.openehr.org/). List what is loaded, and inspect
a template's derived WebTemplate (a JSON description convenient for building
forms), with:

<!-- smoke:template-read -->
```shell
# List templates
curl --fail-with-body -u ferroehr:ferroehr \
  http://localhost:8080/ferroehr/rest/openehr/v1/definition/template/adl1.4

# Fetch the WebTemplate for one template
curl --fail-with-body -u ferroehr:ferroehr \
  -H 'Accept: application/openehr.wt+json' \
  http://localhost:8080/ferroehr/rest/openehr/v1/definition/template/adl1.4/Vital%20signs
```

See [Templates & validation](templates-validation.md) for the full template
lifecycle and the WebTemplate/FLAT/STRUCTURED formats.

## 5. Commit a composition

A **composition** is one clinical document, stored inside an EHR and validated
against its template. Post the composition JSON (its `archetype_details` name
the template it belongs to):

<!-- smoke:composition -->
```shell
curl --fail-with-body -u ferroehr:ferroehr \
  -H 'Content-Type: application/json' \
  -H 'Prefer: return=representation' \
  --data-binary @quickstart-examples/vital-signs.json \
  http://localhost:8080/ferroehr/rest/openehr/v1/ehr/"$EHR_ID"/composition
```

On success you get `201 Created` and (because of `Prefer: return=representation`)
the stored composition in the body, now carrying a server-assigned version
identifier in its `uid`. If the composition does not conform to its template you
get `422 Unprocessable Entity` with the validation errors; a malformed request
gets `400 Bad Request`. The composition walkthrough in
[Resource walkthroughs](using-the-api/resources.md) covers update and delete,
which use the `If-Match` header for optimistic concurrency.

## 6. Query with AQL

Now query across the data with the Archetype Query Language. The simplest query
lists the EHR ids the server holds:

<!-- smoke:aql -->
```shell
curl --fail-with-body -u ferroehr:ferroehr \
  -H 'Content-Type: application/json' \
  -d '{"q":"SELECT e/ehr_id/value FROM EHR e"}' \
  http://localhost:8080/ferroehr/rest/openehr/v1/query/aql
```

The response is a `RESULT_SET`: a `columns` array describing each selected value
and a `rows` array of result tuples. To pull values out of the composition you
committed, select by archetype path. This asks for every systolic blood pressure
above 140, and finds the 142 of the document:

<!-- smoke:aql-value -->
```shell
curl --fail-with-body -u ferroehr:ferroehr -H 'Content-Type: application/json' -d '{
  "q": "SELECT o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude AS systolic FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2] WHERE o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude > 140"
}' http://localhost:8080/ferroehr/rest/openehr/v1/query/aql
```

[Querying with AQL](querying-aql.md) is the full language guide: parameters,
stored queries, version scope, terminology, pagination, and the supported
feature set. To have the codes in a document checked against a value set, add
[FerroTERM](installation/compose-overlays.md#the-terminology-overlay-ferroterm).

## 7. Explore the API interactively

Open <http://localhost:8080/ferroehr/rest/swagger-ui> (signing in with the API
credential when the browser asks) to browse and try every endpoint from your
browser. The UI's spec selector carries one entry per API
family: the standardised openEHR groups (EHR, Query, Definition, Demographic,
Admin) and the server's own extensions (status & management, terminology, party
relationships, messaging, audit, SMART discovery), plus **FerroEHR: Complete surface** last, which
is the whole server in one document. Every entry is filtered from that same
document, which the server generates from its own handlers, so nothing here can
drift from the routes it actually serves. When authentication is enabled the
"Authorize" dialog shows the one scheme the server is configured for (HTTP
Bearer/JWT when OIDC is set up, otherwise HTTP Basic). The hosted sandbox runs
the same UI at <https://sandbox.ferroehr.eu/ferroehr/rest/swagger-ui> if you
want to try it before running anything locally, and
<https://sandbox.ferroehr.eu> itself opens the [viewer](viewer/index.md)
on that server, with the demo credentials `ferroehr` / `ferroehr`.

## Next steps

- [Your first integration](tutorials/first-integration.md): the requests an
  application sends, from a template to an AQL query, with versioning and
  errors.
- [Installation](installation/index.md): running it for real (Compose,
  Kubernetes, or from source) and the
  [configuration reference](installation/configuration.md).
- [Using the API](using-the-api/index.md): the per-resource reference with
  headers, status codes, and versioning.
- [Operations](operations.md): migrations, probes, observability and upgrades,
  plus the [admin & messaging APIs](operations-admin-apis.md).
- [Concepts](concepts/index.md): the openEHR model and how FerroEHR is built,
  if the terms above were unfamiliar.
