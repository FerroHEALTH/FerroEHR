# The sandbox seed's own templates: provenance

FerroEHR authors these operational templates for the demo dataset
(`scripts/sandbox/seed/manifest.json`), where no CKM template carries what
the seed records. Each one is written by `tools/seed-templates`
(`cargo run -p seed-templates`) with the OPT 1.4 writer of
`openehr_its::opt14_writer`, from a definition in that crate and the CKM
archetypes `scripts/vendor/ckm-archetypes.sh` vendored under
`corpus/archetypes/ckm/xml/`. Nothing here is edited by hand: the crate's
test fails when a file differs from what its definition writes.

## Templates

| File | Template id | Archetypes (CKM cid, state, CKM modification time, revision) | Issue |
|---|---|---|---|
| `demo-death.opt` | `FerroEHR demo death record` | `openEHR-EHR-COMPOSITION.report.v1` (1013.1.677, PUBLISHED, 2026-07-07T16:27:11+02:00, 1.3.1); `openEHR-EHR-EVALUATION.death_summary.v1` (1013.1.5605, PUBLISHED, 2023-05-31T08:50:09+02:00, 1.0.0); `openEHR-EHR-EVALUATION.cause_of_death.v1` (1013.1.5606, PUBLISHED, 2024-11-26T07:31:06+01:00, 1.0.2) | #7511 |

The archetype rows are those of `corpus/archetypes/ckm/PROVENANCE.md`, and
`corpus/archetypes/ckm/xml/SHA256SUMS` holds the sha256 of each XML file the
writer reads.

## Licensing

Each archetype states its own licence in its `description`: all three are
under CC-BY-SA 4.0, © openEHR Foundation. A template that copies their
constraints is an adaptation, so each file here is under CC-BY-SA 4.0 too,
as `REUSE.toml` declares; the definition that writes it is FerroEHR's own
code under BUSL-1.1.
