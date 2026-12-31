// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr pmir`: the documents of a record two patients can be of (#8847).
//!
//! No openEHR spec governs it: our own design.

use std::path::{Path, PathBuf};

use clap::Subcommand;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::in_doubt::sorting::SortedRecord;
use ferroehr::service::demographic::identity_feed::undone::moving::Order;
use ferroehr::service::operator::Act;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use serde::Deserialize;
use uuid::Uuid;

use crate::operator::{Operator, document, text};

/// The `ferroehr pmir …` subcommands on a record in doubt.
#[derive(Debug, Subcommand)]
pub enum DoubtCmd {
    /// Print as JSON the documents of a record two patients can be of: who
    /// wrote each, through which system, why it cannot be moved from here, and
    /// the patients' own records it can go to. With `--document` print that
    /// document, also while a restriction of processing keeps it from everybody
    /// else. The access log names the record as read.
    RecordInDoubt {
        /// The record, as `list` prints it.
        ehr_id: Uuid,
        /// A document of it to print.
        #[arg(long, value_name = "OBJECT_ID")]
        document: Option<Uuid>,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Move documents of a record two patients can be of, or say that a record
    /// nobody can place holds none any more, and print the record as it stands
    /// then. `move` writes each document into the record `to` and deletes it
    /// here, both or neither. `empty` ends the doubt about the record.
    SortRecord {
        /// The record.
        ehr_id: Uuid,
        /// The file with the decision, a JSON object of `decision` (`move` or
        /// `empty`) and `reason`, and for a move `objects`, `to` (the EHR of the
        /// patient they are about) and `even_if_from_a_system`; `-` reads
        /// standard input. The reason names no identifier.
        #[arg(long, value_name = "FILE", default_value = "-")]
        input: PathBuf,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
}

/// What a person decides on a record two patients can be of.
#[derive(Debug, Deserialize)]
#[serde(tag = "decision", rename_all = "lowercase", deny_unknown_fields)]
enum Sorting {
    /// Documents go to the patient they are about.
    Move {
        objects: Vec<Uuid>,
        to: Uuid,
        reason: String,
        #[serde(default)]
        even_if_from_a_system: bool,
    },
    /// No document stands in it any more.
    Empty { reason: String },
}

impl Sorting {
    /// Carries this decision out on the record `ehr_id`.
    async fn carry_out(
        &self,
        service: &FerroEhrService,
        ehr_id: EhrId,
    ) -> Result<SortedRecord, ferroehr::error::ServiceError> {
        match self {
            Self::Move {
                objects,
                to,
                reason,
                even_if_from_a_system,
            } => {
                let order = Order {
                    objects,
                    to: Some(*to),
                    reason,
                    even_if_from_a_system: *even_if_from_a_system,
                };
                Box::pin(service.sort_record_in_doubt(ehr_id, order)).await
            }
            Self::Empty { reason } => {
                Box::pin(service.record_in_doubt_is_empty(ehr_id, reason)).await
            }
        }
    }
}

/// Runs one step on a record in doubt and prints its answer.
///
/// # Errors
/// A decision that does not read, no such record or document, a document that cannot be
/// moved, a record that is not empty, or a failure of the store.
#[expect(
    clippy::print_stdout,
    reason = "the answer is the subcommand's output (.claude/rules/reliability.md §tools)"
)]
pub(super) async fn run(
    cmd: &DoubtCmd,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let answer = match cmd {
        DoubtCmd::RecordInDoubt {
            ehr_id,
            document,
            operator,
        } => {
            let act = act("admin_record_in_doubt_get", EventActionCode::Read, ehr_id);
            crate::operator::run(operator, file, sets, async |session, _| {
                let service = &session.service;
                if let Some(object) = document {
                    let work = service.document_in_doubt(EhrId(*ehr_id), *object);
                    return Ok(session.act(act, work).await?);
                }
                let work = service.record_in_doubt(EhrId(*ehr_id));
                Ok(serde_json::to_value(session.act(act, work).await?)?)
            })
            .await?
        }
        DoubtCmd::SortRecord {
            ehr_id,
            input,
            operator,
        } => {
            let decision: Sorting = document(&text(input).await?, DECISION)?;
            let act = act(
                "admin_record_in_doubt_sort",
                EventActionCode::Update,
                ehr_id,
            );
            crate::operator::run(operator, file, sets, async |session, _| {
                let work = decision.carry_out(&session.service, EhrId(*ehr_id));
                Ok(serde_json::to_value(session.act(act, work).await?)?)
            })
            .await?
        }
    };
    println!("{}", serde_json::to_string_pretty(&answer)?);
    Ok(())
}

/// What a decision is, for a refusal of one that does not read.
const DECISION: &str = "a decision: a JSON object of decision (move or empty) and reason, and \
                        for a move objects, to and even_if_from_a_system";

/// What a step on the record `ehr_id` is recorded as.
fn act(operation: &'static str, action: EventActionCode, ehr_id: &Uuid) -> Act {
    Act {
        operation,
        action,
        object: ObjectClass::Ehr,
        object_id: Some(ehr_id.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::{DECISION, Sorting};
    use crate::operator::document;

    const OBJECT: &str = "0d6c7f1e-3b7a-4c2e-9f61-2a8e5d4c3b21";

    /// `decision` with its `OBJECT` placeholder filled in, read as a file is.
    fn read(decision: &str) -> anyhow::Result<Sorting> {
        document(&decision.replace("OBJECT", OBJECT), DECISION)
    }

    #[test]
    fn a_move_names_its_record_and_an_empty_record_a_reason() {
        for taken in [
            r#"{"decision":"move","objects":["OBJECT"],"to":"OBJECT","reason":"theirs"}"#,
            r#"{"decision":"empty","reason":"all moved"}"#,
        ] {
            assert!(read(taken).is_ok(), "{taken}");
        }
        for refused in [
            r#"{"decision":"move","objects":["OBJECT"],"reason":"no record named"}"#,
            r#"{"decision":"empty"}"#,
            r#"{"decision":"empty","objects":["OBJECT"],"reason":"why"}"#,
            r#"{"decision":"leave","objects":["OBJECT"],"reason":"why"}"#,
        ] {
            assert!(read(refused).is_err(), "{refused}");
        }
    }
}
