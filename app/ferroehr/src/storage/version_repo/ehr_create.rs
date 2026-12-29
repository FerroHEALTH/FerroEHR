// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `ehr` row an EHR create's guarded statement inserts (#6836).
//!
//! Two requirements name the create's `409`s: the id is free and the subject
//! is owned by no other EHR, both read at the statement's snapshot. The
//! concepts are arch-overview master06 §The EHR (`system_id`,
//! `time_created`) and RM ehr master04 §EHR Creation and §EHR Status (one EHR
//! per subject).
//!
//! The SQL follows PostgreSQL 19: `INSERT` §Parameters (`ON CONFLICT DO
//! NOTHING` with no target handles every unique index), §13.2.1 (under Read
//! Committed such an insert may not proceed for a row another transaction
//! committed after its snapshot) and §7.8.4 (the sub-statements of one `WITH`
//! share one snapshot, so the requirements read the table before the
//! insert). No openEHR spec governs how a create is run: our own design.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use super::audit_shared::SharedPlan;
use super::guarded::{GuardFlags, SetMember, StatusSync};
use super::head_upsert::Placement;
use crate::access_log::intake::beside::BesideForm;
use crate::db::server_version::FindOrStore;
use crate::storage::error::StorageError;
use crate::storage::sql_text::{SqlText, Token};

/// Who chose the id of an EHR that is created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IdOrigin {
    /// The server minted it for this create, so no EHR ever had it.
    Minted,
    /// The caller named it.
    Given,
}

/// The `ehr` row an EHR create's guarded statement inserts beside the
/// CONTRIBUTION of its `EHR_STATUS` and `EHR_ACCESS`.
#[derive(Debug, Clone)]
pub struct NewEhr {
    /// Who chose its id.
    pub id: IdOrigin,
    /// `EHR.system_id`, recorded at creation and immutable thereafter.
    pub system_id: String,
    /// The promoted `EHR_STATUS` columns the row starts with.
    pub columns: StatusSync,
}

/// The leading CTE of a create's statement: the policy and definition
/// revisions, which an EHR that does not exist yet holds no lock beside.
pub(super) const LEAD: &str =
    "WITH p AS (SELECT rr.policy, rr.definitions FROM request_revisions rr)";

/// What the gate of a create requires beyond every write's requirements:
/// the columns [`free`] writes.
pub(super) const FREE_HELD: &str = " AND k.id_free AND k.subject_free";

/// Writes to `sql` the requirement columns of a create of EHR `ehr` whose
/// row binds from `$first` ([`bind`]), read at the statement's snapshot:
/// `id_free` when no EHR holds the id and, when the caller named it, none that
/// was physically deleted had it, `subject_free` when none holds the
/// subject (`uq_ehr_subject`, which a subject without an id never meets).
pub(super) fn free(sql: &mut SqlText, ehr: Token, (first, id): (usize, IdOrigin)) {
    sql.push(", NOT EXISTS (SELECT 1 FROM ehr x WHERE x.id = ")
        .token(ehr)
        .push(")");
    // NOTE: RM ehr `ehr.adoc` `ehr_id` is unique, so an id names one record for ever; that an
    // erased one keeps it is our own design, no openEHR spec governs a physical deletion.
    if id == IdOrigin::Given {
        sql.push(" AND NOT EXISTS (SELECT 1 FROM ehr_deletion d WHERE d.ehr_id = ")
            .token(ehr)
            .push(")");
    }
    sql.push(" AS id_free, (")
        .param(first + 1)
        .push("::text IS NULL OR NOT EXISTS (SELECT 1 FROM ehr x WHERE x.subject_id = ")
        .param(first + 1)
        .push("::text AND x.subject_namespace = ")
        .param(first + 2)
        .push("::text)) AS subject_free");
}

/// Writes to `sql` the CTE `ne` inserting the created EHR `ehr`'s row,
/// bound from `$first` ([`bind`]) at `time`, once the gate `g` holds. A row
/// another transaction committed after the statement's snapshot is a
/// conflict the insert skips, so the statement writes nothing and its
/// requirements name no `409` ([`read`]).
pub(super) fn insert(sql: &mut SqlText, ehr: Token, first: usize, time: Token) {
    sql.push(
        ", ne AS ( INSERT INTO ehr (id, system_id, subject_id, subject_namespace, is_queryable, \
         is_modifiable, subject_digest, time_created) SELECT ",
    )
    .token(ehr);
    for at in 0..PARAMS {
        sql.push(", ").param(first + at);
    }
    sql.push(", ")
        .token(time)
        .push("::timestamptz FROM g ON CONFLICT DO NOTHING RETURNING id )");
}

/// The parameters [`bind`] binds: the system id and the five columns.
const PARAMS: usize = 6;

/// Writes to `sql`, when the statement creates its EHR, the extra columns
/// of a set statement's last row that [`read`] reads.
pub(super) fn row(sql: &mut SqlText, create: bool) {
    if create {
        sql.push(", k.id_free, k.subject_free, EXISTS (SELECT 1 FROM ne) AS ehr_inserted");
    }
}

/// Bind the parameters of `new` in the order [`insert`] reads them, when
/// the statement creates its EHR.
pub(super) fn bind<'q>(
    query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    new: Option<&'q NewEhr>,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    let Some(new) = new else {
        return query;
    };
    let c = &new.columns;
    query
        .bind(new.system_id.as_str())
        .bind(c.subject_id.as_deref())
        .bind(c.subject_namespace.as_deref())
        .bind(c.is_queryable.unwrap_or(true))
        .bind(c.is_modifiable.unwrap_or(true))
        .bind(c.subject_digest.as_deref())
}

/// `flags` with, when the statement creates its EHR, what its last row says
/// of the row: the EHR requirement holds only when the statement inserted it.
///
/// # Errors
/// [`StorageError::Database`] when a column does not decode.
pub(super) fn read(
    row: &sqlx::postgres::PgRow,
    mut flags: GuardFlags,
    create: bool,
) -> Result<GuardFlags, StorageError> {
    use sqlx::Row as _;
    if !create {
        return Ok(flags);
    }
    flags.ehr = row.try_get("ehr_inserted")?;
    flags.id_free = row.try_get("id_free")?;
    flags.subject_free = row.try_get("subject_free")?;
    Ok(flags)
}

/// What a create statement's text depends on beyond its being a create:
/// each member's placement, each audit's shared part ([`SharedPlan::shape`]),
/// how the server finds or stores a new one ([`SharedPlan::form`]), whether it checks the
/// access fences and who chose the id.
type Shape = (
    Vec<Placement>,
    Vec<Option<usize>>,
    FindOrStore,
    (bool, IdOrigin),
    Option<BesideForm>,
);

/// The create statements' texts by [`Shape`]. A create commits the same two
/// members under one audit, so it meets a handful of shapes, each built once.
static TEXTS: LazyLock<Mutex<BTreeMap<Shape, Arc<str>>>> = LazyLock::new(Mutex::default);

/// The query of a set statement of `members` under `plan`, fenced when
/// `fence`: when it is a `create`, the text of its shape built once by `build`, and
/// otherwise `build`'s text.
pub(super) fn query<'q>(
    (members, plan): (&[SetMember<'_>], &SharedPlan),
    (fence, create, intake): (bool, Option<IdOrigin>, Option<BesideForm>),
    build: impl FnOnce() -> String,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    let Some(id) = create else {
        return sqlx::query(sqlx::AssertSqlSafe(build()));
    };
    let shape = (
        members.iter().map(|m| Placement::of(&m.version)).collect(),
        plan.shape(),
        plan.form(),
        (fence, id),
        intake,
    );
    let mut texts = TEXTS.lock().unwrap_or_else(PoisonError::into_inner);
    let text = texts.entry(shape).or_insert_with(|| build().into());
    sqlx::query(sqlx::AssertSqlSafe(Arc::clone(text)))
}

/// The parameter a create's row binds from in a set statement of `members`,
/// whose members' parameters end at `end`: after the episodes the placed
/// members bind.
pub(super) fn first(members: &[SetMember<'_>], end: usize) -> usize {
    end + members
        .iter()
        .filter(|m| Placement::of(&m.version) == Placement::Placed)
        .count()
}
