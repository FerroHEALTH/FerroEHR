# Vendored openEHR ITS-REST OpenAPI (OAS)

Reproduced by: `scripts/vendor/codegen-inputs.sh` (`--check` verifies the committed files against the pin).

Source repo: https://github.com/openEHR/specifications-ITS-REST
Pinned commit: `72a5750489aa65e9fae609f32859c446db2d1ae0` (master, ITS-REST 1.2.0 development; 34 commits past tag Release-1.1.0)
Upstream path: `computable/OAS/` · Fetched: 2026-12-21.
License: Apache-2.0 (the upstream repo's `LICENSE`; root reference copy
`LICENSE-APACHE-2.0`). Each bundle's own `info.license` stanza contradicts
that grant — all 21 declare CC-BY-ND-3.0 (name and URL agreeing) — and the
contradiction is reported upstream (#2527); we take the files under the
repository `LICENSE`, which is what `REUSE.toml` records.

All **21** OpenAPI 3.0 bundles are vendored verbatim: **7 API groups** ×
**3 variants**.

- **Groups:** `admin`, `definition`, `demographic`, `ehr`, `overview`,
  `query`, `system`.
- **Variants:**
  - `-codegen.openapi.yaml` — authored **for code generation** → the `emit-rest`
    input (settled: the vendored OAS is the codegen input, never served).
  - `-html.openapi.yaml` — for documentation rendering (Redocly).
  - `-validation.openapi.yaml` — for request/response validation.

These are hand-authored, self-contained bundles (openEHR authors the OAS by
hand and publishes these variants); they are the **source of truth** for the
REST contract. Our generator runs spec→code (OAS → Rust), never code→OAS —
`ferroehr-rest` may additionally emit its own OAS via `utoipa` purely as a CI
drift-check against these files.
