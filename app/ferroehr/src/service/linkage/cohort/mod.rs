// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Cohort query: select a population in the DEMOGRAPHIC domain, resolve it to
//! the EHRs whose subject it is, and run the caller's AQL over exactly those
//! EHRs on the clinical pool.
//!
//! **No openEHR spec governs this — our own design/extension.** AQL is defined
//! over the clinical domain alone (QUERY `master03-syntax.adoc` names EHR,
//! COMPOSITION and the RM structures below them; it has no demographic source),
//! so nothing released describes this call. What it exists for is the question a research or public-health caller
//! actually asks — "the blood pressures of everyone in this city" — which today
//! is answered by handing someone a list of patient identifiers.
//!
//! ## Three steps, two credentials, identifiers only
//!
//! 1. **The predicate** ([`predicate`]) runs on the demographic pool against a
//!    binding the deployment declared in `[privacy.cohort.predicates]`. It selects
//!    party ids and nothing else — no name, no address, no identifier leaves
//!    the domain.
//! 2. **The crossing** takes those party ids to EHRs two ways, and a party
//!    reached both ways counts once. On the clinical pool, the EHRs whose
//!    `EHR_STATUS.subject.external_ref` names one of them (RM ehr master04
//!    §EHR Status): one statement, no attribute. And through each record
//!    subject a selected `PERSON` declares, which the installed EHR index
//!    provider resolves forward into the clinical domain as it resolves a
//!    named subject ([`FerroEhrService::subject_ehrs`]). The record subjects
//!    reach the provider and never the caller.
//! 3. **The query** runs on the clinical pool, scoped to those EHR ids through
//!    [`AqlQueryRequest::ehr_ids`] as a [`EhrScopeKind::PopulationSubset`].
//!    A cohort is a population query, so the population gate applies to it as
//!    to an unscoped query: an EHR whose `EHR_STATUS.is_queryable` is false,
//!    an EHR restricted as a whole and an EHR under a research objection
//!    answer no rows (RM `org.openehr.rm.ehr.ehr_status.adoc`: "True if this
//!    EHR should be included in population queries"). The profile gate,
//!    paging and the access columns apply unchanged.
//!
//! The demographic and the clinical statements never meet: under
//! `[database].demographic_url` each pool authenticates as its own role, and
//! [`crate::db::verify_domain_isolation`] refuses to boot a database where one
//! can read another's schema. The caller never learns a party id either — the
//! result set carries whatever the AQL projected, and the cohort metadata
//! carries counts and a digest of the definition.
//!
//! ## Small-cell suppression
//!
//! A cohort that resolves to fewer served EHRs than
//! [`config::CohortConfig::small_cell_threshold`] has its rows withheld. A
//! result set narrow enough to name one person re-identifies that person out of
//! content the caller holds no individual entitlement to, and the count is the
//! standard disclosure control for exactly that
//! (Eurostat, *Handbook on Statistical Disclosure Control*,
//! <https://ec.europa.eu/eurostat/cros/content/handbook-statistical-disclosure-control_en>).
//! The response says it was suppressed rather than pretending the cohort was
//! empty: a caller who cannot tell the two apart will keep re-running the
//! query with a wider predicate until the boundary leaks.
//!
//! ## Under an IHE patient identity source
//!
//! With `[pixm] provider = "ihe"` an `EHR_STATUS` names its patient only
//! by the pseudonym of its own clinical domain, never by a party of this
//! server: the server translates a real identifier forward through the PIX
//! Manager (ITI-83 with `targetSystem` set to that domain), never a pseudonym
//! back (RM ehr master04 §EHR Status, `EHR_STATUS.subject`; GDPR Art. 4(5) and
//! Art. 25). So a named subject, and the record subject of a `PERSON` a
//! predicate selects, are each resolved one at a time through that forward
//! translation, and the `external_ref` statement finds no EHR there.
//!
//! ## Every execution is recorded
//!
//! One `linkage`-domain access event per execution, suppressed and failed ones
//! included, naming the definition digest rather than the predicate values —
//! the values are the selection criterion, and a trail that carried them would
//! be a second copy of the cohort. A crossing nobody can reconstruct afterwards
//! is what the access log exists to prevent.

pub mod config;
pub mod predicate;

/// Every `OBJECT_REF.type` that names a party: the five concrete demographic
/// classes and their two abstract ancestors (RM demographic `PARTY`, `ACTOR`).
pub(crate) const PARTY_TYPES: &[&str] = &[
    "PERSON",
    "ORGANISATION",
    "GROUP",
    "AGENT",
    "ROLE",
    "ACTOR",
    "PARTY",
];

use std::collections::BTreeSet;

use crate::aql::sql::EhrScopeKind;
use crate::error::{ServiceError, Violation};
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::ehr_index::IndexError;
use crate::service::ehr_index::types::SubjectRef;
use crate::service::query::request::{AqlQueryRequest, QueryOutcome};
use crate::system_log::event::{
    AccessDomain, AuditEvent, EventActionCode, EventOutcome, ObjectClass,
};

/// One predicate a caller applies, by the name the deployment bound it under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CohortPredicate {
    /// The `[privacy.cohort.predicates]` key.
    pub name: String,
    /// The value to match, interpreted by the binding's
    /// [`crate::storage::cohort_predicate::PredicateKind`].
    pub value: String,
}

/// A cohort query: the demographic selection, and the AQL to run over what it
/// selects.
#[derive(Debug, Clone, Default)]
pub struct CohortQueryRequest {
    /// The AQL text, executed exactly as an ad-hoc query would be.
    pub aql: String,
    /// The demographic predicates, intersected.
    pub predicates: Vec<CohortPredicate>,
    /// The subjects the cohort names by identifier, in any identifier domain;
    /// their EHRs intersect with what the predicates select.
    pub subjects: Vec<SubjectRef>,
    /// The caller's declared purpose of use for the access record; falls back
    /// to the request scope's own purpose
    /// ([`crate::system_log::access_context`]).
    pub purpose: Option<String>,
    /// The paging window, `$parameter` binds and access condition of the
    /// inner execution. Its `ehr_ids` MUST be empty — the cohort is the scope.
    pub query: AqlQueryRequest,
}

/// What a cohort execution served.
#[derive(Debug, Clone)]
pub struct CohortOutcome {
    /// The inner AQL outcome, with the rows withheld when suppressed.
    pub query: QueryOutcome,
    /// How many EHRs the caller may see the cohort resolved to, before the
    /// query ran.
    pub cohort_size: u64,
    /// How many EHRs the served rows came from; `0` when suppressed.
    pub served_ehrs: u64,
    /// Whether small-cell suppression withheld the rows.
    pub suppressed: bool,
    /// The hex SHA-256 of the canonical predicate list — the cohort's identity
    /// in the access record, carrying no value.
    pub definition_hash: String,
}

/// What went wrong executing a cohort query.
#[derive(Debug, thiserror::Error)]
pub enum CohortError {
    /// This deployment binds no predicate, so the surface is off.
    #[error(
        "no cohort predicate is bound ([privacy.cohort.predicates]), so this deployment serves no \
         cohort queries"
    )]
    NotConfigured,
    /// The request names a predicate this deployment did not bind.
    #[error("`{0}` is not a bound cohort predicate")]
    UnknownPredicate(String),
    /// A predicate's value does not parse for its bound kind.
    #[error("the value of cohort predicate `{name}` is invalid: {reason}")]
    InvalidValue {
        /// The predicate whose value was refused.
        name: String,
        /// Why it was refused.
        reason: String,
    },
    /// The predicate matches more parties than the deployment serves.
    ///
    /// Refused rather than truncated: a silently shortened cohort is a wrong
    /// denominator with nothing on the wire to say so.
    #[error("the cohort matches {size} parties, above the configured maximum of {max}")]
    CohortTooLarge {
        /// How many parties matched.
        size: u64,
        /// The configured ceiling.
        max: u64,
    },
    /// The request carries no predicate and no subject at all.
    ///
    /// An unfiltered cohort is the whole population, which is what the ordinary
    /// ad-hoc query already serves under the population gate; routing it
    /// through here would cross the boundary for nothing.
    #[error("a cohort query names at least one predicate or subject")]
    NoPredicates,
    /// A subject the cohort names, or a record subject of a selected `PERSON`,
    /// could not be resolved: no provider is installed, or the identity source
    /// failed or answered an identifier the subject rule refuses.
    #[error("a cohort subject could not be resolved")]
    Subject(#[source] IndexError),
    /// The request pre-scopes the inner query to EHRs of its own.
    #[error("a cohort query carries no `ehr_ids` of its own — the cohort is the scope")]
    ScopeNotAllowed,
    /// The inner AQL execution failed.
    #[error("the cohort query failed")]
    Query(#[source] ServiceError),
    /// A demographic predicate read, or the read of the EHRs whose subject a
    /// selected party is, failed.
    #[error("the cohort store is unavailable")]
    Storage(#[source] crate::storage::error::StorageError),
    /// The record subjects the selected `PERSON`s declare could not be read.
    #[error("the record subjects of the cohort could not be read")]
    RecordSubjects(#[source] crate::party_binding::grants::live::GrantsUnavailable),
    /// No connection to the demographic or clinical store could be obtained,
    /// so nothing ran.
    #[error("the cohort store is unavailable")]
    Acquire(#[from] crate::db::acquire::AcquireError),
    /// The execution ran but its access record could not be taken, and the
    /// deployment fails closed, so the result is withheld.
    #[error("the access record could not be taken and the deployment fails closed")]
    Unrecorded(#[source] ServiceError),
}

impl From<CohortError> for ServiceError {
    fn from(error: CohortError) -> Self {
        match error {
            CohortError::Query(inner) | CohortError::Unrecorded(inner) => inner,
            CohortError::Subject(inner) => ServiceError::from(inner),
            CohortError::RecordSubjects(inner) => ServiceError::from(inner),
            CohortError::NotConfigured
            | CohortError::UnknownPredicate(_)
            | CohortError::InvalidValue { .. }
            | CohortError::NoPredicates
            | CohortError::ScopeNotAllowed => ServiceError::bad_request(error.to_string(), error),
            CohortError::CohortTooLarge { .. } => {
                ServiceError::content_invalid(Violation::new(error.to_string()).with_source(error))
            }
            CohortError::Storage(_) => ServiceError::internal("execute a cohort query", error),
            CohortError::Acquire(e) => ServiceError::Acquire(e),
        }
    }
}

impl FerroEhrService {
    /// Whether this deployment serves cohort queries
    /// ([`config::CohortConfig::is_enabled`]).
    #[must_use]
    pub fn cohort_enabled(&self) -> bool {
        self.cohort.is_enabled()
    }

    /// Select a cohort in the demographic domain, resolve it to the EHRs whose
    /// subject it is, and run `request.aql` over exactly those EHRs.
    ///
    /// An empty cohort runs no AQL and answers an empty `RESULT_SET` for the
    /// submitted text.
    ///
    /// # Errors
    /// [`CohortError::NotConfigured`] when the deployment binds no predicate,
    /// [`CohortError::NoPredicates`] / [`CohortError::ScopeNotAllowed`] /
    /// [`CohortError::UnknownPredicate`] / [`CohortError::InvalidValue`] for a
    /// malformed request, [`CohortError::CohortTooLarge`] above the configured
    /// ceiling, [`CohortError::Acquire`] when no domain connection can be
    /// obtained, [`CohortError::Storage`] when a domain read fails,
    /// [`CohortError::RecordSubjects`] when the selected persons' record
    /// subjects cannot be read, [`CohortError::Subject`] when a named or a
    /// record subject cannot be resolved,
    /// [`CohortError::Query`] when the AQL execution fails, and
    /// [`CohortError::Unrecorded`] when the access record could not be taken
    /// that cannot be written.
    pub async fn execute_cohort_query(
        &self,
        request: CohortQueryRequest,
    ) -> Result<CohortOutcome, CohortError> {
        let hash = definition_hash(&request.predicates, &request.subjects);
        let purpose = request
            .purpose
            .clone()
            .or_else(crate::system_log::access_context::current_purpose);
        let outcome = self.cohort_query_inner(&request, &hash).await;
        let served = outcome.as_ref().map_or(0, |served| served.served_ehrs);
        self.emit_cohort_access(&hash, purpose, served, outcome.is_ok())
            .await?;
        outcome
    }

    /// The fallible body of [`Self::execute_cohort_query`], so the access
    /// record is taken on every path including the failures.
    async fn cohort_query_inner(
        &self,
        request: &CohortQueryRequest,
        hash: &str,
    ) -> Result<CohortOutcome, CohortError> {
        if !self.cohort.is_enabled() {
            return Err(CohortError::NotConfigured);
        }
        if request.predicates.is_empty() && request.subjects.is_empty() {
            return Err(CohortError::NoPredicates);
        }
        if !request.query.ehr_ids.is_empty() {
            return Err(CohortError::ScopeNotAllowed);
        }
        // The query is judged before the cohort is resolved, so a refusal tells nothing of it.
        self.refuse_unread(&request.aql, &request.query)
            .await
            .map_err(CohortError::Query)?;
        let max = u64::from(self.cohort.max_cohort_size);
        let selected = match (request.predicates.is_empty(), request.subjects.is_empty()) {
            (false, true) => self.predicate_ehrs(&request.predicates, max).await?,
            (true, false) => self.named_subject_ehrs(&request.subjects, max).await?,
            (false, false) => {
                let by_predicate = self.predicate_ehrs(&request.predicates, max).await?;
                let named = self.named_subject_ehrs(&request.subjects, max).await?;
                by_predicate.intersection(&named).copied().collect()
            }
            (true, true) => return Err(CohortError::NoPredicates),
        };
        // NOTE: EHDS Art. 8 and 10, a record that reads as absent to the caller is not in the
        // cohort, as one no store holds would not be.
        let mut ehr_ids: Vec<EhrId> = selected.into_iter().collect();
        let visible = self
            .visible_ehr_ids(&ehr_ids)
            .await
            .map_err(CohortError::Query)?;
        ehr_ids.retain(|ehr_id| visible.contains(&ehr_id.0));
        let cohort_size = u64::try_from(ehr_ids.len()).unwrap_or(u64::MAX);

        // Step three. An empty cohort scopes nothing, and an unscoped AQL is a
        // population query — the opposite of what was asked — so it never runs.
        if ehr_ids.is_empty() {
            return Ok(self.suppress(
                CohortOutcome {
                    query: QueryOutcome::plain(
                        crate::service::query::result_set::empty_result_set(&request.aql),
                    ),
                    cohort_size,
                    served_ehrs: 0,
                    suppressed: false,
                    definition_hash: hash.to_owned(),
                },
                hash,
            ));
        }
        let inner = AqlQueryRequest {
            ehr_ids,
            ehr_scope_kind: EhrScopeKind::PopulationSubset,
            ..request.query.clone()
        };
        let query = self
            .execute_aql(&request.aql, None, &inner)
            .await
            .map_err(CohortError::Query)?;
        // NOTE: our own design (#8920), what the query read over an opt-out is recorded before a
        // small cohort is withheld, and the answer says nothing of it.
        Box::pin(self.record_served_overrides(&query.served_ehrs))
            .await
            .map_err(CohortError::Query)?;
        let served_ehrs = u64::try_from(query.served_ehrs.len()).unwrap_or(u64::MAX);
        Ok(self.suppress(
            CohortOutcome {
                query,
                cohort_size,
                served_ehrs,
                suppressed: false,
                definition_hash: hash.to_owned(),
            },
            hash,
        ))
    }

    /// Steps one and two for the predicates: the parties they select, the EHRs
    /// whose `EHR_STATUS.subject.external_ref` names one of them, and the EHRs
    /// of the record subjects the selected `PERSON`s declare.
    ///
    /// # Errors
    /// [`CohortError::CohortTooLarge`] above `max`,
    /// [`CohortError::RecordSubjects`] when the record subjects cannot be read,
    /// [`CohortError::Subject`] when one cannot be resolved, and the predicate
    /// and store failures.
    async fn predicate_ehrs(
        &self,
        predicates: &[CohortPredicate],
        max: u64,
    ) -> Result<BTreeSet<EhrId>, CohortError> {
        let parties = self.cohort_parties(predicates).await?;
        let size = u64::try_from(parties.len()).unwrap_or(u64::MAX);
        if size > max {
            return Err(CohortError::CohortTooLarge { size, max });
        }
        // Step two: the crossing. Identifiers in, identifiers out.
        let ids: Vec<String> = parties.iter().map(|party| party.0.to_string()).collect();
        // NOTE: BASE `OBJECT_REF.type` names "the class (concrete or abstract)", so a party
        // of any class is named by its own class or an abstract ancestor.
        let found = crate::storage::ehr_repo::ehrs_by_subject_ids(&self.pool, &ids, PARTY_TYPES)
            .await
            .map_err(CohortError::Storage)?;
        let mut ehrs: BTreeSet<EhrId> = found.into_iter().map(|(_, ehr)| ehr).collect();
        let persons: Vec<uuid::Uuid> = parties.iter().map(|party| party.0).collect();
        let declared = self
            .grants
            .declared_subjects(&persons)
            .await
            .map_err(CohortError::RecordSubjects)?;
        for subject in declared {
            let found = self
                .subject_ehrs(&SubjectRef::person(subject.id, subject.namespace))
                .await
                .map_err(CohortError::Subject)?;
            ehrs.extend(found);
        }
        Ok(ehrs)
    }

    /// The EHRs of the subjects the cohort names, each resolved by the
    /// installed provider into the clinical domain (under an IHE identity
    /// source through the forward PIXm translation) and matched against the
    /// subject of each EHR's `EHR_STATUS`, with the EHRs of the other record
    /// subjects of that subject's `PERSON`. A subject no EHR belongs to adds
    /// nothing.
    ///
    /// # Errors
    /// [`CohortError::CohortTooLarge`] for more than `max` subjects, and
    /// [`CohortError::Subject`] when a subject cannot be resolved.
    async fn named_subject_ehrs(
        &self,
        subjects: &[SubjectRef],
        max: u64,
    ) -> Result<BTreeSet<EhrId>, CohortError> {
        let size = u64::try_from(subjects.len()).unwrap_or(u64::MAX);
        if size > max {
            return Err(CohortError::CohortTooLarge { size, max });
        }
        let mut ehrs = BTreeSet::new();
        for subject in subjects {
            let found = self
                .subject_ehrs(subject)
                .await
                .map_err(CohortError::Subject)?;
            ehrs.extend(found);
        }
        Ok(ehrs)
    }

    /// Step one: the intersection of every predicate's matching parties.
    ///
    /// Intersected in the application rather than in one `INTERSECT`: each
    /// predicate is its own constant statement, and composing them in SQL would
    /// make the statement text a function of how many predicates a caller sent.
    async fn cohort_parties(
        &self,
        predicates: &[CohortPredicate],
    ) -> Result<BTreeSet<VoId>, CohortError> {
        let mut selected: Option<BTreeSet<VoId>> = None;
        for requested in predicates {
            let binding = self
                .cohort
                .predicates
                .get(&requested.name)
                .ok_or_else(|| CohortError::UnknownPredicate(requested.name.clone()))?;
            let matched = predicate::matching_parties(
                &self.demographic_pool,
                &requested.name,
                binding,
                &requested.value,
            )
            .await?;
            selected = Some(match selected {
                None => matched,
                Some(previous) => previous.intersection(&matched).copied().collect(),
            });
            if selected.as_ref().is_some_and(BTreeSet::is_empty) {
                break;
            }
        }
        Ok(selected.unwrap_or_default())
    }

    /// Apply small-cell suppression and stamp `meta.cohort` on the result set.
    ///
    /// Suppression clears the rows rather than the whole document, so the
    /// caller still receives the query it submitted, its columns, and the
    /// statement that the cell was too small to serve.
    fn suppress(&self, mut outcome: CohortOutcome, hash: &str) -> CohortOutcome {
        let threshold = u64::from(self.cohort.small_cell_threshold);
        let is_small = outcome.served_ehrs > 0 && outcome.served_ehrs < threshold;
        // A result that does not name its EHRs may be about one: it is withheld as a small one.
        if threshold > 0 && (is_small || outcome.query.served_unnamed) {
            outcome.suppressed = true;
            outcome.served_ehrs = 0;
            outcome.query.served_ehrs.clear();
            outcome.query.served_rows = 0;
            outcome.query.result_set.clear_rows();
        }
        // NOTE: no openEHR spec governs this key — the released `ResultSetMetadata`
        // declares `additionalProperties: true`, so the cohort facts ride there.
        outcome.query.result_set.insert_meta(
            "cohort",
            serde_json::json!({
                "size": outcome.cohort_size,
                "served_ehrs": outcome.served_ehrs,
                "suppressed": outcome.suppressed,
                "definition": hash,
            }),
        );
        outcome
    }

    /// Record one cohort execution as a linkage-domain access.
    ///
    /// The record names the cohort by its definition DIGEST, never by the
    /// values selected on: the values are the cohort, and a trail carrying them
    /// would hold the very selection the boundary exists to keep apart from the
    /// clinical content it reached.
    ///
    /// # Errors
    /// [`CohortError::Unrecorded`] when the record
    /// cannot be written; the caller withholds its result.
    async fn emit_cohort_access(
        &self,
        hash: &str,
        purpose: Option<String>,
        served: u64,
        succeeded: bool,
    ) -> Result<(), CohortError> {
        if !self.audit_enabled() {
            return Ok(());
        }
        let outcome = if succeeded {
            EventOutcome::Success
        } else {
            EventOutcome::MinorFailure
        };
        let mut event = AuditEvent::new(EventActionCode::Execute, ObjectClass::Query, outcome);
        event.domain = AccessDomain::Linkage;
        event.object_id = Some(format!("{COHORT}{hash}"));
        event.result_count = Some(served);
        super::stamp_requester(&mut event);
        event.purpose = purpose;
        event.permit = crate::system_log::access_context::current_permit();
        event.legal_basis = self.audit_legal_basis();
        self.record_access(event)
            .await
            .map_err(CohortError::Unrecorded)
    }
}

/// What the access record of a cohort query writes before the digest of its
/// definition, as the id of what ran.
pub(crate) const COHORT: &str = "cohort:";

/// The hex SHA-256 of the canonical predicate list: sorted by name, each
/// rendered `name=value`, joined by newlines, then one `subjects@<namespace>`
/// line per named subject, sorted.
///
/// Canonicalized so the same cohort has the same identity whichever order a
/// caller sent it in, and digested so the access record can name the cohort
/// without carrying what it selected on. A subject enters by its namespace
/// alone: a digest over a national identifier's value could be reversed by
/// trying every value, so it would carry the identifier after all.
fn definition_hash(predicates: &[CohortPredicate], subjects: &[SubjectRef]) -> String {
    let mut sorted: Vec<&CohortPredicate> = predicates.iter().collect();
    sorted.sort_by(|a, b| (&a.name, &a.value).cmp(&(&b.name, &b.value)));
    let mut namespaces: Vec<&str> = subjects.iter().map(|s| s.namespace.as_str()).collect();
    namespaces.sort_unstable();
    let canonical = sorted
        .iter()
        .map(|p| format!("{}={}", p.name, p.value))
        .chain(namespaces.iter().map(|ns| format!("subjects@{ns}")))
        .collect::<Vec<_>>()
        .join("\n");
    crate::digest::sha256_hex(&canonical)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition_hash_of(predicates: &[CohortPredicate]) -> String {
        definition_hash(predicates, &[])
    }

    fn predicate(name: &str, value: &str) -> CohortPredicate {
        CohortPredicate {
            name: name.to_owned(),
            value: value.to_owned(),
        }
    }

    #[test]
    fn the_definition_hash_is_order_independent_and_value_sensitive() {
        let a = definition_hash_of(&[predicate("city", "Groningen"), predicate("sex", "F")]);
        let b = definition_hash_of(&[predicate("sex", "F"), predicate("city", "Groningen")]);
        assert_eq!(a, b, "the same cohort has one identity");
        assert_ne!(
            a,
            definition_hash_of(&[predicate("city", "Assen"), predicate("sex", "F")]),
            "a different cohort has a different identity"
        );
        assert_eq!(a.len(), 64, "hex SHA-256");
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }

    /// The digest carries no value, which is the property that makes it safe in
    /// the access record.
    #[test]
    fn the_definition_hash_carries_no_predicate_value() {
        let hash = definition_hash_of(&[predicate("city", "Groningen")]);
        assert!(!hash.contains("Groningen") && !hash.contains("city"));
    }

    /// A named subject enters the digest by its namespace, never its value.
    #[test]
    fn the_definition_hash_carries_no_subject_value() {
        let subject = |id: &str| SubjectRef::person(id, "urn:oid:2.16.840.1.113883.2.4.6.3");
        let one = definition_hash(&[], &[subject("synthetic-0019")]);
        assert_eq!(one, definition_hash(&[], &[subject("synthetic-0020")]));
        assert_ne!(
            one,
            definition_hash(&[], &[]),
            "a subject cohort is not the empty one"
        );
        assert!(!one.contains("synthetic-0019"));
    }

    #[test]
    fn the_refusals_map_onto_their_call_statuses() {
        use crate::error::refusal::{Invalid, Malformed, Refusal};
        type Expect<'a> = &'a dyn Fn(&ServiceError) -> bool;
        let precondition = |e: &ServiceError| matches!(e, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition);
        let too_large = |e: &ServiceError| {
            matches!(
                e,
                ServiceError::Unprocessable {
                    kind: Invalid::Content,
                    ..
                }
            )
        };
        let unrecorded = |e: &ServiceError| matches!(e, ServiceError::Unrecorded(_));
        let cases: [(CohortError, Expect<'_>); 7] = [
            (CohortError::NotConfigured, &precondition),
            (CohortError::NoPredicates, &precondition),
            (CohortError::ScopeNotAllowed, &precondition),
            (
                CohortError::UnknownPredicate("nope".to_owned()),
                &precondition,
            ),
            (
                CohortError::InvalidValue {
                    name: "age_band".to_owned(),
                    reason: "bad".to_owned(),
                },
                &precondition,
            ),
            (
                CohortError::CohortTooLarge {
                    size: 200_000,
                    max: 100_000,
                },
                &too_large,
            ),
            (
                CohortError::Unrecorded(ServiceError::Unrecorded(Refusal::new(
                    (),
                    "audit trail unavailable",
                ))),
                &unrecorded,
            ),
        ];
        for (error, expected) in cases {
            let label = format!("{error:?}");
            let mapped = ServiceError::from(error);
            assert!(expected(&mapped), "{label} mapped to {mapped:?}");
        }
    }
}
