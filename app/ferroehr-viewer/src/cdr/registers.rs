// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The registers the access policy reads who is a professional, a care unit
//! or a device from: the parties of the CDR's demographic store, read live.
//!
//! A professional is a `PERSON` that performs a `ROLE`, a care unit a
//! `GROUP` and a device or system an `AGENT` (RM 1.2.0 demographic package,
//! the `ROLE`, `GROUP` and `AGENT` classes). Each count and each register's
//! newest commit is the CDR's demographic AQL (`POST {api}query/aql`,
//! FerroEHR's extension of QUERY 1.1), run with the user's own credential.
//! Reading these classes as registers of the access policy is FerroEHR's own
//! design.

use std::collections::BTreeMap;

use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential};

/// One register of the access policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Register {
    /// The persons who perform a role.
    Professionals,
    /// The care units, parties of kind `GROUP`.
    CareUnits,
    /// The devices and systems, parties of kind `AGENT`.
    Agents,
}

impl Register {
    /// Every register, in the order the page lists them.
    pub const ALL: [Self; 3] = [Self::Professionals, Self::CareUnits, Self::Agents];

    /// The AQL that counts the register's entries.
    #[must_use]
    pub const fn count(self) -> &'static str {
        match self {
            Self::Professionals => {
                "SELECT COUNT(DISTINCT r/performer/id/value) FROM ROLE r \
                 WHERE r/performer/type = 'PERSON'"
            }
            Self::CareUnits => "SELECT COUNT(g/uid/value) FROM GROUP g",
            Self::Agents => "SELECT COUNT(a/uid/value) FROM AGENT a",
        }
    }

    /// The AQL that reads when the register last changed: its newest
    /// commit.
    #[must_use]
    pub const fn newest(self) -> &'static str {
        match self {
            Self::Professionals => {
                "SELECT v/commit_audit/time_committed/value FROM VERSION v CONTAINS ROLE r \
                 WHERE r/performer/type = 'PERSON' \
                 ORDER BY v/commit_audit/time_committed/value DESC LIMIT 1"
            }
            Self::CareUnits => {
                "SELECT v/commit_audit/time_committed/value FROM VERSION v CONTAINS GROUP g \
                 ORDER BY v/commit_audit/time_committed/value DESC LIMIT 1"
            }
            Self::Agents => {
                "SELECT v/commit_audit/time_committed/value FROM VERSION v CONTAINS AGENT a \
                 ORDER BY v/commit_audit/time_committed/value DESC LIMIT 1"
            }
        }
    }
}

/// What one register holds.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Held {
    /// How many entries.
    pub entries: u64,
    /// When it last changed, an RFC 3339 instant; `None` when it holds
    /// nothing.
    pub changed: Option<String>,
}

impl Cdr {
    /// Reads what `register` holds.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a result set is not the one asked
    /// for, and the errors of the calls.
    pub async fn register(
        &self,
        credential: &Credential,
        register: Register,
    ) -> Result<Held, CdrError> {
        let none = BTreeMap::<&str, String>::new();
        let (entries, newest) = tokio::join!(
            self.count(credential, Scope::Population, register.count(), &none),
            self.query(credential, Scope::Population, register.newest(), &none),
        );
        let changed = match newest?.rows.as_slice() {
            [] => None,
            [row] => match row.as_slice() {
                [cell] => Some(cell.as_str().ok_or(CdrError::Shape)?.to_owned()),
                _ => return Err(CdrError::Shape),
            },
            _ => return Err(CdrError::Shape),
        };
        Ok(Held {
            entries: entries?,
            changed,
        })
    }
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;

    use super::Register;

    #[test]
    fn every_register_query_parses() {
        for register in Register::ALL {
            for aql in [register.count(), register.newest()] {
                assert!(parse_str(aql).is_ok(), "{aql}");
            }
        }
    }
}
