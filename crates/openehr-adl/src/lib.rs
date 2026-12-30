// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! openEHR ADL 2.4.0 — the hand-written ADL2 engine: ADL2/cADL/ODIN source
//! parser, the AOM2 validation catalogue, specialisation flattening, OPT2
//! generation, and ADL 1.4→2 conversion, built over the generated
//! `openehr_am::v2_4` object model.
//!
//! Spec oracle: `docs/specs/openehr/AM/docs/{ADL2,AOM2,OPT2}/` (+ the ODIN
//! spec at `docs/specs/openehr/LANG/docs/odin/`). The normative ANTLR4
//! grammars are vendored under `vendor/grammar/` (version-scoped by AM
//! generation: `v1_4/`, `v2_4/`) as reference input for the
//! hand-written `logos`/`chumsky` implementation — no ANTLR runtime.
//!
//! Components: the outer artefact parser ([`source`]), the shared typed
//! [`error`] catalogue, and the cADL definition-section parser ([`parse`]) that
//! builds the `openehr_am::v2_4::aom2` constraint model. The substrate under
//! them is [`aom`] (field accessors, constructors, interval arithmetic),
//! [`artefact`] (artefact views + the parent/supplier repository), [`hrid`] (the
//! archetype-id grammar) and [`odin`] (the ODIN reading bridge). Above them:
//! [`codes`]/[`paths`], [`validate`], [`flatten`] + [`opt`], the ADL2 serializer
//! [`mod@print`], and [`adl14`] (1.4→2 conversion — our own design/extension, no
//! openEHR spec).

// Doctests are copy-paste templates: they must use `?`, never unwrap
// (C-QUESTION-MARK, https://rust-lang.github.io/api-guidelines/documentation.html#c-question-mark).
#![doc(test(attr(deny(warnings))))]
pub mod adl14;
pub mod aom;
pub mod artefact;
pub mod assemble;
pub mod codes;
pub mod copies;
pub mod error;
pub mod flatten;
pub mod hrid;
pub mod instance;
pub mod meta;
pub mod odin;
pub mod opt;
pub mod parse;
pub mod paths;
pub mod print;
pub mod rules;
pub mod source;
pub mod validate;

/// The openEHR specification version this crate implements.
pub const SPEC_VERSION: &str = "2.4.0";
