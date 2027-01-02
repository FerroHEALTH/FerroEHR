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
        "DROP FUNCTION clinical.moved_document_registered() CASCADE",
        "DROP TABLE clinical.document_deletion",
    ],
    &[
        "DROP FUNCTION clinical.document_moved() CASCADE",
        "DROP TABLE clinical.moved_document_back",
    ],
    &[
        "ALTER TABLE clinical.undone_merge_decision DROP COLUMN not_on_copy, \
       DROP COLUMN copy_held_until, DROP COLUMN dismissed",
    ],
    &["ALTER TABLE clinical.undone_merge_decision DROP COLUMN said_by"],
    &[
        "ALTER TABLE clinical.restriction DROP COLUMN follows",
        "DROP TABLE clinical.record_doubt",
    ],
    &[
        "ALTER TABLE clinical.ehr_deletion DROP COLUMN moves_named",
        "DROP FUNCTION clinical.moved_document_erased_head() CASCADE",
        "DROP FUNCTION clinical.moved_into(uuid[])",
        "DROP FUNCTION clinical.moved_through(uuid[])",
    ],
    // Its triggers go with the function they call, below.
    &[
        "ALTER TABLE clinical.withdrawal_note DROP COLUMN noted_at",
        "ALTER TABLE clinical.withdrawal DROP COLUMN noted_at",
    ],
    &[
        "DROP TRIGGER contribution_events_deleted ON clinical.contribution",
        "DROP FUNCTION clinical.contribution_events_deleted()",
        "ALTER TABLE clinical.event_outbox ADD CONSTRAINT fk_event_outbox_contribution \
           FOREIGN KEY (contribution_id) REFERENCES clinical.contribution (id) ON DELETE CASCADE",
    ],
    &["DROP INDEX clinical.idx_vo_attestation_cold_contribution"],
    &["DROP INDEX clinical.idx_version_cold_commit_audit"],
    &["DROP INDEX clinical.idx_version_cold_ehr"],
    &["DROP INDEX clinical.idx_node_hot_value_time"],
    &["DROP STATISTICS clinical.st_node_hot_value_time"],
    &["CREATE INDEX idx_event_outbox_committed ON clinical.event_outbox (committed_at)"],
    &[
        "DROP TRIGGER blob_ref_holds ON clinical.blob_ref",
        "DROP FUNCTION clinical.blob_ref_holds(), clinical.collect_blobs(text[])",
        "DROP TABLE clinical.blob_collected",
    ],
    &[
        "DROP VIEW clinical.commit_audit",
        "DROP FUNCTION clinical.commit_audit_change_type(uuid)",
        "DROP TABLE clinical.commit_audit_stated",
        "ALTER TABLE clinical.version DROP COLUMN lifecycle_state_stated",
        "CREATE VIEW clinical.commit_audit AS SELECT f.id FROM clinical.commit_audit_facts f",
    ],
    &["ALTER TABLE clinical.version DROP COLUMN stamp_unasked"],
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
    &["DROP FUNCTION clinical.moved_document_erased()"],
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

/// Takes `pool`'s store back to the one the candidate left.
async fn back_to_the_candidate(pool: &PgPool) {
    for statement in ADDED_SINCE.iter().copied().flatten() {
        sqlx::query(*statement)
            .execute(pool)
            .await
            .expect("the store goes back to the candidate's");
    }
    let taken_back = sqlx::query("DELETE FROM clinical._sqlx_migrations WHERE version > $1")
        .bind(RC16)
        .execute(pool)
        .await
        .expect("the ledger goes back too")
        .rows_affected();
    assert_eq!(
        usize::try_from(taken_back).ok(),
        Some(ADDED_SINCE.len()),
        "each migration after the candidate's has its line in ADDED_SINCE"
    );
    assert_eq!(
        applied(pool).await.last(),
        Some(&RC16),
        "the ledger ends with the candidate's last"
    );
}

/// An index is built while a commit is under way and others come: the build waits for the
/// first and holds back none of them (#8510). An attestation and a CONTRIBUTION taken member
/// by member ask for the cold tier too, whether or not the record is archived (#8775).
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test holds a lock on a raw pool connection, outside any request"
)]
async fn commits_go_on_beside_the_build_of_an_index() {
    let (db, svc) = crate::fixtures::service().await;
    let pool = db.pool();
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let attested = svc
        .create_composition(
            ehr,
            crate::fixtures::uv(&crate::fixtures::composition("attested"), "249", None),
        )
        .await
        .expect("a composition")
        .version_uid();
    for (schema, file, index, table) in [
        ("clinical", 43_i64, "idx_node_hot_value_time", "node_hot"),
        ("party", 43, "idx_node_hot_value_time", "node_hot"),
        ("clinical", 45, "idx_version_cold_ehr", "version_cold"),
        (
            "clinical",
            46,
            "idx_version_cold_commit_audit",
            "version_cold",
        ),
        (
            "clinical",
            47,
            "idx_vo_attestation_cold_contribution",
            "vo_attestation_cold",
        ),
        ("party", 58, "idx_version_cold_contribution", "version_cold"),
        ("party", 59, "idx_version_cold_commit_audit", "version_cold"),
        (
            "party",
            60,
            "idx_vo_attestation_cold_contribution",
            "vo_attestation_cold",
        ),
        ("party", 62, "idx_version_hot_ids_named", "version_hot"),
        ("party", 63, "idx_version_cold_ids_named", "version_cold"),
    ] {
        for statement in [
            format!("DROP INDEX {schema}.{index}"),
            format!("DELETE FROM {schema}._sqlx_migrations WHERE version = {file}"),
        ] {
            sqlx::query(sqlx::AssertSqlSafe(statement))
                .execute(&pool)
                .await
                .expect("the store goes back to before the index");
        }
        let lock = |how: &str| {
            sqlx::AssertSqlSafe(format!(
                "LOCK TABLE {schema}.{table} IN ROW EXCLUSIVE MODE {how}"
            ))
        };
        let mut commit = pool.begin().await.expect("a commit begins");
        sqlx::query(lock(""))
            .execute(&mut *commit)
            .await
            .expect("the commit writes the table");
        let (migrated, ()) = tokio::join!(ferroehr::db::run_migrations(&pool), async {
            testkit::lock_waits::queued(&pool, 1)
                .await
                .expect("the build waits for the commit");
            let mut other = pool.begin().await.expect("another commit begins");
            sqlx::query(lock("NOWAIT"))
                .execute(&mut *other)
                .await
                .expect("the other commit does not queue behind the build");
            other.commit().await.expect("the other commit ends");
            svc.create_composition(
                ehr,
                crate::fixtures::uv(&crate::fixtures::composition("beside"), "249", None),
            )
            .await
            .expect("a composition is committed beside the build");
            crate::service_aql_attestation::attest(&svc, ehr, &attested, index, false).await;
            commit.commit().await.expect("the commit ends");
        });
        migrated.expect("the migrations apply");
        let valid: bool = sqlx::query_scalar(
            "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass($1)",
        )
        .bind(format!("{schema}.{index}"))
        .fetch_one(&pool)
        .await
        .expect("the index is there");
        assert!(valid, "{schema}.{index}");
    }
}

#[tokio::test]
async fn a_store_of_the_last_candidate_takes_the_later_migrations() {
    let (db, svc) = crate::fixtures::service().await;
    let pool = db.pool();
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let whole = applied(&pool).await;
    back_to_the_candidate(&pool).await;

    ferroehr::db::run_migrations(&pool)
        .await
        .expect("the later migrations apply");

    assert_eq!(applied(&pool).await, whole, "the store holds the whole set");
    svc.ehr_object(ehr, EhrObject::Status, None)
        .await
        .expect("a record of the candidate reads");
    crate::fixtures::create_ehr(&svc).await;
}

/// A candidate stamped every version a `stable` server wrote as released
/// content (#8558). After the upgrade such a version is judged when it is read.
#[tokio::test]
async fn a_wrong_stamp_of_the_candidate_is_judged_at_the_read() {
    let (db, svc) = crate::fixtures::service().await;
    let pool = db.pool();
    let later = crate::service_spec_profile::development_only_composition();
    let clean = crate::service_spec_profile::stable_clean_composition();
    let (later_ehr, later) = crate::service_spec_profile::commit(&svc, &later).await;
    let (clean_ehr, clean) = crate::service_spec_profile::commit(&svc, &clean).await;
    back_to_the_candidate(&pool).await;
    sqlx::query("UPDATE clinical.version SET stable_compatible = true")
        .execute(&pool)
        .await
        .expect("the candidate's stamps");

    ferroehr::db::run_migrations(&pool)
        .await
        .expect("the later migrations apply");

    let stable = crate::service_spec_profile::stable_service(&pool);
    stable
        .read_composition_raw(clean_ehr, clean, None)
        .await
        .expect("released content is served");
    let refused = stable.read_composition_raw(later_ehr, later, None).await;
    assert!(
        matches!(refused, Err(ferroehr::error::ServiceError::Conflict(_))),
        "content of a later release is refused"
    );
}
