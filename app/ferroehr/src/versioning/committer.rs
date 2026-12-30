// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The authenticated-committer request context.
//!
//! Every CONTRIBUTION carries a committer (`AUDIT_DETAILS.committer` `1..1`,
//! RM common `master04-generic_package` §Audit Details): when a request is
//! authenticated, the audit is attributed to that principal; an internal or
//! unauthenticated write falls back to the system identity. The protocol
//! adapter publishes the identity for the request's task scope via
//! [`with_committer`] and the platform reads it via [`current_committer`] —
//! the transport (a task-local) is spec-silent: no openEHR spec governs this
//! — our own design.

use openehr_base::prelude::ObjectId;
use openehr_rm::prelude::{PartyIdentified, PartyProxy};

use crate::error::ServiceError;

pub mod bound;
pub(crate) mod composer;
pub mod external;

/// The authenticated identity a protocol adapter attributes commits to.
#[derive(Debug, Clone)]
pub struct CommitterIdentity {
    /// The authenticated subject (user name / token subject).
    pub subject: String,
    /// The `DV_IDENTIFIER.type` discriminator for the identity's origin
    /// (`"basic"` / `"oauth2"`).
    pub id_type: &'static str,
    /// Who issued [`Self::subject`], when the authenticating party is not this
    /// server — the validated token issuer for an OAuth2/OIDC principal
    /// (`iss`). `None` for a locally-held credential (Basic), whose issuer IS
    /// this deployment.
    ///
    /// NOTE: no openEHR spec governs the value — our own design/extension.
    /// `DV_IDENTIFIER.issuer` is the "authority which issues the kind of id
    /// used in the id field of this object" (RM `data_types`
    /// `UML/classes/org.openehr.rm.data_types.dv_identifier.adoc` §Attributes);
    /// for a subject minted by an identity provider that authority is the
    /// provider, not this CDR, and which concrete string names it is spec-silent.
    pub issuer: Option<String>,
    /// The issuer this deployment names a login it holds itself by, a Basic
    /// user's (`[api] basic_issuer`): the issuer of a Basic caller's login,
    /// and an authority whose logins a stated committer is compared with.
    ///
    /// NOTE: no openEHR spec governs the value: our own design (#6143).
    pub local_issuer: std::sync::Arc<str>,
    /// The client the request came through: the Basic user, or an access
    /// token's `client_id`, failing that its `azp` (RFC 9068 §2.2).
    pub client: Option<String>,
    /// Whether the identity is the record's person, or their representative,
    /// writing through a patient-context credential: a commit it makes is
    /// marked as inserted by the person, and it may alter only what such a
    /// commit inserted (EHDS Art. 5, `docs/law/eu/ehds/text.html`).
    pub person: bool,
    /// The demographic party the login is bound to, with its groups and the
    /// subjects it represents, when the login binding bound one (#5004).
    pub party: Option<ferrohealth_smart::party::Bound>,
    /// Whether the caller acts as a representative of the record subject
    /// (EHDS Art. 4(2)), whose committer is a `PARTY_RELATED`.
    pub representative: bool,
    /// What the server knows of the bound caller beyond the binding: the
    /// `PERSON`'s name, the provider and the namespace.
    pub bound: Option<bound::BoundDetails>,
    /// Whether the caller is a system caller (an OAuth client-credentials
    /// client acting for no person).
    pub system: bool,
    /// The client `ACTOR` a system caller's issuer and `client_id` name in
    /// the party store, when one does: the committer a default commit records
    /// references it, so the commit is attributed to that `AGENT`.
    pub agent: Option<uuid::Uuid>,
    /// What a verified external caller of a `federation` issuer may commit
    /// under the agreement it was admitted under; `None` for any other caller.
    pub external: Option<ExternalCaller>,
}

/// What a verified external caller may commit under its federation
/// agreement ([`crate::party_binding::grants::agreement::Agreement`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalCaller {
    /// A verified external person, who commits a COMPOSITION only of a
    /// template the agreement lists.
    Person {
        /// The templates the agreement lists.
        writes: Vec<String>,
        /// What the token asserts about the professional and the provider.
        professional: Box<external::ExternalProfessional>,
        /// The agreement's discard window in whole hours, where it holds one:
        /// the person may then discard a dispensation of its point of care.
        discard_window_hours: Option<u32>,
    },
    /// An external organisation, whose access is read-only (EHDS Art. 13(4)).
    Organisation,
}

/// The committer identity published for the current request, if any.
///
/// Outside a request scope (background tasks, tests) this is `None` and the
/// audit falls back to the system identity.
#[must_use]
pub fn current_committer() -> Option<CommitterIdentity> {
    crate::request_scope::read(|scope| scope.committer.clone()).flatten()
}

/// The party the server writes for the current request's caller
/// ([`bound::server_committer`]), `None` for one it knows by their login
/// alone and outside a request.
#[must_use]
pub fn known_caller() -> Option<PartyProxy> {
    crate::request_scope::read(|scope| scope.committer.as_ref().and_then(bound::server_committer))
        .flatten()
}

/// Whether the current request's committer is a person writing in their own
/// EHR ([`CommitterIdentity::person`]); `false` outside a request.
#[must_use]
pub fn person_commits() -> bool {
    crate::request_scope::read(|scope| scope.committer.as_ref().is_some_and(|i| i.person))
        == Some(true)
}

/// Whether the current request's committer inserts for the record's person.
///
/// That is the person ([`CommitterIdentity::person`]) or their representative
/// ([`CommitterIdentity::representative`]), whose writes EHDS Art. 5 holds to
/// the same rules; `false` outside a request.
#[must_use]
pub fn inserts_for_the_person() -> bool {
    crate::request_scope::read(|scope| {
        scope
            .committer
            .as_ref()
            .is_some_and(|i| i.person || i.representative)
    }) == Some(true)
}

/// The committer a commit records for the committer the client `stated`, and whether
/// the server wrote it.
///
/// For a caller the server knows ([`bound::server_committer`]) the server's
/// committer is recorded, once `stated` passes [`bound::judge`]; for any
/// other caller `stated` is kept once [`refuse_impersonation`] passes it.
///
/// # Errors
/// [`ServiceError::Forbidden`] (`403`) for a stated committer that is not the
/// caller.
pub fn resolve(stated: &PartyProxy) -> Result<(PartyProxy, bool), ServiceError> {
    let Some(identity) = current_committer() else {
        return Ok((stated.clone(), false));
    };
    if let Some(ExternalCaller::Person { professional, .. }) = &identity.external {
        let server = external::committer(&identity, professional)?;
        bound::judge(stated, &server, &identity)?;
        return Ok((server, true));
    }
    if let Some(server) = bound::server_committer(&identity) {
        bound::judge(stated, &server, &identity)?;
        return Ok((server, true));
    }
    refuse_impersonation(stated)?;
    Ok((stated.clone(), false))
}

/// Refuses an attestation by a caller who is no bound health professional.
///
/// An `ATTESTATION` is "an explicit signing by one healthcare agent of
/// particular content" (RM `UML/classes/org.openehr.rm.common.attestation.adoc`;
/// RM common master04 §Attestation), so only a caller bound to a `PERSON`
/// with the professional marker attests; a patient, a representative, a
/// system caller and an unbound or external caller do not. The RM does not
/// say "only": limiting the healthcare agent to a bound professional is our
/// reading. With no authenticated caller there is no one to judge.
///
/// # Errors
/// [`ServiceError::Forbidden`] (`403`) for an attestation by any other caller.
pub fn refuse_attesting() -> Result<(), ServiceError> {
    let Some(identity) = current_committer() else {
        return Ok(());
    };
    let professional = !identity.person
        && !identity.representative
        && !identity.system
        && identity
            .party
            .as_ref()
            .is_some_and(|bound| bound.markers.professional);
    if professional {
        return Ok(());
    }
    Err(ServiceError::not_permitted(
        "an attestation is an explicit signing by a healthcare agent, so only a caller bound          to a professional PERSON attests (RM common master04 §Attestation)",
    ))
}

/// Refuses a stated committer that the server can show is not the request's
/// authenticated caller.
///
/// `AUDIT_DETAILS.committer` names the user who committed (RM
/// `UML/classes/org.openehr.rm.common.audit_details.adoc`; RM common master04
/// §Audit Information). A `PARTY_IDENTIFIED` identifier whose `issuer`, or an
/// `external_ref` whose `scheme`, names the caller's issuer or this
/// deployment must carry the caller's subject. A `PARTY_SELF` committer from
/// a caller not acting as the person is refused (EHDS Art. 5,
/// `docs/law/eu/ehds/text.html`). Any other committer is kept as stated. No
/// openEHR spec governs who checks the committer: our own design.
///
/// # Errors
/// [`ServiceError::Restricted`] (`403`, `auth_failure`) for a committer naming
/// another login, or a `PARTY_SELF` committer from a caller who is not the
/// person.
pub fn refuse_impersonation(committer: &PartyProxy) -> Result<(), ServiceError> {
    let Some(identity) = current_committer() else {
        return Ok(());
    };
    if !identity.person && matches!(committer, PartyProxy::PartySelf(_)) {
        return Err(ServiceError::not_permitted(
            "the committer is PARTY_SELF, which states that the record subject committed, \
             and the authenticated caller does not act as the person (RM common master04 \
             §Audit Information; EHDS Art. 5)",
        ));
    }
    let local = &*identity.local_issuer;
    let issuer = identity.issuer.as_deref().unwrap_or(local);
    let verifiable = |authority: &str| authority == issuer || authority == local;
    if logins(committer)
        .any(|(authority, login)| verifiable(authority) && login != identity.subject)
    {
        return Err(ServiceError::not_permitted(
            "the committer names a login other than the authenticated caller's, issued by \
             the caller's issuer or this server (AUDIT_DETAILS.committer, RM common master04 \
             §Audit Information)",
        ));
    }
    Ok(())
}

/// Every `(authority, login)` pair a committer states: each
/// `PARTY_IDENTIFIED.identifiers` entry as `(issuer, id)`, and an
/// `external_ref` `GENERIC_ID` as `(scheme, value)`.
fn logins(committer: &PartyProxy) -> impl Iterator<Item = (&str, &str)> {
    let (external_ref, identifiers) = match committer {
        PartyProxy::PartySelf(party) => (party.external_ref.as_ref(), None),
        PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(party)) => {
            (party.external_ref.as_ref(), party.identifiers.as_ref())
        }
        PartyProxy::PartyIdentified(PartyIdentified::PartyRelated(party)) => {
            (party.external_ref.as_ref(), party.identifiers.as_ref())
        }
    };
    let referenced = external_ref.and_then(|reference| match &reference.id {
        ObjectId::GenericId(id) => Some((id.scheme.as_str(), id.value.as_str())),
        _ => None,
    });
    let identified = identifiers
        .into_iter()
        .flat_map(|ids| ids.iter())
        .filter_map(|id| Some((id.issuer.as_deref()?, id.id.as_str())));
    referenced.into_iter().chain(identified)
}

/// Run `fut` with `identity` published as the request's committer.
pub fn with_committer<F: Future>(
    identity: Option<CommitterIdentity>,
    fut: F,
) -> impl Future<Output = F::Output> {
    crate::request_scope::overriding(move |scope| scope.committer = identity, fut)
}

/// The committer a write records when the request supplied none, and the one
/// source of every default committer.
///
/// A caller the server knows is its [`bound::server_committer`]; any other is
/// a `PARTY_IDENTIFIED` named by its subject with one `DV_IDENTIFIER` whose
/// `issuer` is the token issuer, or this deployment's
/// ([`CommitterIdentity::local_issuer`]) for a Basic caller (RM `data_types`
/// `UML/classes/org.openehr.rm.data_types.dv_identifier.adoc`). With no
/// caller it is the system, named by its `system_id`.
// NOTE: no openEHR spec governs which string names the issuing authority; our own design.
#[must_use]
pub fn default_committer(identity: Option<CommitterIdentity>, system_id: &str) -> PartyProxy {
    if let Some(server) = identity.as_ref().and_then(bound::server_committer) {
        return server;
    }
    let party = match identity {
        Some(identity) => openehr_rm::prelude::PartyIdentifiedData {
            external_ref: None,
            name: Some(identity.subject.clone()),
            identifiers: Some(openehr_base::containers::NonEmptyVec::of(
                openehr_rm::prelude::DvIdentifier {
                    issuer: Some(
                        identity
                            .issuer
                            .unwrap_or_else(|| identity.local_issuer.to_string()),
                    ),
                    assigner: None,
                    id: identity.subject,
                    r#type: Some(identity.id_type.to_owned()),
                },
            )),
        },
        None => return system_committer(system_id),
    };
    PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(party))
}

/// The committer of a commit no caller made (auth disabled, or an internal
/// write such as an import or a synthesized composition): the system,
/// named by its `system_id`.
///
/// RM common `master04-generic_package.adoc` §Audit Details makes
/// `AUDIT_DETAILS.committer` mandatory and says nothing about what a system
/// calls itself when it is the committer.
// NOTE: no openEHR spec governs the name; our own design names the system by its system_id (#6143).
#[must_use]
pub fn system_committer(system_id: &str) -> PartyProxy {
    PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(
        openehr_rm::prelude::PartyIdentifiedData {
            external_ref: None,
            name: Some(system_id.to_owned()),
            identifiers: None,
        },
    ))
}

/// The default committer of the current request ([`default_committer`] over
/// [`current_committer`]) on the system `system_id`.
#[must_use]
pub fn request_committer(system_id: &str) -> PartyProxy {
    default_committer(current_committer(), system_id)
}

#[cfg(test)]
mod tests {
    use super::{CommitterIdentity, default_committer};

    const SYSTEM: &str = "cdr.hospital.example";
    const LOCAL: &str = "basic.hospital.example";
    use openehr_rm::prelude::{PartyIdentified, PartyProxy};

    fn caller(id_type: &'static str, issuer: Option<&str>) -> CommitterIdentity {
        CommitterIdentity {
            subject: "alice".to_owned(),
            id_type,
            issuer: issuer.map(str::to_owned),
            local_issuer: LOCAL.into(),
            client: None,
            person: false,
            party: None,
            representative: false,
            bound: None,
            system: false,
            agent: None,
            external: None,
        }
    }

    /// The `(issuer, id, type)` of the one identifier a default committer carries.
    fn identifier(committer: &PartyProxy) -> (Option<&str>, &str, Option<&str>) {
        let PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(party)) = committer else {
            panic!("a default committer is a PARTY_IDENTIFIED: {committer:?}");
        };
        let ids = party.identifiers.as_ref().expect("one identifier");
        assert_eq!(ids.len(), 1);
        let id = ids.iter().next().expect("one identifier");
        (id.issuer.as_deref(), id.id.as_str(), id.r#type.as_deref())
    }

    #[test]
    fn a_basic_caller_is_issued_by_this_deployment() {
        let committer = default_committer(Some(caller("basic", None)), SYSTEM);
        assert_eq!(
            identifier(&committer),
            (Some(LOCAL), "alice", Some("basic"))
        );
    }

    #[test]
    fn a_bearer_caller_is_issued_by_its_token_issuer() {
        let committer =
            default_committer(Some(caller("oauth2", Some("https://idp.example"))), SYSTEM);
        assert_eq!(
            identifier(&committer),
            (Some("https://idp.example"), "alice", Some("oauth2"))
        );
    }

    #[test]
    fn no_caller_is_the_system_identity() {
        let PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(party)) =
            default_committer(None, SYSTEM)
        else {
            panic!("the system committer is a PARTY_IDENTIFIED");
        };
        assert_eq!(party.name.as_deref(), Some(SYSTEM));
        assert!(party.identifiers.is_none());
    }
}
