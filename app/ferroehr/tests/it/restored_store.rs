// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a restored store says of itself, whatever the configuration says, and the
//! records a restore mixes up (#8361). No specification governs a restore: our own
//! design.

use ferroehr::service::admin::existence::Existence;
use ferroehr::service::admin::recovery::Standing;
use ferroehr::withdrawals::access::State;
use ferroehr::withdrawals::restore::keeps;

use crate::admin_fixture::repository;
use crate::fixtures::create_ehr;
use crate::journal_replay::{after, begun, gone, journal, lost, opened, replayed, standings};
use crate::pmir_operator::operator;
use crate::withdrawals::Place;

/// The server that was given no `[recovery]` asks the store, so a store with a journal
/// says so also where it was restored on a new machine, and what it owes is counted.
#[tokio::test]
async fn a_store_says_itself_that_it_keeps_a_journal_and_what_it_owes() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    assert_eq!(keeps(&pool).await.expect("it reads"), None);
    let store = begun(&pool, &place, "clinical").await;
    assert_eq!(keeps(&pool).await.expect("it reads"), Some(0));
    lost(&pool, &journal(&place, "clinical"), vec![gone(ehr.0)]).await;
    let pending = store.pending().await.expect("reads");
    store.take_over(&pending).await.expect("taken over");
    assert_eq!(keeps(&pool).await.expect("it reads"), Some(1));
    let refused = svc.end_journal(&operator()).await.expect_err("refused");
    assert!(refused.to_string().contains("[recovery]"), "{refused}");
    assert_eq!(keeps(&pool).await.expect("it reads"), Some(1), "still owed");
}

/// Whoever ended the journal of a restored store by mistake can still replay it.
#[tokio::test]
async fn a_journal_that_was_ended_by_mistake_is_still_replayed() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    begun(&pool, &place, "clinical").await;
    lost(&pool, &journal(&place, "clinical"), vec![gone(ehr.0)]).await;
    assert!(svc.end_journal(&operator()).await.expect("ended"));
    let stores = [opened(&pool, &place, "clinical")];
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    let known = svc.admin_ehr_existence(&[ehr]).await.expect("reads");
    assert!(!matches!(known.as_slice(), [(_, Existence::Exists)]));
}

/// A backup of a time when no journal was kept, under one that began since.
#[tokio::test]
async fn a_backup_of_a_time_without_a_journal_is_replayed_with_its_gap_named() {
    let (_db, pool, svc) = repository().await;
    let (place, anew) = (Place::new(), Place::new());
    let ehr = create_ehr(&svc).await;
    begun(&pool, &place, "clinical").await;
    svc.end_journal(&operator()).await.expect("ended");
    let backup = crate::withdrawals::head(&pool).await;
    let store = opened(&pool, &anew, "clinical");
    store.begin_anew().await.expect("begun anew");
    lost(&pool, &journal(&anew, "clinical"), vec![gone(ehr.0)]).await;
    crate::withdrawals::restore(&pool, backup).await;
    sqlx::query("UPDATE clinical.withdrawal_head SET kept = false")
        .execute(&pool)
        .await
        .expect("as the backup has it");

    let stores = [store];
    let plan = svc.journal_plan(&stores).await.expect("the plan");
    assert!(plan.has_gap(), "nobody can say what was withdrawn between");
    let digest = plan.digest().expect("a digest");
    let applied = svc
        .apply_journal(&operator(), &stores, &digest, true)
        .await
        .expect("applied");
    assert_eq!(standings(&applied), [Standing::Done]);
}

/// GDPR Art. 17: an EHR that was erased and made again under its id is another record,
/// and the one of the backup goes.
#[tokio::test]
async fn an_erased_record_does_not_pass_for_the_one_made_under_its_id() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    let stores = [begun(&pool, &place, "clinical").await];
    let made_again = after(&stores[0], ehr, |ehr| {
        ehr.created = jiff::Timestamp::MAX;
        ehr.is_queryable = false;
    })
    .await;
    lost(&pool, &journal(&place, "clinical"), vec![made_again]).await;
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    let now = stores[0].now(ehr.0).await.expect("it reads");
    assert_eq!(now, State::Erased);
}

/// RM ehr master04 §EHR Status: the subject says whose record it is. A corrected one is
/// corrected again, also where the settings bind who may do so, and a line that was
/// written for a flag names nobody.
#[tokio::test]
async fn a_corrected_subject_is_corrected_again_and_a_flag_names_nobody() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    let stores = [begun(&pool, &place, "clinical").await];
    let versions = svc.ehr_access_versions(ehr).await.expect("the versions");
    let current = versions.first().expect("a version").0.clone();
    svc.commit_ehr_access_settings(ehr, &current, crate::admin_existence::restricted())
        .await
        .expect("the backup holds an opt-out");
    stores[0].copy().await.expect("copied");
    let State::Ehr(flagged) = crate::journal_replay::newest(&place, "clinical").state else {
        panic!("a line about the EHR");
    };
    assert_eq!(flagged.subject, None, "who it is of did not change");

    let subject = serde_json::json!({ "_type": "PARTY_SELF", "external_ref": {
        "_type": "PARTY_REF", "namespace": "patients.example", "type": "PERSON",
        "id": { "_type": "GENERIC_ID", "value": "the-right-one", "scheme": "test" } } });
    let text = subject.to_string();
    let corrected = after(&stores[0], ehr, |ehr| ehr.subject = Some(text)).await;
    lost(&pool, &journal(&place, "clinical"), vec![corrected]).await;
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    let named: Option<String> =
        sqlx::query_scalar("SELECT subject_id FROM clinical.ehr WHERE id = $1")
            .bind(ehr.0)
            .fetch_one(&pool)
            .await
            .expect("the subject reads");
    assert_eq!(named.as_deref(), Some("the-right-one"));
    let State::Ehr(line) = crate::journal_replay::newest(&place, "clinical").state else {
        panic!("a line about the EHR");
    };
    assert!(line.subject.is_some(), "a correction is in the line");
}
