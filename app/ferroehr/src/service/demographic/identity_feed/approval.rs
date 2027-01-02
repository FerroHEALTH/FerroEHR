// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An administrator's decision on what waits (`waiting`): what the approval of a
//! merge or a pseudonym opens for whom, and the approval itself (#8867).
//!
//! An approval is a message of its own, which names who gave it, when, and the digest of what
//! they were shown ([`super::shown`]). The applier asks the Registry what it states by then,
//! and moves nothing once the digest is another. No specification governs it: our own design
//! (PMIR 1.6.0 §2:3.93.4.1.3).

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::apply::APPLY_LOCK;
use super::holders::Holders;
use super::operator::operator;
use super::read_back::{RECEIPT_LOCK, ReadBackError};
use super::receive::{Answer, CHANNEL, Origin};
use super::shown::Party;
use super::subscribe::Subscription;
use super::waiting::{self, Wait};
use super::{ChangeKind, FeedEvent, Identifier, Refusal, plan};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
use crate::party_binding::policy_mark;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::system_log::event::EventActionCode;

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
    /// Since when a number of the merged patient finds nobody, because the Registry states
    /// the survivor without it and has not said whose it is (#8878).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number_unsure_since: Option<jiff::Timestamp>,
    /// The message that said it.
    pub message_id: String,
    /// The merged patient, or the one the pseudonym is for.
    pub patient: Party,
    /// The patient the merge names as the survivor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub survivor: Option<Party>,
    /// The patient whose `PERSON` declares the pseudonym by now, and would no longer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declared_by: Option<Party>,
    /// The records the approval moves or opens.
    pub ehr_ids: Vec<EhrId>,
    /// What an approval opens and closes, for whom.
    pub after_approval: Vec<String>,
    /// What holds until then.
    pub until_then: String,
    /// The way out without an approval.
    pub otherwise: String,
    /// The digest of the records, the numbers and whoever reaches the records, which the
    /// approval gives back.
    pub digest: String,
}

/// What became of an approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decided {
    /// It is stored, and a running replica works it in.
    Approved(Box<Approved>),
    /// Nothing is approved: what waits is no longer what was shown, and stands so by now.
    Changed(Box<Waiting>),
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
    number_unsure_since: Option<jiff_sqlx::Timestamp>,
}

/// What waits, or only the one of the id `$1`, oldest first.
const WAITING: &str = "SELECT id, pix_id, person_id, survivor_pix, survivor_person, namespace, \
       value, seal, message_id, since, \
       (SELECT min(n.since) FROM pmir_left_out_number n \
           JOIN binding_patient_identifier b ON b.issuer = n.issuer AND b.value = n.value \
            AND b.holder_id = pmir_waiting.person_id AND b.sign_in IS NOT TRUE \
         WHERE n.waiting_id = pmir_waiting.id) AS number_unsure_since \
     FROM pmir_waiting WHERE $1::uuid IS NULL OR id = $1 ORDER BY since, id";

/// What an administrator does about the merge `wait` when a `PERSON` of it is a policy party,
/// which the feed never writes: no approval makes that merge. `None` without one, and for a
/// pseudonym.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
async fn past_policy_party(
    conn: &mut PgConnection,
    wait: &Wait,
) -> Result<Option<String>, StorageError> {
    let Some(survivor) = wait.survivor_person else {
        return Ok(None);
    };
    let merged = wait.person_id;
    let marked = policy_mark::marked_among(conn, &[VoId(merged), VoId(survivor)]).await?;
    let (who, erased, otherwise) = match (
        marked.contains(&VoId(merged)),
        marked.contains(&VoId(survivor)),
    ) {
        (false, false) => return Ok(None),
        (true, true) => (
            format!("PERSON {merged} and PERSON {survivor} are policy parties"),
            "one of them",
            "",
        ),
        (true, false) => (
            format!("PERSON {merged} is a policy party"),
            "that PERSON",
            "",
        ),
        (false, true) => (
            format!("PERSON {survivor} is a policy party"),
            "that PERSON",
            " The Registry can also state the merge into another patient whose PERSON is no policy \
             party: that one is made, or waits in its place when one of the two has a sign-in or a \
             representation.",
        ),
    };
    Ok(Some(format!(
        "{who}. The feed never writes a policy party, so this merge cannot be approved, and a \
         PERSON that was one once stays one. Have the merge undone at the Registry, or erase \
         {erased}: it leaves this list by itself.{otherwise} Until then the two stay apart."
    )))
}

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

/// Stores the approval of `wait` as it was shown with `digest`, in the name of `operator`, in
/// the place of one that was refused; the message it is worked in as.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
async fn store(
    tx: &mut PgConnection,
    wait: &Wait,
    operator: &str,
    digest: &str,
) -> Result<String, StorageError> {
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
        "UPDATE pmir_message SET state = 'settled', events = NULL, decision = 'discard', \
                decision_reason = $2, settled_at = now() \
         WHERE approves = $1 AND state = 'refused'",
    )
    .bind(wait.id)
    .bind(format!("approved anew by the message {message_id}"))
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO pmir_message (message_id, issuer, client_id, events, identities, \
                                   origin, approves, decided_by, approved_digest) \
         SELECT $1, m.issuer, m.client_id, $2, $3, $4, w.id, $5, $7 FROM pmir_waiting w \
           JOIN pmir_message m ON m.message_id = w.message_id WHERE w.id = $6",
    )
    .bind(&message_id)
    .bind(sqlx::types::Json([&event]))
    .bind(&identities)
    .bind(Origin::Approval.code())
    .bind(operator)
    .bind(wait.id)
    .bind(digest)
    .execute(&mut *tx)
    .await?;
    sqlx::query("SELECT pg_notify($1, $2)")
        .bind(CHANNEL)
        .bind(&message_id)
        .execute(&mut *tx)
        .await?;
    Ok(message_id)
}

impl FerroEhrService {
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

    /// What waits for an administrator, oldest first, or only that of `one`, each recorded
    /// as read by the request's operator.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer or the audit trail refuses a record.
    pub(super) async fn waiting_rows(
        &self,
        one: Option<Uuid>,
    ) -> Result<Vec<Waiting>, ServiceError> {
        // Who reaches a record depends on the policy in force.
        self.confirm_policy(false, true).await?;
        let mut conn = acquire(&self.demographic_pool).await?;
        let rows: Vec<Row> = sqlx::query_as(WAITING)
            .bind(one)
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?;
        let mut waiting = Vec::with_capacity(rows.len());
        for row in rows {
            let shown = self.pmir_shown(&mut conn, &row.wait).await?;
            self.record_party_access(
                EventActionCode::Read,
                format!("{OBJECT}:{}", row.wait.id),
                Some(READ),
            )
            .await?;
            let in_the_way = past_policy_party(&mut conn, &row.wait).await?;
            let after_approval = shown.after_approval();
            let (patient, survivor) = (shown.patient, shown.survivor);
            waiting.push(Waiting {
                id: row.wait.id,
                reason: match survivor {
                    Some(_) => "merge-waits",
                    None => "pseudonym-waits",
                },
                since: row.since.to_jiff(),
                number_unsure_since: row.number_unsure_since.map(jiff_sqlx::Timestamp::to_jiff),
                message_id: row.message_id,
                ehr_ids: shown.ehr_ids,
                after_approval,
                until_then: match &survivor {
                    Some(survivor) => format!(
                        "PERSON {} and PERSON {} stay apart: each number, sign-in, representative \
                         and care team finds the records of its own patient alone, and whoever \
                         opens either record is told `record-in-doubt`, by a query only when its \
                         request names the EHR. There is no time limit: it lasts until somebody \
                         decides.",
                        patient.person, survivor.person
                    ),
                    None => format!(
                        "The records in ehr_ids stay closed to whoever signs in as PERSON {} or \
                         represents them.",
                        patient.person
                    ),
                },
                otherwise: match (in_the_way, &survivor) {
                    (Some(ways_out), _) => ways_out,
                    (None, Some(_)) => {
                        "When the merge is wrong, have it undone at the Registry: it \
                                        leaves this list by itself."
                            .to_owned()
                    }
                    (None, None) => {
                        "When the pseudonym is another patient's, have it corrected at \
                                     the Registry: it leaves this list by itself."
                            .to_owned()
                    }
                },
                patient,
                survivor,
                declared_by: shown.declared_by,
                digest: shown.digest,
            });
        }
        Ok(waiting)
    }

    /// The number of merges and pseudonyms that wait for an administrator, a merge nobody
    /// confirmed among them once a sign-in or a representative was refused for it.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub async fn pmir_waiting_count(&self) -> Result<u64, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let count: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM pmir_waiting) + (SELECT count(*) FROM pmir_merge \
               WHERE refused_at IS NOT NULL AND confirmed_by IS NULL AND reverted_by IS NULL)",
        )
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

    /// Approves what waits as `id` in the name of the request's operator, as they were shown
    /// it with `digest`: a message of its own that keeps who approved it and when, which a
    /// running replica applies as the Registry states the patients by then. An approval that
    /// was refused because of a change makes way.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] when nothing waits as `id`, [`ServiceError::Conflict`]
    /// when an approval of it is still to be applied, retried or settled, when its
    /// survivor is merged into another patient by now, or when a policy party is one of the two,
    /// [`ServiceError::BadRequest`] outside a request naming its operator, and
    /// [`ServiceError`] when a store or the audit trail refuses.
    pub async fn pmir_approve(&self, id: Uuid, digest: &str) -> Result<Decided, ServiceError> {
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
             WHERE approves = $1 AND (state = 'received' \
                    OR state = 'refused' AND reason IS DISTINCT FROM $2) LIMIT 1",
        )
        .bind(id)
        .bind(Refusal::ApprovalOutdated.code())
        .fetch_optional(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        if let Some((message, state)) = standing {
            return Err(ServiceError::conflict(format!(
                "{id} is approved already by the message {message}, which is {state}: a received \
                 one is applied next, and a refused one is retried or settled"
            )));
        }
        if let Some(ways_out) = past_policy_party(&mut tx, &wait).await? {
            return Err(ServiceError::conflict(ways_out));
        }
        survivor_stands(&mut tx, &wait).await?;
        if self.pmir_shown(&mut tx, &wait).await?.digest != digest {
            tx.rollback().await.map_err(StorageError::from)?;
            drop(conn);
            return Ok(Decided::Changed(Box::new(self.pmir_waiting_one(id).await?)));
        }
        let message_id = store(&mut tx, &wait, &operator, digest).await?;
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
        self.pmir_refused_count().await?;
        Ok(Decided::Approved(Box::new(Approved {
            message_id,
            state: "received",
            waited: approved,
        })))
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
