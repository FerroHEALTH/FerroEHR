// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The full version reads.
//!
//! One `version`⋈`audit` statement (attestations folded in as a LATERAL
//! aggregate, the canonical body read off the row's own materialized `body`
//! column), yielding the [`StoredVersion`] shape the versioning layer maps
//! into a `VERSION`/`ORIGINAL_VERSION`.
//!
//! No openEHR spec governs the SQL — our own design. The version-access semantics realized are RM common master06
//! (§Versioned Objects, §Logical Deletion) and master08 §Change Management
//! (time-travel).
//!
//! NOTE (no openEHR spec governs storage tiering — our own design): every full
//! version read names the partitioned parents `version`/`vo_attestation` and
//! pins no tier, so ONE statement serves both partitions — an archived object
//! stays retrievable and a miss never pays a cold-tier retry transaction.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): stored canonical fragments — a typed \
              round-trip drops forward-compatible keys (the openEHR release strategy: minors are compatible supersets)"
)]

use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::access_facts::{
    RefusedVersions, Statements, judged_apart, refused_apart, visible, with_episodes,
};
use crate::storage::ehr_repo::RecordNotices;
use crate::storage::error::StorageError;
use crate::storage::stored_text::{StoredText, body_of};
use crate::versioning::object_version_id::TreeId;

/// A loaded `version`⋈`audit` row plus its reassembled content and
/// attestations — the storage read shape the versioning layer maps into a
/// `VERSION`/`ORIGINAL_VERSION`.
///
/// The tree is returned as its three column ints; the audit fields are
/// flattened (versioning rebuilds the `AUDIT_DETAILS`).
#[derive(Debug, Clone)]
pub struct StoredVersion {
    /// The versioned object's id.
    pub vo_id: VoId,
    /// The `version.kind` discriminator text (`COMPOSITION` / `EHR_STATUS` /
    /// `FOLDER` / …).
    pub kind: String,
    /// The owning EHR, or `None` for a demographic party (no EHR scope).
    pub ehr_id: Option<EhrId>,
    /// The per-vo storage commit ordinal.
    pub sys_version: i32,
    /// `VERSION_TREE_ID` first part.
    pub trunk_version: i32,
    /// `VERSION_TREE_ID` second part; `0` on a trunk row.
    pub branch_number: i32,
    /// `VERSION_TREE_ID` third part; `0` on a trunk row.
    pub branch_version: i32,
    /// `ORIGINAL_VERSION.preceding_version_uid`; `None` for a first version.
    pub preceding_version_uid: Option<String>,
    /// The merge provenance (`other_input_version_uids`); empty when not a merge.
    pub other_input_version_uids: Vec<String>,
    /// The `version_lifecycle_state` numeric code.
    pub lifecycle_state: String,
    /// The text stated beside it, where it is not openEHR's rubric.
    pub lifecycle_state_text: Option<String>,
    /// The version's immutable `creating_system_id`.
    pub creating_system_id: String,
    /// The CONTRIBUTION this version was committed in — on an imported row the
    /// LOCAL import CONTRIBUTION (RM common master06 §Committal and Audits).
    pub contribution_id: Uuid,
    /// The version's `commit_audit` fields (master04 §Audit Details), flattened.
    pub audit_system_id: String,
    /// The version audit's numeric `audit_change_type` group code.
    pub audit_change_type: String,
    /// The text stated beside it, where it is not openEHR's rubric.
    pub audit_change_type_text: Option<String>,
    /// The canonical `DV_TEXT` fragment of the version audit's description,
    /// when the committer supplied one.
    pub audit_description: Option<Value>,
    /// Canonical `PARTY_PROXY` of the committer.
    pub audit_committer: Value,
    /// The canonical fragment of the `ATTESTATION`-declared attributes when the
    /// commit audit is an `ATTESTATION` (RM common master06 §Attestation).
    pub audit_attestation: Option<Value>,
    /// Server-computed commit time (master06 §Committal and Audits).
    pub time_committed: jiff::Timestamp,
    /// The OPT `template_id` a COMPOSITION was committed against (else `None`).
    pub template_id: Option<String>,
    /// The archetype id of the version's root node as the composition wrote
    /// it (the `archetype_node_id` of the root fragment, `node.data` at
    /// `num = 0`), read in the same statement; `None` on a logically deleted
    /// version. The access log classifies by it when the
    /// template id does not.
    pub root_archetype: Option<String>,
    /// `VERSION.signature` (0..1), opaque radix-64 — on an imported row the
    /// `IMPORTED_VERSION` wrapper's own.
    pub signature: Option<String>,
    /// Whether `signature` was supplied verbatim by the client (foreign — never
    /// re-verified at read; master06 §Digital Signature) rather than generated
    /// by this server.
    pub signature_client_supplied: bool,
    /// On an `IMPORTED_VERSION` row, the wrapped `ORIGINAL_VERSION`'s own
    /// `{contribution, commit_audit, signature?}` fragment; `None` on a locally
    /// created version (master06 §Committal and Audits).
    pub wrapped_original: Option<Value>,
    /// Whether the RELEASED openEHR generation set can express this version's
    /// body, as stamped at commit; `None` for a row nothing stamped (committed
    /// before the column existed, or written by a verbatim-replay path — the
    /// EHR-Extract import and the archive load), which the read-time
    /// `spec_profile` gate assesses on the fly. No openEHR spec governs runtime
    /// generation selection — our own design/extension.
    pub stable_compatible: Option<bool>,
    /// The commit-time origin stamp (`version.origins`), a JSON array of
    /// system ids; `None` for a row nothing stamped, which
    /// the read path (`versioning::origins::of_stored`) assesses from the body.
    pub origins: Option<Value>,
    /// The restriction-of-processing mark (`vo_head.restricted_at`), `None`
    /// when unrestricted: GDPR Art. 18(2) leaves storage as the only
    /// processing (`docs/law/eu/gdpr/text.html`), so the seam a stored body
    /// leaves storage through refuses a marked object. Our own design.
    pub restricted_at: Option<jiff::Timestamp>,
    /// Whether this is the object's latest version, the one its head row names.
    pub latest: bool,
    /// The template the object's latest version is judged by, when this version
    /// states none; `None` beside one that does.
    pub head_template: Option<String>,
    /// The episodes the object's latest version is placed in, empty when none;
    /// `None` when the read did not select them.
    pub head_episodes: Option<Vec<crate::versioning::episode::EpisodeKey>>,
    /// Whether an EHDS Art. 3(3) delay withholds the object from the person.
    pub person_withheld: bool,
    /// What the owning EHR's row tells of the whole record, on a read of the
    /// EHR's one container of a kind; nothing on any other.
    pub notices: RecordNotices,
    /// The revision of the owning EHR's settings row the read found.
    pub access_revision: crate::storage::access_projection::Revision,
    /// The materialized canonical body (`version.body` — written from the
    /// same value the node rows decompose from), or [`Value::Null`] for a
    /// logically deleted version (master06 §Logical Deletion). [`Value::Null`]
    /// on a raw read that populated [`Self::canonical_text`] instead.
    pub canonical: Value,
    /// The stored body's bytes, populated only by a [`Body::Text`] read
    /// ([`read_one`]); `None` on every parsed read and on a logically deleted
    /// version. The version copy and a response share them uncopied.
    pub canonical_text: Option<StoredText>,
    /// The `ORIGINAL_VERSION.attestations` that were on the version AT the act
    /// of committal, in commit order (master06 §Attestation "Signing content at
    /// committal") — the ones inside the version's signed canonical form.
    pub attestations_at_committal: Vec<Value>,
    /// The `ORIGINAL_VERSION.attestations` added AFTER committal, in commit
    /// order (master06 §Attestation: "Attestations can be added at any time
    /// after committal of the content being attested") — outside the signed
    /// canonical form.
    pub attestations_after_committal: Vec<Value>,
}

/// The versions `rows` hold that the running request may see.
async fn served(pool: &PgPool, rows: Vec<PgRow>) -> Result<Vec<StoredVersion>, StorageError> {
    let mut stored = rows
        .into_iter()
        .map(|row| {
            let vo_id: VoId = row.try_get("vo_id")?;
            stored_version(vo_id, &row)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let refused = refused_apart(pool, &stored).await?;
    stored.retain(|stored| visible(stored, &refused));
    Ok(stored)
}

// ── the rendered statements ──────────────────────────────────────────────────
// The point reads below expose the statement they run as a named
// constant. Their access path is pinned by the plan-shape suite
// (`tests/it/storage_plans.rs`), which runs EXPLAIN over these constants, so
// what it explains is the statement the read path emits and not a copy that can
// drift away from it.

/// Defines a point read's statement, its twin for a ride, which also
/// selects the party store's revisions (`party_revisions!`, #6320) with the
/// facts copy's snapshot bound at the placeholder after the read's own, and
/// the four forms a request chooses from ([`Statements`]), and for a read the
/// party pool runs, its plain and ride forms reading the policy and
/// definition revisions through the clinical door (`policy_revisions!`).
/// Columns before the `;` are selected beside the version's in every form.
macro_rules! point_reads {
    ($(#[$doc:meta])* $vis:vis $plain:ident, $ride:ident, $all:ident ($held:literal) = $tail:expr) => {
        point_reads!($(#[$doc])* $vis $plain, $ride, $all ($held) = ""; $tail);
    };
    ($(#[$doc:meta])* $vis:vis $plain:ident, $ride:ident, $all:ident ($held:literal) = $head:expr; $tail:expr) => {
        $(#[$doc])*
        $vis const $plain: &str = version_select!($head; $tail);
        #[doc = concat!("[`", stringify!($plain), "`] with the party store's revisions.")]
        $vis const $ride: &str = version_select!(concat!($head, party_revisions!($held)); $tail);
        #[doc = concat!("[`", stringify!($plain), "`] in each of its forms.")]
        $vis const $all: Statements = Statements {
            plain: $plain,
            ride: $ride,
            episodes: version_select!(concat!($head, head_episodes!()); $tail),
            ride_episodes: version_select!(concat!($head, party_revisions!($held), head_episodes!()); $tail),
        };
    };
    (
        $(#[$doc:meta])* $vis:vis $plain:ident, $ride:ident, $all:ident, $door:ident, $both:ident
        ($held:literal) = $tail:expr
    ) => {
        point_reads!($(#[$doc])* $vis $plain, $ride, $all ($held) = $tail);
        #[doc = concat!("[`", stringify!($plain), "`] with the policy and definition revisions \
            read through the clinical door.")]
        $vis const $door: &str = version_select!(policy_revisions!(); $tail);
        #[doc = concat!("[`", stringify!($ride), "`] on the party pool, with the policy and \
            definition revisions read through the clinical door.")]
        $vis const $both: &str =
            version_select!(concat!(party_revisions_here!($held), policy_revisions!()); $tail);
    };
}

/// The condition that the version `v` with the head `h` was the latest of its
/// object at the instant bound at `$at`, on the trunk or a branch.
///
/// From the commit time of its head on that is the head. Before it, of the
/// versions one CONTRIBUTION commits, which share a commit time, it is the one
/// added last.
macro_rules! latest_at {
    ($at:literal) => {
        concat!(
            at_or_before!("v", $at),
            " AND (v.sys_version = h.trunk_head_sys_version OR (h.committed_at > ",
            $at,
            "::timestamptz AND NOT EXISTS (SELECT 1 FROM version s \
             WHERE s.vo_id = v.vo_id AND s.committed_at >= v.committed_at \
               AND (s.committed_at > v.committed_at OR s.sys_version > v.sys_version) AND ",
            at_or_before!("s", $at),
            ")))"
        )
    };
}

point_reads! {
    /// The statement [`read_one`] runs for [`VersionAt::Current`]: the latest version of an object
    /// by id, resolved through the head row's `trunk_head_sys_version`.
    pub READ_CURRENT_SQL, READ_CURRENT_RIDE_SQL, READ_CURRENT, READ_CURRENT_DOOR_SQL, READ_CURRENT_RIDE_DOOR_SQL ("$2") =
        "WHERE v.vo_id = $1 AND h.trunk_head_sys_version = v.sys_version"
}

point_reads! {
    /// The statement [`read_one`] runs for [`VersionAt::Instant`]: the version of an object that was
    /// its latest at an instant (`latest_at!`).
    pub VERSION_AT_SQL, VERSION_AT_RIDE_SQL, VERSION_AT, VERSION_AT_DOOR_SQL, VERSION_AT_RIDE_DOOR_SQL ("$3") =
        concat!("WHERE v.vo_id = $1 AND ", latest_at!("$2"))
}

point_reads! {
    /// The statement [`read_one`] runs for [`VersionAt::Ordinal`]: one version of an object by
    /// its storage ordinal, addressed on the partitioned parent.
    pub READ_VERSION_BY_ORDINAL_SQL, READ_VERSION_BY_ORDINAL_RIDE_SQL, READ_VERSION_BY_ORDINAL, READ_VERSION_BY_ORDINAL_DOOR_SQL, READ_VERSION_BY_ORDINAL_RIDE_DOOR_SQL ("$3") =
        "WHERE v.vo_id = $1 AND v.sys_version = $2"
}

point_reads! {
    /// The statement [`read_one`] runs for [`VersionAt::Tree`]: one version of an object by its
    /// `VERSION_TREE_ID` columns, addressed on the partitioned parent.
    pub READ_VERSION_SQL, READ_VERSION_RIDE_SQL, READ_VERSION, READ_VERSION_DOOR_SQL, READ_VERSION_RIDE_DOOR_SQL ("$5") = "WHERE v.vo_id = $1 AND v.trunk_version = $2 \
     AND v.branch_number = $3 AND v.branch_version = $4"
}

/// Build a [`StoredVersion`] from a `version`⋈`audit` row; the canonical
/// body is the row's own materialized `body` column (`NULL` → [`Value::Null`],
/// a logical delete), so the whole version read is the ONE statement that
/// produced `row`, on whichever tier's connection ran it.
fn stored_version(vo_id: VoId, row: &PgRow) -> Result<StoredVersion, StorageError> {
    let canonical = match body_of(row, "body")? {
        Some(text) => serde_json::from_str(&text).map_err(StorageError::BodyDecode)?,
        None => Value::Null,
    };
    stored_version_fields(vo_id, row, canonical, None)
}

/// [`stored_version`] for a raw-read row: the body is kept as the stored
/// bytes in the row that carried them ([`StoredVersion::canonical_text`]),
/// with `canonical = Value::Null`; the caller parses the text wherever a
/// typed value is still needed.
pub(super) fn stored_version_raw(vo_id: VoId, row: PgRow) -> Result<StoredVersion, StorageError> {
    let mut stored = stored_version_fields(vo_id, &row, Value::Null, None)?;
    stored.canonical_text = StoredText::of_row(row, "body")?;
    Ok(stored)
}

/// The code and the text stated beside it that a `coded_column!` `column` of
/// `row` holds. A code is digits, so the first space ends it.
pub(super) fn coded(row: &PgRow, column: &str) -> Result<(String, Option<String>), StorageError> {
    let code: String = row.try_get(column)?;
    Ok(match code.split_once(' ') {
        Some((code, text)) => (code.to_owned(), Some(text.to_owned())),
        None => (code, None),
    })
}

/// The shared `version`⋈`audit` field mapping of [`stored_version`] /
/// [`stored_version_raw`] — everything except the body representation, which
/// the two builders extract each their own way.
fn stored_version_fields(
    vo_id: VoId,
    row: &PgRow,
    canonical: Value,
    canonical_text: Option<StoredText>,
) -> Result<StoredVersion, StorageError> {
    let sys_version: i32 = row.try_get("sys_version")?;
    // A stored `other_input_version_uids` that does not decode is OUR data
    // gone wrong (the merge inputs of an IMPORTED_VERSION, RM common master06
    // §Distributed Versioning) — serving the version with an empty merge list
    // would answer wrongly rather than loudly, so the decode failure is a codec
    // fault, not a default.
    let other_input_version_uids: Vec<String> = row
        .try_get::<Option<Value>, _>("other_input_version_uids")?
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| {
            StorageError::InvalidRows(format!(
                "version.other_input_version_uids of {vo_id} is not a list of \
                 version uids: {e}"
            ))
        })?
        .unwrap_or_default();
    // The attestations arrive folded into the version-select row (the LATERAL
    // aggregates in `version_select!`), in commit order and already split on
    // `at_committal` — no separate round trip.
    let attestation_list = |column: &str| -> Result<Vec<Value>, StorageError> {
        Ok(row
            .try_get::<Value, _>(column)?
            .as_array()
            .cloned()
            .unwrap_or_default())
    };
    let attestations_at_committal = attestation_list("attestations_at_committal")?;
    let attestations_after_committal = attestation_list("attestations_after_committal")?;
    let (lifecycle_state, lifecycle_state_text) = coded(row, "lifecycle_state")?;
    let (audit_change_type, audit_change_type_text) = coded(row, "change_type")?;
    Ok(StoredVersion {
        vo_id,
        kind: row.try_get("kind")?,
        ehr_id: row.try_get("ehr_id")?,
        sys_version,
        trunk_version: row.try_get("trunk_version")?,
        branch_number: row.try_get("branch_number")?,
        branch_version: row.try_get("branch_version")?,
        preceding_version_uid: row.try_get("preceding_version_uid")?,
        other_input_version_uids,
        lifecycle_state,
        lifecycle_state_text,
        creating_system_id: row.try_get("creating_system_id")?,
        contribution_id: row.try_get("contribution_id")?,
        audit_system_id: row.try_get("system_id")?,
        audit_change_type,
        audit_change_type_text,
        audit_description: row.try_get("description")?,
        audit_committer: row.try_get("committer")?,
        audit_attestation: row.try_get("attestation")?,
        time_committed: row
            .try_get::<jiff_sqlx::Timestamp, _>("time_committed")?
            .to_jiff(),
        template_id: row.try_get("template_id")?,
        root_archetype: row.try_get("root_archetype")?,
        signature: row.try_get("signature")?,
        signature_client_supplied: row.try_get("signature_client_supplied")?,
        wrapped_original: row.try_get("wrapped_original")?,
        stable_compatible: row.try_get("stable_compatible")?,
        origins: row.try_get("origins")?,
        restricted_at: row
            .try_get::<Option<jiff_sqlx::Timestamp>, _>("restricted_at")?
            .map(jiff_sqlx::Timestamp::to_jiff),
        latest: row.try_get("latest")?,
        head_template: row.try_get("head_template")?,
        head_episodes: crate::storage::access_facts::episodes(row)?,
        person_withheld: row.try_get("person_withheld")?,
        notices: RecordNotices::default(),
        access_revision: crate::storage::access_projection::Revision::read(row)?,
        canonical,
        canonical_text,
        attestations_at_committal,
        attestations_after_committal,
    })
}

/// One version a batched `spec_profile` gate still has to decide on: the
/// identity facts its refusal names, plus the root node's nested-set interval
/// so the body can be batch-loaded.
///
/// No openEHR spec governs runtime generation selection — our own
/// design/extension.
#[derive(Debug, Clone)]
pub struct ProfileGateCandidate {
    /// The versioned object's id.
    pub vo_id: VoId,
    /// The per-vo storage commit ordinal.
    pub sys_version: i32,
    /// The `version.kind` discriminator text.
    pub kind: String,
    /// The stored stamp: `Some(false)` (the released generations cannot express
    /// the body) or `None` (nobody asked).
    pub stable_compatible: Option<bool>,
    /// The version's immutable `creating_system_id`.
    pub creating_system_id: String,
    /// `VERSION_TREE_ID` first part.
    pub trunk_version: i32,
    /// `VERSION_TREE_ID` second part; `0` on a trunk row.
    pub branch_number: i32,
    /// `VERSION_TREE_ID` third part; `0` on a trunk row.
    pub branch_version: i32,
    /// The root node's `[num, num_cap]` interval, or `None` for a logically
    /// deleted version (no node rows — RM common master06 §Logical Deletion).
    pub root_interval: Option<(i32, i32)>,
}

/// Read, in ONE statement, the versions among `versions` that are NOT stamped
/// stable-compatible — the only ones a `stable`-profile gate has left to decide.
///
/// `versions` is a `(vo_id, sys_version)` pair list (the primary-key columns, so
/// the join is a key lookup). A version stamped `true` is served on the stamp
/// alone and never comes back here, which is what keeps the common page free of
/// per-row work; the rows returned are ordered by `(vo_id, sys_version)` so a
/// refusal names the same version on every execution.
///
/// AQL reads the primary tier only (an archived object leaves the queryable
/// store), so no cold-tier retry applies here — unlike the point reads above.
///
/// # Errors
/// Returns [`StorageError`] on a driver failure.
pub async fn read_profile_gate_candidates(
    pool: &PgPool,
    versions: &[(VoId, i32)],
) -> Result<Vec<ProfileGateCandidate>, StorageError> {
    if versions.is_empty() {
        return Ok(Vec::new());
    }
    let vo_ids: Vec<Uuid> = versions.iter().map(|(vo_id, _)| vo_id.0).collect();
    let sys_versions: Vec<i32> = versions.iter().map(|(_, sv)| *sv).collect();
    let rows = sqlx::query(concat!(
        "SELECT v.vo_id, v.sys_version, v.kind, ",
        stable_stamp!(),
        " AS stable_compatible, v.creating_system_id, \
         v.trunk_version, v.branch_number, v.branch_version, \
         r.num AS root_num, r.num_cap AS root_num_cap \
         FROM unnest($1::uuid[], $2::int[]) AS a(vo_id, sys_version) \
         JOIN version v ON v.vo_id = a.vo_id AND v.sys_version = a.sys_version \
         LEFT JOIN node r ON r.vo_id = v.vo_id AND r.sys_version = v.content_key AND r.num = 0 \
         WHERE ",
        stable_stamp!(),
        " IS NOT TRUE ORDER BY v.vo_id, v.sys_version",
    ))
    .bind(&vo_ids)
    .bind(&sys_versions)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let root_num: Option<i32> = row.try_get("root_num")?;
        let root_num_cap: Option<i32> = row.try_get("root_num_cap")?;
        out.push(ProfileGateCandidate {
            vo_id: row.try_get("vo_id")?,
            sys_version: row.try_get("sys_version")?,
            kind: row.try_get("kind")?,
            stable_compatible: row.try_get("stable_compatible")?,
            creating_system_id: row.try_get("creating_system_id")?,
            trunk_version: row.try_get("trunk_version")?,
            branch_number: row.try_get("branch_number")?,
            branch_version: row.try_get("branch_version")?,
            root_interval: root_num.zip(root_num_cap),
        });
    }
    Ok(out)
}

/// Read the latest versions of a SET of objects in ONE statement.
///
/// The extract export's demographics chapter resolves every referenced party
/// with one round trip instead of a point read per party. Objects that never
/// existed are simply missing from the result.
///
/// # Errors
/// Returns [`StorageError`] on a driver/reassembly failure.
pub async fn read_currents(
    pool: &PgPool,
    vo_ids: &[VoId],
) -> Result<Vec<StoredVersion>, StorageError> {
    macro_rules! currents_sql {
        ($head:expr) => {
            version_select!($head; "WHERE v.vo_id = ANY($1) AND h.trunk_head_sys_version = v.sys_version")
        };
    }
    if vo_ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = vo_ids.iter().map(|id| id.0).collect();
    let sql = with_episodes(currents_sql!(""), currents_sql!(head_episodes!()));
    let rows = sqlx::query(sql)
        .bind(&ids)
        .fetch_all(&mut *acquire(pool).await?)
        .await?;
    served(pool, rows).await
}

/// Read a SET of specific versions in ONE statement.
///
/// Each is addressed by `(vo_id, VERSION_TREE_ID columns)` — the
/// resolved-CONTRIBUTION reader's batch (a K-member CONTRIBUTION resolves
/// its members without K point reads). Absent versions are simply missing
/// from the result; the caller maps absence to its own refusal.
///
/// # Errors
/// Returns [`StorageError`] on a driver/decode failure.
pub async fn read_versions_by_tree(
    pool: &PgPool,
    refs: &[(VoId, (i32, i32, i32))],
) -> Result<Vec<StoredVersion>, StorageError> {
    macro_rules! by_tree_sql {
        ($head:expr) => {
            version_select!($head;
                "JOIN unnest($1::uuid[], $2::int[], $3::int[], $4::int[]) \
                 AS q(vo_id, trunk_version, branch_number, branch_version) \
                 ON q.vo_id = v.vo_id AND q.trunk_version = v.trunk_version \
                 AND q.branch_number = v.branch_number AND q.branch_version = v.branch_version"
            )
        };
    }
    if refs.is_empty() {
        return Ok(Vec::new());
    }
    let vo_ids: Vec<Uuid> = refs.iter().map(|(id, _)| id.0).collect();
    let trunks: Vec<i32> = refs.iter().map(|(_, (t, _, _))| *t).collect();
    let branches: Vec<i32> = refs.iter().map(|(_, (_, b, _))| *b).collect();
    let branch_versions: Vec<i32> = refs.iter().map(|(_, (_, _, bv))| *bv).collect();
    let rows = sqlx::query(with_episodes(
        by_tree_sql!(""),
        by_tree_sql!(head_episodes!()),
    ))
    .bind(&vo_ids)
    .bind(&trunks)
    .bind(&branches)
    .bind(&branch_versions)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    served(pool, rows).await
}

point_reads! {
    /// The statement [`read_one`] runs for [`VersionAt::CurrentOfKind`]: the
    /// latest version of the EHR's one container of a kind.
    READ_CURRENT_OF_KIND_SQL, READ_CURRENT_OF_KIND_RIDE_SQL, READ_CURRENT_OF_KIND ("$3") =
        record_notices!();
        "JOIN ehr e ON e.id = v.ehr_id \
         WHERE v.ehr_id = $1 AND v.kind = $2 AND h.trunk_head_sys_version = v.sys_version"
}

point_reads! {
    /// The statement [`read_one`] runs for [`VersionAt::InstantOfKind`]: the
    /// version of the EHR's one container of a kind that was its latest at an
    /// instant (`latest_at!`).
    VERSION_AT_OF_KIND_SQL, VERSION_AT_OF_KIND_RIDE_SQL, VERSION_AT_OF_KIND ("$4") =
        record_notices!();
        concat!("JOIN ehr e ON e.id = v.ehr_id WHERE v.ehr_id = $1 AND v.kind = $2 AND ", latest_at!("$3"))
}

point_reads! {
    /// The statement [`read_one`] runs for [`VersionAt::Directory`]: the current
    /// version of the EHR's DIRECTORY folder, with the same slot choice
    /// `crate::storage::ehr_repo::directory_current_meta` makes (prefer a live slot over a
    /// logically deleted one, then the lowest `rank`, so a read after a logical
    /// delete resolves to the deleted version → 204, never 404).
    READ_CURRENT_DIRECTORY_SQL, READ_CURRENT_DIRECTORY_RIDE_SQL, READ_CURRENT_DIRECTORY ("$2") =
        "JOIN ehr_folder f ON f.vo_id = v.vo_id \
     WHERE f.ehr_id = $1 AND h.trunk_head_sys_version = v.sys_version \
     ORDER BY (v.lifecycle_state = '523'), f.rank LIMIT 1"
}

point_reads! {
    /// The statement [`read_one`] runs for [`VersionAt::DirectoryAt`]: the
    /// version in force at an instant of the hierarchy that was the EHR's
    /// DIRECTORY then, over every hierarchy the EHR ever indexed. The slot is
    /// chosen among the versions in force at the instant as
    /// [`READ_CURRENT_DIRECTORY_SQL`] chooses it among the current ones, and the
    /// version of each by `latest_at!`.
    READ_DIRECTORY_AT_SQL, READ_DIRECTORY_AT_RIDE_SQL, READ_DIRECTORY_AT ("$3") =
        concat!(
            "JOIN ehr_folder f ON f.vo_id = v.vo_id WHERE f.ehr_id = $1 AND ",
            latest_at!("$2"),
            " ORDER BY (v.lifecycle_state = '523'), f.rank LIMIT 1"
        )
}

/// The one stored version a point read addresses.
#[derive(Debug, Clone, Copy)]
pub enum VersionAt {
    /// The latest version of an object, on the trunk or a branch
    /// (`latest_version`, RM common `VERSIONED_OBJECT`).
    Current(VoId),
    /// One version of an object by its `VERSION_TREE_ID`, trunk or branch
    /// (`.../version/{version_uid}`; BASE master05 §Syntaxes).
    Tree(VoId, TreeId),
    /// One version of an object by its STORAGE ORDINAL (`sys_version`), for
    /// the internal callers that key rows by ordinal, never a wire version id.
    Ordinal(VoId, i32),
    /// The version of an object that was its latest at an instant (master08
    /// §Change Management, any previous state reconstructable).
    ///
    /// NOTE: ITS-REST `composition_get` answers `version_at_time` or else the latest version, and
    /// RM `version_at_time` names no line, so an instant from the last commit on answers the latest.
    Instant(VoId, jiff::Timestamp),
    /// The latest version of the EHR's one container of `kind`, the
    /// container resolution merged into the read. Valid only for the kinds an
    /// EHR holds one container of (`EHR_STATUS`, RM ehr `ehr.adoc`).
    CurrentOfKind(EhrId, &'static str),
    /// [`VersionAt::CurrentOfKind`] in force at an instant.
    InstantOfKind(EhrId, &'static str, jiff::Timestamp),
    /// The current version of the EHR's DIRECTORY folder, the `ehr_folder`
    /// slot resolution merged into the read.
    Directory(EhrId),
    /// [`VersionAt::Directory`] as it was at an instant: the hierarchy that
    /// was the directory then, which a later one may have replaced.
    DirectoryAt(EhrId, jiff::Timestamp),
}

/// How [`read_one`] returns the version body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
    /// Parsed into [`StoredVersion::canonical`].
    Parsed,
    /// Kept as the stored text in [`StoredVersion::canonical_text`], with
    /// `canonical` [`Value::Null`]: the JSON-accept passthrough source.
    Text,
}

/// Read the one stored version `at` addresses, in one statement, with the body
/// as `body` asks.
///
/// `None` when no such version exists, or when the object is absent to the
/// current request (an EHDS access restriction or delay). A logically deleted
/// version returns with a `Null` body and its `523` lifecycle, so the caller
/// can tell a 404 from a deleted read (RM common master06 §Logical Deletion).
///
/// # Errors
/// Returns [`StorageError`] on a driver failure, or
/// [`StorageError::BodyDecode`] when a stored body does not parse.
pub async fn read_one(
    pool: &PgPool,
    at: VersionAt,
    body: Body,
) -> Result<Option<StoredVersion>, StorageError> {
    let ride = crate::party_binding::request::reads_door();
    let door = crate::party_binding::request::door();
    let through = crate::policy_register::observed::reads_clinical_door();
    // A read the party pool runs behind the clinical door takes one of its door forms.
    let chosen =
        |all: &Statements, door_sql: &'static str, both: &'static str| match (through, ride) {
            (false, _) => all.chosen(),
            (true, false) => door_sql,
            (true, true) => both,
        };
    let query = match at {
        VersionAt::Current(vo_id) => sqlx::query(chosen(
            &READ_CURRENT,
            READ_CURRENT_DOOR_SQL,
            READ_CURRENT_RIDE_DOOR_SQL,
        ))
        .bind(vo_id),
        VersionAt::Tree(vo_id, tree) => {
            let (trunk, branch, branch_version) = tree.columns();
            sqlx::query(chosen(
                &READ_VERSION,
                READ_VERSION_DOOR_SQL,
                READ_VERSION_RIDE_DOOR_SQL,
            ))
            .bind(vo_id)
            .bind(trunk)
            .bind(branch)
            .bind(branch_version)
        }
        VersionAt::Ordinal(vo_id, ordinal) => sqlx::query(chosen(
            &READ_VERSION_BY_ORDINAL,
            READ_VERSION_BY_ORDINAL_DOOR_SQL,
            READ_VERSION_BY_ORDINAL_RIDE_DOOR_SQL,
        ))
        .bind(vo_id)
        .bind(ordinal),
        VersionAt::Instant(vo_id, at) => sqlx::query(chosen(
            &VERSION_AT,
            VERSION_AT_DOOR_SQL,
            VERSION_AT_RIDE_DOOR_SQL,
        ))
        .bind(vo_id)
        .bind(at.to_string()),
        VersionAt::CurrentOfKind(ehr_id, kind) => sqlx::query(READ_CURRENT_OF_KIND.chosen())
            .bind(ehr_id)
            .bind(kind),
        VersionAt::InstantOfKind(ehr_id, kind, at) => sqlx::query(VERSION_AT_OF_KIND.chosen())
            .bind(ehr_id)
            .bind(kind)
            .bind(at.to_string()),
        VersionAt::Directory(ehr_id) => sqlx::query(READ_CURRENT_DIRECTORY.chosen()).bind(ehr_id),
        VersionAt::DirectoryAt(ehr_id, at) => sqlx::query(READ_DIRECTORY_AT.chosen())
            .bind(ehr_id)
            .bind(at.to_string()),
    };
    let query = if ride {
        query.bind(door.as_deref())
    } else {
        query
    };
    let Some(row) = query.fetch_optional(&mut *acquire(pool).await?).await? else {
        return Ok(None);
    };
    let vo_id: VoId = row.try_get("vo_id")?;
    let notices = match at {
        VersionAt::CurrentOfKind(..) | VersionAt::InstantOfKind(..) => RecordNotices::read(&row)?,
        _ => RecordNotices::default(),
    };
    let mut stored = match body {
        Body::Parsed => stored_version(vo_id, &row)?,
        Body::Text => stored_version_raw(vo_id, row)?,
    };
    stored.notices = notices;
    let refused = if judged_apart(&stored) {
        Box::pin(refused_apart(pool, std::slice::from_ref(&stored))).await?
    } else {
        RefusedVersions::default()
    };
    Ok(visible(&stored, &refused).then_some(stored))
}

/// The stored canonical body BYTES of one version, across both storage tiers
/// (`version`), parsed back to a value with the stored key order kept.
///
/// This is the dump/export source: the archived payload carries the
/// codec's own field order because it IS the committed bytes — a node-row
/// reassembly would surface the `node.data` fragments' jsonb key order
/// instead. `Value::Null` for a deleted version or an absent row.
///
/// # Errors
/// [`StorageError::Database`] on row I/O; [`StorageError::BodyDecode`] when a
/// stored body does not parse (storage corruption).
pub async fn stored_body_all(
    conn: &mut PgConnection,
    vo_id: VoId,
    sys_version: i32,
) -> Result<Value, StorageError> {
    let row = sqlx::query("SELECT body FROM version WHERE vo_id = $1 AND sys_version = $2")
        .bind(vo_id)
        .bind(sys_version)
        .fetch_optional(conn)
        .await?;
    match row
        .as_ref()
        .map(|row| body_of(row, "body"))
        .transpose()?
        .flatten()
    {
        Some(text) => serde_json::from_str(&text).map_err(StorageError::BodyDecode),
        None => Ok(Value::Null),
    }
}
