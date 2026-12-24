// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party page's reads: the party, the parties that hold a relationship
//! with it as target, the names of the parties on the other end and its
//! versions.
//!
//! A relationship is held in its source party, or stored on its own: a coded
//! membership, care relationship, representation or kinship, and any written
//! as such. The two never overlap, and each has its own query.
//!
//! A page's address names the party by its versioned-object id alone, so
//! the party of any class is the latest version of its `VERSIONED_PARTY`
//! (`GET /demographic/versioned_party/{uid}/version`), which the CDR serves
//! from its archive too; its versions are the same resource's
//! `revision_history`. The parties that hold a relationship with it as
//! target and the parties named on the other end are the CDR's demographic
//! AQL (`POST {api}query/aql` rooted at `PARTY`, FerroEHR's extension of
//! QUERY 1.1), which leaves archived parties out. Every id a query compares
//! is a query parameter. The CDR writes every read to its access log.

use std::collections::{BTreeMap, BTreeSet};

use http::{Method, StatusCode};
use openehr_its::rest::client::Request;
use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use serde::Deserialize as _;
use uuid::Uuid;

use crate::cdr::parties::object_id;
use crate::cdr::party_name::party_name;
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential};

/// The parties that hold a relationship whose target is `$party`.
const SOURCES: &str = "SELECT p FROM PARTY p WHERE p/relationships/target/id/value = $party \
     ORDER BY p/uid/value";

/// How many parties [`SOURCES`] has.
const SOURCES_COUNT: &str = "SELECT COUNT(p/uid/value) FROM PARTY p \
     WHERE p/relationships/target/id/value = $party";

/// The relationships the CDR stores on their own with `$party` at either end:
/// a query rooted at `PARTY` reaches only those a party's version holds.
const APART: &str = "SELECT r FROM PARTY_RELATIONSHIP r \
     WHERE r/source/id/value = $party OR r/target/id/value = $party \
     ORDER BY r/uid/value";

/// The rows a page takes of one query's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rows {
    /// The rows before them.
    pub offset: u64,
    /// How many, none when `0`.
    pub limit: u64,
}

impl Rows {
    /// `aql` over these rows alone.
    fn of(self, aql: &str) -> String {
        format!("{aql} LIMIT {} OFFSET {}", self.limit, self.offset)
    }
}

/// The most parties one query names.
pub const MOST_NAMED: usize = 50;

/// The `LIKE` pattern of every version of the party `uid`.
fn versions_of(uid: &str) -> String {
    format!("{uid}::*")
}

/// The whole parties of `set`, one per row of one cell.
///
/// # Errors
/// Returns [`CdrError::Shape`] when a row is not one party.
pub fn parties(set: &ResultSet) -> Result<Vec<Party>, CdrError> {
    set.rows
        .iter()
        .map(|row| match row.as_slice() {
            [cell] => Party::deserialize(cell).map_err(|_unread| CdrError::Shape),
            _ => Err(CdrError::Shape),
        })
        .collect()
}

impl Cdr {
    /// Reads the latest version of the party `uid`, whatever its class and
    /// whether or not it is archived, or `None` when the CDR holds no such
    /// party or its latest version is a deletion.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200` and `404`, and
    /// the errors of the call.
    pub async fn party_of_any_kind(
        &self,
        credential: &Credential,
        uid: Uuid,
    ) -> Result<Option<Party>, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("/demographic/versioned_party/{uid}/version"),
        );
        match self
            .send::<OriginalVersion<Party>>(request, credential)
            .await
        {
            Ok(version) => Ok(version.data),
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Counts the parties that hold a relationship with the party `uid` as
    /// its target.
    ///
    /// # Errors
    /// Returns the errors of [`Cdr::count`].
    pub async fn count_relationship_sources(
        &self,
        credential: &Credential,
        uid: Uuid,
    ) -> Result<u64, CdrError> {
        let parameters = BTreeMap::from([("party", uid.to_string())]);
        self.count(credential, Scope::Population, SOURCES_COUNT, &parameters)
            .await
    }

    /// Reads `rows` of the parties that hold a relationship with the party
    /// `uid` as its target; no row asks the CDR nothing.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not one party, and the
    /// errors of the call.
    pub async fn relationship_sources(
        &self,
        credential: &Credential,
        uid: Uuid,
        rows: Rows,
    ) -> Result<Vec<Party>, CdrError> {
        if rows.limit == 0 {
            return Ok(Vec::new());
        }
        let parameters = BTreeMap::from([("party", uid.to_string())]);
        parties(
            &self
                .query(
                    credential,
                    Scope::Population,
                    &rows.of(SOURCES),
                    &parameters,
                )
                .await?,
        )
    }

    /// Reads the name of each party of `ids`, by its versioned-object id.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not one party, and the
    /// errors of the call.
    pub async fn party_names(
        &self,
        credential: &Credential,
        ids: &BTreeSet<String>,
    ) -> Result<BTreeMap<String, String>, CdrError> {
        let found = self.parties_of(credential, ids).await?;
        Ok(found
            .iter()
            .map(|(uid, party)| (uid.clone(), party_name(party)))
            .collect())
    }

    /// Reads each party of `ids` the user may read, by its versioned-object
    /// id, [`MOST_NAMED`] of them in one query.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not one party, and the
    /// errors of the call.
    pub async fn parties_of(
        &self,
        credential: &Credential,
        ids: &BTreeSet<String>,
    ) -> Result<BTreeMap<String, Party>, CdrError> {
        let ids: Vec<&String> = ids.iter().collect();
        let reads = ids.chunks(MOST_NAMED).map(|some| async move {
            let mut parameters = BTreeMap::new();
            let compared: Vec<String> = some
                .iter()
                .enumerate()
                .map(|(index, id)| {
                    parameters.insert(format!("p{index}"), versions_of(id));
                    format!("p/uid/value LIKE $p{index}")
                })
                .collect();
            let aql = format!("SELECT p FROM PARTY p WHERE {}", compared.join(" OR "));
            parties(
                &self
                    .query(credential, Scope::Population, &aql, &parameters)
                    .await?,
            )
        });
        Ok(futures::future::try_join_all(reads)
            .await?
            .into_iter()
            .flatten()
            .filter_map(|party| {
                let uid = object_id(crate::cdr::parties::parts(&party).uid?.value()).to_owned();
                Some((uid, party))
            })
            .collect())
    }

    /// Reads `rows` of the relationships stored on their own that the party
    /// `uid` is the source or the target of, ended ones too; no row asks the
    /// CDR nothing. The CDR leaves out a care relationship the user may not
    /// read, and logs the patient of each one it answers.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not one relationship, and
    /// the errors of the call.
    pub async fn relationships_apart(
        &self,
        credential: &Credential,
        uid: Uuid,
        rows: Rows,
    ) -> Result<Vec<PartyRelationship>, CdrError> {
        if rows.limit == 0 {
            return Ok(Vec::new());
        }
        let parameters = BTreeMap::from([("party", uid.to_string())]);
        self.query(credential, Scope::Population, &rows.of(APART), &parameters)
            .await?
            .rows
            .iter()
            .map(|row| match row.as_slice() {
                [cell] => PartyRelationship::deserialize(cell).map_err(|_unread| CdrError::Shape),
                _ => Err(CdrError::Shape),
            })
            .collect()
    }

    /// Reads the revision history of the party `uid`
    /// (`GET {api}demographic/versioned_party/{uid}/revision_history`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn party_history(
        &self,
        credential: &Credential,
        uid: Uuid,
    ) -> Result<RevisionHistory, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("/demographic/versioned_party/{uid}/revision_history"),
        );
        self.send(request, credential).await
    }
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;

    use super::{APART, Rows, SOURCES, SOURCES_COUNT};

    #[test]
    fn every_party_page_query_parses() {
        let rows = Rows {
            offset: 25,
            limit: 25,
        };
        for aql in [
            SOURCES_COUNT,
            rows.of(SOURCES).as_str(),
            rows.of(APART).as_str(),
            "SELECT p FROM PARTY p WHERE p/uid/value LIKE $p0 OR p/uid/value LIKE $p1",
        ] {
            assert!(parse_str(aql).is_ok(), "{aql}");
        }
    }

    #[test]
    fn a_party_is_matched_by_every_version_of_its_id() {
        assert_eq!(
            super::versions_of("1f00aa00-0000-4000-8000-000000000002"),
            "1f00aa00-0000-4000-8000-000000000002::*"
        );
    }
}
