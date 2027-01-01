// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr pmir undone-merges`, `undone-merge` and `decide`: what was written
//! to the records of two patients while they were merged, and a person's
//! decision on each document (#8332).
//!
//! PMIR leaves the Consumer's handling of an undone merge to its capabilities
//! (PMIR 1.6.0 §2:3.93.4.1.3): our own design.

use std::path::{Path, PathBuf};

use clap::Subcommand;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::undone::Review;
use ferroehr::service::demographic::identity_feed::undone::moving::Order;
use ferroehr::service::operator::Act;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use serde::Deserialize;
use uuid::Uuid;

use crate::operator::{Operator, document, text};

/// The `ferroehr pmir …` subcommands on the merges that were undone.
#[derive(Debug, Subcommand)]
pub enum UndoneCmd {
    /// Print the undone merges as JSON, those with something to decide first.
    UndoneMerges {
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Print as JSON what was written to the records of the two patients while
    /// one merge stood: each document with who wrote it, through which system,
    /// and why it cannot be moved. The access log names each record as read.
    UndoneMerge {
        /// The undone merge's id, as `undone-merges` prints it.
        merge_id: Uuid,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Decide on documents written while a merge stood, and print the review
    /// as it stands then. `leave` keeps each where it is, and with no `objects`
    /// closes a review that has none left to decide on. `move` writes each into
    /// the other patient's record and then deletes it here. `dismiss` says that
    /// the copies of moved documents under `not_on_copy` need no restriction or
    /// hold that was set after the move.
    Decide {
        /// The undone merge's id.
        merge_id: Uuid,
        /// The file with the decision, a JSON object of `decision` (`leave`,
        /// `move` or `dismiss`), `objects`, `reason`, for a move `to` (the EHR, where the
        /// other patient has more than one) and `even_if_from_a_system`, and for
        /// `dismiss` the `marks` of each document as they are listed; `-`
        /// reads standard input. The reason names no identifier.
        #[arg(long, value_name = "FILE", default_value = "-")]
        input: PathBuf,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
}

/// What a person decides on documents of an undone merge.
#[derive(Debug, Deserialize)]
#[serde(tag = "decision", rename_all = "lowercase", deny_unknown_fields)]
enum MergeDecision {
    /// They stay where they stand.
    Leave {
        #[serde(default)]
        objects: Vec<Uuid>,
        reason: String,
    },
    /// They go into the other patient's record.
    Move {
        objects: Vec<Uuid>,
        to: Option<Uuid>,
        reason: String,
        #[serde(default)]
        even_if_from_a_system: bool,
    },
    /// The copies need nothing of what was set on the documents after their move.
    Dismiss {
        objects: Vec<Uuid>,
        marks: Vec<String>,
        reason: String,
    },
}

impl MergeDecision {
    /// Carries this decision out on the undone merge `id`.
    async fn carry_out(
        &self,
        service: &FerroEhrService,
        id: Uuid,
    ) -> Result<Review, ferroehr::error::ServiceError> {
        match self {
            Self::Leave { objects, reason } => {
                Box::pin(service.undone_merge_leave(id, objects, reason)).await
            }
            Self::Move {
                objects,
                to,
                reason,
                even_if_from_a_system,
            } => {
                let order = Order {
                    objects,
                    to: *to,
                    reason,
                    even_if_from_a_system: *even_if_from_a_system,
                };
                Box::pin(service.undone_merge_move(id, order)).await
            }
            Self::Dismiss {
                objects,
                marks,
                reason,
            } => Box::pin(service.undone_merge_dismiss(id, (objects, marks), reason)).await,
        }
    }
}

/// Runs one step of the review of the undone merges and prints its answer.
///
/// # Errors
/// A decision that does not read, no such merge or document, a document that
/// cannot be moved or was decided on, or a failure of the store.
#[expect(
    clippy::print_stdout,
    reason = "the answer is the subcommand's output (.claude/rules/reliability.md §tools)"
)]
pub(super) async fn run(
    cmd: &UndoneCmd,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let answer = match cmd {
        UndoneCmd::UndoneMerges { operator } => {
            let act = act("admin_undone_merges_list", EventActionCode::Read, None);
            let listed = crate::operator::run(operator, file, sets, async |session, _| {
                Ok(session.act(act, session.service.undone_merges()).await?)
            })
            .await?;
            serde_json::to_string_pretty(&listed)?
        }
        UndoneCmd::UndoneMerge { merge_id, operator } => {
            let act = act(
                "admin_undone_merge_get",
                EventActionCode::Read,
                Some(merge_id),
            );
            let review = crate::operator::run(operator, file, sets, async |session, _| {
                let work = session.service.undone_merge(*merge_id);
                Ok(session.act(act, work).await?)
            })
            .await?;
            serde_json::to_string_pretty(&review)?
        }
        UndoneCmd::Decide {
            merge_id,
            input,
            operator,
        } => {
            let decision: MergeDecision = document(&text(input).await?, DECISION)?;
            let act = act(
                "admin_undone_merge_decide",
                EventActionCode::Update,
                Some(merge_id),
            );
            let review = crate::operator::run(operator, file, sets, async |session, _| {
                let work = decision.carry_out(&session.service, *merge_id);
                Ok(session.act(act, work).await?)
            })
            .await?;
            serde_json::to_string_pretty(&review)?
        }
    };
    println!("{answer}");
    Ok(())
}

/// What a decision is, for a refusal of one that does not read.
const DECISION: &str = "a decision: a JSON object of decision (leave, move or dismiss), objects \
                        and reason, for a move to and even_if_from_a_system, and for dismiss marks";

/// What a step of the review is recorded as.
fn act(operation: &'static str, action: EventActionCode, merge_id: Option<&Uuid>) -> Act {
    Act {
        operation,
        action,
        object: ObjectClass::Demographic,
        object_id: merge_id.map(Uuid::to_string),
    }
}

#[cfg(test)]
mod tests {
    use super::{DECISION, MergeDecision};
    use crate::operator::document;

    const OBJECT: &str = "0d6c7f1e-3b7a-4c2e-9f61-2a8e5d4c3b21";

    /// `decision` with its `OBJECT` placeholder filled in, read as a file is.
    fn read(decision: &str) -> anyhow::Result<MergeDecision> {
        document(&decision.replace("OBJECT", OBJECT), DECISION)
    }

    /// A review with nothing left to decide on is closed with no objects.
    #[test]
    fn a_decision_leaves_or_moves_with_a_reason() {
        for taken in [
            r#"{"decision":"leave","reason":"nothing to move"}"#,
            r#"{"decision":"leave","objects":["OBJECT"],"reason":"theirs"}"#,
            r#"{"decision":"move","objects":["OBJECT"],"reason":"the other's"}"#,
            r#"{"decision":"move","objects":["OBJECT"],"reason":"r","to":"OBJECT","even_if_from_a_system":true}"#,
            r#"{"decision":"dismiss","objects":["OBJECT"],"marks":["restriction"],"reason":"why"}"#,
        ] {
            assert!(read(taken).is_ok(), "{taken}");
        }
    }

    /// Only a move names a record, and nothing but ids stands in `objects`.
    #[test]
    fn a_decision_that_is_neither_is_refused() {
        for refused in [
            r#"{"objects":["OBJECT"],"reason":"why"}"#,
            r#"{"decision":"leave","objects":["OBJECT"]}"#,
            r#"{"decision":"leave","reason":"why","to":"OBJECT"}"#,
            r#"{"decision":"delete","objects":["OBJECT"],"reason":"why"}"#,
            r#"{"decision":"move","reason":"why"}"#,
            r#"{"decision":"dismiss","marks":["restriction"],"reason":"why"}"#,
            r#"{"decision":"dismiss","objects":["OBJECT"],"reason":"why"}"#,
            r#"{"decision":"move","objects":["composition"],"reason":"why"}"#,
            r#"{"decision":"move","objects":"OBJECT","reason":"why"}"#,
            r#"{"decision":"move","objects":["OBJECT"],"reason":"r","to":"Jane"}"#,
            r#"{"decision":"move","objects":["OBJECT"],"reason":"r","even_if_from_a_system":"yes"}"#,
        ] {
            assert!(read(refused).is_err(), "{refused}");
        }
    }
}
