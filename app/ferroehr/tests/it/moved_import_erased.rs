// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two documents of one import, of which one was moved to another record that is erased
//! since (#8693). An import has one audit for all its versions, and the signature of each
//! covers it (RM common master06 §Copying). No openEHR spec governs a physical deletion:
//! our own design.

use std::sync::Arc;

use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::versioning::signature::config::{Mode, SigningConfig, VerifyOnRead};
use ferroehr::versioning::signature::signer::Signer;
use serde_json::Value;
use uuid::Uuid;

use crate::erasure_reach::naming;
use crate::extract_parties::{extract_of, item, received};
use crate::fixtures::composition;
use crate::pmir_no_holder::announced;
use crate::pmir_refusals::consumer;
use crate::pmir_undone::{merge, relocate, review, undo};

fn strict() -> Arc<Signer> {
    let config = SigningConfig {
        enabled: true,
        mode: Mode::Digest,
        key_file: None,
        key_passphrase: None,
        key_passphrase_file: None,
        retired_key_files: Vec::new(),
        verify_on_read: Some(VerifyOnRead::Strict),
    };
    Arc::new(Signer::from_config(&config).expect("a signer"))
}

/// The commit audit of the version of `document`, as it is stored.
async fn audit(db: &testkit::TestDb, document: Uuid) -> Value {
    sqlx::query_scalar(
        "SELECT to_jsonb(a) FROM clinical.version v \
           JOIN clinical.commit_audit a ON a.id = v.commit_audit_id WHERE v.vo_id = $1",
    )
    .bind(document)
    .fetch_one(&db.pool())
    .await
    .expect("the audit reads")
}

#[tokio::test]
async fn the_other_document_of_the_import_reads_as_before() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await.with_signer(strict());
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let (theirs, own) = (Uuid::now_v7(), Uuid::now_v7());
    let items = [(theirs, "Written For The Other"), (own, "Of This Patient")].map(|(vo, name)| {
        item(
            "X_VERSIONED_COMPOSITION",
            vo,
            &[received(vo, 1, &composition(name))],
        )
    });
    Box::pin(svc.import_ehr_extract(b.ehr, extract_of(&items), &Unscoped))
        .await
        .expect("imported");
    undo(&svc, &both).await;
    let open = review(&svc).await;
    relocate(&svc, &open, &[theirs], true).await.expect("moved");
    let before = audit(&db, own).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");

    assert_eq!(audit(&db, own).await, before, "its audit");
    let version = format!("{own}::source.example::1");
    svc.composition_version_envelope(b.ehr, version.parse().expect("a version id"))
        .await
        .expect("its signature verifies");
    let left = naming(
        &db.pool(),
        "clinical",
        &["Written For The Other".to_owned()],
    )
    .await;
    assert!(left.is_empty(), "the content is left in {left:?}");
}
