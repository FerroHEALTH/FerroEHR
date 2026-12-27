// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The standalone `PARTY_RELATIONSHIP`s whose source is one party, read
//! through the source key migration `party/0020_relationship_source.sql`
//! gives `idx_version_hot_ehr`.
//!
//! RM demographic `master02-demographic_package.adoc` §Party Relationships
//! stores a relationship in the data of its source party; FerroEHR stores a
//! coded one in a version container of its own, and a read of the source
//! shows it there (#7190). No openEHR spec governs the index or its SQL: our
//! own design.

use sqlx::{PgConnection, Row};

use crate::ids::VoId;
use crate::storage::error::StorageError;
use crate::storage::tag_repo::{TagRow, tag_row};

/// The source container of the version `$alias`: the third key of
/// `idx_version_hot_ehr` and the key of `idx_version_cold_relationship_source`,
/// which a statement must repeat exactly for the planner to use them.
macro_rules! source_key {
    ($alias:literal) => {
        concat!(
            "(CASE WHEN ",
            $alias,
            ".kind = 'PARTY_RELATIONSHIP' AND lower(split_part((",
            $alias,
            ".body::jsonb) -> 'source' -> 'id' ->> 'value', '::', 1)) \
             ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$' \
             THEN lower(split_part((",
            $alias,
            ".body::jsonb) -> 'source' -> 'id' ->> 'value', '::', 1))::uuid END)"
        )
    };
}
pub(crate) use source_key;

/// The relationships any of whose versions names `$1` as its source, as `c`,
/// and their heads `h`: a head under restriction of processing is left out,
/// as every read path leaves it out, and a policy party unless `$2`.
macro_rules! candidates {
    () => {
        concat!(
            "FROM (SELECT DISTINCT s.vo_id FROM version s \
                   WHERE s.ehr_id IS NULL AND s.kind = 'PARTY_RELATIONSHIP' AND ",
            source_key!("s"),
            " = $1::uuid) AS c \
             JOIN vo_head h ON h.vo_id = c.vo_id AND h.restricted_at IS NULL \
                           AND (h.policy_party_at IS NULL OR $2) "
        )
    };
}

/// The relationships of [`candidates`] with the body of the version each shows,
/// when that version still names `$1`: the one its head row names, or, with the
/// placeholder of an instant, the one it committed last by then.
macro_rules! shown {
    (@ $version:expr) => {
        concat!(
            candidates!(),
            "CROSS JOIN LATERAL ( \
                 SELECT x.kind, x.body FROM version x \
                 WHERE x.tier = h.tier AND x.vo_id = h.vo_id AND ",
            $version,
            ") AS v \
             WHERE v.body IS NOT NULL AND ",
            source_key!("v"),
            " = $1::uuid "
        )
    };
    () => {
        shown!(@ "x.sys_version = h.trunk_head_sys_version")
    };
    ($at:literal) => {
        shown!(@ concat!(
            at_or_before!("x", $at),
            " ORDER BY x.committed_at DESC, x.sys_version DESC LIMIT 1"
        ))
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
/// Each is its latest version when `at` is `None`, else the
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
    macro_rules! list_sql {
        ($($at:literal)?) => {
            concat!("SELECT h.vo_id, v.body ", shown!($($at)?), "ORDER BY h.vo_id")
        };
    }
    let rows = match at {
        None => sqlx::query(list_sql!()).bind(source).bind(policy_parties),
        Some(at) => sqlx::query(list_sql!("$3"))
            .bind(source)
            .bind(policy_parties)
            .bind(jiff_sqlx::Timestamp::from(at)),
    }
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok::<_, StorageError>(SourceRelationship {
                container: row.try_get("vo_id")?,
                body: row.try_get("body")?,
            })
        })
        .collect()
}

/// What one statement of a party read reads beside the party's version.
///
/// Its container's `ITEM_TAG`s, those of the version a read names, and the
/// standalone relationships whose source it is.
#[derive(Debug, Default)]
pub struct ReadBeside {
    /// The tags of the container.
    pub container_tags: Vec<TagRow>,
    /// The tags of the version.
    pub version_tags: Vec<TagRow>,
    /// The relationships, ordered by container, as [`relationships_of`]
    /// reads them.
    pub relationships: Vec<SourceRelationship>,
}

/// The tags of the party `source` and of its version `version`, and its
/// relationships, in one statement.
///
/// The relationships are those [`relationships_of`] reads at `at` under
/// `policy_parties`, so a party read sends no statement for them of its own
/// (#7190).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn read_beside(
    conn: &mut PgConnection,
    (source, version): (VoId, Option<&str>),
    at: Option<jiff::Timestamp>,
    policy_parties: bool,
) -> Result<ReadBeside, StorageError> {
    macro_rules! beside_sql {
        ($($at:literal)?) => {
            concat!(
                "SELECT false AS held, t.target_vo_id, t.target_version, t.target_type, t.key, \
                        t.value, t.target_path, NULL::uuid AS vo_id, NULL::text AS body \
                 FROM item_tag t \
                 WHERE t.ehr_id IS NULL AND t.target_vo_id = $1 \
                   AND (t.target_version IS NULL OR t.target_version = $3) \
                 UNION ALL \
                 SELECT true, NULL, NULL, NULL, NULL, NULL, NULL, h.vo_id, v.body ",
                shown!($($at)?),
                "ORDER BY held, key, target_path NULLS FIRST, vo_id"
            )
        };
    }
    let read = match at {
        None => sqlx::query(beside_sql!()),
        Some(_) => sqlx::query(beside_sql!("$4")),
    }
    .bind(source)
    .bind(policy_parties)
    .bind(version);
    let rows = match at {
        None => read,
        Some(at) => read.bind(jiff_sqlx::Timestamp::from(at)),
    }
    .fetch_all(&mut *conn)
    .await?;
    let mut beside = ReadBeside::default();
    for row in rows {
        if row.try_get::<bool, _>("held")? {
            beside.relationships.push(SourceRelationship {
                container: row.try_get("vo_id")?,
                body: row.try_get("body")?,
            });
        } else {
            let tag = tag_row(&row)?;
            if tag.target_version.is_none() {
                beside.container_tags.push(tag);
            } else {
                beside.version_tags.push(tag);
            }
        }
    }
    Ok(beside)
}
