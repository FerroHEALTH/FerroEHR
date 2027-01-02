// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr pmir`: the documents of a record two patients can be of (#8847).
//!
//! No openEHR spec governs it: our own design.

use std::path::{Path, PathBuf};

use clap::Subcommand;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::in_doubt::sorting::{Sorted, SortedRecord};
use ferroehr::service::operator::Act;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use serde::Deserialize;
use uuid::Uuid;

use crate::operator::{Operator, document, text};

/// The `ferroehr pmir …` subcommands on a record in doubt.
#[derive(Debug, Subcommand)]
pub enum DoubtCmd {
    /// Print as JSON the documents of a record two patients can be of: who
    /// wrote each, through which system, what a move leaves with the deleted
    /// one, why it cannot be moved from here, and the patients' own records it
    /// can go to. With `--document` print that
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
    /// here, both or neither. `back` undoes such a move. `dismiss` says that the copies of
    /// moved documents under `not_on_copy` need no restriction or hold that was
    /// set after the move. `empty` ends the doubt
    /// about the record. See with `record-in-doubt` first what a move leaves
    /// behind. For an index that asked nothing and never answers, `answer` says
    /// whose the record is and `nobody` that nobody can tell; `withdraw` takes
    /// such an answer back. `keep` says that a document which was moved out and
    /// stands here again after a restore belongs here.
    SortRecord {
        /// The record.
        ehr_id: Uuid,
        /// The file with the decision, a JSON object of `decision` (`move`,
        /// `back`, `keep`, `dismiss`, `empty`, `answer`, `nobody` or `withdraw`), `decided_by` (the name and role of who said whose
        /// the documents are) and `reason`; for a move `versions`, the
        /// `version_uid` of each document as it was read, and `to` (the EHR of the
        /// patient they are about); for a way back, `keep` and `dismiss` `objects`, each `object_id`
        /// as `record-in-doubt` lists it, and for `dismiss` the `marks` of each as listed; for a move also `even_if_from_a_system` and
        /// `even_if_signed`; and for an answer `patient`, one of `patients`. `-`
        /// reads standard input. The reason names no identifier.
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
        versions: Vec<String>,
        to: Uuid,
        decided_by: String,
        reason: String,
        #[serde(default)]
        even_if_from_a_system: bool,
        #[serde(default)]
        even_if_signed: bool,
    },
    /// Moved documents come back.
    Back {
        objects: Vec<Uuid>,
        decided_by: String,
        reason: String,
    },
    /// Documents that came back with a restore belong there.
    Keep {
        objects: Vec<Uuid>,
        decided_by: String,
        reason: String,
    },
    /// The copies need nothing of what was set on the documents after their move.
    Dismiss {
        objects: Vec<Uuid>,
        marks: Vec<String>,
        decided_by: String,
        reason: String,
    },
    /// No document stands in it any more.
    Empty { decided_by: String, reason: String },
    /// The record is this patient's.
    Answer {
        patient: String,
        decided_by: String,
        reason: String,
    },
    /// Nobody can tell whose the record is.
    Nobody { decided_by: String, reason: String },
    /// The answer given here before does not hold.
    Withdraw { decided_by: String, reason: String },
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
                versions,
                to,
                decided_by,
                reason,
                even_if_from_a_system,
                even_if_signed,
            } => {
                let sorted = Sorted {
                    versions,
                    to: Some(*to),
                    reason,
                    even_if_from_a_system: *even_if_from_a_system,
                    decided_by,
                    even_if_signed: *even_if_signed,
                };
                Box::pin(service.sort_record_in_doubt(ehr_id, sorted)).await
            }
            Self::Back {
                objects,
                decided_by,
                reason,
            } => {
                let why = (decided_by.as_str(), reason.as_str());
                Box::pin(service.take_back_into_record_in_doubt(ehr_id, objects, why)).await
            }
            Self::Keep {
                objects,
                decided_by,
                reason,
            } => {
                let why = (decided_by.as_str(), reason.as_str());
                Box::pin(service.keep_documents_back(ehr_id, objects, why)).await
            }
            Self::Dismiss {
                objects,
                marks,
                decided_by,
                reason,
            } => {
                let why = (decided_by.as_str(), reason.as_str());
                Box::pin(service.dismiss_in_doubt(ehr_id, (objects, marks), why)).await
            }
            Self::Empty { decided_by, reason } => {
                Box::pin(service.record_in_doubt_is_empty(ehr_id, (decided_by, reason))).await
            }
            Self::Answer {
                patient,
                decided_by,
                reason,
            } => {
                let why = (decided_by.as_str(), reason.as_str());
                Box::pin(service.answer_record_in_doubt(ehr_id, Some(patient), why)).await
            }
            Self::Nobody { decided_by, reason } => {
                Box::pin(service.answer_record_in_doubt(ehr_id, None, (decided_by, reason))).await
            }
            Self::Withdraw { decided_by, reason } => {
                Box::pin(service.withdraw_answer_in_doubt(ehr_id, (decided_by, reason))).await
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
const DECISION: &str = "a decision: a JSON object of decision (move, back, keep, dismiss, empty, \
                        answer, nobody or withdraw), decided_by and reason, for a way back, keep and \
                        dismiss objects, for dismiss also marks, for a move versions (the version_uid of each document as it was read), to, \
                        even_if_from_a_system and even_if_signed, and for an answer patient";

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
            r#"{"decision":"move","versions":["OBJECT::a::1"],"to":"OBJECT","decided_by":"a clinician","reason":"theirs"}"#,
            r#"{"decision":"back","objects":["OBJECT"],"decided_by":"a clinician","reason":"not theirs"}"#,
            r#"{"decision":"empty","decided_by":"a clinician","reason":"all moved"}"#,
            r#"{"decision":"answer","patient":"p","decided_by":"a clinician","reason":"theirs"}"#,
            r#"{"decision":"nobody","decided_by":"a clinician","reason":"of both"}"#,
            r#"{"decision":"withdraw","decided_by":"a clinician","reason":"a mix-up"}"#,
            r#"{"decision":"keep","objects":["OBJECT"],"decided_by":"a clinician","reason":"of this patient"}"#,
        ] {
            assert!(read(taken).is_ok(), "{taken}");
        }
        for refused in [
            r#"{"decision":"move","versions":["OBJECT::a::1"],"decided_by":"a clinician","reason":"no record named"}"#,
            r#"{"decision":"move","objects":["OBJECT"],"to":"OBJECT","decided_by":"a clinician","reason":"no version"}"#,
            r#"{"decision":"move","versions":["OBJECT::a::1"],"to":"OBJECT","reason":"nobody named"}"#,
            r#"{"decision":"back","objects":["OBJECT"],"reason":"nobody named"}"#,
            r#"{"decision":"empty","reason":"nobody named"}"#,
            r#"{"decision":"answer","decided_by":"a clinician","reason":"no patient"}"#,
            r#"{"decision":"empty"}"#,
            r#"{"decision":"withdraw","reason":"nobody named"}"#,
            r#"{"decision":"empty","objects":["OBJECT"],"decided_by":"a clinician","reason":"why"}"#,
            r#"{"decision":"leave","objects":["OBJECT"],"decided_by":"a clinician","reason":"why"}"#,
            r#"{"decision":"keep","decided_by":"a clinician","reason":"no document"}"#,
            r#"{"decision":"keep","objects":["OBJECT"],"reason":"nobody named"}"#,
        ] {
            assert!(read(refused).is_err(), "{refused}");
        }
    }
}
