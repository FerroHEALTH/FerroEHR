// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Row I/O of the patient list: a page of EHRs on the clinical pool, and on
//! the party pool the `PERSON`s their subjects name and the patients a
//! search by name and date of birth matches.
//!
//! The two pools never meet in one statement: the clinical page carries the
//! subject references, and the party reads take them as identifiers. No
//! openEHR spec governs a cross-EHR patient listing: our own design.

use std::fmt;

use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::EhrId;
use crate::party_binding::card::{JsonPath, PatientSearch};
use crate::storage::error::StorageError;
use crate::stored_time::at_or_after;

/// One EHR of a page.
#[derive(Clone, PartialEq, Eq)]
pub struct EhrRow {
    /// The EHR id.
    pub id: EhrId,
    /// When the EHR was created.
    pub time_created: jiff::Timestamp,
    /// The current `EHR_STATUS.is_queryable`.
    pub is_queryable: bool,
    /// The current `EHR_STATUS.is_modifiable`.
    pub is_modifiable: bool,
    /// The subject's `external_ref.id.value`, when the status names one.
    pub subject_id: Option<String>,
    /// The subject's `external_ref.namespace`, when the status names one.
    pub subject_namespace: Option<String>,
    /// The compositions the EHR holds that are not deleted.
    pub compositions: u64,
    /// The last commit to one of them, when there is one.
    pub last_committed: Option<jiff::Timestamp>,
    /// Since when the EHR is archived, whole or in part, when it is.
    pub archived_at: Option<jiff::Timestamp>,
}

impl fmt::Debug for EhrRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EhrRow")
            .field("id", &self.id)
            .field("time_created", &self.time_created)
            .field("subject", &self.subject_id.is_some())
            .finish_non_exhaustive()
    }
}

/// The subject reference a page of the list is narrowed to.
///
/// An id is unique only within its namespace, so an id alone keeps the EHR of
/// every namespace that issued it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SubjectTerms<'a> {
    /// The subject's `external_ref.id.value`, whole.
    pub id: &'a str,
    /// The subject's `external_ref.namespace`; `None` for any.
    pub namespace: Option<&'a str>,
}

impl fmt::Debug for SubjectTerms<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SubjectTerms")
            .field("namespace", &self.namespace)
            .finish_non_exhaustive()
    }
}

/// What a page of the list keeps beyond a search.
///
/// EHRs whose status needs attention, EHRs committed to since an instant,
/// EHRs holding more than a number of compositions, and EHRs that are not
/// archived; each is off when it is `false` or `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PatientFilter {
    /// Only EHRs whose current `EHR_STATUS` is not queryable or not modifiable.
    pub needs_attention: bool,
    /// Only EHRs with a composition committed at or after this instant.
    pub committed_since: Option<jiff::Timestamp>,
    /// Only EHRs holding more than this many compositions.
    pub compositions_over: Option<u64>,
    /// Only EHRs that are not archived, and in a search only patients whose
    /// `PERSON` is not.
    pub not_archived: bool,
}

impl PatientFilter {
    /// The filter's values as a statement binds them.
    fn bound(self) -> (bool, Option<jiff_sqlx::Timestamp>, Option<i64>, bool) {
        (
            self.needs_attention,
            self.committed_since
                .map(|since| jiff_sqlx::Timestamp::from(at_or_after(since))),
            self.compositions_over
                .map(|over| i64::try_from(over).unwrap_or(i64::MAX)),
            self.not_archived,
        )
    }
}

/// Up to `limit` EHRs that are not restricted, newest first, each with its
/// compositions.
///
/// The page skips the first `offset` EHRs, holds only those of `within` when
/// it is given, only those whose subject is `subject` when that is, and only
/// those `filter` keeps. The order is `idx_ehr_time_created`'s,
/// and the compositions of each EHR are counted on `idx_vo_head_ehr_kind`.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn ehr_page(
    pool: &PgPool,
    within: Option<&[EhrId]>,
    subject: Option<SubjectTerms<'_>>,
    filter: PatientFilter,
    offset: i64,
    limit: i64,
) -> Result<Vec<EhrRow>, StorageError> {
    let (needs_attention, committed_since, compositions_over, not_archived) = filter.bound();
    let rows = sqlx::query(
        "SELECT e.id, e.time_created, e.is_queryable, e.is_modifiable, e.subject_id, \
                e.subject_namespace, e.archived_at, c.compositions, c.last_committed \
         FROM ehr e \
         CROSS JOIN LATERAL ( \
             SELECT count(*) AS compositions, max(h.committed_at) AS last_committed \
             FROM vo_head h \
             WHERE h.ehr_id = e.id AND h.kind = 'COMPOSITION' \
               AND h.lifecycle_state <> '523' AND h.restricted_at IS NULL \
         ) c \
         WHERE e.restricted_at IS NULL \
           AND ($1::uuid[] IS NULL OR e.id = ANY($1)) \
           AND ($2::text IS NULL OR e.subject_id = $2) \
           AND (NOT $5 OR NOT (e.is_queryable AND e.is_modifiable)) \
           AND ($6::timestamptz IS NULL OR c.last_committed >= $6) \
           AND ($7::bigint IS NULL OR c.compositions > $7) \
           AND (NOT $8 OR e.archived_at IS NULL) \
           AND ($9::text IS NULL OR e.subject_namespace = $9) \
         ORDER BY e.time_created DESC, e.id \
         OFFSET $3 LIMIT $4",
    )
    .bind(within.map(uuids))
    .bind(subject.map(|subject| subject.id))
    .bind(offset)
    .bind(limit)
    .bind(needs_attention)
    .bind(committed_since)
    .bind(compositions_over)
    .bind(not_archived)
    .bind(subject.and_then(|subject| subject.namespace))
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(EhrRow {
                id: EhrId(row.try_get("id")?),
                time_created: row
                    .try_get::<jiff_sqlx::Timestamp, _>("time_created")?
                    .to_jiff(),
                is_queryable: row.try_get("is_queryable")?,
                is_modifiable: row.try_get("is_modifiable")?,
                subject_id: row.try_get("subject_id")?,
                subject_namespace: row.try_get("subject_namespace")?,
                compositions: row.try_get::<i64, _>("compositions")?.unsigned_abs(),
                last_committed: row
                    .try_get::<Option<jiff_sqlx::Timestamp>, _>("last_committed")?
                    .map(jiff_sqlx::Timestamp::to_jiff),
                archived_at: row
                    .try_get::<Option<jiff_sqlx::Timestamp>, _>("archived_at")?
                    .map(jiff_sqlx::Timestamp::to_jiff),
            })
        })
        .collect()
}

/// How many EHRs [`ehr_page`] pages through for `within`, `subject` and
/// `filter`; an EHR's compositions are read only when `filter` asks for a
/// commit time or a size.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn ehr_count(
    pool: &PgPool,
    within: Option<&[EhrId]>,
    subject: Option<SubjectTerms<'_>>,
    filter: PatientFilter,
) -> Result<u64, StorageError> {
    let (needs_attention, committed_since, compositions_over, not_archived) = filter.bound();
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ehr e \
         WHERE e.restricted_at IS NULL \
           AND ($1::uuid[] IS NULL OR e.id = ANY($1)) \
           AND ($2::text IS NULL OR e.subject_id = $2) \
           AND (NOT $3 OR NOT (e.is_queryable AND e.is_modifiable)) \
           AND (NOT $6 OR e.archived_at IS NULL) \
           AND ($4::timestamptz IS NULL OR EXISTS ( \
               SELECT FROM vo_head h \
               WHERE h.ehr_id = e.id AND h.kind = 'COMPOSITION' \
                 AND h.lifecycle_state <> '523' AND h.restricted_at IS NULL \
                 AND h.committed_at >= $4)) \
           AND ($5::bigint IS NULL OR ( \
               SELECT count(*) FROM vo_head h \
               WHERE h.ehr_id = e.id AND h.kind = 'COMPOSITION' \
                 AND h.lifecycle_state <> '523' AND h.restricted_at IS NULL) > $5) \
           AND ($7::text IS NULL OR e.subject_namespace = $7)",
    )
    .bind(within.map(uuids))
    .bind(subject.map(|subject| subject.id))
    .bind(needs_attention)
    .bind(committed_since)
    .bind(compositions_over)
    .bind(not_archived)
    .bind(subject.and_then(|subject| subject.namespace))
    .fetch_one(&mut *acquire(pool).await?)
    .await?;
    Ok(count.unsigned_abs())
}

/// The bare ids of `ids`, as a statement binds them.
fn uuids(ids: &[EhrId]) -> Vec<Uuid> {
    ids.iter().map(|id| id.0).collect()
}

/// The `PERSON` each of `(namespaces[i], ids[i])` names by a `record_subject`
/// element, read on `conn` on `uq_binding_record_subject`.
///
/// # Errors
/// [`StorageError::Database`] when the read fails.
pub async fn record_subject_holders(
    conn: &mut PgConnection,
    namespaces: &[&str],
    ids: &[&str],
) -> Result<Vec<(String, String, Uuid)>, StorageError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as(
        "SELECT r.namespace, r.subject_id, r.holder_id \
         FROM unnest($1::text[], $2::text[]) AS s (namespace, id) \
         JOIN binding_record_subject r ON r.namespace = s.namespace AND r.subject_id = s.id \
         WHERE r.lifecycle_state IN ('532', '553')",
    )
    .bind(namespaces)
    .bind(ids)
    .fetch_all(&mut *conn)
    .await?)
}

/// The current body of each of `vo_ids` that is a `PERSON` that is neither
/// deleted nor restricted, with the instant it was archived when it is, read
/// on `conn`.
///
/// # Errors
/// [`StorageError::Database`] when the read fails.
pub async fn person_bodies(
    conn: &mut PgConnection,
    vo_ids: &[Uuid],
) -> Result<Vec<(Uuid, String, Option<jiff::Timestamp>)>, StorageError> {
    if vo_ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<(Uuid, String, Option<jiff_sqlx::Timestamp>)> = sqlx::query_as(
        "SELECT h.vo_id, v.body, h.archived_at FROM vo_head h \
         JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                       AND v.sys_version = h.trunk_head_sys_version \
         WHERE h.vo_id = ANY($1) AND h.kind = 'PERSON' AND h.restricted_at IS NULL \
           AND v.body IS NOT NULL",
    )
    .bind(vo_ids)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(vo, body, archived)| (vo, body, archived.map(jiff_sqlx::Timestamp::to_jiff)))
        .collect())
}

/// What a search compares, each value as the caller gave it: the name part
/// in lower case, the date of birth as `YYYY-MM-DD`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SearchTerms<'a> {
    /// A part of the name, in lower case.
    pub name: Option<&'a str>,
    /// The date of birth.
    pub birth_date: Option<&'a str>,
    /// Whether an archived `PERSON` is left out.
    pub not_archived: bool,
}

impl fmt::Debug for SearchTerms<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchTerms")
            .field("name", &self.name.is_some())
            .field("birth_date", &self.birth_date.is_some())
            .field("not_archived", &self.not_archived)
            .finish()
    }
}

/// The `PERSON`s, up to `cap`, that `terms` match, read on `conn`.
///
/// Each holds `terms.name` in its name and has the date of birth
/// `terms.birth_date`; a term that is `None` matches every one. An archived `PERSON` is one like any other unless
/// `terms` leave it out.
///
/// A `PERSON` of the template of `search` matches at the mapped paths. Any
/// other matches a name in the text of any `ELEMENT` of its identities, and
/// never a date of birth. A date of birth the mapping has no path for
/// matches nobody. The body is read
/// as `jsonb` and each path compiled by the mapping, so a value matches as
/// the `PERSON` carries it whatever its JSON escaping.
///
/// # Errors
/// [`StorageError::Database`] when the read fails.
pub async fn matching_patients(
    conn: &mut PgConnection,
    search: Option<PatientSearch<'_>>,
    terms: SearchTerms<'_>,
    cap: i64,
) -> Result<Vec<Uuid>, StorageError> {
    let mapped = search.filter(|search| {
        (terms.name.is_none() || search.name.is_some())
            && (terms.birth_date.is_none() || search.birth_date.is_some())
    });
    let unmapped = terms.name.is_some() && terms.birth_date.is_none();
    if mapped.is_none() && !unmapped {
        return Ok(Vec::new());
    }
    let (name_path, name_variables) = bound(terms.name, mapped.and_then(|m| m.name));
    let (birth_path, birth_variables) = bound(terms.birth_date, mapped.and_then(|m| m.birth_date));
    Ok(sqlx::query_scalar(
        "SELECT h.vo_id FROM vo_head h \
         JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                       AND v.sys_version = h.trunk_head_sys_version \
         CROSS JOIN LATERAL (SELECT v.body::jsonb AS b) j \
         CROSS JOIN LATERAL (SELECT lower(btrim(j.b -> 'archetype_details' -> 'template_id' \
                                                    ->> 'value')) AS template) t \
         WHERE h.kind = 'PERSON' AND h.restricted_at IS NULL \
           AND (NOT $9 OR h.tier = 'hot') \
           AND v.body IS NOT NULL \
           AND CASE WHEN t.template = $1 THEN \
                 ($2::jsonpath IS NULL OR EXISTS ( \
                     SELECT FROM jsonb_path_query(j.b, $2::jsonpath, $3::jsonb) AS n (x) \
                     WHERE strpos(lower(n.x ->> 'value'), $4) > 0)) \
                 AND ($5::jsonpath IS NULL OR EXISTS ( \
                     SELECT FROM jsonb_path_query(j.b, $5::jsonpath, $6::jsonb) AS d (x) \
                     WHERE d.x ->> 'value' = $7)) \
               ELSE $10 AND EXISTS ( \
                     SELECT FROM jsonb_path_query(j.b, '$.identities[*].details.** ? \
                         (@.value._type == \"DV_TEXT\" || @.value._type == \"DV_CODED_TEXT\")') AS e (x) \
                     WHERE strpos(lower(e.x #>> '{value,value}'), $4) > 0) \
               END \
         ORDER BY h.vo_id \
         LIMIT $8",
    )
    .bind(mapped.map(|m| m.template))
    .bind(name_path)
    .bind(name_variables)
    .bind(terms.name)
    .bind(birth_path)
    .bind(birth_variables)
    .bind(terms.birth_date)
    .bind(cap)
    .bind(terms.not_archived)
    .bind(unmapped)
    .fetch_all(&mut *conn)
    .await?)
}

/// The path and variables a statement binds for `path` when `term` is given,
/// and two `NULL`s when it is not.
fn bound<'a>(term: Option<&str>, path: Option<JsonPath<'a>>) -> (Option<&'a str>, Option<&'a str>) {
    match (term, path) {
        (Some(_), Some(path)) => (Some(path.path), Some(path.variables)),
        _ => (None, None),
    }
}
