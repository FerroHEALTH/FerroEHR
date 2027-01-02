// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The selector identifiers every live `PERSON` head holds, bound or not.
//!
//! A fill holds each value to one party by them, and the pre-flight reports
//! them. No openEHR spec governs the side table: our own design.

use std::collections::{BTreeMap, BTreeSet};

use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::{DELETED, stored_heads};
use crate::party_binding::{BindingMapping, joined};
use crate::storage::error::StorageError;
use crate::versioning::Kind;

/// One selector identifier of a live `PERSON` head, as the unique indexes
/// compare it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct HeldSelector {
    /// `key`, `user_name` or `external_id`.
    pub selector: &'static str,
    /// The `DV_IDENTIFIER.issuer`; empty for a `userName`, which is unique
    /// across issuers.
    pub issuer: String,
    /// The compared value: the canonical key, the folded `userName`, or the
    /// `externalId`.
    pub value: String,
    /// The `PERSON`'s container.
    pub party_id: Uuid,
}

/// Every selector identifier of every live `PERSON` head of a mapped
/// template, whether or not it binds, on `tx`: what [`super::refill`] would hold
/// each value to one party by.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn held_selectors(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
) -> Result<Vec<HeldSelector>, StorageError> {
    let mut out = Vec::new();
    let mut after = None;
    loop {
        let page = stored_heads(tx, mapping, Kind::Person, None, after).await?;
        let Some(last) = page.last() else {
            break;
        };
        after = Some(last.vo_id);
        let start = out.len();
        let mut names = Vec::new();
        for head in &page {
            let Some(facts) = head
                .facts
                .as_ref()
                .filter(|_| head.lifecycle_state != DELETED)
            else {
                continue;
            };
            if !facts
                .template
                .as_ref()
                .is_some_and(|t| mapping.persons.contains_key(t))
            {
                continue;
            }
            for (selector, identifier) in &facts.identifiers {
                let (issuer, value) = match *selector {
                    "key" => (identifier.issuer.clone(), identifier.canonical()),
                    "user_name" => {
                        names.push(identifier.id.clone());
                        (String::new(), identifier.id.clone())
                    }
                    _ => (identifier.issuer.clone(), identifier.id.clone()),
                };
                out.push(HeldSelector {
                    selector,
                    issuer,
                    value,
                    party_id: head.vo_id,
                });
            }
        }
        let folded = fold(tx, &names).await?;
        for held in out
            .iter_mut()
            .skip(start)
            .filter(|h| h.selector == "user_name")
        {
            if let Some(value) = folded.get(&held.value) {
                held.value.clone_from(value);
            }
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// The merges nobody confirmed that keep a key from being written by a fill under `mapping`,
/// of `issuer` alone when one is given: each by its id, where a `PERSON` that holds a record
/// by it carries a key that does not bind yet and would. One binds by a live row in a key
/// space that is active: a commit writes the rows of one that is not as well. A key of an
/// issuer `mapping` has no key space for binds nowhere.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn kept_from(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    issuer: Option<&str>,
) -> Result<Vec<Uuid>, StorageError> {
    let holders = joined::everybody(tx).await?;
    let mut persons: Vec<Uuid> = holders.iter().map(|(person, _)| *person).collect();
    persons.dedup();
    if persons.is_empty() {
        return Ok(Vec::new());
    }
    let live: BTreeSet<(Uuid, String, String)> = sqlx::query_as(
        "SELECT b.party_id, b.issuer, b.value FROM binding_identifier b \
           JOIN binding_key_space s ON s.issuer = b.issuer AND s.state = 'active' \
         WHERE b.selector = 'key' AND b.retired_at IS NULL AND b.party_id = ANY ($1)",
    )
    .bind(&persons)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();
    let spaces = mapping.key_spaces();
    let heads = stored_heads(tx, mapping, Kind::Person, Some(&persons), None).await?;
    let anew: BTreeSet<Uuid> = heads
        .iter()
        .filter(|head| head.lifecycle_state != DELETED)
        .filter(|head| {
            head.facts.as_ref().is_some_and(|facts| {
                joined::keys(mapping, facts)
                    .into_iter()
                    .filter(|(of, _)| {
                        spaces.contains(of) && issuer.is_none_or(|issuer| of == issuer)
                    })
                    .any(|(of, value)| !live.contains(&(head.vo_id, of, value)))
            })
        })
        .map(|head| head.vo_id)
        .collect();
    let merges: BTreeSet<Uuid> = holders
        .into_iter()
        .filter(|(person, _)| anew.contains(person))
        .map(|(_, merge)| merge)
        .collect();
    Ok(merges.into_iter().collect())
}

/// The fold of each of `values`, as `party.binding_fold` compares a
/// `userName`.
async fn fold(
    tx: &mut PgConnection,
    values: &[String],
) -> Result<BTreeMap<String, String>, StorageError> {
    if values.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows = sqlx::query(
        "SELECT DISTINCT v, party.binding_fold(v) AS folded FROM unnest($1::text[]) AS t(v)",
    )
    .bind(values)
    .fetch_all(&mut *tx)
    .await?;
    let mut out = BTreeMap::new();
    for row in rows {
        out.insert(row.try_get("v")?, row.try_get("folded")?);
    }
    Ok(out)
}
