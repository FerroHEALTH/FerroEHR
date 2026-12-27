// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A feed reader that keeps acknowledging learns of every version it was not
//! served, once it may read it, against a real `PostgreSQL` 18 (#8334).
//!
//! The reader acknowledges past an event a legal mark or a directive
//! withheld. While the mark or the denial stands the feed says nothing of it,
//! and afterwards the event arrives once, for that reader alone. No openEHR
//! spec governs eventing: our own design/extension.

use std::time::Duration;

use ferroehr::extensions::outbox::{OutboxDomain, prune};
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use openehr_rm::draft::access_control::terminology::{AccessDefault, CallerKind};
use serde_json::Value;

use crate::fixtures::{composition_by, uv};
use crate::outbox_access::{
    READER, Reader, commit_settings, contribution_of, deny, envelopes, granted_feed, object_scope,
    served, settings,
};

/// Commits a composition named `name` in `ehr` and returns its contribution.
async fn committed(
    svc: &FerroEhrService,
    pool: &sqlx::PgPool,
    ehr: EhrId,
    name: &str,
) -> (uuid::Uuid, Value) {
    let made = svc
        .create_composition(ehr, uv(&composition_by(name, "a clinician"), "249", None))
        .await
        .expect("the composition commits");
    (made.vo_id.0, contribution_of(pool, made.vo_id.0).await)
}

/// Reads everything there is for `reader`, acknowledges the highest `seq` of
/// the outbox as a reader that keeps up does, and returns the contributions
/// it was served.
async fn read_and_acknowledge(
    svc: &FerroEhrService,
    pool: &sqlx::PgPool,
    reader: &Reader,
) -> Vec<Value> {
    let events = served(svc, reader, 100).await;
    let tail: i64 = sqlx::query_scalar("SELECT max(seq) FROM clinical.event_outbox")
        .fetch_one(pool)
        .await
        .expect("the tail");
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, tail)
        .await
        .expect("acknowledge the tail");
    events
        .into_iter()
        .map(|(_, contribution)| contribution)
        .collect()
}

/// A commit under a research objection reaches the reader when the objection
/// is withdrawn, although the reader acknowledged past it and the retention
/// has emptied the outbox; until then the feed says nothing of it.
#[tokio::test]
async fn a_commit_under_a_mark_arrives_once_the_mark_is_lifted() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let marked = crate::fixtures::create_ehr(&svc).await;
    let other = crate::fixtures::create_ehr(&svc).await;
    assert_eq!(read_and_acknowledge(&svc, &pool, &system).await.len(), 2);

    svc.set_research_objection(marked, true, None)
        .await
        .expect("the objection is recorded");
    let (_, unseen) = committed(&svc, &pool, marked, "under the objection").await;
    let (_, seen) = committed(&svc, &pool, other, "beside it").await;
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        [seen],
        "only the other EHR's event is served"
    );
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        Vec::<Value>::new(),
        "the feed says nothing while the objection stands"
    );
    prune(&pool, Duration::ZERO).await.expect("prune");

    svc.set_research_objection(marked, false, None)
        .await
        .expect("the objection is withdrawn");
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        [unseen],
        "the reader learns of the version it was not served"
    );
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        Vec::<Value>::new(),
        "and once"
    );
}

/// An event a directive denied arrives once the settings no longer deny it,
/// while the event of a composition that is still denied stays out.
#[tokio::test]
async fn an_event_a_directive_denied_arrives_once_it_is_admitted() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let (first, first_event) = committed(&svc, &pool, ehr, "first").await;
    let (second, second_event) = committed(&svc, &pool, ehr, "second").await;
    let denied = |vo_id| deny("restriction", &object_scope(vo_id));
    commit_settings(&svc, ehr, settings(&[denied(first), denied(second)])).await;

    let before = read_and_acknowledge(&svc, &pool, &system).await;
    assert!(
        !before.contains(&first_event) && !before.contains(&second_event),
        "both are withheld: {before:?}"
    );

    commit_settings(&svc, ehr, settings(&[denied(second)])).await;
    let after = read_and_acknowledge(&svc, &pool, &system).await;
    assert!(
        after.contains(&first_event),
        "the admitted one arrives: {after:?}"
    );
    assert!(
        !after.contains(&second_event),
        "the denied one still does not: {after:?}"
    );
}

/// An event left out that the reader did not acknowledge past is served in its
/// place and not a second time, and the erasure of an EHR leaves nothing of
/// what was withheld.
#[tokio::test]
async fn an_event_is_not_written_twice_and_an_erasure_leaves_none() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let open = Reader::new(CallerKind::System, None);
    let closed = || Reader::new(CallerKind::System, None).under(AccessDefault::Restricted);
    let withheld = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM clinical.event_outbox_withheld")
            .fetch_one(&pool)
            .await
            .expect("the withheld events")
    };
    let ehr = crate::fixtures::create_ehr(&svc).await;
    assert_eq!(served(&svc, &closed(), 100).await, Vec::new());
    assert_eq!(withheld().await, 1, "the creation is recorded as left out");
    assert_eq!(served(&svc, &open, 100).await.len(), 1);
    assert_eq!(withheld().await, 0, "a served event is withheld no longer");

    let (_, event) = committed(&svc, &pool, ehr, "note").await;
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &closed()).await,
        Vec::<Value>::new()
    );
    assert_eq!(withheld().await, 2);
    svc.admin_ehr_delete(ehr).await.expect("the EHR is deleted");
    assert_eq!(withheld().await, 0, "the erasure removes them");
    let told: Vec<Value> = envelopes(&svc, &open, 100)
        .await
        .into_iter()
        .map(|(_, envelope)| envelope)
        .collect();
    let commits: Vec<&Value> = told
        .iter()
        .filter(|envelope| envelope.get("contribution_id").is_some())
        .collect();
    assert!(
        commits.is_empty(),
        "no commit of the erased EHR is served, the withheld {event} included: {commits:?}"
    );
    let (erase, erased) = (serde_json::json!("erase"), serde_json::json!(ehr.0));
    assert_eq!(
        told.iter()
            .map(|envelope| (envelope.get("event"), envelope.get("ehr_id")))
            .collect::<Vec<_>>(),
        [(Some(&erase), Some(&erased))],
        "the reader is told once that the EHR is erased"
    );
}

/// A reader that lost rows to the prune and caught up while an EHR carried a
/// mark is served the EHR's commits when the mark is lifted, those from before
/// the mark included, and is told nothing of it while a mark stands. A reader
/// that caught up before a mark is told nothing twice.
#[tokio::test]
async fn a_reader_that_caught_up_under_a_mark_is_served_what_it_hid() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let marked = crate::fixtures::create_ehr(&svc).await;
    assert_eq!(served(&svc, &system, 100).await.len(), 1);
    let (_, before) = committed(&svc, &pool, marked, "before the mark").await;
    svc.restrict_processing(marked, None, "gdpr-18-1-a", None)
        .await
        .expect("the EHR is restricted");
    svc.set_research_objection(marked, true, None)
        .await
        .expect("the objection is recorded");

    // An inactive reader holds the prune back no longer, and loses the rows.
    sqlx::query("UPDATE clinical.event_outbox_reader SET active = false")
        .execute(&pool)
        .await
        .expect("the reader is inactive");
    prune(&pool, Duration::ZERO).await.expect("prune");
    let pruned: i64 =
        sqlx::query_scalar("SELECT pruned_through FROM clinical.event_outbox_horizon")
            .fetch_one(&pool)
            .await
            .expect("the horizon");
    svc.reconcile_change_feed()
        .await
        .expect("the reader is granted again");
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, pruned)
        .await
        .expect("the reader goes on after the loss");
    crate::fixtures::create_ehr(&svc).await;
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await.len(),
        1,
        "only the other EHR's creation"
    );

    let nothing = Vec::<Value>::new();
    svc.lift_restriction(marked, None)
        .await
        .expect("the restriction is lifted");
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        nothing,
        "the objection still stands"
    );
    svc.set_research_objection(marked, false, None)
        .await
        .expect("the objection is withdrawn");
    let told = read_and_acknowledge(&svc, &pool, &system).await;
    assert!(told.contains(&before), "the commit is served: {told:?}");
    assert_eq!(told.len(), 2, "the creation and the commit, each once");

    svc.restrict_processing(marked, None, "gdpr-18-1-a", None)
        .await
        .expect("the EHR is restricted again");
    svc.lift_restriction(marked, None)
        .await
        .expect("and the restriction lifted");
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        nothing,
        "a reader that caught up before the mark is told nothing twice"
    );
}
