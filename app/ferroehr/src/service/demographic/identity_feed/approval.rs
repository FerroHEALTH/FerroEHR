// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An administrator's decision on what waits ([`super::waiting`]): what the approval of a
//! merge or a pseudonym opens for whom, and the approval itself (#8867).
//!
//! An approval is a message of its own, which names who gave it and when. The applier asks
//! the Registry what it states by then, and moves no more than what was approved. No
//! specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

use std::collections::BTreeSet;

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::apply::APPLY_LOCK;
use super::body::{SubjectRef, named};
use super::holders::Holders;
use super::operator::operator;
use super::read_back::{RECEIPT_LOCK, ReadBackError};
use super::receive::{Answer, CHANNEL, Origin};
use super::subscribe::Subscription;
use super::waiting::{self, Wait};
use super::{ChangeKind, FeedEvent, Identifier, plan};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::error::StorageError;
use crate::storage::subject_ehrs::ehrs_of_subjects;
use crate::system_log::event::EventActionCode;

/// A patient of something that waits, with who reads their record by a sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Party {
    /// The Registry's `Patient.id`.
    pub identity: String,
    /// Their `PERSON`.
    pub person: Uuid,
    /// Whether the `PERSON` has a sign-in.
    pub signs_in: bool,
    /// The `PERSON`s that represent them, now or from a later day.
    pub represented_by: Vec<Uuid>,
    /// The `PERSON`s they represent, now or from a later day.
    pub represents: Vec<Uuid>,
}

impl Party {
    /// Whoever reads the record of this `PERSON` by a sign-in, in words.
    fn readers(&self) -> Vec<String> {
        let own = self
            .signs_in
            .then(|| format!("Whoever signs in as PERSON {}", self.person));
        let represented = self
            .represented_by
            .iter()
            .map(|other| format!("PERSON {other}, who represents PERSON {},", self.person));
        own.into_iter().chain(represented).collect()
    }
}

/// Something that waits, as the administrator who decides on it reads it: ids, and never a
/// number, a pseudonym or a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Waiting {
    /// What `ferroehr pmir approve` names it by.
    pub id: Uuid,
    /// `merge-waits` or `pseudonym-waits`.
    pub reason: &'static str,
    /// Since when it waits.
    pub since: jiff::Timestamp,
    /// The message that said it.
    pub message_id: String,
    /// The merged patient, or the one the pseudonym is for.
    pub patient: Party,
    /// The patient the merge names as the survivor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub survivor: Option<Party>,
    /// The records the approval moves or opens.
    pub ehr_ids: Vec<EhrId>,
    /// What an approval opens and closes, for whom.
    pub after_approval: Vec<String>,
    /// What holds until then.
    pub until_then: String,
    /// The way out without an approval.
    pub otherwise: &'static str,
}

/// What an approval did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Approved {
    /// The message it is worked in as.
    pub message_id: String,
    /// Its state now, `received`.
    pub state: &'static str,
    /// What waited until then.
    pub waited: Waiting,
}

/// The object id prefix an act on something that waits is recorded under.
const OBJECT: &str = "pmir-waiting";
/// The operation of an approval.
const APPROVE: &str = "admin_pmir_waiting_approve";
/// The operation of reading what waits.
const READ: &str = "admin_pmir_waiting_read";

/// A row of `pmir_waiting` with the message that said it and since when.
#[derive(sqlx::FromRow)]
struct Row {
    #[sqlx(flatten)]
    wait: Wait,
    message_id: String,
    since: jiff_sqlx::Timestamp,
}

/// What waits, or only the one of the id `$1`, oldest first.
const WAITING: &str = "SELECT id, pix_id, person_id, survivor_pix, survivor_person, namespace, \
       value, message_id, since \
     FROM pmir_waiting WHERE $1::uuid IS NULL OR id = $1 ORDER BY since, id";

/// Refuses the approval of a merge whose survivor is merged into another patient by now: the
/// administrator was told of a `PERSON` that has no records any more.
///
/// # Errors
/// [`ServiceError::Conflict`] then, and [`ServiceError`] when the store does not answer.
async fn survivor_stands(conn: &mut PgConnection, wait: &Wait) -> Result<(), ServiceError> {
    let Some(survivor) = wait.survivor_pix.as_deref() else {
        return Ok(());
    };
    let known = plan::identity(conn, survivor).await?;
    let Some(onward) = known.and_then(|identity| identity.merged_into) else {
        return Ok(());
    };
    Err(ServiceError::conflict(format!(
        "{} cannot be approved: the Registry has merged {survivor} into {onward} since, and \
         nothing was moved. Have the Registry state that {} is merged into {onward}, which waits \
         in its place, or undo the merge of {survivor}, after which this one can be approved",
        wait.id, wait.pix_id
    )))
}

/// The patient `identity` with the `PERSON` `person`.
async fn party(
    conn: &mut PgConnection,
    identity: &str,
    person: Uuid,
) -> Result<Party, StorageError> {
    let (signs_in, represented_by, represents) = sqlx::query_as(
        "WITH held AS (SELECT representative_id, subject_id FROM binding_representation \
             WHERE (representative_id = $1 OR subject_id = $1) AND retired_at IS NULL \
               AND NOT isempty(validity) \
               AND (upper_inf(validity) OR upper(validity) > CURRENT_DATE)) \
         SELECT EXISTS (SELECT FROM binding_identifier \
                         WHERE party_id = $1 AND retired_at IS NULL), \
                ARRAY(SELECT DISTINCT representative_id FROM held WHERE subject_id = $1 \
                       ORDER BY 1), \
                ARRAY(SELECT DISTINCT subject_id FROM held WHERE representative_id = $1 \
                       ORDER BY 1)",
    )
    .bind(person)
    .fetch_one(&mut *conn)
    .await?;
    Ok(Party {
        identity: identity.to_owned(),
        person,
        signs_in,
        represented_by,
        represents,
    })
}

/// The record subjects the approval of `wait` moves or opens.
async fn moved(conn: &mut PgConnection, wait: &Wait) -> Result<Vec<SubjectRef>, StorageError> {
    if let Some(pseudonym) = wait.pseudonym() {
        return Ok(vec![pseudonym]);
    }
    let declared: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT holder_id, namespace, subject_id FROM binding_record_subject \
         WHERE holder_id = $1 OR holder_id = $2",
    )
    .bind(wait.person_id)
    .bind(wait.survivor_person)
    .fetch_all(&mut *conn)
    .await?;
    let (merged, own): (Vec<_>, Vec<_>) = declared
        .into_iter()
        .partition(|(holder, ..)| *holder == wait.person_id);
    let own: Vec<SubjectRef> = own.into_iter().map(|(_, space, id)| (space, id)).collect();
    Ok(merged
        .into_iter()
        .map(|(_, space, id)| (space, id))
        .filter(|subject| !named(&own, subject))
        .collect())
}

/// What the approval of the merge of `merged` into `survivor` opens and closes.
fn after_merge(merged: &Party, survivor: &Party) -> Vec<String> {
    let opens = survivor.readers().into_iter().map(|reader| {
        format!(
            "{reader} reads the records in ehr_ids as well, beside those of PERSON {}.",
            survivor.person
        )
    });
    let closes = merged
        .readers()
        .into_iter()
        .map(|reader| format!("{reader} no longer reads the records in ehr_ids."));
    let numbers = format!(
        "The numbers the Registry states for {} and the records in ehr_ids go to PERSON {}, so \
         each number finds the records of both.",
        survivor.identity, survivor.person
    );
    opens
        .chain(closes)
        .chain(std::iter::once(numbers))
        .collect()
}

/// What the approval of a pseudonym for `patient` opens.
fn after_pseudonym(patient: &Party) -> Vec<String> {
    let opens = patient
        .readers()
        .into_iter()
        .map(|reader| format!("{reader} reads the records in ehr_ids."));
    let numbers = format!(
        "Each number of PERSON {} finds the records in ehr_ids.",
        patient.person
    );
    opens.chain(std::iter::once(numbers)).collect()
}

impl FerroEhrService {
    /// What waits for an administrator, oldest first, each recorded as read by the
    /// request's operator.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer or the audit trail refuses a record.
    pub(super) async fn pmir_waiting(&self) -> Result<Vec<Waiting>, ServiceError> {
        self.waiting_rows(None).await
    }

    /// What waits as `id`, for the administrator who decides on it.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] when nothing waits as `id`, and those of the stores and
    /// the audit trail.
    pub async fn pmir_waiting_one(&self, id: Uuid) -> Result<Waiting, ServiceError> {
        self.waiting_rows(Some(id))
            .await?
            .pop()
            .ok_or_else(|| none(id))
    }

    /// What waits, or only that of `one`.
    async fn waiting_rows(&self, one: Option<Uuid>) -> Result<Vec<Waiting>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let rows: Vec<Row> = sqlx::query_as(WAITING)
            .bind(one)
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?;
        let mut waiting = Vec::with_capacity(rows.len());
        for row in rows {
            let subjects: Vec<EhrSubject> = moved(&mut conn, &row.wait)
                .await?
                .into_iter()
                .flat_map(|(space, id)| [(space.clone(), id.to_lowercase()), (space, id)])
                .flat_map(|(space, id)| [(space.clone(), id.to_uppercase()), (space, id)])
                .collect::<BTreeSet<SubjectRef>>()
                .into_iter()
                .map(|(space, id)| EhrSubject::new(space, id))
                .collect();
            let patient = party(&mut conn, &row.wait.pix_id, row.wait.person_id).await?;
            let survivor = match (&row.wait.survivor_pix, row.wait.survivor_person) {
                (Some(pix), Some(person)) => Some(party(&mut conn, pix, person).await?),
                _ => None,
            };
            self.record_party_access(
                EventActionCode::Read,
                format!("{OBJECT}:{}", row.wait.id),
                Some(READ),
            )
            .await?;
            let ehrs: BTreeSet<EhrId> = ehrs_of_subjects(&self.pool, &subjects)
                .await?
                .into_iter()
                .map(|(_, ehr)| ehr)
                .collect();
            waiting.push(Waiting {
                id: row.wait.id,
                reason: match survivor {
                    Some(_) => "merge-waits",
                    None => "pseudonym-waits",
                },
                since: row.since.to_jiff(),
                message_id: row.message_id,
                ehr_ids: ehrs.into_iter().collect(),
                after_approval: match &survivor {
                    Some(survivor) => after_merge(&patient, survivor),
                    None => after_pseudonym(&patient),
                },
                until_then: match &survivor {
                    Some(survivor) => format!(
                        "PERSON {} and PERSON {} stay apart: each number, sign-in and \
                         representation reaches the records it reached before the message.",
                        patient.person, survivor.person
                    ),
                    None => format!(
                        "The records in ehr_ids stay closed to whoever signs in as PERSON {} or \
                         represents them.",
                        patient.person
                    ),
                },
                otherwise: match survivor {
                    Some(_) => {
                        "When the merge is wrong, have it undone at the Registry: it leaves this \
                         list by itself."
                    }
                    None => {
                        "When the pseudonym is another patient's, have it corrected at the \
                         Registry: it leaves this list by itself."
                    }
                },
                patient,
                survivor,
            });
        }
        Ok(waiting)
    }

    /// The number of merges and pseudonyms that wait for an administrator.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub async fn pmir_waiting_count(&self) -> Result<u64, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM pmir_waiting")
            .fetch_one(&mut *conn)
            .await
            .map_err(StorageError::from)?;
        let count = u64::try_from(count)
            .map_err(|error| ServiceError::internal("counting what waits", error))?;
        crate::telemetry::metrics::metrics()
            .pmir_waiting
            .record(count, &[]);
        Ok(count)
    }

    /// Approves what waits as `id` in the name of the request's operator: a message of its
    /// own that keeps who approved it and when, which a running replica applies as the
    /// Registry states the patients by then.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] when nothing waits as `id`, [`ServiceError::Conflict`]
    /// when an approval of it is still to be applied, retried or settled, or when its
    /// survivor is merged into another patient by now,
    /// [`ServiceError::BadRequest`] outside a request naming its operator, and
    /// [`ServiceError`] when a store or the audit trail refuses.
    pub async fn pmir_approve(&self, id: Uuid) -> Result<Approved, ServiceError> {
        let operator = operator()?;
        let approved = self.pmir_waiting_one(id).await?;
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        for (lock, statement) in [
            (RECEIPT_LOCK, "SELECT pg_advisory_xact_lock_shared($1)"),
            (APPLY_LOCK, "SELECT pg_advisory_xact_lock($1)"),
        ] {
            sqlx::query(statement)
                .bind(lock)
                .execute(&mut *tx)
                .await
                .map_err(StorageError::from)?;
        }
        let wait = waiting::by_id(&mut tx, id).await?.ok_or_else(|| none(id))?;
        let standing: Option<(String, String)> = sqlx::query_as(
            "SELECT message_id, state FROM pmir_message \
             WHERE approves = $1 AND state IN ('received', 'refused') LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        if let Some((message, state)) = standing {
            return Err(ServiceError::conflict(format!(
                "{id} is approved already by the message {message}, which is {state}: a received \
                 one is applied next, and a refused one is retried or settled"
            )));
        }
        survivor_stands(&mut tx, &wait).await?;
        let event = FeedEvent {
            kind: ChangeKind::Approved,
            pseudonyms: wait
                .pseudonym()
                .map(|(system, value)| Identifier { system, value })
                .into_iter()
                .collect(),
            replaced_by: wait.survivor_pix.clone(),
            ..FeedEvent::unanswered(wait.pix_id.clone())
        };
        let identities: Vec<&str> = std::iter::once(wait.pix_id.as_str())
            .chain(wait.survivor_pix.as_deref())
            .collect();
        let message_id = format!("approval-{}", Uuid::now_v7());
        sqlx::query(
            "INSERT INTO pmir_message (message_id, issuer, client_id, events, identities, \
                                       origin, approves, decided_by) \
             SELECT $1, m.issuer, m.client_id, $2, $3, $4, w.id, $5 FROM pmir_waiting w \
               JOIN pmir_message m ON m.message_id = w.message_id WHERE w.id = $6",
        )
        .bind(&message_id)
        .bind(sqlx::types::Json([&event]))
        .bind(&identities)
        .bind(Origin::Approval.code())
        .bind(&operator)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        sqlx::query("SELECT pg_notify($1, $2)")
            .bind(CHANNEL)
            .bind(&message_id)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        let record = self.party_record(
            EventActionCode::Update,
            format!("{OBJECT}:{id}"),
            Some(APPROVE),
        );
        self.commit_act_recorded(tx, vec![record]).await?;
        tracing::info!(
            message_id,
            operator,
            reason = approved.reason,
            "what waited of the patient identity feed is approved"
        );
        Ok(Approved {
            message_id,
            state: "received",
            waited: approved,
        })
    }

    /// What `registry` states of the patients of an approval that was `told`, with whose the
    /// other identifiers are of a `PERSON` they would tie somebody to; `None` when it has no
    /// answer for one. A pseudonym that was approved stands while the Registry states no
    /// other one of its domain: it may send them in the feed alone.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry or the store does not answer.
    pub(super) async fn pmir_approval_states(
        &self,
        registry: &Subscription,
        told: &[FeedEvent],
    ) -> Result<Option<(Vec<FeedEvent>, Holders)>, ReadBackError> {
        let mut conn = acquire(&self.demographic_pool)
            .await
            .map_err(ServiceError::from)?;
        let Some(asked) = told.first() else {
            return Ok(None);
        };
        let merge = FeedEvent {
            kind: ChangeKind::Merge,
            active: Some(false),
            ..asked.clone()
        };
        let mut now = match self.read_patient(registry, &asked.id).await? {
            Answer::Stands(now) => now,
            // NOTE: PDQm 3.2.0 §2:3.78.4.3.3, Case 3, a Supplier may leave a merged patient out; the
            // survivor is asked for below.
            Answer::NotInUse if asked.replaced_by.is_some() => merge,
            Answer::NotInUse | Answer::Unreadable => return Ok(None),
        };
        if now.kind != ChangeKind::Merge {
            let unsaid = asked
                .pseudonyms
                .iter()
                .filter(|own| !now.pseudonyms.iter().any(|one| one.system == own.system))
                .cloned()
                .collect::<Vec<_>>();
            now.pseudonyms.extend(unsaid);
        }
        let known = plan::identity(&mut conn, &asked.id)
            .await?
            .unwrap_or_default();
        let Some(events) = self.concerned(&mut conn, registry, &known, now).await? else {
            return Ok(None);
        };
        let holders = self.pmir_holders(&mut conn, registry, &events).await?;
        Ok(holders.map(|holders| (events, holders)))
    }
}

/// The refusal of an id nothing waits as.
fn none(id: Uuid) -> ServiceError {
    ServiceError::not_found(
        Missing::VersionedObject,
        format!("nothing of the patient identity feed waits as {id}"),
    )
}

#[cfg(test)]
mod tests {
    use super::{Party, after_merge, after_pseudonym};
    use uuid::Uuid;

    fn party(person: u128, signs_in: bool, represented_by: &[u128]) -> Party {
        Party {
            identity: format!("pix-{person}"),
            person: Uuid::from_u128(person),
            signs_in,
            represented_by: represented_by
                .iter()
                .copied()
                .map(Uuid::from_u128)
                .collect(),
            represents: Vec::new(),
        }
    }

    #[test]
    fn a_merge_names_whom_it_opens_a_record_for_and_whom_it_closes_one_to() {
        let (merged, survivor) = (party(1, true, &[]), party(2, false, &[3]));
        let told = after_merge(&merged, &survivor);
        assert_eq!(
            told[0],
            format!(
                "PERSON {}, who represents PERSON {}, reads the records in ehr_ids as well, \
                 beside those of PERSON {}.",
                Uuid::from_u128(3),
                survivor.person,
                survivor.person
            )
        );
        assert_eq!(
            told[1],
            format!(
                "Whoever signs in as PERSON {} no longer reads the records in ehr_ids.",
                merged.person
            )
        );
        assert_eq!(told.len(), 3);
    }

    #[test]
    fn a_pseudonym_names_whom_it_opens_a_record_for() {
        let patient = party(1, true, &[]);
        assert_eq!(
            after_pseudonym(&patient)[0],
            format!(
                "Whoever signs in as PERSON {} reads the records in ehr_ids.",
                patient.person
            )
        );
    }
}
