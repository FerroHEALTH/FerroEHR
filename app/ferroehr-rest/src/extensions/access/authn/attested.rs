// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The treatment context an external person's verified credential attests,
//! read once at admission for the `attested` care path.
//!
//! The draft access control decision procedure (Holding a Care Relationship)
//! admits a care relationship that is never stored: a verified credential,
//! issued under an agreement `ACCESS_POLICY.attested_care` names, attests a
//! treatment context for the subject that is current at the access. The
//! issuer's `[auth.issuer.<name>.federation]` table maps the claims, and a
//! credential without a complete context attests none. Our own design (#6078).

use std::sync::Arc;

use axum::response::Response;
use ferroehr::access_policy::PolicyInForce;
use ferroehr::error::ServiceError;
use ferroehr::party_binding::grants::caller::attestation::{
    Attestation, AttestedRole, AttestingAgreement,
};
use ferroehr::service::ehr_index::IndexError;
use ferroehr::service::ehr_index::provider::StatedPatient;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferrohealth_smart::federation::{Attribute, Code, External, Field};
use ferrohealth_smart::kind::CallerKind;
use ferrohealth_smart::resource::{Access, Caller};
use openehr_base::prelude::TerminologyId;
use openehr_rm::prelude::{CodePhrase, DvCodedText};

use super::{AuthError, AuthLayer, Principal};

/// The treatment context the caller's credential attests, carried on its
/// [`Caller`] as an extension for the evaluator's caller facts.
#[derive(Debug, Clone)]
pub(crate) struct Attested {
    /// The context.
    pub(crate) attestation: Arc<Attestation>,
    /// Why its patient's number gives it no EHR, when the number names somebody.
    pub(crate) no_record: Option<NoRecord>,
}

/// Why a number that names a patient opens no record (our own design, #8857, #8881).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoRecord {
    /// The patient index states it for more than one patient.
    SharedNumber,
    /// The store cannot say now whose it is.
    UnsureNumber,
}

impl NoRecord {
    /// What the caller is told. It names nobody and no record.
    pub(crate) const fn said(self) -> &'static str {
        match self {
            Self::SharedNumber => SHARED_NUMBER,
            Self::UnsureNumber => UNSURE_NUMBER,
        }
    }

    /// The reason the log and the refusal carry.
    pub(crate) const fn reason(self) -> &'static str {
        match self {
            Self::SharedNumber => "refused-patient-number-shared",
            Self::UnsureNumber => "refused-patient-number-unsure",
        }
    }

    /// What the access record says of the number.
    pub(crate) const fn recorded(self) -> &'static str {
        match self {
            Self::SharedNumber => "shared",
            Self::UnsureNumber => "unsure",
        }
    }
}

/// What a caller is told who knows a patient by a number of more than one patient. It
/// names nobody and no record (our own design, #8857).
const SHARED_NUMBER: &str = "the patient index states this patient number for more \
     than one patient, so no record can be opened by it now; contact the holder of the record";

/// What a caller is told who knows a patient by a number the store cannot place now.
const UNSURE_NUMBER: &str = "whose this patient number is cannot be said now, so no record can \
     be opened by it; contact the holder of the record";

/// Why the number by which the running request's caller attests care gives them no record,
/// when they state no reason that could justify the access without that care.
pub(crate) fn no_record() -> Option<NoRecord> {
    super::current_principal()
        .and_then(|principal| principal.access.extension::<Attested>()?.no_record)
        .filter(|_| {
            ferroehr::access_eval::condition::current()
                .is_none_or(|access| access.reason().is_none())
        })
}

/// The uid of the access policy version an external caller's attestation was
/// read under, `None` when no version was committed.
///
/// The agreements that attest, the value set of the attested role and the rules
/// that name it are parts of one policy, so a request is judged by the version
/// its attestation was read under and by no other.
#[derive(Debug, Clone)]
pub(crate) struct ReadUnder(pub(crate) Option<String>);

/// Reads the treatment context the external person of `principal` attests
/// under the agreement it was admitted by, and carries it as [`Attested`]
/// beside the policy version it was read under ([`ReadUnder`]); the refusal when
/// the policy or the attested patient cannot be read, `None` otherwise.
pub(super) async fn attest(
    layer: &AuthLayer,
    principal: &mut Principal,
    headers: &http::HeaderMap,
) -> Option<Response> {
    let agreement = super::declared::attesting(&principal.access)?;
    let caller = principal.access.caller()?;
    let CallerKind::ExternalPerson(external) = caller.kind() else {
        return None;
    };
    // NOTE: our own design (#6251), the policy is confirmed before its agreements are read, so
    // an agreement and a rule on its callers committed together decide together.
    let read = match layer.service.confirm_policy(false, true).await {
        Ok(()) => {
            let policy = layer.service.access_policy().in_force();
            attestation(layer, agreement, external, &policy)
                .await
                .map(|attested| (attested, policy.uid.clone()))
        }
        Err(error) => Err(error),
    };
    let (attested, uid) = match read {
        Ok(read) => read,
        Err(error) => {
            tracing::warn!(
                error = %ferroehr::error::ErrorChain::new(&error),
                "the treatment context a credential attests could not be read"
            );
            let refusal = AuthError::PartyUnavailable { retry_after: None };
            return Some(super::refusal::refused(
                &layer.authenticator,
                headers,
                &refusal,
                Some(principal.clone()),
            ));
        }
    };
    let mut caller = Caller::clone(caller).with_extension(ReadUnder(uid));
    if let Some(attested) = attested {
        caller = caller.with_extension(attested);
    }
    principal.access = Access::Caller(Arc::new(caller));
    None
}

/// The attestation of `external` under `agreement` and `policy`; `None` when the
/// policy names no such agreement or the credential states no complete context.
///
/// # Errors
/// The failure to resolve the attested patient to its EHRs.
async fn attestation(
    layer: &AuthLayer,
    agreement: AttestingAgreement,
    external: &External,
    policy: &PolicyInForce,
) -> Result<Option<Attested>, ServiceError> {
    // NOTE: our own design (#6078), with no agreement named in attested_care the path is off,
    // so no credential's patient is resolved.
    let agreements = policy.care().attested_agreements();
    if agreements.is_empty() {
        return Ok(None);
    }
    let Some(context) = Context::of(external) else {
        return Ok(None);
    };
    // NOTE: our own design (#8881), such a caller can reach the record another way, so a number
    // the store cannot place takes this way from them and no other.
    let (ehrs, no_record) = match layer.service.stated_patient(&context.patient).await {
        Ok(StatedPatient::Ehrs(ehrs)) => (ehrs, None),
        Ok(StatedPatient::NumberOfMoreThanOne) => (Vec::new(), Some(NoRecord::SharedNumber)),
        Err(IndexError::NumberUnsure) => (Vec::new(), Some(NoRecord::UnsureNumber)),
        Err(error) => return Err(error.into()),
    };
    let mut attestation = Attestation {
        agreement,
        assertion: context.assertion,
        assertion_issuer: context.assertion_issuer,
        not_before: context.not_before,
        not_on_or_after: context.not_on_or_after,
        role: AttestedRole::Unnamed,
        ehrs,
    };
    if !attestation.named_by(agreements) {
        return Ok(None);
    }
    attestation.role = layer
        .service
        .attested_care_role(policy, context.care_role.as_ref())
        .await;
    Ok(Some(Attested {
        attestation: Arc::new(attestation),
        no_record,
    }))
}

/// The treatment context a credential states.
struct Context {
    patient: SubjectRef,
    assertion: String,
    assertion_issuer: Option<String>,
    not_before: Option<jiff::Timestamp>,
    not_on_or_after: jiff::Timestamp,
    care_role: Option<DvCodedText>,
}

impl Context {
    /// The context `external` states; `None` when it lacks the patient, the
    /// assertion's id or the end of its window, or a bound does not read as
    /// seconds since the epoch.
    fn of(external: &External) -> Option<Self> {
        let text = |field| external.field(field).and_then(Attribute::text);
        let instant = |field| {
            text(field).map(|seconds| {
                seconds
                    .trim()
                    .parse::<i64>()
                    .ok()
                    .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
            })
        };
        let patient = external.trc_patient()?;
        let not_before = match instant(Field::TrcNotBefore) {
            Some(read) => Some(read?),
            None => None,
        };
        Some(Self {
            patient: SubjectRef::person(patient.value(), patient.system()),
            assertion: text(Field::TrcId)?.to_owned(),
            assertion_issuer: text(Field::AssertionIssuer).map(str::to_owned),
            not_before,
            not_on_or_after: instant(Field::TrcNotOnOrAfter)??,
            care_role: care_role(external),
        })
    }
}

/// The care role `external` attests (`trc.care_role`), as the coded text
/// whose `defining_code` is the code in its code system; `None` when it
/// attests none. `ferrohealth-smart` refuses a token whose `trc.care_role`
/// is not one code with its system, so a value here always names both.
fn care_role(external: &External) -> Option<DvCodedText> {
    let Attribute::Codes(codes) = external.field(Field::TrcCareRole)? else {
        return None;
    };
    let [
        Code {
            system: Some(system),
            code,
        },
    ] = codes.as_slice()
    else {
        return None;
    };
    Some(DvCodedText {
        value: code.clone(),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
        defining_code: CodePhrase {
            terminology_id: TerminologyId {
                value: system.clone(),
            },
            code_string: code.clone(),
            preferred_term: None,
        },
    })
}
