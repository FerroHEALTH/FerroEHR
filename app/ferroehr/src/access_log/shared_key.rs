// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The inputs an access-log entry's shared part is written from, and the one
//! function that writes the shared part from them alone (#7103).
//!
//! The shared part describes the caller once (`crate::access_log::stored_form`):
//! who accessed, how they authenticated, what they acted under, the
//! classification, the decision and the retention. [`SharedKey`] holds the
//! facts of an [`AuditEvent`] the shared part is written from, and
//! [`shared_part`] writes it from a key and nothing else, so two events with
//! equal keys have the same shared part by construction. The facts of the
//! access itself (its time, request, EHR, object, counts and origins) stay
//! out of the key: they are written to the row. How an entry is stored is
//! our own design; no openEHR spec governs it.

use std::hash::{Hash, Hasher};

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_rm::draft::access_control::terminology::{Confidentiality, Refusal, Term as _};
use openehr_rm::draft::access_log::access_log::access_authorisation::AccessAuthorisation;
use openehr_rm::draft::access_log::access_log::access_retention::AccessRetention;
use openehr_rm::v1_2::common::change_control::canonical_serializer_impl::canonical_object_without;

use crate::access_eval::justification::Justification;
use crate::access_eval::record::{Decision, Refused, Step};
use crate::access_log::entry::entry_of;
use crate::access_log::store::AccessLogError;
use crate::access_log::stored_form::parts::Cut;
use crate::system_log::binding::BindingRecord;
use crate::system_log::categories::{CategoryRecord, MapDigest};
use crate::system_log::event::{
    AccessDecision, AccessDomain, ActorAuthentication, AuditEvent, EntryScope, EventActionCode,
    EventOutcome, EventType, ObjectClass, QueryNaming, TokenAttributes,
};

/// The EHR a key's event names when the access named one: the shared part
/// holds no EHR id, only whether the entry has an accessed item.
const SOME_EHR: &str = "00000000-0000-4000-8000-000000000000";

/// The facts of an access the shared part of its access-log entry is written
/// from.
///
/// Two keys are equal when every fact is: the type derives `Eq` over every
/// field, and its hash reads every field through parts that equal fields
/// share, which keeps it consistent with that equality.
// NOTE: .claude/rules/codegen.md (no shadow model), the key holds the event's own values and the
// generated draft values it carries only as their JSON text, never a copy of a draft type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedKey {
    system_id: String,
    action: EventActionCode,
    object: ObjectClass,
    event_type: Option<EventType>,
    outcome: EventOutcome,
    decision: AccessDecision,
    entry: EntryScope,
    domain: AccessDomain,
    user_id: String,
    issuer: Option<String>,
    client_id: Option<String>,
    user_is_requestor: bool,
    roles: Vec<String>,
    token_id: Option<String>,
    purpose: Option<String>,
    permit: Option<String>,
    justification: Option<Justification>,
    legal_basis: Option<ehds_logging::regulatory::LegalBasis>,
    category: Option<CategoryRecord>,
    category_map_digest: Option<MapDigest>,
    actor: ActorAuthentication,
    binding: Option<BindingRecord>,
    token: Option<TokenAttributes>,
    query: Option<QueryNaming>,
    /// Whether the access named an EHR, which decides whether the entry has
    /// an accessed item to hold its categories.
    names_ehr: bool,
    /// Whether the access served several parties, which writes an entry in any
    /// domain (`crate::access_log::entry::writes_entry`).
    serves_parties: bool,
    decided: Option<Decided>,
    /// The JSON text of the retention the entry is kept under.
    retention: String,
}

/// What a key holds of the access decision.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Decided {
    refused: Option<RefusedKey>,
    /// The JSON text of the decision's grounds.
    grounds: String,
    policies: Vec<String>,
    /// The code of the record's confidentiality level.
    confidentiality: Option<&'static str>,
    justification: Option<Justification>,
}

/// What a key holds of a refusal: its code's `(terminology, code)`, the step
/// and what decided it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RefusedKey {
    code: (&'static str, &'static str),
    step: Step,
    by: String,
}

impl Hash for SharedKey {
    // NOTE: our own design, the hash reads every fact the equality compares, through each
    // value's own hashable parts, so the keys of one caller rarely collide in the cache.
    fn hash<H: Hasher>(&self, state: &mut H) {
        use std::mem::discriminant;
        self.system_id.hash(state);
        discriminant(&self.action).hash(state);
        discriminant(&self.object).hash(state);
        self.event_type.hash(state);
        discriminant(&self.outcome).hash(state);
        discriminant(&self.decision).hash(state);
        discriminant(&self.entry).hash(state);
        discriminant(&self.domain).hash(state);
        self.user_id.hash(state);
        self.issuer.hash(state);
        self.client_id.hash(state);
        self.user_is_requestor.hash(state);
        self.roles.hash(state);
        self.token_id.hash(state);
        self.purpose.hash(state);
        self.permit.hash(state);
        hash_justification(self.justification.as_ref(), state);
        self.legal_basis.hash(state);
        self.category.is_some().hash(state);
        if let Some(category) = &self.category {
            let classification = &category.classification;
            classification
                .categories()
                .keys()
                .for_each(|key| key.hash(state));
            classification.templates().hash(state);
            classification.archetypes().hash(state);
            classification.digest().hash(state);
            category.content.written.hash(state);
        }
        self.category_map_digest.hash(state);
        self.actor.mode.map(|mode| discriminant(&mode)).hash(state);
        self.actor
            .assurance_level
            .map(|level| discriminant(&level))
            .hash(state);
        self.actor.assurance_value.hash(state);
        self.actor.professional_id.hash(state);
        self.binding.is_some().hash(state);
        if let Some(binding) = &self.binding {
            binding.code.map(|code| discriminant(&code)).hash(state);
            binding.groups.hash(state);
            binding.external.hash(state);
            binding.actor_chain.hash(state);
            binding.detail.hash(state);
        }
        self.token
            .as_ref()
            .map(|token| (token.purposes.len(), token.roles.len()))
            .hash(state);
        self.query
            .as_ref()
            .map(|query| {
                (
                    query.language,
                    query.stored.as_deref(),
                    query.text_digest.as_str(),
                )
            })
            .hash(state);
        self.names_ehr.hash(state);
        self.serves_parties.hash(state);
        self.decided.is_some().hash(state);
        if let Some(decided) = &self.decided {
            decided
                .refused
                .as_ref()
                .map(|refused| {
                    (
                        refused.code,
                        discriminant(&refused.step),
                        refused.by.as_str(),
                    )
                })
                .hash(state);
            decided.grounds.hash(state);
            decided.policies.hash(state);
            decided.confidentiality.hash(state);
            hash_justification(decided.justification.as_ref(), state);
        }
        self.retention.hash(state);
    }
}

/// Hashes a justification by its flag and its reason's text.
fn hash_justification<H: Hasher>(justification: Option<&Justification>, state: &mut H) {
    justification
        .map(|justification| (justification.emergency, justification.reason.as_str()))
        .hash(state);
}

impl SharedKey {
    /// The key of the entry `event` writes as recorded by `system_id` and
    /// kept under `retention`, taking the facts it holds out of `event`.
    ///
    /// # Errors
    /// [`AccessLogError::Canonical`] when the decision's grounds or the
    /// retention do not serialize.
    pub fn of(
        event: AuditEvent,
        system_id: &str,
        retention: &AccessRetention,
    ) -> Result<Self, AccessLogError> {
        // NOTE: our own design, every fact of the event is named, so one the event gains is placed
        // in the key or left to the row before it compiles.
        let AuditEvent {
            action,
            object,
            event_type,
            outcome,
            user_id,
            issuer,
            client_id,
            user_is_requestor,
            roles,
            client_ip: _,
            ehr_id,
            subject_namespace: _,
            judged_subject: _,
            subject_lookup_failed: _,
            object_id: _,
            token_id,
            domain,
            purpose,
            permit,
            justification,
            review: _,
            legal_basis,
            result_count: _,
            origins: _,
            origin_count: _,
            category,
            category_map_digest,
            actor,
            request_id: _,
            binding,
            summary: _,
            token,
            decision,
            entry,
            parties,
            query,
            decided,
            timestamp: _,
        } = event;
        let decided = decided
            .map(|decided| {
                let Decision {
                    refused,
                    grounds,
                    policies,
                    confidentiality,
                    justification,
                } = *decided;
                Ok::<_, AccessLogError>(Decided {
                    refused: refused.map(|refused| RefusedKey {
                        code: refused.code.phrase(),
                        step: refused.step,
                        by: refused.by,
                    }),
                    grounds: text_of(&grounds, 1024)?,
                    policies,
                    confidentiality: confidentiality.map(Confidentiality::code),
                    justification: justification.map(|justification| *justification),
                })
            })
            .transpose()?;
        Ok(Self {
            system_id: system_id.to_owned(),
            action,
            object,
            event_type,
            outcome,
            decision,
            entry,
            domain,
            user_id,
            issuer,
            client_id,
            user_is_requestor,
            roles,
            token_id,
            purpose,
            permit,
            justification: justification.map(|justification| *justification),
            legal_basis,
            category,
            category_map_digest,
            actor,
            binding,
            token,
            query,
            // NOTE: BASE `HIER_OBJECT_ID`, an EHR segment outside its form names no EHR, which is
            // legitimately absent, as `crate::access_log::entry` reads it.
            names_ehr: ehr_id
                .as_deref()
                .is_some_and(|id| HierObjectId::new(id).is_ok()),
            // NOTE: our own design, each party is a member of the entry and a row of its own, so
            // the key holds only that the access served them.
            serves_parties: parties.is_some(),
            decided,
            retention: text_of(retention, 512)?,
        })
    }

    /// The event whose entry has this key's shared part: the key's facts,
    /// and none of the access's own.
    fn event(&self) -> Result<AuditEvent, AccessLogError> {
        let mut event = AuditEvent::new(self.action, self.object, self.outcome);
        event.event_type.clone_from(&self.event_type);
        event.decision = self.decision;
        event.entry = self.entry;
        event.domain = self.domain;
        event.user_id.clone_from(&self.user_id);
        event.issuer.clone_from(&self.issuer);
        event.client_id.clone_from(&self.client_id);
        event.user_is_requestor = self.user_is_requestor;
        event.roles.clone_from(&self.roles);
        event.token_id.clone_from(&self.token_id);
        event.purpose.clone_from(&self.purpose);
        event.permit.clone_from(&self.permit);
        event.justification = self.justification.clone().map(Box::new);
        event.legal_basis = self.legal_basis;
        event.category.clone_from(&self.category);
        event.category_map_digest = self.category_map_digest;
        event.actor.clone_from(&self.actor);
        event.binding.clone_from(&self.binding);
        event.token.clone_from(&self.token);
        event.query.clone_from(&self.query);
        event.ehr_id = self.names_ehr.then(|| SOME_EHR.to_owned());
        event.parties = self.serves_parties.then(std::sync::Arc::default);
        event.decided = self
            .decided
            .as_ref()
            .map(|decided| decided.decision().map(Box::new))
            .transpose()?;
        Ok(event)
    }
}

/// The JSON text of the draft value `value`, written into one buffer of
/// `capacity` bytes, which it grows only past them.
///
/// # Errors
/// [`AccessLogError::Canonical`] when `value` does not serialize.
fn text_of<T: serde::Serialize + ?Sized>(
    value: &T,
    capacity: usize,
) -> Result<String, AccessLogError> {
    let mut out = Vec::with_capacity(capacity);
    serde_json::to_writer(&mut out, value).map_err(AccessLogError::Canonical)?;
    String::from_utf8(out)
        .map_err(|error| AccessLogError::Canonical(serde::ser::Error::custom(error)))
}

impl Decided {
    /// The decision this holds.
    fn decision(&self) -> Result<Decision, AccessLogError> {
        let grounds: Vec<AccessAuthorisation> =
            openehr_its::json::from_canonical_json(&self.grounds)
                .map_err(|error| AccessLogError::KeyText(Box::new(error)))?;
        let confidentiality = self
            .confidentiality
            .map(|code| {
                Confidentiality::ALL
                    .into_iter()
                    .find(|level| level.code() == code)
                    .ok_or(AccessLogError::KeyLevel(code))
            })
            .transpose()?;
        let refused = self
            .refused
            .as_ref()
            .map(|refused| {
                let (terminology, code) = refused.code;
                Refusal::read(terminology, code).map(|code| Refused {
                    code,
                    step: refused.step,
                    by: refused.by.clone(),
                })
            })
            .transpose()
            .map_err(|error| AccessLogError::KeyTerm(Box::new(error)))?;
        Ok(Decision {
            refused,
            grounds,
            policies: self.policies.clone(),
            confidentiality,
            justification: self.justification.clone().map(Box::new),
        })
    }
}

/// The shared part of every entry whose key is `key`, in its canonical form;
/// `None` when such an entry keeps none or writes no entry.
///
/// It reads the key alone, so every event of that key has this shared part.
///
/// # Errors
/// [`AccessLogError::KeyText`] or [`AccessLogError::KeyTerm`] when a text the
/// key holds does not read back, and [`AccessLogError::Canonical`] when the
/// entry has no canonical form.
pub fn shared_part(key: &SharedKey) -> Result<Option<String>, AccessLogError> {
    let retention: AccessRetention = openehr_its::json::from_canonical_json(&key.retention)
        .map_err(|error| AccessLogError::KeyText(Box::new(error)))?;
    let event = key.event()?;
    let Some(entry) = entry_of(&event, None, &key.system_id, retention) else {
        return Ok(None);
    };
    let whole = canonical_object_without(&entry, &[]).map_err(AccessLogError::Canonical)?;
    let (_, shared) = Cut::of(&whole)
        .and_then(|cut| cut.parts(None))
        .map_err(AccessLogError::Canonical)?;
    Ok(shared)
}

/// How many shared parts [`SharedParts`] keeps: far more than the callers,
/// templates and query shapes of a deployment's busy hour.
// NOTE: no specification governs this: our own design, a fixed bound, since a new configuration
// key must be infrastructure or trust (.claude/rules/configuration.md).
const CAPACITY: u64 = 4096;

/// A shared part as the writer stores it: its canonical text and its
/// SHA-256, in bytes and in hexadecimal.
#[derive(Debug)]
pub struct SharedText {
    /// The canonical text.
    pub text: String,
    /// Its SHA-256.
    pub digest: [u8; 32],
    /// Its SHA-256 in hexadecimal.
    pub hex: String,
}

/// The shared parts written so far, by key: at most 4,096 of them by default,
/// the least likely to be asked again evicted first (`moka`'s `TinyLFU`).
///
/// A key it does not hold is written by [`shared_part`] from the key alone
/// and kept, so every entry of one key gets the same shared part whether it
/// was kept or not.
#[derive(Debug, Clone)]
pub struct SharedParts {
    kept: moka::sync::Cache<SharedKey, Option<std::sync::Arc<SharedText>>>,
}

impl Default for SharedParts {
    fn default() -> Self {
        Self::with_capacity(CAPACITY)
    }
}

impl SharedParts {
    /// A store of at most `capacity` shared parts.
    #[must_use]
    pub fn with_capacity(capacity: u64) -> Self {
        Self {
            kept: moka::sync::Cache::new(capacity),
        }
    }

    /// The shared part of every entry whose key is `key`: the one kept, or
    /// the one [`shared_part`] writes, which is then kept.
    ///
    /// # Errors
    /// As [`shared_part`].
    pub fn of(
        &self,
        key: &SharedKey,
    ) -> Result<Option<std::sync::Arc<SharedText>>, AccessLogError> {
        if let Some(kept) = self.kept.get(key) {
            return Ok(kept);
        }
        let written = shared_part(key)?.map(|text| {
            let digest = crate::digest::sha256(&text);
            std::sync::Arc::new(SharedText {
                hex: crate::digest::hex(&digest),
                text,
                digest,
            })
        });
        self.kept.insert(key.clone(), written.clone());
        Ok(written)
    }

    /// How many shared parts are kept, once pending evictions are applied.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> u64 {
        self.kept.run_pending_tasks();
        self.kept.entry_count()
    }
}

#[cfg(test)]
pub(crate) mod tests;
