// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! CONTRIBUTION reads: a contribution's own audit, the versions it affected,
//! and per-EHR listing/counting.
//!
//! No openEHR spec governs the SQL — our own design. The CONTRIBUTION semantics realized are RM common master06
//! §Contributions / §Committal and Audits.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): stored canonical fragments — a typed \
              round-trip drops forward-compatible keys (the openEHR release strategy: minors are compatible supersets)"
)]

use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::access_facts::Statements;
use crate::storage::error::StorageError;
use crate::storage::version_repo::content::ServedContent;

/// A CONTRIBUTION's own audit row (`contribution` ⋈ `audit`), flattened.
#[derive(Debug, Clone)]
pub struct ContributionAudit {
    /// `AUDIT_DETAILS.system_id`.
    pub system_id: String,
    /// The numeric `audit_change_type` group code of the change set.
    pub change_type: String,
    /// The canonical `DV_TEXT` fragment of `AUDIT_DETAILS.description`, when
    /// the committer supplied one.
    pub description: Option<Value>,
    /// The canonical `PARTY_PROXY` JSON of the committer.
    pub committer: Value,
    /// The canonical fragment of the `ATTESTATION`-declared attributes when the
    /// change-set audit is an `ATTESTATION` (RM common master06 §Attestation).
    pub attestation: Option<Value>,
    /// The server-computed commit instant.
    pub time_committed: jiff::Timestamp,
}

/// Read a CONTRIBUTION's audit, scoped to its owning EHR (`None` scope = the
/// demographic, ehr-less store). `None` when the contribution does not exist
/// in that scope.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn contribution_audit(
    pool: &PgPool,
    contribution_id: Uuid,
    ehr_id: Option<EhrId>,
) -> Result<Option<ContributionAudit>, StorageError> {
    let Some(row) = sqlx::query(
        "SELECT a.system_id, a.change_type, a.description, a.committer, a.attestation, \
         a.time_committed \
         FROM contribution c JOIN commit_audit a ON a.id = c.commit_audit_id \
         WHERE c.id = $1 AND c.ehr_id IS NOT DISTINCT FROM $2",
    )
    .bind(contribution_id)
    .bind(ehr_id)
    .fetch_optional(&mut *acquire(pool).await?)
    .await?
    else {
        return Ok(None);
    };
    Ok(Some(audit_of(&row)?))
}

/// The [`ContributionAudit`] a row selecting the `commit_audit` columns holds.
fn audit_of(row: &PgRow) -> Result<ContributionAudit, StorageError> {
    Ok(ContributionAudit {
        system_id: row.try_get("system_id")?,
        change_type: row.try_get("change_type")?,
        description: row.try_get("description")?,
        committer: row.try_get("committer")?,
        attestation: row.try_get("attestation")?,
        time_committed: row
            .try_get::<jiff_sqlx::Timestamp, _>("time_committed")?
            .to_jiff(),
    })
}

/// The versions a CONTRIBUTION affected: the rows it committed, unioned with
/// the rows its `666|attestation|` items attested (which add no new version)
/// — deduplicated.
///
/// Returned as `(vo_id, (trunk, branch_number, branch_version),
/// creating_system_id, kind_text)`. A version withheld from the person is
/// left out when `person_withheld` (EHDS Art. 3(3)).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn contribution_version_refs(
    pool: &PgPool,
    contribution_id: Uuid,
    person_withheld: bool,
) -> Result<Vec<VersionRef>, StorageError> {
    // NOTE: EHDS Art. 8 and Art. 3(3) (`docs/law/eu/ehds/text.html`), a member the access
    // evaluator does not admit, or withheld from the person, is left out.
    macro_rules! refs_sql {
        ($($facts:ident)?) => {
            concat!(
        "SELECT m.*, ",
        head_facts!($($facts)?),
        " FROM (\
         SELECT vo_id, trunk_version, branch_number, branch_version, creating_system_id, \
         kind FROM version \
         WHERE contribution_id = $1 \
         UNION \
         SELECT v.vo_id, v.trunk_version, v.branch_number, v.branch_version, \
         v.creating_system_id, v.kind FROM version v \
         JOIN vo_attestation att ON att.vo_id = v.vo_id AND att.sys_version = v.sys_version \
         WHERE att.contribution_id = $1) m \
         JOIN vo_head h ON h.vo_id = m.vo_id \
         WHERE (NOT $2 OR (h.person_withheld_until > now()) IS NOT TRUE) \
         ORDER BY m.vo_id"
            )
        };
    }
    let rows = sqlx::query(crate::storage::access_facts::with_episodes(
        refs_sql!(),
        refs_sql!(episodes),
    ))
    .bind(contribution_id)
    .bind(person_withheld)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    let mut refs = Vec::with_capacity(rows.len());
    for row in &rows {
        let vo_id: VoId = row.try_get("vo_id")?;
        if !crate::storage::access_facts::HeadFacts::read(row, vo_id)?.admitted() {
            continue;
        }
        refs.push(version_ref(row, vo_id)?);
    }
    Ok(refs)
}

/// The version a CONTRIBUTION affected, as
/// `(vo_id, (trunk, branch_number, branch_version), creating_system_id, kind)`.
pub type VersionRef = (VoId, (i32, i32, i32), String, String);

/// The [`VersionRef`] of `vo_id` a row selecting its version columns holds.
fn version_ref(row: &PgRow, vo_id: VoId) -> Result<VersionRef, StorageError> {
    Ok((
        vo_id,
        (
            row.try_get("trunk_version")?,
            row.try_get("branch_number")?,
            row.try_get("branch_version")?,
        ),
        row.try_get("creating_system_id")?,
        row.try_get("kind")?,
    ))
}

/// An EHR CONTRIBUTION as one statement reads it ([`ehr_contribution_read`]).
#[derive(Debug, Clone)]
pub struct ContributionRead {
    /// The CONTRIBUTION's own audit.
    pub audit: ContributionAudit,
    /// Whether the whole EHR is under a restriction of processing.
    pub restricted: bool,
    /// The versions it affected that the running request may read.
    pub refs: Vec<VersionRef>,
    /// The content identities of the versions it committed, for the access
    /// record; empty when they were not asked for.
    pub content: Vec<ServedContent>,
}

/// The statement [`ehr_contribution_read`] runs, `$party` leading its select
/// list and `$episodes` leading its affected versions' facts.
///
/// The affected versions are the rows the CONTRIBUTION committed, unioned with
/// the rows its `666|attestation|` items attested, which add no new version,
/// each with its head's access facts; a version withheld from the person is
/// left out when `$4` (EHDS Art. 3(3)). The content identities are those of
/// the rows it committed, each logical delete read through to the version it
/// deleted, read only when `$3`.
macro_rules! contribution_select {
    ($party:expr, $episodes:expr) => {
        concat!(
            "SELECT ",
            $party,
            "r.*, a.system_id, a.change_type, a.description, a.committer, \
             a.attestation, a.time_committed, \
             CASE WHEN $3 THEN ( \
                 SELECT json_agg(json_build_array(x.ehr_id, x.kind, x.template_id, x.archetype) \
                        ORDER BY x.ehr_id, x.kind, x.template_id, x.archetype) \
                 FROM ( \
                     SELECT DISTINCT v.ehr_id, v.kind, p.template_id, p.archetype \
                     FROM version v \
                     LEFT JOIN LATERAL ( \
                         SELECT p.template_id, COALESCE(n.data->>'archetype_node_id', \
                                ext.node_archetype_node_id(n.archetype, n.rm_version)) AS archetype \
                         FROM version p \
                         LEFT JOIN node n ON n.tier = p.tier AND n.vo_id = p.vo_id \
                              AND n.sys_version = p.content_key AND n.num = 0 \
                         WHERE p.vo_id = v.vo_id AND p.sys_version <= v.sys_version \
                           AND p.body IS NOT NULL \
                         ORDER BY p.sys_version DESC LIMIT 1 \
                     ) p ON true \
                     WHERE v.contribution_id = $1 \
                 ) x \
             ) END AS content, \
             (EXISTS (SELECT 1 FROM version WHERE contribution_id = c.id) \
              OR EXISTS (SELECT 1 FROM vo_attestation WHERE contribution_id = c.id)) AS affects, \
             EXISTS (SELECT 1 FROM ehr WHERE id = c.ehr_id AND restricted_at IS NOT NULL) \
                 AS restricted, ",
            access_revision!("c.ehr_id"),
            " FROM contribution c JOIN commit_audit a ON a.id = c.commit_audit_id \
             LEFT JOIN LATERAL ( \
                 SELECT m.*, ", $episodes, head_object_facts!(), "h.vo_id AS head_vo \
                 FROM ( \
                     SELECT vo_id, trunk_version, branch_number, branch_version, \
                            creating_system_id, kind \
                     FROM version WHERE contribution_id = c.id \
                     UNION \
                     SELECT v.vo_id, v.trunk_version, v.branch_number, v.branch_version, \
                            v.creating_system_id, v.kind \
                     FROM version v \
                     JOIN vo_attestation att ON att.vo_id = v.vo_id AND att.sys_version = v.sys_version \
                     WHERE att.contribution_id = c.id \
                 ) m \
                 JOIN vo_head h ON h.vo_id = m.vo_id \
                 WHERE (NOT $4 OR (h.person_withheld_until > now()) IS NOT TRUE) \
             ) r ON true \
             WHERE c.id = $1 AND c.ehr_id = $2 \
             ORDER BY r.vo_id"
        )
    };
}

/// [`contribution_select`] in each form a request runs it in: in a ride with
/// the party store's revisions, the facts copy's snapshot bound at `$5`
/// (#7745), and with the heads' episodes ([`crate::access_eval::episodes`]).
const CONTRIBUTION_READ: Statements = Statements {
    plain: contribution_select!("", ""),
    ride: contribution_select!(party_revisions!("$5"), ""),
    episodes: contribution_select!("", head_episodes!()),
    ride_episodes: contribution_select!(party_revisions!("$5"), head_episodes!()),
};

/// Reads an EHR CONTRIBUTION in one statement.
///
/// It reads the audit, the versions the CONTRIBUTION affected that the
/// running request may read, and, when `content`, the content identities of
/// the versions it committed. The statement selects the policy and definition
/// revisions, so the read confirms the request's policy copies after it ran
/// (#6251), and in a ride that has not read the party store's revisions yet
/// it reads them through the clinical door, so the ride sends no party read
/// of its own (#7745).
///
/// A version the access evaluator does not admit is left out, and with
/// `person_withheld` one withheld from the person (EHDS Art. 8 and Art. 3(3)).
/// `None` when the CONTRIBUTION does not exist in `ehr_id`, or each version it
/// affected was left out; one whose objects were erased is served empty.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn ehr_contribution_read(
    pool: &PgPool,
    contribution_id: Uuid,
    ehr_id: EhrId,
    person_withheld: bool,
    content: bool,
) -> Result<Option<ContributionRead>, StorageError> {
    let query = sqlx::query(CONTRIBUTION_READ.chosen())
        .bind(contribution_id)
        .bind(ehr_id)
        .bind(content)
        .bind(person_withheld);
    let query = if crate::party_binding::request::reads_door() {
        query.bind(crate::party_binding::request::door().as_deref())
    } else {
        query
    };
    let rows = query.fetch_all(&mut *acquire(pool).await?).await?;
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    crate::storage::access_projection::observe_revisions(first)?;
    let content = match first.try_get::<Option<Json<Vec<ContentTuple>>>, _>("content")? {
        Some(Json(tuples)) => tuples.into_iter().map(ServedContent::from).collect(),
        None => Vec::new(),
    };
    let mut refs = Vec::with_capacity(rows.len());
    for row in &rows {
        let Some(vo_id) = row.try_get::<Option<VoId>, _>("vo_id")? else {
            continue;
        };
        if !crate::storage::access_facts::HeadFacts::read(row, vo_id)?.admitted() {
            continue;
        }
        refs.push(version_ref(row, vo_id)?);
    }
    if refs.is_empty() && first.try_get::<bool, _>("affects")? {
        return Ok(None);
    }
    Ok(Some(ContributionRead {
        audit: audit_of(first)?,
        restricted: first.try_get("restricted")?,
        refs,
        content,
    }))
}

/// One `(ehr_id, kind, template_id, archetype)` content identity as
/// [`ehr_contribution_read`] aggregates it.
type ContentTuple = (Option<Uuid>, String, Option<String>, Option<String>);

impl From<ContentTuple> for ServedContent {
    fn from((ehr_id, kind, template_id, root_archetype): ContentTuple) -> Self {
        Self {
            ehr_id: ehr_id.map(EhrId),
            kind,
            template_id,
            root_archetype,
        }
    }
}

/// One row of the EHR CONTRIBUTION-list extension: the contribution's own audit,
/// flattened to the fields the list surface reports.
#[derive(Debug, Clone)]
pub struct ContributionSummary {
    /// The CONTRIBUTION uid.
    pub uid: Uuid,
    /// The server-computed commit instant.
    pub time_committed: jiff::Timestamp,
    /// The committer `PARTY_PROXY`'s `name` (`PARTY_IDENTIFIED` /
    /// `PARTY_RELATED`); `None` for a `PARTY_SELF` committer, which has no name.
    pub committer: Option<String>,
    /// Whether the committer is `PARTY_SELF` or `PARTY_RELATED`: the record's
    /// person or their representative inserted the change set (EHDS Art. 5;
    /// RM common master04 §Audit Details).
    pub person: bool,
    /// The numeric `audit_change_type` group code of the change set.
    pub change_type: String,
}

/// Which of an EHR's CONTRIBUTIONs a caller is served.
#[derive(Debug, Clone, Default)]
pub struct Served {
    /// Whether those that commit an `EHR_ACCESS` version are among them.
    pub settings: bool,
    /// The CONTRIBUTIONs served, for an EHR whose access depends on the
    /// object; `None` for every one.
    pub among: Option<Vec<Uuid>>,
}

/// The condition holding the CONTRIBUTION `c` to a [`Served`]: its `settings`
/// at `$4`, over the versions `c` committed or attested, its `among` at `$5`.
macro_rules! served_condition {
    () => {
        "($4 OR NOT EXISTS (SELECT 1 FROM version v \
              WHERE v.contribution_id = c.id AND v.kind = 'EHR_ACCESS' \
              UNION ALL \
              SELECT 1 FROM vo_attestation att JOIN vo_head h ON h.vo_id = att.vo_id \
              WHERE att.contribution_id = c.id AND h.kind = 'EHR_ACCESS')) \
         AND ($5::uuid[] IS NULL OR c.id = ANY($5))"
    };
}

/// The CONTRIBUTIONs of `ehr_id` that affected a version the running request
/// may read, or none any more, as [`ehr_contribution_read`] serves each one.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn served_contributions(
    pool: &PgPool,
    ehr_id: EhrId,
    person_withheld: bool,
) -> Result<Vec<Uuid>, StorageError> {
    macro_rules! members_sql {
        ($($facts:ident)?) => {
            concat!(
                "SELECT c.id AS contribution_id, h.vo_id, m.vo_id IS NOT NULL AS affects, \
                        (h.person_withheld_until > now()) IS TRUE AS withheld, ",
                head_facts!($($facts)?),
                " FROM contribution c \
                 LEFT JOIN LATERAL ( \
                     SELECT vo_id FROM version WHERE contribution_id = c.id \
                     UNION \
                     SELECT vo_id FROM vo_attestation WHERE contribution_id = c.id \
                 ) m ON true \
                 LEFT JOIN vo_head h ON h.vo_id = m.vo_id \
                 WHERE c.ehr_id = $1"
            )
        };
    }
    let rows = sqlx::query(crate::storage::access_facts::with_episodes(
        members_sql!(),
        members_sql!(episodes),
    ))
    .bind(ehr_id)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    let mut served = std::collections::BTreeSet::new();
    for row in &rows {
        let admitted = match row.try_get::<Option<VoId>, _>("vo_id")? {
            // Nothing is left of what it affected; an object with no head is served to no one.
            None => !row.try_get::<bool, _>("affects")?,
            Some(vo_id) => {
                let withheld = person_withheld && row.try_get::<bool, _>("withheld")?;
                !withheld && crate::storage::access_facts::HeadFacts::read(row, vo_id)?.admitted()
            }
        };
        if admitted {
            served.insert(row.try_get("contribution_id")?);
        }
    }
    Ok(served.into_iter().collect())
}

/// The CONTRIBUTIONs of an EHR in `served`, newest-first (audit
/// `time_committed`, then id), flattened to the list-surface fields, paged by
/// `offset`/`limit`.
///
/// No openEHR spec governs the SQL — our own design; the ITS-REST contract
/// defines only the by-uid CONTRIBUTION GET, so the paged list is an extension.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn list_contribution_summaries(
    pool: &PgPool,
    ehr_id: EhrId,
    served: &Served,
    offset: i64,
    limit: i64,
) -> Result<Vec<ContributionSummary>, StorageError> {
    let rows = sqlx::query(concat!(
        "SELECT c.id, a.time_committed, a.change_type, a.committer #>> '{name}' AS committer_name, \
                COALESCE(a.committer ->> '_type' IN ('PARTY_SELF', 'PARTY_RELATED'), false) \
                    AS person \
         FROM contribution c JOIN commit_audit a ON a.id = c.commit_audit_id \
         WHERE c.ehr_id = $1 \
           AND ",
        served_condition!(),
        " \
         -- newest-first: this extension is an activity feed (a UI-facing
         -- summary — our own extension, no openEHR spec governs it)
         ORDER BY a.time_committed DESC, c.id DESC \
         OFFSET $2 LIMIT $3",
    ))
    .bind(ehr_id)
    .bind(offset)
    .bind(limit)
    .bind(served.settings)
    .bind(served.among.as_deref())
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(ContributionSummary {
                uid: row.try_get("id")?,
                time_committed: row
                    .try_get::<jiff_sqlx::Timestamp, _>("time_committed")?
                    .to_jiff(),
                committer: row.try_get("committer_name")?,
                person: row.try_get("person")?,
                change_type: row.try_get("change_type")?,
            })
        })
        .collect()
}

/// The number of the CONTRIBUTIONs of an EHR in `served` within the optional
/// inclusive commit-time window.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn count_contributions(
    pool: &PgPool,
    ehr_id: EhrId,
    served: &Served,
    lower: Option<jiff::Timestamp>,
    upper: Option<jiff::Timestamp>,
) -> Result<i64, StorageError> {
    Ok(sqlx::query_scalar(concat!(
        "SELECT count(*) FROM contribution c JOIN commit_audit_facts a ON a.id = c.commit_audit_id \
         WHERE c.ehr_id = $1 \
           AND ($2::timestamptz IS NULL OR a.time_committed >= $2::timestamptz) \
           AND ($3::timestamptz IS NULL OR a.time_committed <= $3::timestamptz) \
           AND ",
        served_condition!()
    ))
    .bind(ehr_id)
    .bind(lower.map(|t| t.to_string()))
    .bind(upper.map(|t| t.to_string()))
    .bind(served.settings)
    .bind(served.among.as_deref())
    .fetch_one(&mut *acquire(pool).await?)
    .await?)
}
