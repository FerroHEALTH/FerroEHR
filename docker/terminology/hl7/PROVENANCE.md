# Provenance: HL7 Terminology (THO)

- Source: the package `hl7.terminology.r4` 7.5.0, <https://packages.fhir.org/hl7.terminology.r4/7.5.0>
- Pin: the package tarball by sha256 `1da3004587602c3f5120061abc2309fef1f96668a477a9964354fa9af6fa6e60`, and each file
  below by its own
- What is taken: the value set of the care roles
  (`http://terminology.hl7.org/ValueSet/v3-ParticipationType`) and the code
  system it includes whole. FerroTERM serves both beside the shaped seed in
  the compose overlay, the hosted sandbox, the Helm chart and the conformance
  stack.
- Retrieved: 2026-12-23
- Upstream licence: CC0 1.0, as the package's `license` and each file's
  `copyright` state. `REUSE.toml` declares the tree `CC0-1.0`.
- Fetched by: `scripts/vendor/hl7-terminology.sh`; never hand-edit, re-run
  the script to update (.claude/rules/vendored-corpora.md)

| File | sha256 |
|---|---|
| `CodeSystem-v3-ParticipationType.json` | `049bf640d647705d0de9c9b251fe0b6313e367b54ea491b5bb8304037d7850c4` |
| `ValueSet-v3-ParticipationType.json` | `d5b9895350208c145961fdf956f4f53d4eca91a301eda88c523f77f177327afb` |
