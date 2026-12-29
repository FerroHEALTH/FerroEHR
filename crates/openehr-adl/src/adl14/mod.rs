// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! ADL 1.4 → ADL 2 conversion.
//!
//! NOTE: `ADL2/master01-preface.adoc` §ADL 2.0 and §ADL 2.4 and `AOM2/master01-preface.adoc`
//! §Release 2.3 to 2.4 govern the output; the id-code numbering is our own design,
//! pinned by the `tests/corpus/adl2-reference/upgrade/upgrade_from_14/**` fixtures.
//!
//! The node identifiers follow `ADL2/master07.04` §Node Identifier Codes and the
//! `v1.0.0` versions `master07.05`; the meta-data follows
//! `ADL1.4/masterAppB-extended_metadata.adoc` §Standardised Items and
//! `AOM2/master01-preface.adoc` §Release 2.3 to 2.4.

pub(crate) mod as_adl2;
pub(crate) mod authored_flat;
mod code_shift;
pub mod convert;
pub mod differ;
pub mod domain;
pub mod log;
pub mod lower;
mod metadata;
mod multiplicity;
pub mod opt;
pub(crate) mod quantity_property;
mod slots;
pub mod specialised_codes;
pub(crate) mod term_constraint;
mod walk;
