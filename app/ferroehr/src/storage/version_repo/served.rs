// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the versions an AQL statement served carried, for the access record.
//!
//! The distinct origins (EHDS Annex II 3.2(e), #3212) and the distinct
//! template and root-archetype ids per EHR the category classification reads
//! (Annex II 3.2(c), #3621), read in the statement that served them (#6839).
//!
//! The AQL emitter wraps its statement as `q` and selects these facts on the
//! first served row (`crate::aql::sql`); this module owns their SQL and
//! decodes them. No openEHR spec governs the SQL: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the origin set is a jsonb aggregate \
              the statement builds"
)]

use serde_json::Value;
use sqlx::Row;
use sqlx::postgres::PgRow;
use uuid::Uuid;

use crate::ids::EhrId;
use crate::storage::error::StorageError;
use crate::storage::version_repo::content::ServedContent;

/// What a set of served versions carried, for the access record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ServedFacts {
    /// The distinct origins, sorted and capped at the record cap.
    pub(crate) origins: Vec<String>,
    /// The true number of distinct origins behind [`Self::origins`].
    pub(crate) origin_count: u64,
    /// The distinct `(EHR, kind, template id, root archetype id)` tuples of
    /// the served versions, sorted.
    pub(crate) content: Vec<ServedContent>,
}

/// The `(ehr_id, kind, template_id, root archetype)` tuple the served-content
/// aggregate decodes into.
type ContentTuple = (Option<Uuid>, String, Option<String>, Option<String>);

/// The column holding the true distinct origin count.
pub(crate) const SERVED_TOTAL_COL: &str = "served_total";
/// The column holding the capped, sorted origin set.
pub(crate) const SERVED_ORIGINS_COL: &str = "served_origins";
/// The column holding the sorted content tuples.
pub(crate) const SERVED_CONTENT_COL: &str = "served_content";

/// The CTEs that read the facts of the versions the locator pairs of `q`
/// name, ending in the one-row relation `served_f`, with `$head` first in
/// its select list: the party store's revisions in a ride, the policy and
/// definition revisions through the clinical door on the party pool (#6320).
///
/// Every served row is a hot row, since the emitter pins every partitioned
/// relation to `tier = 'hot'`, so the version and node reads pin it too.
/// Both aggregates sort, so the facts do not depend on the order the
/// statement served its rows in.
macro_rules! served_facts {
    ($head:expr) => {
        concat!(
            "served_s AS ( \
             SELECT v.vo_id, v.sys_version, v.ehr_id, v.kind, v.template_id, \
                    v.origins, v.creating_system_id, v.content_key \
             FROM ({locators}) AS a(vo_id, sys_version) \
             JOIN version v ON v.tier = 'hot' AND v.vo_id = a.vo_id \
                  AND v.sys_version = a.sys_version \
         ), served_o AS ( \
             SELECT DISTINCT e.origin \
             FROM served_s s CROSS JOIN LATERAL jsonb_array_elements_text( \
                 coalesce(s.origins, jsonb_build_array(s.creating_system_id))) AS e(origin) \
         ), served_c AS ( \
             SELECT DISTINCT s.ehr_id, s.kind, s.template_id, \
                    COALESCE(n.data->>'archetype_node_id', \
                             ext.node_archetype_node_id(n.archetype, n.rm_version)) AS archetype \
             FROM served_s s LEFT JOIN node n ON n.tier = 'hot' AND n.vo_id = s.vo_id \
                  AND n.sys_version = s.content_key AND n.num = 0 \
         ), served_f AS ( \
             SELECT ", $head, "(SELECT count(*) FROM served_o) AS served_total, \
                (SELECT rr.policy FROM request_revisions rr) AS policy_revision, \
                (SELECT rr.definitions FROM request_revisions rr) AS definition_revision, \
                (SELECT coalesce(jsonb_agg(x.origin ORDER BY x.origin), '[]'::jsonb) \
                 FROM (SELECT origin FROM served_o ORDER BY origin LIMIT {cap}) x) \
                 AS served_origins, \
                (SELECT coalesce(jsonb_agg(jsonb_build_array(c.ehr_id, c.kind, c.template_id, \
                     c.archetype) ORDER BY c.ehr_id, c.kind, c.template_id, c.archetype), \
                     '[]'::jsonb) FROM served_c c) AS served_content \
         )"
        )
    };
}

/// The columns of `served_f` every statement selects.
const FACTS: [&str; 5] = [
    SERVED_TOTAL_COL,
    crate::aql::sql::POLICY_REVISION_COL,
    crate::aql::sql::DEFINITION_REVISION_COL,
    SERVED_ORIGINS_COL,
    SERVED_CONTENT_COL,
];
/// [`FACTS`] with the party store's revisions.
const RIDE_FACTS: [&str; 6] = [
    crate::aql::sql::PARTY_REVISIONS_COL,
    FACTS[0],
    FACTS[1],
    FACTS[2],
    FACTS[3],
    FACTS[4],
];
/// [`FACTS`] with the policy and definition revisions through the door.
const DOOR_FACTS: [&str; 6] = [
    crate::storage::access_projection::POLICY_REVISIONS,
    FACTS[0],
    FACTS[1],
    FACTS[2],
    FACTS[3],
    FACTS[4],
];
/// [`RIDE_FACTS`] on the party pool, through the door.
const RIDE_DOOR_FACTS: [&str; 7] = [
    crate::aql::sql::PARTY_REVISIONS_COL,
    crate::storage::access_projection::POLICY_REVISIONS,
    FACTS[0],
    FACTS[1],
    FACTS[2],
    FACTS[3],
    FACTS[4],
];

/// The SQL of the served facts: the CTEs to add beside `q` and the columns
/// of `served_f` they define.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FactsSql {
    /// The `served_s`, `served_o`, `served_c` and `served_f` CTEs, comma
    /// separated, with no leading `WITH`.
    pub(crate) ctes: String,
    /// The columns of `served_f`, which a statement selects under the same
    /// names.
    pub(crate) columns: &'static [&'static str],
    /// Whether the CTEs bind the held facts snapshot at the placeholder they
    /// were given.
    pub(crate) binds_held: bool,
}

/// The facts of the versions the `(vo_id, sys_version)` column pairs
/// `locators` of the relation `q` name, capped at `cap` origins, with the
/// held snapshot of a ride bound at `$held`.
///
/// The ride and the clinical door are read from the running request, as
/// every statement that reads the revisions does
/// (`party_binding::request::reads_door`,
/// `policy_register::observed::reads_clinical_door`).
#[must_use]
pub(crate) fn facts_sql(locators: &[(&str, &str)], cap: usize, held: usize) -> FactsSql {
    let locators = locators
        .iter()
        .map(|(vo, sv)| format!("SELECT q.\"{vo}\", q.\"{sv}\" FROM q"))
        .collect::<Vec<_>>()
        .join(" UNION ");
    let ride = crate::party_binding::request::reads_door();
    let through = crate::policy_register::observed::reads_clinical_door();
    let (ctes, columns): (String, &'static [&'static str]) = match (ride, through) {
        (false, false) => (
            format!(served_facts!(""), locators = locators, cap = cap),
            &FACTS,
        ),
        (true, false) => (
            format!(
                served_facts!(party_revisions!("${held}")),
                locators = locators,
                cap = cap,
                held = held
            ),
            &RIDE_FACTS,
        ),
        (false, true) => (
            format!(
                served_facts!(policy_revisions!()),
                locators = locators,
                cap = cap
            ),
            &DOOR_FACTS,
        ),
        (true, true) => (
            format!(
                served_facts!(concat!(
                    party_revisions_here!("${held}"),
                    policy_revisions!()
                )),
                locators = locators,
                cap = cap,
                held = held
            ),
            &RIDE_DOOR_FACTS,
        ),
    };
    FactsSql {
        ctes,
        columns,
        binds_held: ride,
    }
}

/// The facts the first served row of a statement that selects them carries.
///
/// # Errors
/// [`StorageError::Database`] when a facts column cannot be read;
/// [`StorageError::InvalidRows`] when the row carries no facts, when the
/// aggregated content does not decode, or when the distinct count is
/// negative.
pub(crate) fn facts_of(row: &PgRow) -> Result<ServedFacts, StorageError> {
    let total: Option<i64> = row.try_get(SERVED_TOTAL_COL)?;
    let Some(total) = total else {
        return Err(StorageError::InvalidRows(
            "the first served row carries no served facts".to_owned(),
        ));
    };
    let set: Value = row.try_get(SERVED_ORIGINS_COL)?;
    let origins = set
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let content: Vec<ContentTuple> = serde_json::from_value(row.try_get(SERVED_CONTENT_COL)?)
        .map_err(|e| {
            StorageError::InvalidRows(format!("the served-content aggregate did not decode: {e}"))
        })?;
    Ok(ServedFacts {
        origins,
        origin_count: u64::try_from(total).map_err(|e| {
            StorageError::InvalidRows(format!(
                "the served-origin count {total} is not a count: {e}"
            ))
        })?,
        content: content
            .into_iter()
            .map(
                |(ehr_id, kind, template_id, root_archetype)| ServedContent {
                    ehr_id: ehr_id.map(EhrId),
                    kind,
                    template_id,
                    root_archetype,
                },
            )
            .collect(),
    })
}
