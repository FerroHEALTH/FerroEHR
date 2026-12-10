// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reference model a PROC Task Planning archetype is validated against:
//! the openEHR RM 1.2.0 extended by the PROC 1.7.0 class table.

use openehr_rm::v1_2::model::ClassTable;

use super::rm_extended::ExtendedRmModel;

/// The openEHR RM 1.2.0 extended by the classes and enumerations of PROC
/// Release-1.7.0 Task Planning and of the LANG 1.0.0 classes its BMM includes
/// (`CONTEXT_VALUE.type` takes the `EL_TYPE_DEF` descendants).
///
/// The PROC BMM includes `openehr_rm_1.1.0`; the RM 1.2.0 this crate validates
/// every other archetype against answers for the RM classes it reaches, and
/// the RM attributes the PROC classes inherit are flattened into their rows as
/// the PROC BMM states them. Every type the PROC and LANG rows name resolves
/// in this model (`tests/it/task_planning_rm.rs`), so the newer RM release
/// is the one the validator uses throughout.
pub static TASK_PLANNING_RM: ExtendedRmModel = ExtendedRmModel::new(
    "openEHR RM 1.2.0 with PROC 1.7.0 Task Planning and LANG 1.0.0",
    &TABLES,
);

/// The PROC 1.7.0 table and the LANG 1.0.0 table it includes.
static TABLES: [&ClassTable; 2] = [
    &openehr_proc::v1_7::model::TABLE,
    &openehr_proc::v1_7::model::LANG_TABLE,
];
