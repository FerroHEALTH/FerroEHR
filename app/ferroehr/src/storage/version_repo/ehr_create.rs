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
use crate::storage::error::StorageError;

/// The `ehr` row an EHR create's guarded statement inserts beside the
/// CONTRIBUTION of its `EHR_STATUS` and `EHR_ACCESS`.
#[derive(Debug, Clone)]
pub struct NewEhr {
    /// `EHR.system_id`, recorded at creation and immutable thereafter.
    pub system_id: String,
    /// The promoted `EHR_STATUS` columns the row starts with.
    pub columns: StatusSync,
}

/// The leading CTE of a create's statement: the policy and definition
/// revisions, which an EHR that does not exist yet holds no lock beside.
pub(super) const LEAD: &str =
    "WITH p AS (SELECT rr.policy, rr.definitions FROM request_revisions rr)";

/// What the create of EHR `ehr` from `$first` at `time` adds to its gate:
/// the requirement columns ([`FREE`]), the gate's condition on them, and the
/// insert of its row ([`INSERT`]).
pub(super) fn requirements(ehr: &str, first: usize, time: &str) -> (String, &'static str, String) {
    (
        filled(FREE, ehr, first, time),
        " AND k.id_free AND k.subject_free",
        filled(INSERT, ehr, first, time),
    )
}

/// The requirement columns of a create, read at the statement's snapshot:
/// `id_free` when no EHR holds the id, `subject_free` when none holds the
/// subject (`uq_ehr_subject`, which a subject without an id never meets).
/// The markers are those [`filled`] replaces.
const FREE: &str = ", NOT EXISTS (SELECT 1 FROM ehr x WHERE x.id = $E) AS id_free, \
     ($N2::text IS NULL OR NOT EXISTS (SELECT 1 FROM ehr x \
         WHERE x.subject_id = $N2::text AND x.subject_namespace = $N3::text)) AS subject_free";

/// The CTE `ne` inserting the created EHR's row once the gate `g` holds. A
/// row another transaction committed after the statement's snapshot is a
/// conflict the insert skips, so the statement writes nothing and its
/// requirements name no `409` ([`read`]). The markers are those [`filled`]
/// replaces.
const INSERT: &str = ", ne AS ( \
     INSERT INTO ehr (id, system_id, subject_id, subject_namespace, is_queryable, \
                      is_modifiable, subject_digest, time_created) \
     SELECT $E, $N1, $N2, $N3, $N4, $N5, $N6, $T::timestamptz FROM g \
     ON CONFLICT DO NOTHING RETURNING id )";

/// `text` with its markers replaced: `$E` by the EHR `ehr`, `$T` by the
/// commit instant `time`, and `$N1` to `$N6` by the parameters of the row
/// from `$first`, in the order [`bind`] binds them.
fn filled(text: &str, ehr: &str, first: usize, time: &str) -> String {
    (1..=PARAMS).fold(text.replace("$E", ehr).replace("$T", time), |text, at| {
        text.replace(&format!("$N{at}"), &format!("${}", first + at - 1))
    })
}

/// The parameters [`bind`] binds: the system id and the five columns.
const PARAMS: usize = 6;

/// The extra columns of a set statement's last row: `learned`, and when it
/// creates its EHR, the requirements [`read`] reads.
pub(super) fn row(learned: String, create: bool) -> String {
    if create {
        learned + ", k.id_free, k.subject_free, EXISTS (SELECT 1 FROM ne) AS ehr_inserted"
    } else {
        learned
    }
}

/// Bind the parameters of `new` in the order [`insert_cte`] reads them, when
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
        .bind(c.is_queryable)
        .bind(c.is_modifiable)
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
/// each member's placement, each audit's shared part ([`SharedPlan::shape`])
/// and whether it checks the access fences.
type Shape = (Vec<Placement>, Vec<Option<usize>>, bool);

/// The create statements' texts by [`Shape`]. A create commits the same two
/// members under one audit, so it meets a handful of shapes, each built once.
static TEXTS: LazyLock<Mutex<BTreeMap<Shape, Arc<str>>>> = LazyLock::new(Mutex::default);

/// The query of a set statement of `members` under `plan`, fenced when
/// `fence`: when `create`, the text of its shape built once by `build`, and
/// otherwise `build`'s text.
pub(super) fn query<'q>(
    (members, plan): (&[SetMember<'_>], &SharedPlan),
    (fence, create): (bool, bool),
    build: impl FnOnce() -> String,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    if !create {
        return sqlx::query(sqlx::AssertSqlSafe(build()));
    }
    let shape = (
        members.iter().map(|m| Placement::of(&m.version)).collect(),
        plan.shape(),
        fence,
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
