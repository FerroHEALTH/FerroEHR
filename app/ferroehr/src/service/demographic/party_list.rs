// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party list: a page of the parties the caller may read, each told
//! apart from the next by its type, its own name, what identifies it, what
//! it grants and whose role it is.
//!
//! RM demographic `ROLE.performer` names the party that performs a role and
//! `ACTOR.roles` the roles an actor lists; the list reads those parties too
//! and says of each what it says of a row. A party the caller may not read is
//! neither a row nor named beside one: a policy party is an administrator's
//! (`party_binding::protect`), as in demographic AQL. No openEHR spec
//! governs a list of parties: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::party_binding::summary::PartySummary;
use crate::service::FerroEhrService;
use crate::service::demographic::support::kind_of;
use crate::service::demographic::types::PartyKind;
use crate::storage::party_list::{self, PartyFilter, PartyRow};

/// What the caller asks for.
#[derive(Clone, PartialEq, Eq)]
pub struct PartyListRequest {
    /// A part of a name in any case, or a whole identifier.
    pub search: Option<String>,
    /// One party, by its version container.
    pub uid: Option<Uuid>,
    /// One kind of party, every kind when `None`.
    pub kind: Option<PartyKind>,
    /// How many parties of the list come before the page.
    pub offset: u32,
    /// The most parties the page holds.
    pub limit: u16,
}

impl fmt::Debug for PartyListRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PartyListRequest")
            .field("search", &self.search.is_some())
            .field("uid", &self.uid)
            .field("kind", &self.kind)
            .field("offset", &self.offset)
            .field("limit", &self.limit)
            .finish()
    }
}

/// One party with what a list says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Described {
    /// The party's version container.
    pub id: Uuid,
    /// Its class.
    pub kind: PartyKind,
    /// What the list says of it.
    pub summary: PartySummary,
    /// Since when it is archived, when it is.
    pub archived_at: Option<jiff::Timestamp>,
}

/// One row of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartyEntry {
    /// The party.
    pub party: Described,
    /// The party that performs it, for a `ROLE` whose performer the caller
    /// may read.
    pub performer: Option<Described>,
    /// The roles it lists that the caller may read, in the party's order.
    pub roles: Vec<Described>,
}

/// A page of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartyPage {
    /// The parties, the newest commit first.
    pub entries: Vec<PartyEntry>,
    /// How many parties the whole list holds.
    pub total: u64,
}

impl FerroEhrService {
    /// The page `request` asks for.
    ///
    /// # Errors
    /// The store failures, and an internal fault for a stored body that does
    /// not read.
    pub async fn party_list(&self, request: &PartyListRequest) -> Result<PartyPage, ServiceError> {
        let name = request.search.as_deref().map(str::to_lowercase);
        let policy_parties = self.policy_parties_shown();
        let filter = PartyFilter {
            name: name.as_deref(),
            identifier: request.search.as_deref(),
            id: request.uid,
            kind: request.kind,
            policy_parties,
        };
        // NOTE: FerroEHR #5879; a request holds one connection of a pool at a time,
        // so the reads of one page run one after the other on it.
        let mut conn = acquire(&self.demographic_pool).await?;
        let rows = party_list::party_page(
            &mut conn,
            filter,
            i64::from(request.offset),
            i64::from(request.limit),
        )
        .await?;
        let total = party_list::party_count(&mut conn, filter).await?;
        let parties = rows
            .iter()
            .map(|row| self.described(row))
            .collect::<Result<Vec<_>, _>>()?;
        let beside: Vec<Uuid> = parties
            .iter()
            .flat_map(|party| party.summary.performer.iter().chain(&party.summary.roles))
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let named = party_list::named_parties(&mut conn, &beside, policy_parties)
            .await?
            .iter()
            .map(|row| Ok((row.id, self.described(row)?)))
            .collect::<Result<BTreeMap<_, _>, ServiceError>>()?;
        Ok(PartyPage {
            entries: parties
                .into_iter()
                .map(|party| PartyEntry {
                    performer: party
                        .summary
                        .performer
                        .and_then(|id| named.get(&id).cloned()),
                    roles: party
                        .summary
                        .roles
                        .iter()
                        .filter_map(|id| named.get(id).cloned())
                        .collect(),
                    party,
                })
                .collect(),
            total,
        })
    }

    /// What the list says of `row`.
    fn described(&self, row: &PartyRow) -> Result<Described, ServiceError> {
        let summary = self
            .binding
            .party_summary(kind_of(row.kind), &row.body)
            .map_err(|e| ServiceError::internal("read a stored party body", e))?;
        Ok(Described {
            id: row.id,
            kind: row.kind,
            summary,
            archived_at: row.archived_at,
        })
    }
}
