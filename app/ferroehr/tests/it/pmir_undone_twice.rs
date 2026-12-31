// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two patients merged at the Registry and taken apart again, twice (#8865), with the
//! messages `FerroPIX` sent about the second undoing and the load behind it. The merges
//! and the first undoing are built from those. Every patient in them is invented.
//! PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: the
//! rules are our own design.

use ihe_iti::pmir::server::notification::Notice;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::create_ehr_subject;
use crate::patient_index::{NATIONAL, identifier, patient};
use crate::pmir_no_holder::applied;
use crate::pmir_person::{consumer, declared, expected};
use crate::pmir_refusals::{fhir_patient, merged, receive};
use crate::policy_fixtures::create;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::config::IdentifierDomain;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr_index::types::SubjectRef;

/// `FerroPIX`'s extension of a `Patient` a pseudonym can be of.
const IN_QUESTION: &str = "https://ferropix.eu/fhir/StructureDefinition/pseudonym-in-question";

/// When the questions of the first undoing were asked, and when the second merge
/// answered them.
const FIRST: &str = "2026-12-31T17:44:44.8Z";
const MERGED: &str = "2026-12-31T17:44:47.1Z";

/// The events of the message `sequence` as they were received.
fn events(sequence: i64) -> Vec<Value> {
    let kept = include_str!("../data/pmir_second_undoing.json")
        .replace("urn:oid:2.999.7.1", CLINICAL)
        .replace("urn:oid:2.999.1.1", NATIONAL);
    let kept: Vec<Value> = serde_json::from_str(&kept).expect("it reads");
    let one = kept
        .iter()
        .find(|one| one["sequence"] == sequence)
        .expect("the message is kept");
    one["events"].as_array().expect("its events").clone()
}

fn text(value: &Value) -> &str {
    value.as_str().expect("a text")
}

/// The change of `event`, with the word `said` in place of `open` and notice(&survivor, said) `notice(&survivor, said)`
/// instead of its own moment, where they are given.
fn notice(event: &Value, said: Option<(&str, &str)>) -> Notice {
    let both = ["identifiers", "pseudonyms"].map(|list| event[list].as_array().expect("a list"));
    let identifiers: Vec<(&str, &str)> = both
        .into_iter()
        .flatten()
        .map(|one| (text(&one["system"]), text(&one["value"])))
        .collect();
    let mut patient =
        serde_json::to_value(fhir_patient(text(&event["id"]), &identifiers)).expect("it writes");
    let words: Vec<Value> = event["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|one| {
            let (state, since) = said.unwrap_or((text(&one["word"]), text(&one["since"])));
            json!({ "url": IN_QUESTION, "extension": [
                { "url": "identifier", "valueIdentifier": one["pseudonym"] },
                { "url": "state", "valueCode": state },
                { "url": "since", "valueDateTime": since },
            ] })
        })
        .collect();
    if !words.is_empty() {
        patient["extension"] = json!(words);
    }
    Notice::Updated(Box::new(serde_json::from_value(patient).expect("it reads")))
}

/// The two patients of the message about them alone.
#[derive(Clone)]
struct Pair {
    first: Value,
    second: Value,
}

impl Pair {
    fn kept() -> Self {
        let [first, second]: [Value; 2] = events(25).try_into().expect("two patients");
        Self { first, second }
    }

    fn pseudonym(event: &Value) -> &str {
        text(&event["pseudonyms"][0]["value"])
    }

    fn apart(&self, said: Option<(&str, &str)>) -> [Notice; 2] {
        [notice(&self.first, said), notice(&self.second, said)]
    }

    /// The second one merged into the first, whose are both pseudonyms then, with the
    /// word `said` on each one the first is asked about.
    fn merged(&self, said: Option<(&str, &str)>) -> [Notice; 2] {
        let mut survivor = self.first.clone();
        for list in ["identifiers", "pseudonyms"] {
            let more = self.second[list].as_array().expect("a list").clone();
            survivor[list].as_array_mut().expect("a list").extend(more);
        }
        if said.is_none() {
            survivor["questions"] = Value::Null;
        }
        let gone = merged(text(&self.second["id"]), text(&self.first["id"]));
        [
            Notice::Merged(Box::new(gone)),
            notice(&survivor, since.map(|since| ("this-patient", since))),
        ]
    }

    /// The two announced and merged, their `PERSON`s made by a client or by the feed.
    async fn merged_once(&self, svc: &FerroEhrService, by_client: bool) {
        for event in [&self.first, &self.second] {
            create_ehr_subject(svc, &SubjectRef::person(Self::pseudonym(event), CLINICAL)).await;
            if by_client {
                let national = identifier(NATIONAL, text(&event["identifiers"][0]["value"]), "NI");
                let own = identifier(CLINICAL, Self::pseudonym(event), "PI");
                create(
                    svc,
                    PartyKind::Person,
                    &patient("Lisa", &[national], &[own]),
                )
                .await
                .expect("the patient commits");
            }
            let mut alone = event.clone();
            alone["questions"] = Value::Null;
            let id = Uuid::now_v7().to_string();
            receive(svc, &id, &[notice(&alone, None)]).await;
            applied(svc).await;
        }
        receive(svc, "merge", &self.merged(None)).await;
        applied(svc).await;
    }

    /// The two merged, taken apart and merged again by a message that says `said`.
    async fn merged_twice(&self, svc: &FerroEhrService, by_client: bool, said: (&str, &str)) {
        self.merged_once(svc, by_client).await;
        receive(svc, "undoing", &self.apart(Some(("open", FIRST)))).await;
        applied(svc).await;
        receive(svc, "merge-again", &self.merged(Some(said))).await;
        applied(svc).await;
    }
}

/// The consumer over `db` with a type for each domain of the messages.
async fn typed(db: &testkit::TestDb) -> FerroEhrService {
    let types = [
        (NATIONAL, "NI"),
        ("urn:oid:2.999.1.2", "PI"),
        ("urn:oid:2.999.1.9", "RI"),
    ];
    consumer(db)
        .await
        .with_pmir_identifier_domains(&types.map(|(system, kind)| IdentifierDomain {
            system: system.to_owned(),
            identifier_type: kind.to_owned(),
        }))
}

/// Applies the second undoing, after which each `PERSON` declares its patient's own.
async fn assert_apart_again(pair: &Pair, by_client: bool, said: (&str, &str)) {
    let db = testkit::db().await.expect("testkit database");
    let svc = typed(&db).await;
    pair.merged_twice(&svc, by_client, said).await;

    receive(&svc, "undoing-again", &Pair::kept().apart(None)).await;
    applied(&svc).await;

    let own = [&pair.first, &pair.second].map(Pair::pseudonym);
    assert_eq!(
        declared(&db).await,
        expected(&[&[own[0]], &[own[1]]]),
        "each has their own alone"
    );
}

#[tokio::test]
async fn a_second_undoing_of_persons_the_feed_made_is_applied() {
    assert_apart_again(&Pair::kept(), false, ("this-patient", MERGED)).await;
}

#[tokio::test]
async fn a_second_undoing_of_persons_a_client_made_is_applied() {
    assert_apart_again(&Pair::kept(), true, ("this-patient", MERGED)).await;
}

/// `FerroEHR` was stopped: the load is received before the undoing is applied.
#[tokio::test]
async fn a_second_undoing_received_with_the_load_behind_it_is_applied() {
    let db = testkit::db().await.expect("testkit database");
    let svc = typed(&db).await;
    let pair = Pair::kept();
    pair.merged_twice(&svc, true, ("this-patient", MERGED))
        .await;

    receive(&svc, "undoing-again", &pair.apart(None)).await;
    let load = events(26);
    let told: Vec<Notice> = load.iter().map(|event| notice(event, None)).collect();
    receive(&svc, "load", &told).await;
    applied(&svc).await;
    applied(&svc).await;

    let each: Vec<[&str; 1]> = load.iter().map(|event| [Pair::pseudonym(event)]).collect();
    let each: Vec<&[&str]> = each.iter().map(<[&str; 1]>::as_slice).collect();
    assert_eq!(declared(&db).await, expected(&each));
}

/// The second merge says a word of the second patient's pseudonym alone.
#[tokio::test]
async fn a_second_undoing_after_a_word_on_one_pseudonym_is_applied() {
    let mut pair = Pair::kept();
    let word = pair.first["questions"][1].clone();
    pair.first["questions"] = json!([word]);
    assert_apart_again(&pair, true, ("this-patient", MERGED)).await;
}

#[tokio::test]
async fn a_second_undoing_after_a_merge_that_leaves_the_questions_open_is_applied() {
    assert_apart_again(&Pair::kept(), true, ("open", FIRST)).await;
}

#[tokio::test]
async fn a_second_undoing_after_a_merge_that_asks_anew_is_applied() {
    assert_apart_again(&Pair::kept(), true, ("open", MERGED)).await;
}

/// The undoing gives the second patient's pseudonym back, and the answer received
/// behind it says already that it is the first one's.
#[tokio::test]
async fn an_answer_received_before_the_undoing_is_worked_in_holds() {
    let db = testkit::db().await.expect("testkit database");
    let svc = typed(&db).await;
    let pair = Pair::kept();
    pair.merged_once(&svc, true).await;

    receive(&svc, "undoing", &pair.apart(Some(("open", FIRST)))).await;
    let mut first = pair.first.clone();
    let theirs = pair.second["pseudonyms"][0].clone();
    let own = first["pseudonyms"].as_array_mut().expect("a list");
    own.push(theirs);
    let answer = [notice(&first, Some(("this-patient", MERGED)))];
    receive(&svc, "answer", &answer).await;
    applied(&svc).await;
    applied(&svc).await;

    let both = [&pair.first, &pair.second].map(Pair::pseudonym);
    assert_eq!(declared(&db).await, expected(&[&both]));
}
