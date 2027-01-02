// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A `PERSON` that holds a record joined by a merge nobody confirmed is given no sign-in and
//! no representative (#8869). PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling of a
//! merge to its capabilities: our own design.

use uuid::Uuid;

use crate::caller_facts::{as_client, day, interval};
use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::{commit_audit, if_match, lifecycle, object, written_vo};
use crate::party_binding_source::{PROVIDER, REPRESENTATION, representation};
use crate::patient_index::{NATIONAL, identifier, patient};
use crate::pmir_operator::operator;
use crate::pmir_person::{Patient, consumer, states};
use crate::pmir_signed_in::{LOGIN, carries, worked_in};
use crate::pmir_waiting::{Held, Pair, of};
use crate::policy_fixtures::{as_admin, as_holding, capability, create, granted, operation_code};
use ferroehr::error::ServiceError;
use ferroehr::ids::VoId;
use ferroehr::party_binding::protect;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::confirmed::{Outcome, Which};
use ferroehr::service::demographic::rekey::BindingKey;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::versioning::committer::with_committer;
use serde_json::{Value, json};

/// The client of the desk, which may write a representation for [`PROVIDER`].
const DESK: &str = "desk";

/// The `OBJECT_VERSION_ID` of the last version of the `PERSON` `person`.
async fn last_version(db: &testkit::TestDb, person: Uuid) -> String {
    sqlx::query_scalar(
        "SELECT vo_id || '::' || creating_system_id || '::' || trunk_version \
           FROM party.version WHERE vo_id = $1 ORDER BY trunk_version DESC LIMIT 1",
    )
    .bind(person)
    .fetch_one(&db.pool())
    .await
    .expect("the version reads")
}

/// Writes the next version of the `PERSON` `person`, in state `state`, with `identifiers` and
/// declaring `pseudonyms`, as whoever the caller is.
pub(crate) async fn rewritten(
    db: &testkit::TestDb,
    svc: &FerroEhrService,
    (person, state): (Uuid, &str),
    (identifiers, pseudonyms): (&[(&str, &str, &str)], &[String]),
) -> Result<(), ServiceError> {
    let vo = VoId(person);
    let uid = last_version(db, person).await;
    let identifiers: Vec<Value> = identifiers
        .iter()
        .map(|(issuer, id, kind)| identifier(issuer, id, kind))
        .collect();
    let subjects: Vec<Value> = pseudonyms
        .iter()
        .map(|one| identifier(CLINICAL, one, "PI"))
        .collect();
    let body = patient("Eva", &identifiers, &subjects);
    let mut write = WriteRequest::new(crate::typed_body::typed(&body));
    write.lifecycle_state = Some(state.to_owned());
    write.preceding = Some(uid.parse().expect("an OBJECT_VERSION_ID"));
    Box::pin(svc.party_update(
        PartyKind::Person,
        object(vo.to_string()),
        if_match(&uid),
        write,
    ))
    .await
    .map(|_| ())
}

/// An administrator gives `person` the sign-in `login`, and leaves the rest of it.
pub(crate) async fn signs_in(
    db: &testkit::TestDb,
    svc: &FerroEhrService,
    person: Uuid,
    login: &str,
) -> Result<(), ServiceError> {
    let pseudonyms = of(db, person).await;
    let numbers: Vec<String> = sqlx::query_scalar(
        "SELECT value FROM party.binding_patient_identifier \
          WHERE holder_id = $1 AND issuer = $2 ORDER BY value",
    )
    .bind(person)
    .bind(NATIONAL)
    .fetch_all(&db.pool())
    .await
    .expect("the numbers read");
    let mut identifiers = vec![(LOGIN, login, "login")];
    identifiers.extend(numbers.iter().map(|one| (NATIONAL, one.as_str(), "NI")));
    as_admin(rewritten(
        db,
        svc,
        (person, "532"),
        (&identifiers, &pseudonyms),
    ))
    .await
}

/// A representation of the `PERSON` `of` by `by` on `basis`, valid as `validity`, as whoever
/// the caller is; its container and its version.
pub(crate) async fn represents(
    svc: &FerroEhrService,
    (by, of): (Uuid, Uuid),
    (basis, validity): (&str, Option<Value>),
) -> Result<(VoId, String), ServiceError> {
    let body = representation(REPRESENTATION, (VoId(by), VoId(of)), basis, validity);
    let mut write = WriteRequest::new(crate::typed_body::typed(&body));
    write.lifecycle_state = Some("532".to_owned());
    let created = Box::pin(svc.party_relationship_create(write)).await?;
    let uid = created.meta.as_ref().expect("a version").uid.clone();
    Ok((written_vo(&created), uid))
}

/// Somebody who is no patient of the feed.
pub(crate) async fn relative(svc: &FerroEhrService) -> Uuid {
    let (person, _) = create(svc, PartyKind::Person, &patient("Mia", &[], &[]))
        .await
        .expect("the PERSON commits");
    person.0
}

/// The merges that stand, each by its id, the first applied first.
pub(crate) async fn standing(db: &testkit::TestDb) -> Vec<Uuid> {
    sqlx::query_scalar(
        "SELECT id FROM party.pmir_merge WHERE reverted_by IS NULL ORDER BY applied_at, id",
    )
    .fetch_all(&db.pool())
    .await
    .expect("the merges read")
}

/// The administrator looks at the merges of `which` and confirms them as they were shown.
pub(crate) async fn confirm(svc: &FerroEhrService, which: Which) -> Outcome {
    with_committer(Some(operator()), async {
        let shown = svc.pmir_to_confirm(which).await.expect("it is shown");
        svc.pmir_confirm(which, &shown.digest, "checked in the index")
            .await
            .expect("it is confirmed")
    })
    .await
}

/// The text of the refusal `answer` is, which has to be a `409`.
#[track_caller]
pub(crate) fn kept<T: std::fmt::Debug>(answer: Result<T, ServiceError>) -> String {
    let refused = answer.expect_err("nobody confirmed the merge");
    assert!(matches!(refused, ServiceError::Conflict(_)), "{refused:?}");
    refused.to_string()
}

/// Ben merged into Eva although nobody was asked, since neither had a sign-in or somebody who
/// represents them.
pub(crate) struct Joined {
    pub(crate) db: testkit::TestDb,
    pub(crate) svc: FerroEhrService,
    pub(crate) pair: Pair,
}

impl Joined {
    pub(crate) async fn new() -> Self {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db).await;
        let pair = Pair::known(&db, &svc, (Held::Nothing, Held::Nothing)).await;
        let joined = Self { db, svc, pair };
        joined.merges("merge").await;
        joined
    }

    /// The Registry merges them, in the message `id`.
    async fn merges(&self, id: &str) {
        worked_in(&self.svc, id, &self.pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
        self.pair.assert_merged(&self.db, &self.svc).await;
    }

    /// The store an earlier candidate left: what was confirmed is unconfirmed.
    pub(crate) async fn nobody_confirmed(&self) {
        sqlx::query(
            "UPDATE party.pmir_merge SET confirmed_by = NULL, confirmed_at = NULL, \
                    confirm_reason = NULL",
        )
        .execute(&self.db.pool())
        .await
        .expect("the merges are as they were");
    }

    async fn sign_in(&self) -> Result<(), ServiceError> {
        signs_in(&self.db, &self.svc, self.pair.eva_person, "sub-eva").await
    }

    /// Eva signed in and had the merge confirmed before the upgrade that asks for it.
    pub(crate) async fn signed_in_before() -> Self {
        let joined = Self::new().await;
        confirm(&joined.svc, Which::One(standing(&joined.db).await[0])).await;
        joined.sign_in().await.expect("confirmed, she gets one");
        joined.nobody_confirmed().await;
        joined
    }

    async fn carries(&self) -> Vec<String> {
        carries(&self.db, self.pair.eva_person).await
    }
}

#[tokio::test]
async fn a_sign_in_waits_until_the_merge_is_confirmed() {
    let joined = Joined::new().await;
    let merge = standing(&joined.db).await[0];
    let before = joined.carries().await;

    let text = kept(joined.sign_in().await);

    assert!(text.contains(&merge.to_string()), "{text}");
    assert_eq!(joined.carries().await, before, "nothing is written");

    confirm(&joined.svc, Which::One(merge)).await;
    joined.sign_in().await.expect("confirmed, she gets one");
    assert!(joined.carries().await.contains(&"login sub-eva".to_owned()));
}

/// How many representations are kept.
async fn represented(db: &testkit::TestDb) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM party.binding_representation WHERE retired_at IS NULL")
        .fetch_one(&db.pool())
        .await
        .expect("the representations count")
}

/// The desk may write a representation for [`PROVIDER`].
async fn desk(svc: &FerroEhrService) {
    let provider = json!({ "_type": "ELEMENT", "archetype_node_id": "at0031",
        "name": operation_code("provider"),
        "value": { "_type": "DV_IDENTIFIER", "issuer": PROVIDER.0, "id": PROVIDER.1 } });
    granted(
        svc,
        DESK,
        &[capability("write_representation", &[provider])],
    )
    .await;
}

#[tokio::test]
async fn a_representation_waits_and_only_an_administrator_reads_why() {
    let joined = Joined::new().await;
    let (svc, eva) = (&joined.svc, joined.pair.eva_person);
    let merge = standing(&joined.db).await[0].to_string();
    let mia = relative(svc).await;
    desk(svc).await;
    let guard = || represents(svc, (mia, eva), ("GUARD", None));
    let proxy = || represents(svc, (mia, eva), ("DELEGATEE", None));

    let administrator = kept(as_admin(guard()).await);
    let at_the_desk = kept(as_client(svc, DESK, guard()).await);
    let patient = kept(protect::patient(eva, as_holding(&[], proxy())).await);
    let nobody = as_holding(&["CLINICIAN"], guard()).await;

    assert!(administrator.contains(&merge), "{administrator}");
    for text in [&at_the_desk, &patient] {
        assert!(text.contains("waits for an administrator"), "{text}");
        assert!(!text.contains(&merge), "the id in {text}");
        assert!(!text.to_lowercase().contains("merge"), "why in {text}");
    }
    assert!(
        matches!(nobody, Err(ServiceError::Forbidden(_))),
        "{nobody:?}"
    );
    assert_eq!(represented(&joined.db).await, 0);

    confirm(svc, Which::One(standing(&joined.db).await[0])).await;
    as_client(svc, DESK, guard()).await.expect("confirmed");
    assert_eq!(represented(&joined.db).await, 1);
}

/// A steward moves Ben's record by hand: onto somebody who signs in it waits, and back onto
/// Ben's own `PERSON` it goes at once, although he signs in by then.
#[tokio::test]
async fn a_moved_pseudonym_waits_on_another_sign_in_and_goes_back_at_once() {
    let joined = Joined::new().await;
    let (db, svc, pair) = (&joined.db, &joined.svc, &joined.pair);
    let other = Patient::registered(svc).await;
    let login = [(LOGIN, "sub-other", "login")];
    let third = crate::pmir_signed_in::person(svc, &other, &login).await;
    signs_in(db, svc, pair.ben_person, "sub-ben")
        .await
        .expect("Ben's PERSON holds no record by now");
    let own = [pair.eva.pseudonym.clone()];
    let numbers = [(NATIONAL, "NAT-EVA", "NI")];
    as_admin(rewritten(
        db,
        svc,
        (pair.eva_person, "532"),
        (&numbers, &own),
    ))
    .await
    .expect("it is taken off Eva's");
    let both = [other.pseudonym.clone(), pair.ben.pseudonym.clone()];

    let onto_another = as_admin(rewritten(db, svc, (third, "532"), (&login, &both))).await;

    kept(onto_another);
    assert_eq!(of(db, third).await, [other.pseudonym.as_str()]);
    let bens = [pair.ben.pseudonym.clone()];
    let login = [(LOGIN, "sub-ben", "login")];
    as_admin(rewritten(
        db,
        svc,
        (pair.ben_person, "532"),
        (&login, &bens),
    ))
    .await
    .expect("it goes back to whom it was taken from");
    assert_eq!(of(db, pair.ben_person).await, bens);
}

#[tokio::test]
async fn a_sign_in_that_was_there_goes_on_and_another_one_waits() {
    let joined = Joined::signed_in_before().await;
    let (db, svc, eva) = (&joined.db, &joined.svc, joined.pair.eva_person);
    let pseudonyms = of(db, eva).await;
    let login = [(LOGIN, "sub-eva", "login")];

    as_admin(rewritten(db, svc, (eva, "532"), (&login, &pseudonyms)))
        .await
        .expect("a change that gives nobody a sign-in");
    let more = [states(
        &joined.pair.eva.pix,
        &["NAT-EVA", "NAT-BEN", "NAT-MORE"],
        &[&joined.pair.eva.pseudonym, &joined.pair.ben.pseudonym],
    )];
    assert_eq!(
        worked_in(svc, "more", &more).await,
        Vec::<String>::new(),
        "the feed goes on"
    );
    assert!(joined.carries().await.contains(&"NI NAT-MORE".to_owned()));

    let to = BindingKey {
        issuer: LOGIN.to_owned(),
        value: "sub-new".to_owned(),
    };
    kept(as_admin(svc.rekey_party(VoId(eva), to)).await);
    assert!(joined.carries().await.contains(&"login sub-eva".to_owned()));
}

/// RM common master06 §Version Lifecycle: a contribution may revert a deletion.
#[tokio::test]
async fn a_deleted_person_is_not_brought_back_with_its_sign_in() {
    let joined = Joined::signed_in_before().await;
    let (db, svc, eva) = (&joined.db, &joined.svc, joined.pair.eva_person);
    let pseudonyms = of(db, eva).await;
    crate::policy_fixtures::delete(svc, PartyKind::Person, &last_version(db, eva).await).await;
    let subjects: Vec<Value> = pseudonyms
        .iter()
        .map(|one| identifier(CLINICAL, one, "PI"))
        .collect();
    let back = json!({
        "versions": [{
            "commit_audit": commit_audit("816", "restoration", "T"),
            "lifecycle_state": lifecycle("532"),
            "preceding_version_uid": { "value": last_version(db, eva).await },
            "data": patient("Eva", &[identifier(LOGIN, "sub-eva", "login")], &subjects),
        }],
        "audit": commit_audit("251", "modification", "T"),
    });

    let refused = as_admin(Box::pin(svc.demographic_contribution_create(back.clone()))).await;

    kept(refused);
    assert_eq!(joined.carries().await, Vec::<String>::new());
    confirm(svc, Which::One(standing(db).await[0])).await;
    as_admin(Box::pin(svc.demographic_contribution_create(back)))
        .await
        .expect("confirmed, she comes back");
    assert!(joined.carries().await.contains(&"login sub-eva".to_owned()));
}

/// The next version of the representation `held` of `of` by `by`, valid as `validity`.
async fn renewed(
    svc: &FerroEhrService,
    (by, of): (Uuid, Uuid),
    held: &(VoId, String),
    validity: Value,
) -> Result<(), ServiceError> {
    let parties = (VoId(by), VoId(of));
    let body = representation(REPRESENTATION, parties, "GUARD", Some(validity));
    let mut write = WriteRequest::new(crate::typed_body::typed(&body));
    write.lifecycle_state = Some("532".to_owned());
    write.preceding = Some(held.1.parse().expect("an OBJECT_VERSION_ID"));
    as_admin(async {
        Box::pin(svc.party_relationship_update(held.0, if_match(&held.1), write)).await
    })
    .await
    .map(|_| ())
}

#[tokio::test]
async fn a_live_representation_is_prolonged_and_a_lapsed_one_waits() {
    let joined = Joined::new().await;
    let (svc, eva) = (&joined.svc, joined.pair.eva_person);
    let (mia, tom) = (relative(svc).await, relative(svc).await);
    confirm(svc, Which::One(standing(&joined.db).await[0])).await;
    let until = |last: i64| interval(&day(-900), Some(&day(last)));
    let live = as_admin(represents(svc, (mia, eva), ("GUARD", Some(until(30)))))
        .await
        .expect("the live one");
    let lapsed = as_admin(represents(svc, (tom, eva), ("GUARD", Some(until(-300)))))
        .await
        .expect("the one that ended");
    joined.nobody_confirmed().await;

    renewed(svc, (mia, eva), &live, until(300))
        .await
        .expect("a longer end");
    kept(renewed(svc, (tom, eva), &lapsed, until(300)).await);
}

/// Cara had no `PERSON` and no record: the merge gives her Ben's, and moves no record.
#[tokio::test]
async fn a_person_a_merge_took_over_waits_too() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::Nothing)).await;
    crate::pmir_waiting::merged_into_cara(&db, &svc, &pair, &[]).await;
    let merge = standing(&db).await[0];

    let text = kept(signs_in(&db, &svc, pair.ben_person, "sub-cara").await);

    assert!(text.contains(&merge.to_string()), "{text}");
    confirm(&svc, Which::One(merge)).await;
    signs_in(&db, &svc, pair.ben_person, "sub-cara")
        .await
        .expect("confirmed");
}

#[tokio::test]
async fn every_merge_of_a_chain_has_to_be_confirmed() {
    let joined = Joined::new().await;
    let (db, svc, pair) = (&joined.db, &joined.svc, &joined.pair);
    let cara = Patient::registered(svc).await;
    let all = [&cara.pseudonym, &pair.eva.pseudonym, &pair.ben.pseudonym];
    worked_in(
        svc,
        "cara",
        &[states(&cara.pix, &["NAT-CARA"], &[&cara.pseudonym])],
    )
    .await;
    let notices = [
        crate::pmir_apart::merges(&pair.eva.pix, &cara.pix),
        states(
            &cara.pix,
            &["NAT-CARA", "NAT-EVA", "NAT-BEN"],
            &all.map(String::as_str),
        ),
    ];
    worked_in(svc, "on", &notices).await;
    let [first, second] = standing(db).await[..] else {
        panic!("two merges stand");
    };
    let holder: Uuid = sqlx::query_scalar(
        "SELECT DISTINCT holder_id FROM party.binding_record_subject \
          WHERE lower(subject_id) = lower($1)",
    )
    .bind(&pair.ben.pseudonym)
    .fetch_one(&db.pool())
    .await
    .expect("one PERSON holds Ben's record");

    let both = kept(signs_in(db, svc, holder, "sub-cara").await);
    confirm(svc, Which::One(first)).await;
    let one = kept(signs_in(db, svc, holder, "sub-cara").await);

    for merge in [first, second] {
        assert!(both.contains(&merge.to_string()), "{merge} in {both}");
    }
    assert!(!one.contains(&first.to_string()), "{one}");
    assert!(one.contains(&second.to_string()), "{one}");
    confirm(svc, Which::One(second)).await;
    signs_in(db, svc, holder, "sub-cara")
        .await
        .expect("both are confirmed");
}

#[tokio::test]
async fn an_undone_merge_keeps_nobody_out() {
    let joined = Joined::new().await;
    kept(joined.sign_in().await);

    worked_in(&joined.svc, "undone", &joined.pair.apart()).await;

    joined.pair.assert_apart(&joined.db, &joined.svc).await;
    joined.sign_in().await.expect("her record is hers alone");
}

#[tokio::test]
async fn the_same_merge_made_again_is_confirmed_again() {
    let joined = Joined::new().await;
    let first = standing(&joined.db).await[0];
    confirm(&joined.svc, Which::One(first)).await;
    worked_in(&joined.svc, "undone", &joined.pair.apart()).await;
    joined.merges("again").await;

    let text = kept(joined.sign_in().await);

    let [again] = standing(&joined.db).await[..] else {
        panic!("one merge stands");
    };
    assert_ne!(again, first);
    assert!(text.contains(&again.to_string()), "{text}");
}
