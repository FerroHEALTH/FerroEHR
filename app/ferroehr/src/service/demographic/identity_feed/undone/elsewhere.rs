// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A document the system that wrote it has moved itself (#8332).
//!
//! The move of a document a connected system wrote belongs in that system. Such a
//! move ends here as every move does: the document is deleted, and the deletion's
//! audit names the version it became. A review reads that audit, so it shows the
//! document as moved and asks nobody about it again. The version named has to
//! stand in a record of the other person; with any other the document waits for a
//! person. No openEHR spec governs this: our own design.

use std::collections::BTreeMap;

use uuid::Uuid;

use super::{Decided, Document, Side, source};
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::undone_merge::{deletions_described, holders};
use crate::versioning::object_version_id::parse_object_version_id;

/// How the audit of a deletion that ends a move begins; the version the document
/// became follows, then a full stop and the reason.
pub(super) const MOVED_TO: &str = "Moved after an undone merge to ";

/// The version and the reason `description`, the audit of a deletion that ends a
/// move, names.
fn read(description: &str) -> Option<(&str, &str)> {
    let named = description.strip_prefix(MOVED_TO)?;
    let (version, reason) = named.split_once(char::is_whitespace).unwrap_or((named, ""));
    Some((version.strip_suffix('.').unwrap_or(version), reason.trim()))
}

impl FerroEhrService {
    /// Notes on each of `documents` nobody decided on here that it was moved into
    /// one of the other person's `records` by the system that wrote it.
    pub(super) async fn note_moves(
        &self,
        records: &BTreeMap<EhrId, Side>,
        documents: &mut [Document],
    ) -> Result<(), ServiceError> {
        let deleted: Vec<VoId> = documents
            .iter()
            .filter(|document| document.deleted && document.decided.is_none())
            .map(|document| VoId(document.object_id))
            .collect();
        if deleted.is_empty() {
            return Ok(());
        }
        let described = deletions_described(&self.pool, &deleted, MOVED_TO).await?;
        let moves: Vec<(Uuid, VoId, Decided)> = described
            .into_iter()
            .filter_map(|deletion| {
                let (version, reason) = read(&deletion.description)?;
                // NOTE: our own design, an audit is free text: one that names no version is no
                // move, and the document stays with the undecided.
                let (became, _, _) = parse_object_version_id(version).ok()?;
                let decided = Decided {
                    decided_by: None,
                    decision: "move".to_owned(),
                    reason: reason.to_owned(),
                    by: source::name(&deletion.committer).unwrap_or(deletion.system_id),
                    at: deletion.committed_at.to_jiff(),
                    unfinished: false,
                    to_ehr_id: None,
                    moved_to: Some(version.to_owned()),
                    warning: None,
                };
                Some((deletion.vo_id.0, VoId(became), decided))
            })
            .collect();
        let became: Vec<VoId> = moves.iter().map(|(_, became, _)| *became).collect();
        let holders = holders(&self.pool, &became).await?;
        for (object, became, decided) in moves {
            let Some(document) = documents.iter_mut().find(|d| d.object_id == object) else {
                continue;
            };
            let to = holders.get(&became.0).filter(|ehr| {
                records
                    .get(ehr)
                    .is_some_and(|side| *side != document.record_of)
            });
            if let Some(to) = to {
                document.decided = Some(Decided {
                    to_ehr_id: Some(to.0),
                    ..decided
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_audit_of_a_move_names_the_version_and_the_reason() {
        let version = "8849182c-82ad-4088-a07f-48ead4180515::cdr.example.org::1";
        assert_eq!(
            read(&format!("{MOVED_TO}{version}. It is theirs.")),
            Some((version, "It is theirs."))
        );
        assert_eq!(read(&format!("{MOVED_TO}{version}.")), Some((version, "")));
        assert_eq!(read("Entered in error"), None);
    }
}
