// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Row I/O of the party list on the party pool: a page of the current
//! parties, their count, and the current bodies of named ones.
//!
//! Every read leaves out what demographic AQL leaves out: a deleted party, a
//! party under restriction of processing, and a policy party
//! ([`crate::party_binding::policy_mark`]) unless the caller may read those.
//! No openEHR spec governs a list of parties: our own design.

use std::fmt;

use sqlx::{PgConnection, Row};
use uuid::Uuid;

use crate::service::demographic::types::PartyKind;
use crate::storage::error::StorageError;

/// What a page of the list keeps.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PartyFilter<'a> {
    /// A part of a name in lower case, compared with every text of the
    /// identities.
    pub name: Option<&'a str>,
    /// A whole identifier, compared with every `DV_IDENTIFIER` of the details.
    pub identifier: Option<&'a str>,
    /// One party, by its version container.
    pub id: Option<Uuid>,
    /// One kind of party, every kind when `None`.
    pub kind: Option<PartyKind>,
    /// Whether the policy parties are kept.
    pub policy_parties: bool,
}

impl fmt::Debug for PartyFilter<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PartyFilter")
            .field("name", &self.name.is_some())
            .field("identifier", &self.identifier.is_some())
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("policy_parties", &self.policy_parties)
            .finish()
    }
}

/// The current version of one party.
#[derive(Clone, PartialEq, Eq)]
pub struct PartyRow {
    /// The party's version container.
    pub id: Uuid,
    /// Its class.
    pub kind: PartyKind,
    /// Its canonical body.
    pub body: String,
    /// Since when it is archived, when it is.
    pub archived_at: Option<jiff::Timestamp>,
}

impl fmt::Debug for PartyRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PartyRow")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The five concrete party classes.
const KINDS: [PartyKind; 5] = [
    PartyKind::Agent,
    PartyKind::Group,
    PartyKind::Organisation,
    PartyKind::Person,
    PartyKind::Role,
];

/// The heads `h` a caller may list: of the kinds `$1`, and the policy parties
/// only when `$2`.
macro_rules! listed {
    () => {
        "h.kind = ANY($1::text[]) AND h.restricted_at IS NULL AND h.lifecycle_state <> '523' \
         AND ($2 OR h.policy_party_at IS NULL)"
    };
}

/// Whether the head `h` is the party `$5`, unless that is `NULL`, and
/// matches the name part `$3` or the identifier `$4`, unless both are.
macro_rules! matching {
    () => {
        "($5::uuid IS NULL OR h.vo_id = $5) AND (($3::text IS NULL AND $4::text IS NULL) OR EXISTS ( \
             SELECT FROM version s CROSS JOIN LATERAL (SELECT s.body::jsonb AS b) j \
             WHERE s.tier = h.tier AND s.vo_id = h.vo_id \
               AND s.sys_version = h.trunk_head_sys_version AND s.body IS NOT NULL \
               AND (EXISTS ( \
                     SELECT FROM jsonb_path_query(j.b, '$.identities[*].details.** ? \
                         (@.value._type == \"DV_TEXT\" || @.value._type == \"DV_CODED_TEXT\")') AS e (x) \
                     WHERE strpos(lower(e.x #>> '{value,value}'), $3) > 0) \
                 OR EXISTS ( \
                     SELECT FROM jsonb_path_query(j.b, '$.details.** ? \
                         (@._type == \"DV_IDENTIFIER\")') AS i (x) \
                     WHERE i.x ->> 'id' = $4))))"
    };
}

/// The RM classes `kind` keeps, as a statement binds them.
fn classes(kind: Option<PartyKind>) -> Vec<&'static str> {
    kind.map_or_else(
        || KINDS.map(PartyKind::rm_type).to_vec(),
        |kind| vec![kind.rm_type()],
    )
}

/// Up to `limit` parties `filter` keeps after the first `offset`, the newest
/// commit first, read on `conn`.
///
/// # Errors
/// [`StorageError`] when the read fails or a row names no party class.
pub async fn party_page(
    conn: &mut PgConnection,
    filter: PartyFilter<'_>,
    offset: i64,
    limit: i64,
) -> Result<Vec<PartyRow>, StorageError> {
    let rows = sqlx::query(concat!(
        "SELECT p.vo_id, p.kind, p.archived_at, v.body \
         FROM (SELECT h.vo_id, h.kind, h.tier, h.trunk_head_sys_version, h.archived_at, \
                      h.committed_at \
               FROM vo_head h WHERE ",
        listed!(),
        " AND ",
        matching!(),
        " ORDER BY h.committed_at DESC, h.vo_id OFFSET $6 LIMIT $7) p \
         JOIN version v ON v.tier = p.tier AND v.vo_id = p.vo_id \
                       AND v.sys_version = p.trunk_head_sys_version AND v.body IS NOT NULL \
         ORDER BY p.committed_at DESC, p.vo_id",
    ))
    .bind(classes(filter.kind))
    .bind(filter.policy_parties)
    .bind(filter.name)
    .bind(filter.identifier)
    .bind(filter.id)
    .bind(offset)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter().map(party_row).collect()
}

/// How many parties [`party_page`] pages through for `filter`.
///
/// # Errors
/// [`StorageError::Database`] when the read fails.
pub async fn party_count(
    conn: &mut PgConnection,
    filter: PartyFilter<'_>,
) -> Result<u64, StorageError> {
    let count: i64 = sqlx::query_scalar(concat!(
        "SELECT count(*) FROM vo_head h WHERE ",
        listed!(),
        " AND ",
        matching!(),
    ))
    .bind(classes(filter.kind))
    .bind(filter.policy_parties)
    .bind(filter.name)
    .bind(filter.identifier)
    .bind(filter.id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(count.unsigned_abs())
}

/// The parties of `ids` a list may show, the policy parties only when
/// `policy_parties`, read on `conn`.
///
/// # Errors
/// [`StorageError`] when the read fails or a row names no party class.
pub async fn named_parties(
    conn: &mut PgConnection,
    ids: &[Uuid],
    policy_parties: bool,
) -> Result<Vec<PartyRow>, StorageError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(concat!(
        "SELECT h.vo_id, h.kind, h.archived_at, v.body FROM vo_head h \
         JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                       AND v.sys_version = h.trunk_head_sys_version AND v.body IS NOT NULL \
         WHERE h.vo_id = ANY($3) AND ",
        listed!(),
    ))
    .bind(classes(None))
    .bind(policy_parties)
    .bind(ids)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter().map(party_row).collect()
}

/// The party of `row`.
fn party_row(row: &sqlx::postgres::PgRow) -> Result<PartyRow, StorageError> {
    let class: String = row.try_get("kind")?;
    let kind = KINDS
        .into_iter()
        .find(|kind| kind.rm_type() == class)
        .ok_or_else(|| sqlx::Error::ColumnDecode {
            index: String::from("kind"),
            source: "the class is no party class".into(),
        })?;
    Ok(PartyRow {
        id: row.try_get("vo_id")?,
        kind,
        body: row.try_get("body")?,
        archived_at: row
            .try_get::<Option<jiff_sqlx::Timestamp>, _>("archived_at")?
            .map(jiff_sqlx::Timestamp::to_jiff),
    })
}
