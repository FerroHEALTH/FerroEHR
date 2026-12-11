# `seed-templates`: the sandbox seed's own templates (tooling, not part of the app)

One binary that writes the operational templates FerroEHR authors for the
sandbox seed (`scripts/sandbox/seed/templates/`) with
`openehr_its::opt14_writer`, from the CKM archetypes vendored under
`corpus/archetypes/ckm/xml/` (#7511). No CKM template carries what the seed
records, so the definition lives here and the OPT is its output.

- **Never hand-edit a written template.** Change the definition in
  `src/` and run `cargo run -p seed-templates`; the crate's test fails
  when a committed template differs from what the definition writes, and
  `cargo run -p seed-templates -- --check` says the same.
- **Inputs are the vendored archetypes only**, read as `scripts/vendor/
  ckm-archetypes.sh` fetched them; a new archetype comes through that
  script, never a copy here.
- **Provenance** for every written template is in
  `scripts/sandbox/seed/templates/PROVENANCE.md`; a new template adds its row.
- **Gates:** `cargo clippy -p seed-templates --all-targets -- -D warnings`,
  `cargo nextest run -p seed-templates` (in CI).
