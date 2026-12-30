// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The login of a record's person: a user whose one `PERSON` carries no
//! professional and no representative marker, or a patient whose `PERSON`
//! carries no professional one; and the login of a representative: a
//! `RelatedPerson` bound to a representative's `PERSON`, or a user whose one
//! `PERSON` carries the representative marker alone.
//!
//! The shared binding answers a user's login on such a `PERSON`
//! `wrong_marker`, since a user other than a `Patient` or a `RelatedPerson`
//! needs a professional party there. An identity bound to a patient's
//! `PERSON` is that patient (EHDS Art. 3), so FerroEHR admits it as the
//! person themself: it holds no role, and the access evaluator confines it
//! to the EHRs whose `EHR_STATUS.subject` names that `PERSON`. The shared
//! binding never looks a `Patient` up, so FerroEHR looks its login up as a
//! user's ([`as_person`]): the binding stays the one source of own access,
//! and the token's reading is only checked against it. A representative is
//! admitted for a subject its stored representation names, and for its own
//! record as the person themself ([`binds_a_representative`]). A token that
//! names an RFC 8693 §4.1 actor is someone acting for the user, never the
//! person themself. No openEHR spec governs resolving a login to a party:
//! our own design.

use ferrohealth_smart::kind::CallerKind;
use ferrohealth_smart::openehr::smart_scopes::{Compartment, SmartScope};
use ferrohealth_smart::party::{Marker, Markers, Outcome, PartyRef};
use ferrohealth_smart::resource::Caller;

use super::super::AuthError;

/// Whether a caller of `kind` is a user the shared binding looks up as a
/// professional: a `Practitioner`, a `PractitionerRole`, a `Person`, or a user
/// of no stated type.
pub(crate) const fn professional_login(kind: &CallerKind) -> bool {
    matches!(
        kind,
        CallerKind::Practitioner
            | CallerKind::PractitionerRole
            | CallerKind::Person
            | CallerKind::User
    )
}

/// The markers of the one live `PERSON` `outcome` binds a user's login to when
/// it is no professional's; `None` for every other outcome.
fn record_markers(outcome: &Outcome) -> Option<Markers> {
    match outcome {
        Outcome::WrongMarker {
            party,
            markers,
            needed: Marker::Professional,
        } if party.type_name() == "PERSON" && !markers.professional => Some(*markers),
        _ => None,
    }
}

/// Whether `outcome`, the binding of `caller`, binds the person themself on
/// every request: the patient's own token ([`Caller::is_the_person`]), or a
/// `Person` or untyped user naming no actor who represents nobody.
///
/// The patient's own token names their own record alone, so whom they also
/// represent changes nothing for it (EHDS Art. 3, #8771). A `Person` or an
/// untyped user who represents somebody is the person themself or a
/// representative by the subject each request reaches
/// ([`binds_a_representative`]).
pub(in crate::extensions::access::authn) fn binds_the_person(
    caller: &Caller,
    outcome: &Outcome,
) -> bool {
    record_markers(outcome).is_some_and(|markers| match caller.kind() {
        CallerKind::Patient => caller.is_the_person(),
        CallerKind::Person | CallerKind::User => {
            caller.actor().is_none() && !markers.representative
        }
        _ => false,
    })
}

/// Whether `outcome`, the binding of `caller`, binds a representative
/// FerroEHR admits from its own facts: a `RelatedPerson` bound to a party, or
/// a `Person` or untyped user naming no actor whose one live `PERSON` carries
/// the representative marker alone.
///
/// The request is admitted only for a subject a live stored representation
/// names this `PERSON` for, or as the person themself when the subject is
/// this `PERSON` ([`super::super::portal`]). No openEHR spec governs
/// resolving a login to a party: our own design.
pub(in crate::extensions::access::authn) fn binds_a_representative(
    caller: &Caller,
    outcome: &Outcome,
) -> bool {
    match caller.kind() {
        CallerKind::RelatedPerson => {
            matches!(outcome, Outcome::Party(bound) if bound.party.type_name() == "PERSON")
        }
        CallerKind::Person | CallerKind::User => {
            caller.actor().is_none()
                && record_markers(outcome).is_some_and(|markers| markers.representative)
        }
        _ => false,
    }
}

/// The `PERSON` the login binding bound `caller` to as a representative
/// ([`binds_a_representative`]); `None` for any other caller.
pub(crate) fn representative_person(caller: &Caller) -> Option<&PartyRef> {
    let outcome = caller.party()?;
    if binds_a_representative(caller, outcome) {
        outcome.party()
    } else {
        None
    }
}

/// The `PERSON` the login binding bound `caller` to as the person themself
/// ([`binds_the_person`]); `None` for any other caller.
pub(crate) fn own_person(caller: &Caller) -> Option<&PartyRef> {
    let outcome = caller.party()?;
    if binds_the_person(caller, outcome) {
        outcome.party()
    } else {
        None
    }
}

/// The `PERSON` `caller` signs in as for a record rather than as a
/// professional: the person themself ([`own_person`]) or a representative
/// ([`representative_person`]); `None` for any other caller.
pub(in crate::extensions::access::authn) fn record_person(caller: &Caller) -> Option<&PartyRef> {
    own_person(caller).or_else(|| representative_person(caller))
}

/// The caller of the login of `caller`, a token read as the patient's own,
/// as an untyped user of the same issuer, client, scopes and claims, which
/// the shared binding looks up under the issuer's `[auth.issuer.<name>.party]` table.
pub(in crate::extensions::access::authn) fn as_person(caller: &Caller) -> Caller {
    let probe = Caller::new(
        caller.subject().to_owned(),
        caller.client_id().map(str::to_owned),
        &caller.scope().join(" "),
        caller.patient().map(str::to_owned),
        CallerKind::User,
    )
    .with_claims(caller.claims().clone());
    match caller.issuer() {
        Some(issuer) => probe.with_issuer(issuer.to_owned()),
        None => probe,
    }
}

/// The caller `caller`, a token `ferrohealth-smart` reads as a patient's,
/// carrying the binding of its login when its issuer has an
/// `[auth.issuer.<name>.party]` table; `None` for an issuer with none.
///
/// The token's reading never grants: its login has to bind the person
/// themself ([`binds_the_person`]), looked up as a person's
/// ([`as_person`]). No openEHR spec governs resolving a login to a
/// party: our own design (#6080).
///
/// # Errors
/// [`AuthError::PartyRefused`] when the login binds no `PERSON`
/// (`refused-unbound`, `refused-key-claim-missing`), a professional's
/// (`refused-wrong-marker`) or one the binding refuses for its state, and
/// [`AuthError::PartyUnavailable`] when the source could not answer.
pub(super) async fn own_patient(
    binding: &super::Binding,
    caller: &Caller,
) -> Result<Option<Caller>, AuthError> {
    let Some(issuer) = caller
        .issuer()
        .filter(|issuer| binding.identifier_issuers.contains_key(*issuer))
    else {
        return Ok(None);
    };
    let outcome = binding
        .shared
        .resolve(&as_person(caller))
        .await
        .map_err(|error| super::closed::unanswered(&error))?
        .unwrap_or(Outcome::Unbound);
    if binds_the_person(caller, &outcome) {
        return Ok(Some(Caller::clone(caller).with_party(outcome)));
    }
    // NOTE: our own design (#6080), a patient's token bound to a professional's party, or one
    // that is not the patient's own, binds a party of another kind than it claims.
    let refusal = match outcome {
        Outcome::Party(_) => wrong_marker(),
        outcome => super::refusal(&outcome).unwrap_or_else(wrong_marker),
    };
    tracing::warn!(
        issuer,
        outcome = refusal.label(),
        "the login binding names no person for a patient's own token"
    );
    Err(refusal)
}

/// The refusal of a login bound to a party of another kind than its caller
/// claims.
const fn wrong_marker() -> AuthError {
    AuthError::PartyRefused {
        code: "refused-wrong-marker",
        principal: None,
        party: None,
        named: None,
    }
}

/// The roles `caller` holds: `honoured`, or none for the person themself,
/// who reads their record for who they are, and for a representative the
/// binding bound, who reads it for whom they represent; neither holds a
/// professional right (EHDS Art. 3 and Art. 4(2)).
pub(in crate::extensions::access::authn) fn roles(
    caller: &Caller,
    honoured: impl FnOnce() -> Vec<String>,
) -> Vec<String> {
    if record_person(caller).is_some() {
        Vec::new()
    } else {
        honoured()
    }
}

/// The scopes `caller` holds of `granted`, the texts of its `hold_scopes`
/// grants, each a space-separated list: every one, or for the person themself
/// and a representative the `patient/` resource scopes alone.
///
/// A `patient/` scope says what the two need, "access is restricted to data
/// within that patient's EHR" (SMART on openEHR `master08` §Resource Scopes),
/// so no other scope counts for them (EHDS Art. 3 and Art. 4(2)). No openEHR
/// spec governs this: our own design (#8555).
pub(in crate::extensions::access::authn) fn scopes(
    caller: &Caller,
    granted: Vec<String>,
) -> Vec<String> {
    if record_person(caller).is_none() {
        return granted;
    }
    granted
        .iter()
        .flat_map(|text| text.split_whitespace())
        .filter(|token| {
            matches!(SmartScope::parse(token), SmartScope::Resource(scope)
                if scope.compartment == Compartment::Patient)
        })
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use ferrohealth_smart::kind::Actor;

    use super::*;

    fn wrong(class: &str, markers: Markers, needed: Marker) -> Outcome {
        Outcome::WrongMarker {
            party: PartyRef::new("ferroehr", class, "p-1"),
            markers,
            needed,
        }
    }

    fn caller(kind: CallerKind) -> Caller {
        Caller::new("login".to_owned(), Some("app".to_owned()), "", None, kind)
    }

    fn acted(kind: CallerKind) -> Caller {
        caller(kind).with_actor(Actor {
            issuer: "https://login.example".to_owned(),
            sub: "agent".to_owned(),
        })
    }

    const REP: Markers = Markers::REPRESENTATIVE;

    #[test]
    fn a_user_login_on_a_plain_person_binds_the_person() {
        let outcome = wrong("PERSON", Markers::default(), Marker::Professional);
        assert!(binds_the_person(&caller(CallerKind::User), &outcome));
        assert!(binds_the_person(&caller(CallerKind::Person), &outcome));
        assert!(!binds_the_person(
            &caller(CallerKind::Practitioner),
            &outcome
        ));
    }

    #[test]
    fn a_representative_row_an_actor_or_another_class_binds_no_person() {
        let user = caller(CallerKind::User);
        assert!(!binds_the_person(
            &user,
            &wrong("PERSON", REP, Marker::Professional)
        ));
        let plain = wrong("PERSON", Markers::default(), Marker::Professional);
        assert!(!binds_the_person(&acted(CallerKind::User), &plain));
        assert!(!binds_the_person(
            &user,
            &wrong("AGENT", Markers::default(), Marker::Professional)
        ));
        assert!(!binds_the_person(
            &user,
            &wrong("PERSON", Markers::default(), Marker::Representative)
        ));
        assert!(!binds_the_person(
            &user,
            &wrong("PERSON", Markers::PROFESSIONAL, Marker::Professional)
        ));
    }

    #[test]
    fn a_user_login_on_a_representative_person_binds_a_representative() {
        let outcome = wrong("PERSON", REP, Marker::Professional);
        assert!(binds_a_representative(&caller(CallerKind::User), &outcome));
        assert!(binds_a_representative(
            &caller(CallerKind::Person),
            &outcome
        ));
        assert!(!binds_a_representative(&acted(CallerKind::User), &outcome));
        assert!(!binds_a_representative(
            &caller(CallerKind::Patient),
            &outcome
        ));
        assert!(!binds_a_representative(
            &caller(CallerKind::User),
            &wrong("AGENT", REP, Marker::Professional)
        ));
        assert!(!binds_a_representative(
            &caller(CallerKind::User),
            &wrong("PERSON", REP, Marker::Representative)
        ));
        for markers in [Markers::default(), Markers::BOTH] {
            assert!(
                !binds_a_representative(
                    &caller(CallerKind::User),
                    &wrong("PERSON", markers, Marker::Professional)
                ),
                "{markers:?}"
            );
        }
    }

    /// The person themself and a representative hold the `patient/` scopes of
    /// their grants and no other; a professional holds every one.
    #[test]
    fn a_record_person_holds_the_patient_scopes_alone() {
        let granted = || {
            vec![
                "user/aql-*.s __ferroehr.platform".to_owned(),
                "patient/composition-*.r".to_owned(),
                "system/aql-*.s".to_owned(),
                "user/template-*.cruds patient/aql-*.s".to_owned(),
            ]
        };
        for markers in [Markers::default(), REP] {
            let bound =
                caller(CallerKind::User).with_party(wrong("PERSON", markers, Marker::Professional));
            assert_eq!(
                scopes(&bound, granted()),
                ["patient/composition-*.r", "patient/aql-*.s"],
                "{markers:?}"
            );
        }
        assert_eq!(scopes(&caller(CallerKind::User), granted()), granted());
    }

    #[test]
    fn a_related_person_the_binding_refuses_binds_neither() {
        let related = caller(CallerKind::RelatedPerson);
        let needs_rep = wrong("PERSON", Markers::default(), Marker::Representative);
        assert!(!binds_a_representative(&related, &needs_rep));
        assert!(!binds_the_person(&related, &needs_rep));
    }

    #[test]
    fn the_patients_own_token_on_a_plain_person_binds_the_person() {
        let own = Caller::new(
            "eva".to_owned(),
            Some("app".to_owned()),
            "patient/composition-*.r",
            Some("p-1".to_owned()),
            CallerKind::Patient,
        )
        .with_claims(
            [("fhirUser".to_owned(), serde_json::json!("Patient/p-1"))]
                .into_iter()
                .collect(),
        );
        let outcome = wrong("PERSON", Markers::default(), Marker::Professional);
        assert!(binds_the_person(&own, &outcome));
        let representing = wrong("PERSON", REP, Marker::Professional);
        assert!(
            binds_the_person(&own, &representing),
            "who represents somebody"
        );
        assert!(!binds_a_representative(&own, &representing));
        assert!(!binds_the_person(
            &own,
            &wrong("PERSON", Markers::PROFESSIONAL, Marker::Professional)
        ));
        assert!(
            !binds_the_person(&caller(CallerKind::Patient), &outcome),
            "a patient token that is not the patient's own"
        );
    }

    #[test]
    fn the_person_probe_keeps_the_login_and_drops_the_patient_reading() {
        let caller = Caller::new(
            "eva-login".to_owned(),
            Some("app".to_owned()),
            "patient/composition-*.r",
            Some("p-1".to_owned()),
            CallerKind::Patient,
        )
        .with_issuer("https://smart.example".to_owned());
        let probe = as_person(&caller);
        assert_eq!(probe.kind(), &CallerKind::User);
        assert!(!probe.is_the_person());
        assert_eq!(probe.issuer(), Some("https://smart.example"));
        assert_eq!(probe.subject(), "eva-login");
        assert_eq!(probe.client_id(), Some("app"));
    }
}
