- 18 operations of FerroEHR's own that whoever runs the server used. A
  subcommand of `ferroehr` does each now, on the server's configuration and
  database roles. Each takes `--operator NAME`, whom the audit record names
  beside the operating-system account, and each reads what names a person from a
  file or standard input (#8418):
  - `POST /admin/dump` and `/admin/load`: `ferroehr dump DIRECTORY` and
    `ferroehr load DIRECTORY`. A load exits non-zero when an entity did not load.
  - `POST /admin/integrity/verify` and `/rebuild-nodes`: `ferroehr integrity
    verify` and `rebuild-nodes`, with `--ehr-id`, `--vo-id`, `--sys-version` and
    `--committed-since`. They exit non-zero when damage is found or left.
  - `POST /admin/archive/ehrs`, `/ehrs/restore`, `/parties` and
    `/parties/restore`: `ferroehr archive ehrs`, `restore-ehrs`, `parties` and
    `restore-parties`, with the ids one a line.
  - `GET /admin/audit-delivery` and its `/retry`, `/dismiss` and `/forget`:
    `ferroehr audit-delivery list`, `retry`, `retry-all`, `dismiss` and `forget`.
  - `DELETE /admin/party/{party_id}`: `ferroehr party delete`.
  - `POST /admin/party/binding-key`: `ferroehr party-binding rekey`.
  - `DELETE /admin/template/{template_id}`, `/admin/query/{name}/{version}`,
    `/definition/archetype/adl1.4/{archetype_id}` and
    `/definition/artefact/adl2/{artefact_id}`: `ferroehr definitions
    delete-template`, `delete-query`, `delete-archetype` and `delete-artefact`.

  The problem type `archive-invalid` goes with the load. The physical delete of
  an EHR is an ITS-REST operation and stays.
