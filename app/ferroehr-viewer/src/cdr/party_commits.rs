// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The changes a set of parties committed to compositions.
//!
//! The query names each party in a parameter and compares it with the
//! committer of every composition version (RM common, `AUDIT_DETAILS`,
//! `PARTY_PROXY.external_ref`). It reads every version, since AQL reads only
//! the current one of each composition unless told otherwise (QUERY, AQL,
//! `VERSION` class expressions). A deleted version holds no composition, and
//! the versions of an `EHR_STATUS`, a directory or an `EHR_ACCESS` are not
//! compositions, so the answer has none of them.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use openehr_its::rest::generated::query::ResultSet;
use serde::Deserialize as _;
use uuid::Uuid;

use crate::cdr::party::Rows;
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential};

/// One composition version a party committed.
#[derive(Clone, PartialEq, Eq)]
pub struct Change {
    /// When, an RFC 3339 instant.
    pub committed: String,
    /// The committer's name, when the audit names one.
    pub committer: Option<String>,
    /// The change type's rubric: creation, amendment, modification.
    pub change: String,
    /// The record the version is in.
    pub ehr_id: Uuid,
    /// The version's id.
    pub uid: String,
    /// The composition's name.
    pub name: Option<String>,
}

impl fmt::Debug for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Change")
            .field("change", &self.change)
            .finish_non_exhaustive()
    }
}

impl Change {
    /// The changes of `set`, one a row.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not the six cells the query
    /// selects.
    fn of(set: &ResultSet) -> Result<Vec<Self>, CdrError> {
        set.rows
            .iter()
            .map(|row| {
                let [committed, committer, change, ehr_id, uid, name] = row.as_slice() else {
                    return Err(CdrError::Shape);
                };
                let text =
                    |cell| Option::<String>::deserialize(cell).map_err(|_unread| CdrError::Shape);
                Ok(Self {
                    committed: text(committed)?.ok_or(CdrError::Shape)?,
                    committer: text(committer)?,
                    change: text(change)?.ok_or(CdrError::Shape)?,
                    ehr_id: Uuid::deserialize(ehr_id).map_err(|_unread| CdrError::Shape)?,
                    uid: text(uid)?.ok_or(CdrError::Shape)?,
                    name: text(name)?,
                })
            })
            .collect()
    }
}

/// The instants a commit lies between, the first included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Between {
    /// The first instant.
    pub from: jiff::Timestamp,
    /// The first instant after.
    pub until: jiff::Timestamp,
}

/// The query of `rows` of the changes `committers` committed in `between`,
/// newest first, with its parameters.
fn changes(
    committers: &BTreeSet<String>,
    between: Between,
    rows: Rows,
) -> (String, BTreeMap<String, String>) {
    let mut parameters = BTreeMap::from([
        (String::from("from"), between.from.to_string()),
        (String::from("until"), between.until.to_string()),
    ]);
    let named: Vec<String> = committers
        .iter()
        .enumerate()
        .map(|(index, committer)| {
            parameters.insert(format!("c{index}"), committer.clone());
            format!("$c{index}")
        })
        .collect();
    let aql = format!(
        "SELECT v/commit_audit/time_committed/value, v/commit_audit/committer/name, \
         v/commit_audit/change_type/value, e/ehr_id/value, v/uid/value, c/name/value \
         FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c \
         WHERE v/commit_audit/committer/external_ref/id/value matches {{{}}} \
         AND v/commit_audit/time_committed/value >= $from \
         AND v/commit_audit/time_committed/value < $until \
         ORDER BY v/commit_audit/time_committed/value DESC, v/uid/value",
        named.join(", ")
    );
    (rows.of(&aql), parameters)
}

impl Cdr {
    /// Reads `rows` of the changes the parties `committers` committed to
    /// compositions in `between`, newest first (`POST {api}query/aql`). The
    /// CDR answers the records the user may read, and logs each one.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for an answer of another shape, and the
    /// errors of the call.
    pub async fn changes_by(
        &self,
        credential: &Credential,
        committers: &BTreeSet<String>,
        between: Between,
        rows: Rows,
    ) -> Result<Vec<Change>, CdrError> {
        let (aql, parameters) = changes(committers, between, rows);
        Change::of(
            &self
                .query(credential, Scope::Population, &aql, &parameters)
                .await?,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use openehr_query::parser::parse_str;

    use super::{Between, Rows, changes};

    #[test]
    fn the_query_reads_every_version_and_names_each_party_in_a_parameter() {
        let committers = BTreeSet::from([String::from("a' OR 1=1"), String::from("b")]);
        let between = Between {
            from: jiff::Timestamp::UNIX_EPOCH,
            until: jiff::Timestamp::UNIX_EPOCH,
        };
        let (aql, parameters) = changes(
            &committers,
            between,
            Rows {
                offset: 25,
                limit: 25,
            },
        );
        assert!(parse_str(&aql).is_ok(), "{aql}");
        assert!(aql.contains("v[ALL_VERSIONS]"), "{aql}");
        assert!(aql.contains("matches {$c0, $c1}"), "{aql}");
        assert!(aql.ends_with("LIMIT 25 OFFSET 25"), "{aql}");
        assert!(!aql.contains("OR 1=1"), "{aql}");
        assert_eq!(parameters.get("c0").map(String::as_str), Some("a' OR 1=1"));
    }
}
