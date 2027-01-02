// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the identity feed leaves to an administrator: a merge, or a new pseudonym, of a
//! patient with a sign-in or a representation (#8867). Until the approval each number and
//! each `PERSON` reaches the records it reached before the message. PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: our own design.

use ihe_iti::pmir::server::notification::Notice;
use uuid::Uuid;

use crate::caller_facts::{care_of, day, interval, relate_as, team};
use crate::ehr_index_ihe::CLINICAL;
use crate::patient_index::{NATIONAL, sorted};
use crate::pmir_apart::{merges, opens};
use crate::pmir_operator::read_back;
use crate::pmir_person::{Patient, consumer, declared, expected, states, versions};
use crate::pmir_read_back::read_all;
use crate::pmir_refusals::{CLIENT, merged};
use crate::pmir_registry::registry;
use crate::pmir_signed_in::{LOGIN, carries, person, worked_in};
use crate::policy_fixtures::{CARE_PROVIDER, care_provider, create};
use ferroehr::ids::VoId;
use ferroehr::party_binding::grants::caller::care_of::CareOf;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::storage::access_projection::EhrSubject;

/// Why a patient is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// They are not.
    Nothing,
    /// They have a sign-in.
    SignIn,
    /// Somebody represents them.
    Represented,
    /// Somebody represents them from a later day.
    RepresentedLater,
    /// They represent somebody.
    Represents,
}

/// Two patients the feed knows, each with a `PERSON`, a record and a number: `NAT-BEN`,
/// whom the Registry merges into `NAT-EVA`.
pub(crate) struct Pair {
    pub(crate) eva: Patient,
    pub(crate) ben: Patient,
    pub(crate) eva_person: Uuid,
    pub(crate) ben_person: Uuid,
}

impl Pair {
    pub(crate) async fn known(
        db: &testkit::TestDb,
        svc: &FerroEhrService,
        (eva_held, ben_held): (Held, Held),
    ) -> Self {
        let (eva, ben) = (
            Patient::registered(svc).await,
            Patient::registered(svc).await,
        );
        let eva_person = protected(db, svc, &eva, "NAT-EVA", eva_held).await;
        let ben_person = protected(db, svc, &ben, "NAT-BEN", ben_held).await;
        let pair = Self {
            eva,
            ben,
            eva_person,
            ben_person,
        };
        assert_eq!(
            worked_in(svc, "known", &pair.apart()).await,
            Vec::<String>::new(),
            "both are known"
        );
        pair
    }

    /// The Registry stating both of them, each alone.
    pub(crate) fn apart(&self) -> [Notice; 2] {
        [
            states(&self.eva.pix, &["NAT-EVA"], &[&self.eva.pseudonym]),
            states(&self.ben.pix, &["NAT-BEN"], &[&self.ben.pseudonym]),
        ]
    }

    /// The Registry merging Ben into Eva, who is stated with `nationals`.
    pub(crate) fn merge(&self, nationals: &[&str]) -> [Notice; 2] {
        [
            merges(&self.ben.pix, &self.eva.pix),
            states(
                &self.eva.pix,
                nationals,
                &[&self.eva.pseudonym, &self.ben.pseudonym],
            ),
        ]
    }

    /// Holds that each number and each `PERSON` reaches their own record and no other.
    pub(crate) async fn assert_apart(&self, db: &testkit::TestDb, svc: &FerroEhrService) {
        assert_eq!(opens(svc, "NAT-EVA").await, [self.eva.ehr], "by Eva's");
        assert_eq!(opens(svc, "NAT-BEN").await, [self.ben.ehr], "by Ben's");
        assert_eq!(
            of(db, self.eva_person).await,
            [self.eva.pseudonym.as_str()],
            "what Eva's sign-in and representatives go by"
        );
        assert_eq!(
            of(db, self.ben_person).await,
            [self.ben.pseudonym.as_str()],
            "what Ben's sign-in and representatives go by"
        );
    }

    /// Holds that the merge is made: Eva's `PERSON` has both, and Ben's has nothing.
    pub(crate) async fn assert_merged(&self, db: &testkit::TestDb, svc: &FerroEhrService) {
        let both = sorted(vec![self.eva.ehr, self.ben.ehr]);
        assert_eq!(opens(svc, "NAT-EVA").await, both, "by Eva's");
        assert_eq!(opens(svc, "NAT-BEN").await, both, "by Ben's");
        assert_eq!(
            of(db, self.ben_person).await,
            Vec::<String>::new(),
            "what Ben's sign-in and representatives go by"
        );
    }
}

/// The pseudonyms `person` declares.
pub(crate) async fn of(db: &testkit::TestDb, person: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT subject_id FROM party.binding_record_subject WHERE holder_id = $1 ORDER BY 1",
    )
    .bind(person)
    .fetch_all(&db.pool())
    .await
    .expect("the record subjects read")
}

/// The `PERSON` of `one` with the number `national`, protected by `held`.
async fn protected(
    db: &testkit::TestDb,
    svc: &FerroEhrService,
    one: &Patient,
    national: &str,
    held: Held,
) -> Uuid {
    let mut identifiers = vec![(NATIONAL, national, "NI")];
    if held == Held::SignIn {
        identifiers.push((LOGIN, national, "login"));
    }
    let own = person(svc, one, &identifiers).await;
    let other = Uuid::now_v7();
    let (representative, subject, validity) = match held {
        Held::Nothing | Held::SignIn => return own,
        Held::Represented => (other, own, "{[2020-01-01,)}"),
        Held::RepresentedLater => (other, own, "{[2999-01-01,)}"),
        Held::Represents => (own, other, "{[2020-01-01,)}"),
    };
    sqlx::query(
        "INSERT INTO party.binding_representation (representative_id, subject_id, validity, \
           relationship_id, basis_terminology, basis_code, provider_issuer, provider_id) \
         VALUES ($1, $2, $3::datemultirange, $4, 'urn:basis', 'LEGAL', 'urn:x', '1')",
    )
    .bind(representative)
    .bind(subject)
    .bind(validity)
    .bind(Uuid::now_v7())
    .execute(&db.pool())
    .await
    .expect("the representation is written");
    own
}

/// How much waits for an administrator.
pub(crate) async fn waiting(db: &testkit::TestDb) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM party.pmir_waiting")
        .fetch_one(&db.pool())
        .await
        .expect("what waits counts")
}

/// The merge of a pair `held` as they say waits, and nobody reaches another record.
async fn waits(held: (Held, Held)) {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, held).await;

    let listed = worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;

    pair.assert_apart(&db, &svc).await;
    assert_eq!(listed, Vec::<String>::new(), "the message is applied");
    assert_eq!(waiting(&db).await, 1, "for an administrator");
}

#[tokio::test]
async fn a_merge_into_a_patient_with_a_sign_in_waits() {
    waits((Held::SignIn, Held::Nothing)).await;
}

#[tokio::test]
async fn a_merge_of_a_patient_with_a_sign_in_waits() {
    waits((Held::Nothing, Held::SignIn)).await;
}

#[tokio::test]
async fn a_merge_into_a_represented_patient_waits() {
    waits((Held::Represented, Held::Nothing)).await;
}

#[tokio::test]
async fn a_merge_of_a_patient_represented_from_a_later_day_waits() {
    waits((Held::Nothing, Held::RepresentedLater)).await;
}

#[tokio::test]
async fn a_merge_of_a_representative_waits() {
    waits((Held::Nothing, Held::Represents)).await;
}

#[tokio::test]
async fn a_merge_of_two_without_a_sign_in_or_a_representation_is_made_at_once() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::Nothing)).await;

    let listed = worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;

    pair.assert_merged(&db, &svc).await;
    assert_eq!(listed, Vec::<String>::new());
}

/// Ben, who signs in, is merged into Cara, whom FerroEHR has no `PERSON` of and whom the
/// Registry states with `pseudonyms`; how much waits then.
pub(crate) async fn merged_into_cara(
    db: &testkit::TestDb,
    svc: &FerroEhrService,
    pair: &Pair,
    pseudonyms: &[&str],
) -> i64 {
    let cara = Uuid::now_v7().to_string();
    let notices = [
        merges(&pair.ben.pix, &cara),
        states(&cara, &["NAT-BEN", "NAT-CARA"], pseudonyms),
    ];
    let listed = worked_in(svc, "merge", &notices).await;
    assert_eq!(listed, Vec::<String>::new(), "nothing is refused");
    waiting(db).await
}

#[tokio::test]
async fn a_merge_into_a_patient_without_a_person_waits_when_they_have_a_pseudonym() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;

    let waits = merged_into_cara(&db, &svc, &pair, &[&pair.ben.pseudonym]).await;

    assert_eq!(waits, 1, "Cara has a PERSON of their own by then");
    pair.assert_apart(&db, &svc).await;
}

/// There is no second record to open: the survivor takes over the `PERSON` and its record.
#[tokio::test]
async fn a_merge_into_a_patient_without_a_person_or_a_pseudonym_waits_for_nobody() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;

    let waits = merged_into_cara(&db, &svc, &pair, &[]).await;

    assert_eq!(waits, 0);
    assert_eq!(opens(&svc, "NAT-CARA").await, [pair.ben.ehr]);
    pair.assert_apart(&db, &svc).await;
}

#[tokio::test]
async fn the_rest_of_a_load_is_worked_in_while_a_merge_waits() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    let (kim, noa) = (
        Patient::registered(&svc).await,
        Patient::registered(&svc).await,
    );
    let mut load = vec![states(&kim.pix, &["NAT-KIM"], &[&kim.pseudonym])];
    load.extend(pair.merge(&["NAT-EVA", "NAT-NEW", "NAT-BEN"]));
    load.push(states(&noa.pix, &["NAT-NOA"], &[&noa.pseudonym]));

    let listed = worked_in(&svc, "load", &load).await;

    pair.assert_apart(&db, &svc).await;
    assert_eq!(opens(&svc, "NAT-NEW").await, [pair.eva.ehr], "their own");
    assert_eq!(opens(&svc, "NAT-KIM").await, [kim.ehr]);
    assert_eq!(opens(&svc, "NAT-NOA").await, [noa.ehr]);
    assert_eq!(listed, Vec::<String>::new());
}

#[tokio::test]
async fn later_messages_change_what_is_the_patients_own_and_not_what_waits() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let [_, eva] = pair.merge(&["NAT-EVA", "NAT-NEW", "NAT-BEN"]);
    let ben = Notice::Updated(Box::new(merged(&pair.ben.pix, &pair.eva.pix)));

    let listed = worked_in(&svc, "eva", &[eva]).await;
    assert_eq!(listed, Vec::<String>::new());
    let listed = worked_in(&svc, "ben", &[ben]).await;

    pair.assert_apart(&db, &svc).await;
    assert_eq!(listed, Vec::<String>::new());
    assert_eq!(opens(&svc, "NAT-NEW").await, [pair.eva.ehr]);
    assert_eq!(
        carries(&db, pair.ben_person).await,
        ["NI NAT-BEN", "login NAT-BEN"]
    );
}

#[tokio::test]
async fn a_merge_that_waits_leaves_the_list_when_the_registry_undoes_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let before = versions(&db).await;

    let listed = worked_in(&svc, "undone", &pair.apart()).await;

    pair.assert_apart(&db, &svc).await;
    assert_eq!(listed, Vec::<String>::new());
    assert_eq!(versions(&db).await, before, "nothing had moved");
    assert_eq!(waiting(&db).await, 0);
}

#[tokio::test]
async fn a_new_pseudonym_of_a_patient_with_a_sign_in_waits() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    let other = Patient::registered(&svc).await;
    let notice = states(
        &pair.eva.pix,
        &["NAT-EVA", "NAT-NEW"],
        &[&pair.eva.pseudonym, &other.pseudonym],
    );

    let listed = worked_in(&svc, "second", &[notice]).await;

    pair.assert_apart(&db, &svc).await;
    assert_eq!(opens(&svc, "NAT-NEW").await, [pair.eva.ehr], "the number");
    assert_eq!(
        declared(&db).await,
        expected(&[&[&pair.eva.pseudonym], &[&pair.ben.pseudonym]]),
        "nobody declares the other one"
    );
    assert_eq!(listed, Vec::<String>::new());
    assert_eq!(waiting(&db).await, 1);
}

#[tokio::test]
async fn an_erased_patient_waits_for_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    assert_eq!(waiting(&db).await, 1, "before");

    svc.physical_party_delete(VoId(pair.ben_person))
        .await
        .expect("erased");

    assert_eq!(waiting(&db).await, 0);
}

#[tokio::test]
async fn reading_back_finds_no_difference_in_what_waits() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    read_back(&svc).await;
    let begun: i64 = sqlx::query_scalar(
        "WITH begun AS (UPDATE party.pmir_feed SET reading_since = now(), stopped_since = NULL, \
           read_due = false, patients_read = 0 RETURNING 1) SELECT count(*) FROM begun",
    )
    .fetch_one(&db.pool())
    .await
    .expect("the reading back begins");
    assert_eq!(begun, 1);

    read_all(&svc, &registry().await.subscription).await;

    let read: i64 = sqlx::query_scalar("SELECT patients_read FROM party.pmir_feed")
        .fetch_one(&db.pool())
        .await
        .expect("the feed reads");
    assert_eq!(read, 2, "both were asked about");

    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM party.pmir_message WHERE origin = 'read-back'")
            .fetch_one(&db.pool())
            .await
            .expect("the messages count");
    assert_eq!(stored, 0, "nothing to work in");
    pair.assert_apart(&db, &svc).await;
}

/// A care team goes by whom a record is of and who is under its care: neither changes while
/// the merge of `held` waits, so it reaches Ben's record and not Eva's, as before.
async fn keeps_the_care_team(held: (Held, Held)) {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, held).await;
    care_provider(&svc, CARE_PROVIDER).await;
    let (ward, _) = create(&svc, PartyKind::Group, &team())
        .await
        .expect("the team commits");
    let stay = care_of(
        VoId(pair.ben_person),
        ward,
        &interval(&day(0), Some(&day(30))),
    );
    relate_as(&svc, CLIENT, &stay)
        .await
        .expect("Ben is admitted");
    let carers = async |patient: &Patient| {
        let subject = EhrSubject::new(CLINICAL, patient.pseudonym.as_str());
        svc.grants().refresh().await.expect("the copy reads");
        let person = svc.grants().person_of(&subject).await.expect("it resolves");
        let person = person.expect("a PERSON");
        let cared = svc.grants().under_care_of(person).await;
        let cared = cared.expect("the care relationships read");
        cared.iter().map(CareOf::carer).collect::<Vec<Uuid>>()
    };
    assert_eq!(carers(&pair.ben).await, [ward.0], "before");
    assert_eq!(carers(&pair.eva).await, Vec::<Uuid>::new(), "before");

    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;

    assert_eq!(waiting(&db).await, 1, "for an administrator");
    assert_eq!(carers(&pair.ben).await, [ward.0], "after");
    assert_eq!(carers(&pair.eva).await, Vec::<Uuid>::new(), "after");
}

#[tokio::test]
async fn a_care_team_keeps_its_patient_while_a_merge_into_a_sign_in_waits() {
    keeps_the_care_team((Held::SignIn, Held::Nothing)).await;
}

#[tokio::test]
async fn a_care_team_keeps_its_patient_while_a_merge_of_a_sign_in_waits() {
    keeps_the_care_team((Held::Nothing, Held::SignIn)).await;
}
