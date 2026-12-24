// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ITI-94 subscription FerroEHR holds at the Patient Identity Registry
//! (PMIR 1.6.0 §2:3.94).
//!
//! One replica at a time, under a transaction-level advisory lock, makes sure
//! one subscription exists: it reads the status of the subscription whose
//! `Location` the store records (§2:3.94.4.3), and creates one when the store
//! records none or the Registry no longer holds it (§2:3.94.4.1). The criteria are every `Patient` (§2:3.94.4.1.2.1.1):
//! a Registry matches criteria against the `Patient` after the change, so a
//! criterion on an identifier system would not report the unlink that
//! removes the identifier it matches.
//!
//! A subscription in `error` is switched on again (§2:3.94.4.4) when the
//! Registry states that it goes on with the first message it could not deliver
//! ([`RESUMES`]); PMIR leaves that open, and an enable that skips one would hide
//! it. One in `off` was switched off by somebody, so it is only reported. What a
//! check finds is kept ([`super::standing`]). No specification governs when the
//! subscriber checks: our own design.

use std::time::Duration;

use ferrohealth_smart::client::outbound::OutboundClient;
use ferrohealth_smart::config::ServerTls;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pdqm::PdqmClient;
use ihe_iti::pdqm::error::PdqmError;
use ihe_iti::pdqm::matches::Retrieved;
use ihe_iti::pmir::PmirSubscriber;
use ihe_iti::pmir::feed::{Identifier, Link, LinkType, PatientIdentity};
use ihe_iti::pmir::subscription::{
    Criteria, Current, Subscribed, SubscriptionRequest, SubscriptionStatus, Switch,
};
use secrecy::SecretString;
use sqlx::Connection as _;
use url::Url;

use super::FeedSender;
use super::config::PixConfig;
use super::standing::{self, Checked};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// The advisory lock key the subscribing replica holds ("pmir" in ASCII).
const LOCK: i64 = 0x706d_6972;

/// The extension of a `Subscription` in which a Registry states that a feed goes
/// on with the first message its subscriber did not take, a boolean.
pub const RESUMES: &str = "https://ferropix.eu/fhir/StructureDefinition/subscription-resumes";

/// How long after the check before a check cannot tell any more what happened
/// between them: the feed may have stopped and gone on.
const LAPSE_SECONDS: f64 = 300.0;

/// What a check of the subscription found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubscribeOutcome {
    /// A subscription for the feed route exists with this status.
    Held(SubscriptionStatus),
    /// The subscription was in `error`, and this check switched it on.
    Resumed,
    /// This check created the subscription.
    Created,
    /// Another replica is checking.
    Busy,
}

/// Why the subscription could not be checked.
#[derive(Debug, thiserror::Error)]
pub enum SubscribeError {
    /// The `[pix.endpoint]` table does not build a client.
    #[error("the [pix.endpoint] table does not build a client")]
    Endpoint(#[from] ferrohealth_smart::client::outbound::OutboundError),
    /// The Registry's base is no address a patient can be read at (ITI-78).
    #[error("the Registry's endpoint is not valid ITI-78 input")]
    Patients(#[from] ihe_iti::pdqm::error::InvalidInput),
    /// The subscription request is not valid ITI-94 input.
    #[error("the subscription request is not valid ITI-94 input")]
    Input(#[from] ihe_iti::pmir::error::InvalidInput),
    /// The Registry did not answer as ITI-94 has it.
    #[error("the Patient Identity Registry did not answer the subscription")]
    Registry(#[from] ihe_iti::pmir::error::SubscribeError),
    /// The store did not answer.
    #[error(transparent)]
    Service(#[from] ServiceError),
}

impl From<StorageError> for SubscribeError {
    fn from(error: StorageError) -> Self {
        Self::Service(error.into())
    }
}

impl From<sqlx::Error> for SubscribeError {
    fn from(error: sqlx::Error) -> Self {
        Self::Service(ServiceError::from(StorageError::from(error)))
    }
}

/// The subscriber `config` names, reaching the Registry for the feed route
/// `endpoint`.
#[derive(Debug, Clone)]
pub struct Subscription {
    subscriber: PmirSubscriber,
    patients: PdqmClient,
    request: SubscriptionRequest,
    sender: FeedSender,
    timeout: Duration,
}

impl Subscription {
    /// The subscriber of `config` whose channel is `endpoint`.
    ///
    /// # Errors
    /// [`SubscribeError::Endpoint`] or [`SubscribeError::Input`] for a table
    /// or an endpoint the ITI-94 client refuses.
    pub fn new(config: &PixConfig, endpoint: &str) -> Result<Self, SubscribeError> {
        let client = OutboundClient::build(&config.endpoint, "pix.endpoint", &ServerTls)?;
        let endpoint = Url::parse(endpoint).map_err(|_unparsable| {
            SubscribeError::Input(ihe_iti::pmir::error::InvalidInput::Endpoint)
        })?;
        Ok(Self {
            patients: PdqmClient::new(client.clone())?,
            subscriber: PmirSubscriber::new(client)?,
            sender: FeedSender {
                issuer: config.feed_issuer.trim().to_owned(),
                client_id: config.feed_client_id.trim().to_owned(),
            },
            request: SubscriptionRequest::new(Criteria::AllPatients, endpoint)?,
            timeout: config.endpoint.timeout.get(),
        })
    }
}

impl Subscription {
    /// The client whose messages the feed applies, under whose grants a state
    /// read back is applied too.
    pub(super) const fn sender(&self) -> &FeedSender {
        &self.sender
    }

    /// What the Registry states of the patient `id` (ITI-78, PDQm 3.2.0
    /// §2:3.78.4.3); `None` when it has no such patient to show.
    pub(super) async fn patient(&self, id: &str) -> Result<Option<PatientIdentity>, PdqmError> {
        let retrieved = self
            .patients
            .retrieve(
                &SecretString::from(id.to_owned()),
                &OnBehalfOf::System,
                self.timeout,
            )
            .await?;
        Ok(retrieved.map(|retrieved| identity(&retrieved)))
    }

    /// The subscription at the stored `location` as the Registry holds it, and the
    /// location; `None` when the Registry no longer holds it (`404`, `410`,
    /// FHIR R4 http.html, read) or the location lies outside its base, so
    /// a new one is created.
    async fn held(&self, location: &str) -> Result<Option<(Subscribed, Current)>, SubscribeError> {
        // NOTE: a stored location outside the Registry's base names no subscription of it.
        let Ok(subscribed) = Subscribed::at(self.subscriber.endpoint(), location) else {
            return Ok(None);
        };
        match self.subscriber.current(&subscribed, self.timeout).await {
            Ok(current) => Ok(Some((subscribed, current))),
            Err(ihe_iti::pmir::error::SubscribeError::Rejected { status, .. })
                if status == http::StatusCode::NOT_FOUND || status == http::StatusCode::GONE =>
            {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }
}

impl FerroEhrService {
    /// Makes sure `subscription` is held at the Registry: the one whose
    /// `Location` the store records, or a new one.
    ///
    /// # Errors
    /// A [`SubscribeError`] when the Registry or the store does not answer.
    pub async fn pmir_subscribe(
        &self,
        subscription: &Subscription,
    ) -> Result<SubscribeOutcome, SubscribeError> {
        let mut conn = acquire(&self.demographic_pool)
            .await
            .map_err(ServiceError::from)?;
        let mut tx = conn.begin().await?;
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
            .bind(LOCK)
            .fetch_one(&mut *tx)
            .await?;
        if !locked {
            return Ok(SubscribeOutcome::Busy);
        }
        let endpoint = subscription.request.endpoint().as_str();
        let recorded: Option<(String, String, jiff_sqlx::Timestamp, bool)> = sqlx::query_as(
            "SELECT location, endpoint, checked_at, \
                    checked_at < now() - make_interval(secs => $1) FROM pmir_subscription",
        )
        .bind(LAPSE_SECONDS)
        .fetch_optional(&mut *tx)
        .await?;
        let held = match &recorded {
            Some((location, for_endpoint, ..)) if for_endpoint == endpoint => {
                subscription.held(location).await?
            }
            _ => None,
        };
        let mut checked = Checked {
            status: SubscriptionStatus::Requested,
            resumes: false,
            made: held.is_none(),
            lapsed: recorded.as_ref().is_some_and(|(.., lapsed)| *lapsed),
            before: recorded.map(|(_, _, at, _)| at),
        };
        let mut switch = None;
        let (location, outcome) = if let Some((subscribed, current)) = held {
            checked.status = current.status;
            checked.resumes = current.states(RESUMES) == Some(true);
            let location = subscribed.location().to_string();
            if checked.status == SubscriptionStatus::Error && checked.resumes {
                switch = Some(subscribed);
            }
            (location, SubscribeOutcome::Held(checked.status))
        } else {
            let created = subscription
                .subscriber
                .subscribe(&subscription.request, subscription.timeout)
                .await?;
            (created.location().to_string(), SubscribeOutcome::Created)
        };
        sqlx::query(
            "INSERT INTO pmir_subscription (location, endpoint, status) VALUES ($1, $2, $3) \
             ON CONFLICT (singleton) DO UPDATE SET location = EXCLUDED.location, \
               endpoint = EXCLUDED.endpoint, status = EXCLUDED.status, checked_at = now()",
        )
        .bind(&location)
        .bind(endpoint)
        .bind(checked.status.as_str())
        .execute(&mut *tx)
        .await?;
        standing::record(&mut tx, checked).await?;
        let outcome = if let Some(subscribed) = switch {
            Self::pmir_resume(subscription, &subscribed, tx).await?
        } else {
            // NOTE: our own design (#5762), the PMIR subscription, which runs in the background.
            tx.commit().await?;
            outcome
        };
        if matches!(
            outcome,
            SubscribeOutcome::Held(SubscriptionStatus::Error | SubscriptionStatus::Off)
        ) {
            tracing::error!(
                status = checked.status.as_str(),
                "the PMIR subscription is not active at the Registry: its ITI-93 messages wait \
                 until it is switched on there"
            );
        }
        Ok(outcome)
    }

    /// Switches `subscribed` on at the Registry and commits `tx`, which holds the
    /// check's lock until then, so one replica asks; what the check found is kept
    /// whether the Registry takes the update or not.
    async fn pmir_resume(
        subscription: &Subscription,
        subscribed: &Subscribed,
        tx: sqlx::Transaction<'_, sqlx::Postgres>,
    ) -> Result<SubscribeOutcome, SubscribeError> {
        let switched = subscription
            .subscriber
            .switch(
                subscribed,
                &subscription.request,
                Switch::On,
                subscription.timeout,
            )
            .await;
        tx.commit().await?;
        switched?;
        tracing::warn!("the PMIR subscription was in error and is switched on again");
        Ok(SubscribeOutcome::Resumed)
    }
}

/// What identifies the patient `retrieved` and their state, as a message of the
/// feed gives it: the resource id, the business identifiers, `active` and the
/// `replaced-by` link, and none of the demographics the `Patient` carries.
fn identity(retrieved: &Retrieved) -> PatientIdentity {
    let patient = retrieved.patient();
    // NOTE: FHIR R4 Identifier.value is 0..1; an identifier with no value identifies nothing, so
    // it is left out as the feed's reader leaves it out.
    let identifiers = patient
        .identifier
        .iter()
        .filter_map(|identifier| {
            let value = identifier.value.as_ref()?.value.clone()?;
            let system = identifier.system.as_ref().and_then(|uri| uri.value.clone());
            Some(Identifier::new(system, SecretString::from(value)))
        })
        .collect();
    let links = retrieved
        .replaced_by()
        .map(|survivor| Link::new(LinkType::ReplacedBy, survivor));
    let identity = PatientIdentity::new(patient.id.clone().map(SecretString::from), identifiers)
        .with_links(links.into_iter().collect());
    match patient.active.as_ref().and_then(|active| active.value) {
        Some(active) => identity.with_active(active),
        None => identity,
    }
}
