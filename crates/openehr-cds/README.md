# openehr-cds

openEHR Decision Modules for Rust: the FerroHEALTH CDS 3.0.0 draft, generated
by
[`openehr-codegen`](https://github.com/FerroHEALTH/FerroEHR/tree/main/tools/openehr-codegen)
from the BMM schema FerroTASK publishes beside the draft text. The draft has
no openEHR status and can change in any version.

## What it provides

The `draft` feature, off by default, adds `openehr_cds::draft::cds_3_0`, with
the draft's packages, its class table (`model::TABLE`) and canonical-JSON
`serde` impls for every type. Without the feature the crate is empty.

The draft resolves against RM 1.2.0 and BASE 1.3.0 and names their classes
by their published paths.

## Generated code: do not edit

Every source file carries a `// @generated` header. Changes belong in the
emitter or the draft BMM (`tools/openehr-codegen/vendor/drafts/cds/`,
vendored from FerroTASK), never in the output.

## Versioning

The package version is the crate's own SemVer line, in lockstep with the other
`openehr-*` crates. The draft's version is in its module name, `cds_3_0`.

## Minimum supported Rust version

Rust 1.98 (edition 2024).

## License

Licensed under either of the Apache License 2.0 ([`LICENSE-APACHE`](LICENSE-APACHE))
or the MIT license ([`LICENSE-MIT`](LICENSE-MIT)), at your option, from VERSION
(SPDX `MIT OR Apache-2.0`). The `openehr-*` crates carry this dual licence so
any Rust project can use them; the Business Source License of the FerroEHR
application does not apply to them. The generated types derive their
structure from the FerroHEALTH CDS 3.0.0 draft BMM.

Versions up to 0.14.1 were published under Apache-2.0 and keep it.

## Part of FerroEHR

This crate is part of the specification layer of
[FerroEHR](https://github.com/FerroHEALTH/FerroEHR). It is usable standalone;
FerroTASK is its reference consumer.
