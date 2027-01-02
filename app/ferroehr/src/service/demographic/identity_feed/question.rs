// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whose a pseudonym is that the Registry took away from a patient (#8840).
//!
//! A Registry that takes two patients apart may not know whose a pseudonym is that was
//! made while they were one. `FerroPIX` says so in an extension of each `Patient` it can
//! be of ([`IN_QUESTION`]), and says it again when somebody decided. Its `since` orders
//! what it says: an older word than the one held changes nothing. Another Registry
//! leaves the pseudonym out of the list and says nothing: one it announced for the
//! patient before is then in question too, since a record that opens by the wrong
//! number is worse than one that opens by none.
//!
//! What a message says is held from its receipt, in `party.pmir_question`. The apply
//! takes the pseudonym off each `PERSON` that is not its patient's. PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: our own design.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;

use super::body::{SubjectRef, named};
use super::{ChangeKind, FeedEvent, Identifier, plan};
use crate::storage::error::StorageError;

/// `FerroPIX`'s extension of a `Patient` a pseudonym can be of.
const IN_QUESTION: &str = "https://ferropix.eu/fhir/StructureDefinition/pseudonym-in-question";

/// What the Registry says of a pseudonym, read from the `Patient` that carries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Word {
    /// Nobody knows whose it is.
    Open,
    /// It is this patient's.
    ThisPatient,
    /// It is another patient's.
    OtherPatient,
    /// It is of none of the patients it could be of.
    Neither,
}

/// What a `Patient` says of a pseudonym it can be of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Question {
    /// The pseudonym.
    pub(crate) pseudonym: Identifier,
    /// Whose it is.
    pub(crate) word: Word,
    /// When that was asked or decided.
    pub(crate) since: jiff::Timestamp,
}

/// A resource of the message, down to the extensions of its `Patient`s.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Resource {
    #[serde(rename = "resourceType")]
    kind: String,
    id: Option<String>,
    entry: Vec<Entry>,
    extension: Vec<Extension>,
}

/// An entry of a `Bundle`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Entry {
    resource: Option<Resource>,
}

/// An extension, with the values the parts of [`IN_QUESTION`] have.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Extension {
    url: String,
    #[serde(rename = "extension")]
    parts: Vec<Extension>,
    value_identifier: Option<Named>,
    value_code: Option<String>,
    value_date_time: Option<String>,
}

/// A `valueIdentifier`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Named {
    system: Option<String>,
    value: Option<String>,
}

impl Extension {
    /// The question it states; `None` for one that lacks a part or has a state this
    /// release does not know.
    fn question(&self) -> Option<Question> {
        let part = |url: &str| self.parts.iter().find(|part| part.url == url);
        let named = part("identifier")?.value_identifier.as_ref()?;
        let word = match part("state")?.value_code.as_deref()? {
            "open" => Word::Open,
            "this-patient" => Word::ThisPatient,
            "other-patient" => Word::OtherPatient,
            "neither" => Word::Neither,
            _ => return None,
        };
        // NOTE: our own design (#8840), without a time that reads the word has no place
        // among the others, so it is no word.
        let since = part("since")?.value_date_time.as_deref()?.parse().ok()?;
        Some(Question {
            pseudonym: Identifier {
                system: named.system.clone()?,
                value: named.value.clone()?,
            },
            word,
            since,
        })
    }
}

impl Resource {
    /// Adds what each `Patient` in it says of the pseudonyms of `domain`.
    fn questions(&self, domain: &str, said: &mut BTreeMap<String, Vec<Question>>) {
        for resource in self
            .entry
            .iter()
            .filter_map(|entry| entry.resource.as_ref())
        {
            resource.questions(domain, said);
        }
        let Some(id) = self.id.as_ref().filter(|_| self.kind == "Patient") else {
            return;
        };
        for extension in self.extension.iter().filter(|one| one.url == IN_QUESTION) {
            match extension.question() {
                Some(question) if question.pseudonym.system == domain => {
                    said.entry(id.clone()).or_default().push(question);
                }
                Some(_) => {}
                None => tracing::warn!(
                    "an ITI-93 message says of a pseudonym in question what this release cannot \
                     read: what is held of it stays"
                ),
            }
        }
    }
}

/// What each `Patient` of the message `body` says of the pseudonyms of `domain` it can
/// be of, by `Patient.id`.
pub(super) fn said(body: &[u8], domain: &str) -> BTreeMap<String, Vec<Question>> {
    let mut said = BTreeMap::new();
    match serde_json::from_slice::<Resource>(body) {
        Ok(message) => message.questions(domain, &mut said),
        Err(error) => tracing::warn!(
            line = error.line(),
            column = error.column(),
            "the extensions of an ITI-93 message do not read"
        ),
    }
    said
}

/// Whose a pseudonym is, as it is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Open,
    Decided,
    Nobody,
}

impl State {
    const fn code(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Decided => "decided",
            Self::Nobody => "nobody",
        }
    }
}

/// A pseudonym whose patient the Registry changed, as the store holds it.
#[derive(Debug, Clone)]
pub(super) struct Placed {
    /// The pseudonym.
    pub(super) subject: SubjectRef,
    /// Who has it; `None` for nobody.
    pub(super) holder: Option<String>,
    /// The patients whose own word says that they do not have it.
    pub(super) without: Vec<String>,
    /// Whether nobody has it, for good.
    pub(super) nobodys: bool,
    /// Whether the Registry said so.
    stated: bool,
}

impl Placed {
    /// The pseudonym as an identifier of the feed.
    pub(super) fn pseudonym(&self) -> Identifier {
        Identifier {
            system: self.subject.0.clone(),
            value: self.subject.1.clone(),
        }
    }

    /// Whether `event` names it, or is of who has it or of one whose own word says that
    /// they do not.
    pub(super) fn concerns(&self, event: &FeedEvent) -> bool {
        let names = |one: &Identifier| named(&[reference(one)], &self.subject);
        self.holder.as_ref() == Some(&event.id)
            || self.without.contains(&event.id)
            || event.pseudonyms.iter().any(names)
            || event.questions.iter().any(|said| names(&said.pseudonym))
    }

    /// Whether the patient `pix` can have it by what is held.
    fn can_be_of(&self, pix: &str) -> bool {
        match &self.holder {
            Some(holder) => holder == pix,
            None => !self.nobodys && !self.without.iter().any(|one| one == pix),
        }
    }
}

/// A row of `pmir_question`: the pseudonym, who has it, who does not, the state and
/// whether the Registry said so.
type Held = (String, String, Option<String>, Vec<String>, String, bool);

/// What one message says of one pseudonym, over all its patients.
#[derive(Debug)]
struct Said {
    subject: SubjectRef,
    state: State,
    holder: Option<String>,
    patients: BTreeSet<String>,
    /// The patients whose own word it is that they do not have it.
    without: Vec<String>,
    /// When the Registry says it was asked or decided; `None` when it says nothing.
    since: Option<jiff::Timestamp>,
}

/// `pseudonym` as a record subject reference.
fn reference(pseudonym: &Identifier) -> SubjectRef {
    (pseudonym.system.clone(), pseudonym.value.clone())
}

/// What the extensions of `events` say, the newest word of each pseudonym.
///
/// A word is about the `Patient` that carries it: `open` without the pseudonym and
/// `other-patient` say that this one does not have it, and nothing of who does.
fn stated(events: &[FeedEvent]) -> Vec<Said> {
    let mut newest: BTreeMap<SubjectRef, jiff::Timestamp> = BTreeMap::new();
    for question in events.iter().flat_map(|event| &event.questions) {
        let since = newest
            .entry(reference(&question.pseudonym))
            .or_insert(question.since);
        *since = question.since.max(*since);
    }
    newest
        .into_iter()
        .map(|(subject, since)| {
            let words: Vec<(&FeedEvent, Word)> = events
                .iter()
                .flat_map(|event| event.questions.iter().map(move |one| (event, one)))
                .filter(|(_, one)| one.since == since && reference(&one.pseudonym) == subject)
                .map(|(event, one)| (event, one.word))
                .collect();
            let of = |word: Word| words.iter().find(|(_, said)| *said == word);
            let (state, holder) = if of(Word::Neither).is_some() {
                (State::Nobody, None)
            } else if let Some((event, _)) = of(Word::ThisPatient) {
                (State::Decided, Some(event.id.clone()))
            } else if of(Word::OtherPatient).is_some() {
                (State::Decided, None)
            } else {
                let has = words.iter().find(|(event, _)| {
                    event.pseudonyms.iter().any(|one| reference(one) == subject)
                });
                (State::Open, has.map(|(event, _)| event.id.clone()))
            };
            let without = words.iter().filter(|(event, word)| match word {
                Word::OtherPatient => true,
                Word::Open => !event.pseudonyms.iter().any(|one| reference(one) == subject),
                Word::ThisPatient | Word::Neither => false,
            });
            Said {
                state,
                holder,
                without: without.map(|(event, _)| event.id.clone()).collect(),
                patients: words.iter().map(|(event, _)| event.id.clone()).collect(),
                since: Some(since),
                subject,
            }
        })
        .collect()
}

/// The pseudonyms `events` leave out without a word of the Registry: each one announced
/// for the patient of an event before, which its `PERSON` declares and which no merge
/// that stands brought there.
async fn left_out(
    conn: &mut PgConnection,
    events: &[FeedEvent],
) -> Result<Vec<Said>, StorageError> {
    let mut left = Vec::new();
    for event in events {
        if !event.stands_alone() || event.pseudonyms.is_empty() {
            continue;
        }
        let Some(person) = plan::identity(conn, &event.id)
            .await?
            .filter(|known| known.merged_into.is_none())
            .and_then(|known| known.person)
        else {
            continue;
        };
        let stated: Vec<SubjectRef> = event.pseudonyms.iter().map(reference).collect();
        let brought = plan::moved_into(conn, &event.id).await?.standing;
        for subject in announced(conn, &event.id, person).await? {
            let worded = events
                .iter()
                .flat_map(|event| &event.questions)
                .any(|one| named(&[reference(&one.pseudonym)], &subject));
            if worded || named(&stated, &subject) || named(&brought, &subject) {
                continue;
            }
            let holder = events.iter().find(|other| {
                let theirs: Vec<SubjectRef> = other.pseudonyms.iter().map(reference).collect();
                named(&theirs, &subject)
            });
            let others = events.iter().filter(|other| other.stands_alone());
            left.push(Said {
                state: holder.map_or(State::Open, |_| State::Decided),
                holder: holder.map(|holder| holder.id.clone()),
                patients: others.map(|other| other.id.clone()).collect(),
                without: vec![event.id.clone()],
                since: None,
                subject,
            });
        }
    }
    Ok(left)
}

/// The pseudonyms the Registry announced last for `pix` that its `PERSON` `person`
/// declares, without one a person said is theirs: the Registry leaves that out every time.
async fn announced(
    conn: &mut PgConnection,
    pix: &str,
    person: Uuid,
) -> Result<Vec<SubjectRef>, StorageError> {
    Ok(sqlx::query_as(
        "SELECT b.namespace, b.subject_id FROM pmir_identity i \
         CROSS JOIN LATERAL jsonb_array_elements(i.announced) a (subject) \
         JOIN binding_record_subject b ON b.holder_id = $2 AND b.namespace = a.subject ->> 0 \
           AND lower(b.subject_id) = lower(a.subject ->> 1) \
         WHERE i.pix_id = $1 AND NOT EXISTS (SELECT 1 FROM pmir_question q \
           WHERE q.answer = 'given' AND q.holder_pix = $1 \
             AND q.namespace = b.namespace AND lower(q.value) = lower(b.subject_id)) \
         ORDER BY b.ordinal",
    )
    .bind(pix)
    .bind(person)
    .fetch_all(&mut *conn)
    .await?)
}

/// Holds what `events` say of the pseudonyms whose patient the Registry changed, and
/// returns each one they concern as it is held now. One FerroEHR concluded from a silence
/// concerns who has it and who lost it, and nobody else of the message it was left out of.
///
/// A word is taken when it is newer than the one held, and over what FerroEHR concluded
/// from a silence, or a person answered to it, whenever it was. What a silence says is taken
/// over another such conclusion alone, and never over a person's answer. So a message worked in twice changes nothing.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn hold(
    conn: &mut PgConnection,
    events: &[FeedEvent],
) -> Result<Vec<Placed>, StorageError> {
    let mut all = stated(events);
    all.extend(left_out(conn, events).await?);
    let mut answers: Vec<Identifier> = Vec::new();
    for said in &all {
        let patients: Vec<&str> = said.patients.iter().map(String::as_str).collect();
        let answer: Option<bool> = sqlx::query_scalar(
            "INSERT INTO pmir_question AS q \
               (id, namespace, value, state, holder_pix, patients, without, since, stated) \
             VALUES ($1, $2, $3, $4, $5, $6, $8, COALESCE($7, now()), $7 IS NOT NULL) \
             ON CONFLICT (namespace, lower(value)) DO UPDATE SET \
               state = EXCLUDED.state, \
               holder_pix = CASE WHEN q.stated AND q.since = EXCLUDED.since AND q.state = EXCLUDED.state \
                 THEN COALESCE(EXCLUDED.holder_pix, q.holder_pix) ELSE EXCLUDED.holder_pix END, \
               patients = ARRAY(SELECT DISTINCT p.pix FROM unnest(q.patients || EXCLUDED.patients) \
                 AS p (pix) ORDER BY p.pix), \
               without = CASE WHEN q.state = EXCLUDED.state AND q.stated = EXCLUDED.stated \
                    AND (NOT q.stated OR q.since = EXCLUDED.since) \
                 THEN ARRAY(SELECT DISTINCT p.pix FROM unnest(q.without || EXCLUDED.without) \
                   AS p (pix) ORDER BY p.pix) ELSE EXCLUDED.without END, \
               since = CASE WHEN q.state = EXCLUDED.state AND NOT EXCLUDED.stated \
                 THEN q.since ELSE EXCLUDED.since END, \
               stated = EXCLUDED.stated, \
               emptied = q.emptied AND q.state = EXCLUDED.state, \
               answer = CASE WHEN q.state = EXCLUDED.state AND NOT EXCLUDED.stated \
                 THEN q.answer END \
             WHERE (EXCLUDED.stated AND (NOT q.stated OR q.since < EXCLUDED.since \
                   OR (q.since = EXCLUDED.since AND q.state = EXCLUDED.state))) \
                OR (NOT EXCLUDED.stated AND NOT q.stated AND q.answer IS DISTINCT FROM 'given') \
             RETURNING COALESCE(old.answer IS NOT NULL, false)",
        )
        .bind(Uuid::now_v7())
        .bind(&said.subject.0)
        .bind(&said.subject.1)
        .bind(said.state.code())
        .bind(&said.holder)
        .bind(&patients)
        .bind(said.since.map(jiff_sqlx::ToSqlx::to_sqlx))
        .bind(&said.without)
        .fetch_optional(&mut *conn)
        .await?;
        if answer == Some(true) {
            answers.push(Identifier {
                system: said.subject.0.clone(),
                value: said.subject.1.clone(),
            });
        }
    }
    answers.extend(answered(conn, events).await?);
    for pseudonym in &answers {
        opens_anew(conn, pseudonym).await?;
    }
    ended(conn, events).await?;
    let named: Vec<&str> = events.iter().map(|event| event.id.as_str()).collect();
    let rows: Vec<Held> = sqlx::query_as(
        "SELECT namespace, value, holder_pix, without, state, stated FROM pmir_question \
         WHERE patients && $1 AND (stated OR without && $1 OR holder_pix = ANY ($1)) \
         ORDER BY id",
    )
    .bind(&named)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(namespace, value, holder, without, state, stated)| Placed {
                subject: (namespace, value),
                holder,
                without,
                nobodys: state == State::Nobody.code(),
                stated,
            },
        )
        .collect())
}

/// Ends each open question FerroEHR concluded from a silence whose pseudonym `events`
/// announce for a patient: that is whose it is, whatever a person answered here. Returns each
/// pseudonym a person had answered about.
async fn answered(
    conn: &mut PgConnection,
    events: &[FeedEvent],
) -> Result<Vec<Identifier>, StorageError> {
    let mut answers = Vec::new();
    let changes = events
        .iter()
        .filter(|event| matches!(event.kind, ChangeKind::Create | ChangeKind::Update));
    for event in changes {
        for pseudonym in &event.pseudonyms {
            let answer: Option<bool> = sqlx::query_scalar(
                "UPDATE pmir_question SET state = 'decided', holder_pix = $3, since = now(), \
                   answer = NULL, emptied = false, \
                   patients = ARRAY(SELECT DISTINCT p.pix FROM unnest(patients || $3::text) \
                     AS p (pix) ORDER BY p.pix) \
                 WHERE namespace = $1 AND lower(value) = lower($2) AND NOT stated \
                   AND (state = 'open' OR (answer = 'given' \
                     AND holder_pix IS DISTINCT FROM $3)) \
                 RETURNING old.answer IS NOT NULL",
            )
            .bind(&pseudonym.system)
            .bind(&pseudonym.value)
            .bind(&event.id)
            .fetch_optional(&mut *conn)
            .await?;
            if answer == Some(true) {
                answers.push(pseudonym.clone());
            }
        }
    }
    Ok(answers)
}

/// Has each replica read again for whom `pseudonym` opens its record, which what a person
/// answered here decides beside what a `PERSON` declares.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn opens_anew(
    conn: &mut PgConnection,
    pseudonym: &Identifier,
) -> Result<(), StorageError> {
    let holders = plan::declarers(conn, pseudonym).await?;
    crate::party_binding::grants::caller::store::finish(conn, holders).await
}

/// Ends each question that names nobody about a pseudonym the `PERSON` of a patient `events`
/// delete declares. The Registry says no last word on it, and the record stays that `PERSON`'s. One
/// the other patient is deleted of goes on, since nobody has said whose the record is, and so
/// does one a person answered here that the record is not of the deleted one.
async fn ended(conn: &mut PgConnection, events: &[FeedEvent]) -> Result<(), StorageError> {
    let deleted: Vec<&str> = events
        .iter()
        .filter(|event| event.kind == ChangeKind::Delete)
        .map(|event| event.id.as_str())
        .collect();
    if deleted.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "DELETE FROM pmir_question q USING pmir_identity i, binding_record_subject b \
         WHERE (q.state = 'open' OR (q.state = 'decided' AND q.holder_pix IS NULL)) \
           AND i.pix_id = ANY ($1) \
           AND NOT (q.answer IS NOT NULL AND i.pix_id = ANY (q.without)) \
           AND b.holder_id = i.person_id AND b.namespace = q.namespace \
           AND lower(b.subject_id) = lower(q.value)",
    )
    .bind(&deleted)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Keeps `pseudonyms` as what the Registry announced last for `pix`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn keep_announced(
    conn: &mut PgConnection,
    pix: &str,
    pseudonyms: &[Identifier],
) -> Result<(), StorageError> {
    let subjects: Vec<SubjectRef> = pseudonyms.iter().map(reference).collect();
    sqlx::query("UPDATE pmir_identity SET announced = $2 WHERE pix_id = $1 AND announced <> $2")
        .bind(pix)
        .bind(sqlx::types::Json(subjects))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The pseudonyms of the patient `pix`, whom `pseudonyms` are announced for: without
/// each one the Registry said is somebody else's or nobody's, and with each one held for
/// them. One FerroEHR concluded from a silence stays, so a `PERSON` that declares it
/// refuses the message.
pub(super) fn settled(pix: &str, pseudonyms: &[Identifier], held: &[Placed]) -> Vec<Identifier> {
    let mut theirs: Vec<Identifier> = pseudonyms
        .iter()
        .filter(|pseudonym| {
            held.iter()
                .find(|one| named(std::slice::from_ref(&one.subject), &reference(pseudonym)))
                .is_none_or(|one| !one.stated || one.can_be_of(pix))
        })
        .cloned()
        .collect();
    for one in held.iter().filter(|one| one.holder.as_deref() == Some(pix)) {
        let listed: Vec<SubjectRef> = theirs.iter().map(reference).collect();
        if !named(&listed, &one.subject) {
            theirs.push(one.pseudonym());
        }
    }
    theirs
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{IN_QUESTION, Word, said};

    const DOMAIN: &str = "urn:oid:2.999.7.1";

    /// A message of one `Patient` that says `state` of a pseudonym of `system`.
    fn message(system: &str, state: &str, since: &str) -> Vec<u8> {
        let patient = json!({ "resourceType": "Patient", "id": "a", "extension": [
            { "url": "https://example.org/another", "valueString": "x" },
            { "url": IN_QUESTION, "extension": [
                { "url": "identifier", "valueIdentifier": { "system": system, "value": "X" } },
                { "url": "state", "valueCode": state },
                { "url": "since", "valueDateTime": since },
                { "url": "later", "valueCode": "a part of a later release" } ] }] });
        let history =
            json!({ "resourceType": "Bundle", "id": "h", "entry": [{ "resource": patient }] });
        json!({ "resourceType": "Bundle", "entry": [
            { "resource": { "resourceType": "MessageHeader" } }, { "resource": history }] })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn each_state_reads_with_its_time() {
        for (state, word) in [
            ("open", Word::Open),
            ("this-patient", Word::ThisPatient),
            ("other-patient", Word::OtherPatient),
            ("neither", Word::Neither),
        ] {
            let said = said(
                &message(DOMAIN, state, "2026-12-31T10:30:00.000001+01:00"),
                DOMAIN,
            );
            let [question] = said["a"].as_slice() else {
                panic!("one question")
            };
            assert_eq!(question.word, word);
            assert_eq!(question.pseudonym.value, "X");
            assert_eq!(question.since.to_string(), "2026-12-31T09:30:00.000001Z");
        }
    }

    #[test]
    fn an_unknown_state_a_time_that_does_not_read_and_another_domain_say_nothing() {
        for body in [
            message(DOMAIN, "undecided", "2026-12-31T09:30:00Z"),
            message(DOMAIN, "neither", "2026-12-31"),
            message("urn:oid:2.999.8", "neither", "2026-12-31T09:30:00Z"),
        ] {
            assert!(said(&body, DOMAIN).is_empty());
        }
    }
}
