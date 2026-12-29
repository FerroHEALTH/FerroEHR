// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A store that a release candidate of 6.0.0 left goes on in this build: the
//! later migrations run over its data, against a real `PostgreSQL` 18.
//!
//! The clinical set of 6.0.0-rc16 ends with `0023_ehr_access_latest_head`, so
//! every file after it has to apply to a store that stands there. No openEHR
//! spec governs migrations: our own design.

use ferroehr::service::ehr::object::EhrObject;
use sqlx::PgPool;

/// The last clinical migration of 6.0.0-rc16.
const RC16: i64 = 23;

/// What each clinical migration after [`RC16`] adds, as the statements that take
/// it away again, newest first.
///
/// Without its door the store is the one a dump of the candidate restores.
const ADDED_SINCE: &[&[&str]] = &[
    &[
        "DROP VIEW clinical.commit_audit",
        "DROP FUNCTION clinical.commit_audit_change_type(uuid)",
        "DROP TABLE clinical.commit_audit_stated",
        "ALTER TABLE clinical.version DROP COLUMN lifecycle_state_stated",
        "CREATE VIEW clinical.commit_audit AS SELECT f.id FROM clinical.commit_audit_facts f",
    ],
    &[
        "ALTER TABLE clinical.ehr_deletion DROP COLUMN journaled",
        "DROP FUNCTION clinical.withdrawal_noted() CASCADE",
        "DROP TABLE clinical.withdrawal, clinical.withdrawal_head, clinical.withdrawal_note",
    ],
    &["DROP VIEW clinical_door.policy_revisions"],
    &["DELETE FROM clinical.version_without_template"],
    &[
        "ALTER TABLE clinical.template_ref DROP COLUMN provisioned",
        "DROP TRIGGER version_template_unnamed ON clinical.version",
        "DROP FUNCTION clinical.version_template_unnamed()",
        "DROP TABLE clinical.version_without_template",
    ],
    &[
        "DROP VIEW clinical.commit_audit",
        "ALTER TABLE clinical.commit_audit_facts DROP COLUMN change_type_text",
        "ALTER TABLE clinical.version DROP COLUMN lifecycle_state_text",
        "CREATE VIEW clinical.commit_audit AS \
         SELECT f.id, f.time_committed, s.system_id, f.change_type, \
                coalesce(f.description, s.description) AS description, \
                coalesce(f.committer, s.committer) AS committer, f.attestation \
           FROM clinical.commit_audit_facts f \
           LEFT JOIN LATERAL (SELECT p.system_id, p.description, p.committer \
                                FROM clinical.commit_audit_shared p \
                               WHERE p.id = f.shared LIMIT 1) s ON true",
    ],
    &["ALTER TABLE clinical.ehr DROP COLUMN hidden_at"],
    &["ALTER TABLE clinical.ehr DROP COLUMN undone_merges"],
    &["CREATE INDEX idx_commit_audit_time_brin \
         ON clinical.commit_audit_facts USING brin (time_committed) WITH (pages_per_range = 16)"],
    &["ALTER TABLE clinical.access_projection_state DROP COLUMN heads_without_archetype"],
    &[
        "DROP INDEX clinical.idx_version_hot_at_time",
        "CREATE INDEX idx_version_hot_trunk_at_time \
         ON clinical.version_hot (vo_id, committed_at DESC) WHERE branch_number = 0",
    ],
    &[
        "DROP TABLE clinical.event_outbox_withheld",
        "ALTER TABLE clinical.event_outbox DROP COLUMN reader",
    ],
    &["DROP TABLE clinical.undone_merge_decision"],
    &["DROP SCHEMA clinical_door CASCADE"],
    &["DROP TABLE clinical.version_notice"],
];

/// The clinical migrations `pool`'s store has applied.
async fn applied(pool: &PgPool) -> Vec<i64> {
    sqlx::query_scalar("SELECT version FROM clinical._sqlx_migrations ORDER BY version")
        .fetch_all(pool)
        .await
        .expect("the ledger")
}

#[tokio::test]
async fn a_store_of_the_last_candidate_takes_the_later_migrations() {
    let (db, svc) = crate::fixtures::service().await;
    let pool = db.pool();
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let whole = applied(&pool).await;
    for statement in ADDED_SINCE.iter().copied().flatten() {
        sqlx::query(*statement)
            .execute(&pool)
            .await
            .expect("the store goes back to the candidate's");
    }
    let taken_back = sqlx::query("DELETE FROM clinical._sqlx_migrations WHERE version > $1")
        .bind(RC16)
        .execute(&pool)
        .await
        .expect("the ledger goes back too")
        .rows_affected();
    assert_eq!(
        usize::try_from(taken_back).ok(),
        Some(ADDED_SINCE.len()),
        "each migration after the candidate's has its line in ADDED_SINCE"
    );
    assert_eq!(applied(&pool).await.last(), Some(&RC16));

    ferroehr::db::run_migrations(&pool)
        .await
        .expect("the later migrations apply");

    assert_eq!(applied(&pool).await, whole, "the store holds the whole set");
    svc.ehr_object(ehr, EhrObject::Status, None)
        .await
        .expect("a record of the candidate reads");
    crate::fixtures::create_ehr(&svc).await;
}
