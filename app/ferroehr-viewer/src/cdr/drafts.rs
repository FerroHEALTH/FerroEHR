// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The drafts of a record that stand over a finished version.
//!
//! A new version replaces the one before it in every list, a draft too (RM
//! 1.2.0 common, "Version Lifecycle"), so what its author finished earlier is
//! out of sight until the draft is done. The drafts are one query and the
//! finished versions beneath them a second, which is asked only for drafts
//! that are no first version.

use std::collections::BTreeMap;

use uuid::Uuid;

use crate::cdr::composition::VersionUid;
use crate::cdr::lifecycle::Draft;
use crate::cdr::query::Scope;
use crate::cdr::record::{Entries, MOST};
use crate::cdr::{Cdr, CdrError, Credential};

/// The compositions of a record whose latest version is a draft, the one
/// committed last first: `553|incomplete|` or `801|abandoned|`.
pub const DRAFTS: &str = "SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, \
     c/name/value \
     FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
     WHERE e/ehr_id/value = $ehr_id \
     AND (v/lifecycle_state/defining_code/code_string = '553' \
     OR v/lifecycle_state/defining_code/code_string = '801') \
     ORDER BY v/commit_audit/time_committed/value DESC LIMIT 201";

/// The most drafts whose finished version is read.
pub const MOST_DRAFTS: usize = 20;

/// A draft that stands over a finished version of the same composition.
#[derive(Clone, PartialEq, Eq)]
pub struct OverFinished {
    /// The draft, the composition's latest version.
    pub uid: VersionUid,
    /// The composition's name in the draft.
    pub name: Option<String>,
    /// The draft's state.
    pub draft: Draft,
    /// The latest finished version, `532|complete|`.
    pub finished: VersionUid,
}

impl std::fmt::Debug for OverFinished {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OverFinished")
            .field("uid", &self.uid)
            .field("draft", &self.draft)
            .field("finished", &self.finished)
            .finish_non_exhaustive()
    }
}

/// The drafts over a finished version, and whether the record can hold more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drafts {
    /// The drafts, the one committed last first.
    pub rows: Vec<OverFinished>,
    /// Whether the record holds more drafts than were read.
    pub more: bool,
}

/// The query of the finished versions of `count` compositions, the one
/// committed last first; `$object0` and on are their versioned objects.
fn finished(count: usize) -> String {
    let objects: Vec<String> = (0..count)
        .map(|index| format!("vo/uid/value = $object{index}"))
        .collect();
    format!(
        "SELECT v/uid/value \
         FROM EHR e CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v[ALL_VERSIONS] \
         CONTAINS COMPOSITION c \
         WHERE e/ehr_id/value = $ehr_id \
         AND v/lifecycle_state/defining_code/code_string = '532' \
         AND ({}) \
         ORDER BY v/commit_audit/time_committed/value DESC",
        objects.join(" OR ")
    )
}

/// The version id `text` names.
///
/// # Errors
/// Returns [`CdrError::Shape`] for a text of another form.
fn version(text: Option<&str>) -> Result<VersionUid, CdrError> {
    text.and_then(|text| text.parse().ok())
        .ok_or(CdrError::Shape)
}

impl Cdr {
    /// Reads the drafts of the EHR `ehr_id` that stand over a finished version,
    /// each with the latest finished one.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for a result set of another shape, and the
    /// errors of [`Cdr::query`].
    pub async fn drafts(&self, credential: &Credential, ehr_id: Uuid) -> Result<Drafts, CdrError> {
        let Entries { rows, mut more } = self.entries(credential, DRAFTS, ehr_id, MOST).await?;
        let mut later = Vec::new();
        for row in rows {
            let uid = version(row.composition.as_deref())?;
            let draft = row.draft.ok_or(CdrError::Shape)?;
            // NOTE: BASE 1.2.0, VERSION_TREE_ID: the first version of an object is `1`.
            if uid.number() != Some(1) {
                later.push((uid, draft, row.cells.into_iter().next().flatten()));
            }
        }
        more |= later.len() > MOST_DRAFTS;
        later.truncate(MOST_DRAFTS);
        if later.is_empty() {
            return Ok(Drafts {
                rows: Vec::new(),
                more,
            });
        }
        let parameters: BTreeMap<String, String> = later
            .iter()
            .enumerate()
            .map(|(index, (uid, ..))| (format!("object{index}"), uid.object().to_string()))
            .collect();
        let set = self
            .query(
                credential,
                Scope::Record(ehr_id),
                &finished(later.len()),
                &parameters,
            )
            .await?;
        let mut latest: BTreeMap<Uuid, VersionUid> = BTreeMap::new();
        for row in &set.rows {
            let uid = version(row.first().and_then(|cell| cell.as_str()))?;
            latest.entry(uid.object()).or_insert(uid);
        }
        let rows = later
            .into_iter()
            .filter_map(|(uid, draft, name)| {
                // A composition without a finished version was never finished: its draft hides none.
                let finished = latest.remove(&uid.object())?;
                Some(OverFinished {
                    uid,
                    name,
                    draft,
                    finished,
                })
            })
            .collect();
        Ok(Drafts { rows, more })
    }
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;

    use super::{DRAFTS, MOST_DRAFTS, finished};

    #[test]
    fn the_drafts_and_their_finished_versions_parse() {
        for aql in [DRAFTS.to_owned(), finished(1), finished(MOST_DRAFTS)] {
            assert!(parse_str(&aql).is_ok(), "{aql}");
        }
    }
}
