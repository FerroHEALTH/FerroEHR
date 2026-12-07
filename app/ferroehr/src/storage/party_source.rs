// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The standalone `PARTY_RELATIONSHIP`s whose source is one party, read
//! through the source index of migration `party/0019`.
//!
//! RM demographic `master02-demographic_package.adoc` §Party Relationships
//! stores a relationship in the data of its source party; FerroEHR stores a
//! coded one in a version container of its own, and a read of the source
//! shows it there (#7190). No openEHR spec governs the index or its SQL: our
//! own design.

use sqlx::{PgConnection, Row};

use crate::ids::VoId;
use crate::storage::error::StorageError;

/// The root of the source id of the version body `$alias.body`, lower case:
/// the expression `idx_version_relationship_source` indexes, which a
/// statement must repeat exactly for the planner to use it.
macro_rules! source_root {
    ($alias:literal) => {
        concat!(
            "lower(split_part((",
            $alias,
            ".body::jsonb) -> 'source' -> 'id' ->> 'value', '::', 1))"
        )
    };
}

/// The containers any of whose versions names `$1` as its source, as `c`,
/// and their heads `h`: a head under restriction of processing is left out,
/// as every read path leaves it out, and a policy party unless `$2`.
macro_rules! candidates {
    () => {
        concat!(
            "FROM (SELECT DISTINCT s.vo_id FROM version s \
                   WHERE s.kind = 'PARTY_RELATIONSHIP' AND s.body IS NOT NULL AND ",
            source_root!("s"),
            " = $1::text) AS c \
             JOIN vo_head h ON h.vo_id = c.vo_id AND h.restricted_at IS NULL \
                           AND (h.policy_party_at IS NULL OR $2) "
        )
    };
}

/// One standalone relationship whose source is the party a read addresses.
pub struct SourceRelationship {
    /// The relationship's version container.
    pub container: VoId,
    /// The canonical body of the version the read serves.
    pub body: String,
}

impl std::fmt::Debug for SourceRelationship {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceRelationship")
            .field("container", &self.container)
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// The standalone relationships whose source is `source`, ordered by
/// container.
///
/// Each is its current trunk version when `at` is `None`, else the trunk
/// version it committed last at or before `at`, when that version names
/// `source` and is no deletion. A policy party is read only when
/// `policy_parties`.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn relationships_of(
    conn: &mut PgConnection,
    source: VoId,
    at: Option<jiff::Timestamp>,
    policy_parties: bool,
) -> Result<Vec<SourceRelationship>, StorageError> {
    let rows = match at {
        None => {
            sqlx::query(concat!(
                "SELECT h.vo_id, v.body ",
                candidates!(),
                "JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                              AND v.sys_version = h.trunk_head_sys_version \
                 WHERE v.body IS NOT NULL AND ",
                source_root!("v"),
                " = $1::text ORDER BY h.vo_id"
            ))
            .bind(source)
            .bind(policy_parties)
            .fetch_all(&mut *conn)
            .await?
        }
        Some(at) => {
            sqlx::query(concat!(
                "SELECT h.vo_id, v.body ",
                candidates!(),
                "CROSS JOIN LATERAL ( \
                     SELECT x.body FROM version x \
                     WHERE x.tier = h.tier AND x.vo_id = h.vo_id AND x.branch_number = 0 \
                       AND x.committed_at <= $3 \
                     ORDER BY x.committed_at DESC, x.trunk_version DESC LIMIT 1 \
                 ) AS v \
                 WHERE v.body IS NOT NULL AND ",
                source_root!("v"),
                " = $1::text ORDER BY h.vo_id"
            ))
            .bind(source)
            .bind(policy_parties)
            .bind(jiff_sqlx::Timestamp::from(at))
            .fetch_all(&mut *conn)
            .await?
        }
    };
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(SourceRelationship {
            container: row.try_get("vo_id")?,
            body: row.try_get("body")?,
        });
    }
    Ok(out)
}
