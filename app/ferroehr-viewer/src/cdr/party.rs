// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party page's reads: the party, the parties that hold a relationship
//! with it as target, the names of the parties on the other end and its
//! versions.
//!
//! A page's address names the party by its versioned-object id alone, so
//! the party of any class is the CDR's demographic AQL (`POST {api}query/aql`
//! rooted at `PARTY`, FerroEHR's extension of QUERY 1.1) matching that id's
//! versions; so are the parties that hold a relationship with it as target
//! and the parties named on the other end. The versions are the Demographic
//! API's `GET /demographic/versioned_party/{uid}/revision_history`. Every id
//! a query compares is a query parameter. The CDR writes every read to its
//! access log.

use std::collections::{BTreeMap, BTreeSet};

use http::Method;
use openehr_its::rest::client::Request;
use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::demographic::party::Party;
use serde::Deserialize as _;
use uuid::Uuid;

use crate::cdr::parties::object_id;
use crate::cdr::party_name::party_name;
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential};

/// The party whose versions match `$uid`.
const ONE: &str = "SELECT p FROM PARTY p WHERE p/uid/value LIKE $uid";

/// The parties that hold a relationship whose target is `$party`.
const SOURCES: &str = "SELECT p FROM PARTY p WHERE p/relationships/target/id/value = $party";

/// The most parties on the other end of a relationship one page names.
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
    /// Reads the latest version of the party `uid`, whatever its class, or
    /// `None` when the CDR holds no such party for the user.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when the answer is not one party, and the
    /// errors of the call.
    pub async fn party_of_any_kind(
        &self,
        credential: &Credential,
        uid: Uuid,
    ) -> Result<Option<Party>, CdrError> {
        let parameters = BTreeMap::from([("uid", versions_of(&uid.to_string()))]);
        let set = self
            .query(credential, Scope::Population, ONE, &parameters)
            .await?;
        let mut found = parties(&set)?;
        match found.len() {
            0 => Ok(None),
            1 => Ok(found.pop()),
            _ => Err(CdrError::Shape),
        }
    }

    /// Reads the parties that hold a relationship with the party `uid` as
    /// its target.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not one party, and the
    /// errors of the call.
    pub async fn relationship_sources(
        &self,
        credential: &Credential,
        uid: Uuid,
    ) -> Result<Vec<Party>, CdrError> {
        let parameters = BTreeMap::from([("party", uid.to_string())]);
        parties(
            &self
                .query(credential, Scope::Population, SOURCES, &parameters)
                .await?,
        )
    }

    /// Reads the name of each party of `ids`, by its versioned-object id, at
    /// most [`MOST_NAMED`] of them.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not one party, and the
    /// errors of the call.
    pub async fn party_names(
        &self,
        credential: &Credential,
        ids: &BTreeSet<String>,
    ) -> Result<BTreeMap<String, String>, CdrError> {
        let mut parameters = BTreeMap::new();
        let compared: Vec<String> = ids
            .iter()
            .take(MOST_NAMED)
            .enumerate()
            .map(|(index, id)| {
                parameters.insert(format!("p{index}"), versions_of(id));
                format!("p/uid/value LIKE $p{index}")
            })
            .collect();
        if compared.is_empty() {
            return Ok(BTreeMap::new());
        }
        let aql = format!("SELECT p FROM PARTY p WHERE {}", compared.join(" OR "));
        let found = parties(
            &self
                .query(credential, Scope::Population, &aql, &parameters)
                .await?,
        )?;
        Ok(found
            .iter()
            .filter_map(|party| {
                let uid = crate::cdr::parties::parts(party).uid?;
                Some((object_id(uid.value()).to_owned(), party_name(party)))
            })
            .collect())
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

    use super::{ONE, SOURCES};

    #[test]
    fn every_party_page_query_parses() {
        for aql in [
            ONE,
            SOURCES,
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
