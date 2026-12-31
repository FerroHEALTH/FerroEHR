// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The checks on what a system caller commits: only a client whose `ACTOR`
//! performs a `ROLE` granting `commit_composition` commits into an EHR, and
//! each COMPOSITION names a facility of that grant and is either a device act
//! of a `device` grant, a relayed person act of a `relay` grant or what a
//! natural person inserted under a `person` grant. Which
//! templates any caller may commit is a rule of the controller's
//! `ACCESS_POLICY`, which the access evaluator applies to the committed
//! version ([`crate::versioning::restriction`]).
//!
//! The grants are read from the policy parties per request through
//! [`Capabilities::current`], by the codes of the draft access terminology
//! (`crate::party_binding::grants::operation`).
//! EHDS Art. 13(4) (`docs/law/eu/ehds/text.html`) asks the record to
//! "identify the health professional and healthcare provider that carried out
//! such registration or update", so the server checks the facility and never
//! fills it, but for what a natural person or their representative inserts,
//! which no provider registered (EHDS Art. 5). RM `COMPOSITION.composer` is "The person primarily responsible
//! for the content of the Composition" (`org.openehr.rm.composition.composition.adoc`);
//! `EVENT_CONTEXT.health_care_facility` names the facility of the event, and
//! `FEEDER_AUDIT_DETAILS.location` the "particular site/facility within an
//! organisation which handled the item" for a COMPOSITION with no context
//! (`org.openehr.rm.common.feeder_audit_details.adoc`). Naming the device in
//! `composer` for a registration no professional made, and what a system
//! caller may do, are our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the canonical COMPOSITION body and \
              the grant credentials a system commit is judged against"
)]

use crate::versioning::body::Body;
use crate::versioning::content_facts::{ContentFacts, Identifier, names_person};
use std::collections::BTreeSet;
use std::sync::Arc;

use sqlx::PgConnection;

use crate::error::{ServiceError, Violation};
use crate::ids::{EhrId, VoId};
use crate::party_binding::grants::capabilities::{Capabilities, Credentials, Grant};
use crate::party_binding::grants::operation::{
    DEVICE, DEVICE_IDENTIFIER_ISSUER, ORIGIN, Operation, PERSON, PROFESSIONAL_IDENTIFIER_ISSUER,
    RELAY,
};
use crate::versioning::change::Preceding;
use crate::versioning::notice::Notice;
use crate::versioning::{Kind, person};

mod facility;

use facility::{admit_facility, covered};

/// The capabilities of the request's system caller for a commit of `kind`,
/// when the commit is a COMPOSITION's; `None` for a commit no system caller
/// makes, one of a demographic kind, or a granted client's commit of another
/// EHR kind.
///
/// # Errors
/// [`ServiceError::Forbidden`] (`403`) for a system caller holding no
/// `commit_composition` grant.
fn composing_grants(kind: Kind) -> Result<Option<Arc<Capabilities>>, ServiceError> {
    let Some(identity) = crate::versioning::committer::current_committer() else {
        return Ok(None);
    };
    if !identity.system || kind.is_demographic() {
        return Ok(None);
    }
    let capabilities = Capabilities::current();
    if !capabilities.holds(Operation::CommitComposition) {
        return Err(ServiceError::not_permitted(
            "a system caller commits into an EHR only under a commit_composition grant: a \
             CAPABILITY of a ROLE its client's ACTOR performs, coding \
             openehr_access::commit_composition",
        ));
    }
    Ok((kind == Kind::Composition).then_some(capabilities))
}

/// Admits the content of a create or a modify of `kind` by the request's
/// system caller, with what its answer tells of it; any other caller passes.
/// `replaced` is the object and the version a modify follows, which a person's act
/// is judged against ([`person::refuse_altering_through_a_system`]).
///
/// # Errors
/// [`ServiceError::Forbidden`] (`403`) for a caller without a grant, a
/// person act under no `relay` grant and a device act under no `device`
/// grant;
/// [`ServiceError::Unprocessable`] (`422`) for an organisation composer, a
/// person act naming no professional by an identifier, and a COMPOSITION
/// naming no facility of an admitting grant; the refusals of the two rules of
/// [`person`] on what a system commits, and the storage error of their reads.
pub(super) async fn admit_content(
    tx: &mut PgConnection,
    (kind, ehr_id): (Kind, Option<EhrId>),
    body: &Body,
    replaced: Option<(VoId, &Preceding)>,
) -> Result<Option<Notice>, ServiceError> {
    let Some(capabilities) = composing_grants(kind)? else {
        return Ok(None);
    };
    let grants: Vec<Credentials<'_>> = capabilities
        .of(Operation::CommitComposition)
        .map(Grant::credentials)
        .collect();
    let facts = body.content_facts();
    let judged = judge(&grants, &facts)?;
    if facts.composer_type == Some("PARTY_SELF")
        && let Some(named) = facts.composer_ref
    {
        person::refuse_another_as_the_subject(tx, ehr_id, named).await?;
    }
    match (judged, replaced) {
        (Judged::Inserted, Some((vo_id, preceding))) => {
            person::refuse_altering_through_a_system(tx, vo_id, preceding).await?;
            Ok(None)
        }
        (judged, _) => Ok(judged.notice()),
    }
}

/// What a `commit_composition` grant admits.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Judged {
    /// What a natural person or their representative inserted (EHDS Art. 5).
    Inserted,
    /// A professional's or a device's act, with what the answer tells of it.
    Registered(Option<Notice>),
}

impl Judged {
    /// What the answer tells of it.
    fn notice(self) -> Option<Notice> {
        match self {
            Self::Inserted => None,
            Self::Registered(notice) => notice,
        }
    }
}

/// Judges `canonical` against the `commit_composition` grants `grants`.
fn judge(grants: &[Credentials<'_>], facts: &ContentFacts<'_>) -> Result<Judged, ServiceError> {
    if facts.composer_ref_type == Some("ORGANISATION") {
        return Err(ServiceError::content_invalid(
            Violation::new(
                "names an organisation, and the composer is the person primarily responsible \
                 for the content; a performing organisation goes into \
                 feeder_audit.originating_system_audit.provider or a participation",
            )
            .with_path("COMPOSITION.composer"),
        ));
    }
    let devices: Vec<Credentials<'_>> = grants
        .iter()
        .copied()
        .filter(|grant| device_act(*grant, facts))
        .collect();
    if devices.is_empty() {
        if inserted_by_a_person(facts) {
            return judge_inserted(grants, facts);
        }
        return judge_relayed(grants, facts).map(Judged::Registered);
    }
    let devices = of_origin(&devices, DEVICE);
    if devices.is_empty() {
        return Err(ServiceError::not_permitted(
            "a device act is committed only under a commit_composition grant whose origin is \
             device",
        ));
    }
    admit_facility(&devices, facts).map(|()| Judged::Registered(None))
}

/// Whether the patient (`PARTY_SELF`) or somebody related to them
/// (`PARTY_RELATED`) composed what `facts` are of.
fn inserted_by_a_person(facts: &ContentFacts<'_>) -> bool {
    matches!(facts.composer_type, Some("PARTY_SELF" | "PARTY_RELATED"))
}

/// Judges what a natural person or their representative composed against the
/// `commit_composition` grants `grants`.
///
/// A `person` grant admits it. It needs no facility, and one it names is one of
/// the grant. A `relay` grant admits it where a performer is a professional.
fn judge_inserted(
    grants: &[Credentials<'_>],
    facts: &ContentFacts<'_>,
) -> Result<Judged, ServiceError> {
    let persons = of_origin(grants, PERSON);
    let judged = if persons.is_empty() {
        Err(ServiceError::not_permitted(
            "a COMPOSITION whose composer is a PARTY_SELF or a PARTY_RELATED is what the patient \
             or a representative inserted (EHDS Art. 5), which a system client commits only under \
             a commit_composition grant whose origin is person",
        ))
    } else if facts.has_facility {
        admit_facility(&persons, facts)
    } else {
        Ok(())
    };
    match judged {
        Ok(()) => Ok(Judged::Inserted),
        Err(refused) if facts.performer_identifiers.is_empty() => Err(refused),
        Err(refused) => judge_relayed(grants, facts)
            .map(Judged::Registered)
            .or(Err(refused)),
    }
}

/// Judges a person's act against the `commit_composition` grants `grants`.
///
/// A professional is named by an identifier of an issuer the grant lists as a
/// `professional_identifier_issuer`, and never by one of the type `device`,
/// `Patient` or `RelatedPerson`. A grant without a list admits any identifier with
/// an issuer. The act carries a notice of its own where only the type `Patient` or
/// `RelatedPerson` stands in the professional's place. The act carries a
/// notice where nobody judged whether it names a professional: under a grant
/// without a list, and where the issuer numbers devices too and the identifier has no type.
fn judge_relayed(
    grants: &[Credentials<'_>],
    facts: &ContentFacts<'_>,
) -> Result<Option<Notice>, ServiceError> {
    let relays = of_origin(grants, RELAY);
    if relays.is_empty() {
        return Err(ServiceError::not_permitted(
            "a COMPOSITION that is no device act records a person's act, which a system client \
             commits only under a commit_composition grant whose origin is relay; a local \
             person who acted commits under a token of their own",
        ));
    }
    let acting = acting(facts);
    let people: Vec<(&str, bool)> = acting
        .iter()
        .filter(|identifier| !names_device(identifier) && !names_person(identifier))
        .filter_map(|identifier| Some((issuer_of(identifier)?, is_typed(identifier))))
        .collect();
    let persons: Vec<&str> = acting
        .iter()
        .filter(|identifier| names_person(identifier))
        .filter_map(issuer_of)
        .collect();
    let is_issued = acting.iter().any(|identifier| identifier.issuer.is_some());
    let (naming, rest): (Vec<_>, Vec<_>) = relays
        .into_iter()
        .partition(|grant| people.iter().any(|(issuer, _)| lists(*grant, issuer)));
    // TODO(#8816): in 6.0.0 a grant without a list names nobody and a person's identifier
    // stands for no professional, so `standing` goes.
    let standing: Vec<Credentials<'_>> = rest
        .into_iter()
        .filter(|grant| {
            let is_unlisted = grant.texts(PROFESSIONAL_IDENTIFIER_ISSUER).is_empty();
            (is_unlisted && is_issued) || persons.iter().any(|issuer| lists(*grant, issuer))
        })
        .collect();
    if naming.is_empty() && standing.is_empty() {
        return Err(names_nobody(&acting));
    }
    if standing.is_empty() || covered(&naming, facts).is_some() {
        admit_facility(&naming, facts)?;
        let numbers_devices = |issuer: &str| {
            grants
                .iter()
                .any(|grant| grant.texts(DEVICE_IDENTIFIER_ISSUER).contains(&issuer))
        };
        let is_judged = people.iter().any(|(issuer, typed)| {
            (*typed || !numbers_devices(issuer)) && naming.iter().any(|grant| lists(*grant, issuer))
        });
        return Ok((!is_judged).then_some(Notice::ProfessionalNotJudged { counted: true }));
    }
    admit_facility(&standing, facts)?;
    // A grant with a list stands here by a person's identifier alone.
    let are_listing = standing
        .iter()
        .all(|grant| !grant.texts(PROFESSIONAL_IDENTIFIER_ISSUER).is_empty());
    Ok(Some(
        if !persons.is_empty() && (people.is_empty() || are_listing) {
            Notice::PersonNamedAsProfessional { counted: true }
        } else {
            Notice::ProfessionalNotJudged { counted: true }
        },
    ))
}

/// Whether `grant` lists `issuer` as a `professional_identifier_issuer`.
fn lists(grant: Credentials<'_>, issuer: &str) -> bool {
    grant
        .texts(PROFESSIONAL_IDENTIFIER_ISSUER)
        .contains(&issuer)
}

/// Whether `identifier` says that it is a device's: it has the type `device`.
fn names_device(identifier: &Identifier<'_>) -> bool {
    identifier.kind == Some(DEVICE)
}

/// Whether `identifier` says what it identifies.
fn is_typed(identifier: &Identifier<'_>) -> bool {
    identifier.kind.is_some_and(|kind| !kind.trim().is_empty())
}

/// The issuer of `identifier`, unless it is blank.
fn issuer_of<'a>(identifier: &Identifier<'a>) -> Option<&'a str> {
    identifier.issuer.filter(|issuer| !issuer.trim().is_empty())
}

/// How many issuers a refusal repeats.
const ISSUERS_TOLD: usize = 3;

/// How many characters of an issuer a refusal repeats.
const ISSUER_CHARS: usize = 100;

/// The refusal of a relayed person act whose composer and performers carry the
/// identifiers `acting` and name no professional, with why each does not count.
fn names_nobody(acting: &[Identifier<'_>]) -> ServiceError {
    let mut detail = "a relayed person act names the professional by an identifier with its \
                      issuer, in the composer or in the performer of a participation (EHDS \
                      Art. 13(4))"
        .to_owned();
    if acting.iter().any(names_device) {
        detail.push_str("; an identifier of the type device names a system");
    }
    if acting.iter().any(names_person) {
        detail
            .push_str("; an identifier of the type Patient or RelatedPerson names no professional");
    }
    let is_another =
        |identifier: &&Identifier<'_>| !names_device(identifier) && !names_person(identifier);
    let mut people = acting.iter().filter(is_another);
    if people.any(|identifier| issuer_of(identifier).is_none()) {
        detail.push_str("; an identifier without an issuer names nobody");
    }
    let unlisted: BTreeSet<&str> = acting
        .iter()
        .filter(is_another)
        .filter_map(issuer_of)
        .collect();
    if !unlisted.is_empty() {
        let told: Vec<String> = unlisted
            .iter()
            .take(ISSUERS_TOLD)
            .map(|issuer| issuer.chars().take(ISSUER_CHARS).collect())
            .collect();
        detail.push_str("; no relay grant of the client lists the issuer ");
        detail.push_str(&told.join(", "));
        if unlisted.len() > ISSUERS_TOLD {
            detail.push_str(" or another it names");
        }
        detail.push_str(" as a professional_identifier_issuer");
    }
    ServiceError::content_invalid(Violation::new(detail).with_path("COMPOSITION.composer"))
}

/// The identifiers by which `facts` names who acted: those of its composer and of
/// the performers of its context's participations, where each is a
/// `PARTY_IDENTIFIED`.
fn acting<'a>(facts: &ContentFacts<'a>) -> Vec<Identifier<'a>> {
    let composer = (facts.composer_type == Some("PARTY_IDENTIFIED"))
        .then_some(&facts.composer_identifiers)
        .into_iter()
        .flatten();
    composer
        .chain(&facts.performer_identifiers)
        .copied()
        .collect()
}

/// The grants of `grants` whose `origin` elements code `origin`.
fn of_origin<'a>(grants: &[Credentials<'a>], origin: &str) -> Vec<Credentials<'a>> {
    grants
        .iter()
        .copied()
        .filter(|grant| grant.words(ORIGIN).contains(&origin))
        .collect()
}

/// Admits a logical deletion of `vo_id`, of `kind`, by the request's system
/// caller; any other caller passes. A client whose grants have the origin
/// `person` alone deletes only what a person inserted; a deletion does not say who
/// asked for it, so a client that also relays or registers deletes any.
///
/// # Errors
/// [`ServiceError::Forbidden`] (`403`) for a caller without a grant, and the
/// refusal of [`person::refuse_altering_through_a_system`].
pub(super) async fn admit_delete(
    tx: &mut PgConnection,
    kind: Kind,
    vo_id: VoId,
    preceding: &Preceding,
) -> Result<(), ServiceError> {
    let Some(capabilities) = composing_grants(kind)? else {
        return Ok(());
    };
    let is_for_persons_alone = capabilities
        .of(Operation::CommitComposition)
        .flat_map(|grant| grant.credentials().words(ORIGIN))
        .all(|origin| origin == PERSON);
    if is_for_persons_alone {
        person::refuse_altering_through_a_system(tx, vo_id, preceding).await?;
    }
    Ok(())
}

/// Whether `canonical`'s composer is a `PARTY_IDENTIFIED` whose identifier of
/// an issuer `grant` lists as a `device_identifier_issuer` is the
/// `feeder_audit.originating_system_audit.system_id`: a device's registration.
fn device_act(grant: Credentials<'_>, facts: &ContentFacts<'_>) -> bool {
    if facts.composer_type != Some("PARTY_IDENTIFIED") {
        return false;
    }
    let Some(system) = facts.feeder_system_id else {
        return false;
    };
    let issuers = grant.texts(DEVICE_IDENTIFIER_ISSUER);
    facts.composer_identifiers.iter().any(|named| {
        named.id == system && named.issuer.is_some_and(|issuer| issuers.contains(&issuer))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// The rules over a canonical COMPOSITION, as a CONTRIBUTION member
    /// carries one.
    fn admit_facility(
        admitting: &[Credentials<'_>],
        canonical: &Value,
    ) -> Result<(), ServiceError> {
        super::admit_facility(admitting, &ContentFacts::of_canonical(canonical))
    }

    fn device_act(grant: Credentials<'_>, canonical: &Value) -> bool {
        super::device_act(grant, &ContentFacts::of_canonical(canonical))
    }

    fn judge(
        grants: &[Credentials<'_>],
        canonical: &Value,
    ) -> Result<Option<Notice>, ServiceError> {
        super::judge(grants, &ContentFacts::of_canonical(canonical)).map(Judged::notice)
    }

    use crate::party_binding::policy_mark::TERMINOLOGY;

    fn coded(code: &str) -> Value {
        json!({ "_type": "DV_CODED_TEXT", "value": code,
                "defining_code": { "terminology_id": { "value": TERMINOLOGY },
                                   "code_string": code } })
    }

    fn element(code: &str, value: &Value) -> Value {
        json!({ "_type": "ELEMENT", "name": coded(code), "value": value })
    }

    fn text(code: &str, value: &str) -> Value {
        element(code, &json!({ "_type": "DV_TEXT", "value": value }))
    }

    fn cluster(code: &str, items: &[Value]) -> Value {
        json!({ "_type": "CLUSTER", "name": coded(code), "items": items })
    }

    /// A `commit_composition` grant of `origins`, writing at ward 7 of one
    /// issuer and any site of another, for the professionals of a third.
    fn grant(origins: &[&str]) -> Grant {
        listing(origins, &["urn:oid:2.999.5"])
    }

    /// [`grant`] listing `professionals`.
    fn listing(origins: &[&str], professionals: &[&str]) -> Grant {
        let mut items = vec![
            element("operation", &coded("commit_composition")),
            cluster(
                "facility",
                &[
                    text("issuer", "urn:oid:2.999.1"),
                    text("identifier", "ward-7"),
                ],
            ),
            cluster(
                "facility",
                &[
                    text("issuer", "urn:oid:2.999.2"),
                    text("identifier_prefix", "site-"),
                ],
            ),
            text("device_identifier_issuer", "urn:oid:2.999.9"),
        ];
        items.extend(
            origins
                .iter()
                .map(|origin| element("origin", &coded(origin))),
        );
        items.extend(
            professionals
                .iter()
                .map(|issuer| text("professional_identifier_issuer", issuer)),
        );
        Grant::new(
            Operation::CommitComposition,
            uuid::Uuid::nil(),
            Some(Arc::new(json!({ "_type": "ITEM_TREE", "items": items }))),
        )
    }

    fn party(issuer: &str, id: &str) -> Value {
        json!({ "_type": "PARTY_IDENTIFIED",
                "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": issuer, "id": id }] })
    }

    #[test]
    fn a_facility_matches_by_id_or_by_prefix_under_its_issuer() {
        let lab = grant(&[RELAY]);
        let lab = [lab.credentials()];
        let with = |facility: Value| json!({ "context": { "health_care_facility": facility } });
        assert!(admit_facility(&lab, &with(party("urn:oid:2.999.1", "ward-7"))).is_ok());
        assert!(admit_facility(&lab, &with(party("urn:oid:2.999.2", "site-3"))).is_ok());
        for refused in [
            party("urn:oid:2.999.1", "ward-8"),
            party("urn:oid:2.999.3", "ward-7"),
            party("urn:oid:2.999.1", "site-3"),
        ] {
            assert!(admit_facility(&lab, &with(refused)).is_err());
        }
    }

    #[test]
    fn a_facility_is_also_an_identifier_element() {
        let identified = Grant::new(
            Operation::CommitComposition,
            uuid::Uuid::nil(),
            Some(Arc::new(json!({ "_type": "ITEM_TREE", "items": [element(
                "facility",
                &json!({ "_type": "DV_IDENTIFIER", "issuer": "urn:oid:2.999.4", "id": "ward-1" })
            )] }))),
        );
        let with = |facility: Value| json!({ "context": { "health_care_facility": facility } });
        let grants = [identified.credentials()];
        assert!(admit_facility(&grants, &with(party("urn:oid:2.999.4", "ward-1"))).is_ok());
        assert!(admit_facility(&grants, &with(party("urn:oid:2.999.4", "ward-10"))).is_err());
    }

    #[test]
    fn a_composition_without_context_names_its_location_in_the_feeder_audit() {
        let lab = grant(&[RELAY]);
        let lab = [lab.credentials()];
        let located = json!({ "feeder_audit": { "originating_system_audit": {
            "system_id": "lab", "location": party("urn:oid:2.999.1", "ward-7") } } });
        assert!(admit_facility(&lab, &located).is_ok());
        let unlocated = json!({ "context": null, "feeder_audit": {
            "originating_system_audit": { "system_id": "lab" } } });
        match admit_facility(&lab, &unlocated) {
            Err(ServiceError::Unprocessable { violation, .. }) => assert_eq!(
                violation.path(),
                Some("COMPOSITION.feeder_audit.originating_system_audit.location")
            ),
            other => panic!("expected 422, got {other:?}"),
        }
    }

    #[test]
    fn a_device_act_names_the_device_in_the_composer_and_the_feeder_audit() {
        let device = grant(&[DEVICE]);
        let act = |system: &str| {
            json!({ "composer": party("urn:oid:2.999.9", "pump-1"),
                    "feeder_audit": { "originating_system_audit": { "system_id": system } } })
        };
        assert!(device_act(device.credentials(), &act("pump-1")));
        assert!(!device_act(device.credentials(), &act("pump-2")));
        let other_issuer = json!({ "composer": party("urn:oid:2.999.1", "pump-1"),
            "feeder_audit": { "originating_system_audit": { "system_id": "pump-1" } } });
        assert!(!device_act(device.credentials(), &other_issuer));
    }

    #[test]
    fn each_origin_admits_only_its_own_acts() {
        let at_ward = json!({ "health_care_facility": party("urn:oid:2.999.1", "ward-7") });
        let device_act = json!({ "composer": party("urn:oid:2.999.9", "pump-1"), "context": at_ward,
            "feeder_audit": { "originating_system_audit": { "system_id": "pump-1" } } });
        let person_act =
            json!({ "composer": party("urn:oid:2.999.5", "hp-1"), "context": at_ward });
        let relay = grant(&[RELAY]);
        let device = grant(&[DEVICE]);
        assert!(judge(&[relay.credentials()], &person_act).is_ok());
        assert!(matches!(
            judge(&[relay.credentials()], &device_act),
            Err(ServiceError::Forbidden(_))
        ));
        assert!(judge(&[device.credentials()], &device_act).is_ok());
        assert!(matches!(
            judge(&[device.credentials()], &person_act),
            Err(ServiceError::Forbidden(_))
        ));
    }

    /// The notice of an act nobody judged.
    const NOT_JUDGED: Option<Notice> = Some(Notice::ProfessionalNotJudged { counted: true });

    /// `composer`'s act at ward 7.
    fn at_ward(composer: &Value) -> Value {
        json!({ "composer": composer,
                "context": { "health_care_facility": party("urn:oid:2.999.1", "ward-7") } })
    }

    /// The text of the `422` `judged` is.
    fn refusal(judged: Result<Option<Notice>, ServiceError>) -> String {
        match judged {
            Err(ServiceError::Unprocessable { violation, .. }) => {
                assert_eq!(violation.path(), Some("COMPOSITION.composer"));
                format!("{violation:?}")
            }
            other => panic!("expected 422, got {other:?}"),
        }
    }

    #[test]
    fn a_professional_is_named_in_the_composer_or_a_participation() {
        let relay = grant(&[RELAY]);
        let relay = [relay.credentials()];
        assert_eq!(
            judge(&relay, &at_ward(&party("urn:oid:2.999.5", "hp-1"))).ok(),
            Some(None)
        );
        let nameless = json!({ "_type": "PARTY_IDENTIFIED", "name": "Lab" });
        let mut performed = at_ward(&nameless);
        performed["context"]["participations"] =
            json!([{ "performer": party("urn:oid:2.999.5", "hp-1") }]);
        assert_eq!(judge(&relay, &performed).ok(), Some(None));
        assert!(!refusal(judge(&relay, &at_ward(&nameless))).contains("; "));
        let own = at_ward(&json!({ "_type": "PARTY_SELF" }));
        assert!(matches!(
            judge(&relay, &own),
            Err(ServiceError::Forbidden(_))
        ));
    }

    /// The text of the refusal says of each identifier why it does not count, and
    /// repeats a bounded part of what was sent.
    #[test]
    fn a_refusal_says_why_each_identifier_does_not_count() {
        let relay = grant(&[RELAY]);
        let said = |identifiers: Value| {
            let composer = json!({ "_type": "PARTY_IDENTIFIED", "identifiers": identifiers });
            refusal(judge(&[relay.credentials()], &at_ward(&composer)))
        };
        let lists = "no relay grant of the client lists the issuer";
        let one = said(json!([{ "issuer": "urn:example:devices", "id": "LAB" }]));
        assert!(
            one.contains(&format!("{lists} urn:example:devices as")),
            "{one}"
        );
        assert!(!one.contains("LAB"), "{one}");
        for unissued in [
            json!([{ "id": "LAB" }]),
            json!([{ "issuer": " ", "id": "LAB" }]),
        ] {
            let said = said(unissued);
            assert!(said.contains("without an issuer names nobody"), "{said}");
            assert!(!said.contains(lists), "{said}");
        }
        let device = said(json!([{ "issuer": "urn:oid:2.999.5", "id": "LAB", "type": "device" }]));
        assert!(
            device.contains("of the type device names a system"),
            "{device}"
        );
        assert!(!device.contains(lists), "{device}");
        let many: Vec<Value> = (0..50)
            .map(|n| json!({ "issuer": format!("{n:02}{}", "x".repeat(5000)), "id": "LAB" }))
            .collect();
        let many = said(json!(many));
        assert!(many.contains("or another it names"), "{many}");
        assert!(many.chars().count() < 1000, "{many}");
    }

    #[test]
    fn a_grant_without_a_list_stores_the_act_with_a_notice() {
        let open = listing(&[RELAY], &[]);
        let act = at_ward(&party("urn:example:devices", "LAB"));
        assert_eq!(judge(&[open.credentials()], &act).ok(), Some(NOT_JUDGED));
        // A grant beside it that lists the issuer judges the act.
        let listed = listing(&[RELAY], &["urn:example:devices"]);
        assert_eq!(
            judge(&[open.credentials(), listed.credentials()], &act).ok(),
            Some(None)
        );
    }

    /// What an old grant stored before the list it stores after: a result or a visit,
    /// with its context, and an allergy or a vaccination kept without one.
    #[test]
    fn a_grant_without_a_list_stores_what_names_no_clinician() {
        let open = listing(&[RELAY], &[]);
        let mut system = party("urn:example:devices", "LAB");
        system["identifiers"][0]["type"] = json!("device");
        let feeder = json!({ "originating_system_audit": { "system_id": "LAB",
            "location": party("urn:oid:2.999.1", "ward-7") } });
        let mut with_context = at_ward(&system);
        with_context["feeder_audit"] = feeder.clone();
        let without_context = json!({ "composer": system, "feeder_audit": feeder });
        for act in [with_context, without_context] {
            assert_eq!(judge(&[open.credentials()], &act).ok(), Some(NOT_JUDGED));
        }
    }

    /// One issuer can number people and devices, as the issuer of a token does.
    #[test]
    fn the_type_tells_a_device_from_a_professional_of_one_issuer() {
        let both = "urn:oid:2.999.9";
        let device = grant(&[DEVICE]);
        let of = |kind: Option<&str>| {
            // The feeder audit names no system, so this is no device act.
            let mut composer = party(both, "one");
            if let Some(kind) = kind {
                composer["identifiers"][0]["type"] = json!(kind);
            }
            at_ward(&composer)
        };
        let listed = listing(&[RELAY], &[both]);
        let open = listing(&[RELAY], &[]);
        let under =
            |relay: &Grant, kind| judge(&[relay.credentials(), device.credentials()], &of(kind));
        assert!(refusal(under(&listed, Some("device"))).contains("names a system"));
        assert_eq!(under(&open, Some("device")).ok(), Some(NOT_JUDGED));
        assert_eq!(under(&listed, Some("practitioner")).ok(), Some(None));
        assert_eq!(under(&open, Some("practitioner")).ok(), Some(NOT_JUDGED));
        // Without a type nothing tells the two apart.
        for unsaid in [None, Some(" ")] {
            assert_eq!(under(&listed, unsaid).ok(), Some(NOT_JUDGED));
        }
    }

    /// Under a grant with a list a document stands by the identifier of a person alone,
    /// whatever else it names, and a performer who is no `PARTY_IDENTIFIED` names nobody.
    #[test]
    fn a_person_named_beside_an_unlisted_issuer_is_told_as_a_person() {
        let listed = grant(&[RELAY]);
        let mut composer = party("urn:oid:2.999.5", "Patient/one");
        composer["identifiers"][0]["type"] = json!("Patient");
        let another = json!({ "_type": "DV_IDENTIFIER", "issuer": "urn:oid:2.999.7", "id": "two" });
        composer["identifiers"]
            .as_array_mut()
            .expect("the identifiers")
            .push(another);
        let mut act = at_ward(&composer);
        act["context"]["participations"] = json!([
            { "performer": { "_type": "PARTY_SELF" } },
            { "performer": { "_type": "PARTY_RELATED", "identifiers": [
                { "_type": "DV_IDENTIFIER", "issuer": "urn:oid:2.999.5", "id": "three" }] } },
        ]);
        let named = Notice::PersonNamedAsProfessional { counted: true };
        assert_eq!(judge(&[listed.credentials()], &act).ok(), Some(Some(named)));
        let open = listing(&[RELAY], &[]);
        assert_eq!(judge(&[open.credentials()], &act).ok(), Some(NOT_JUDGED));
    }

    /// A blank issuer in a grant names nobody.
    #[test]
    fn a_blank_issuer_names_no_professional() {
        let relay = listing(&[RELAY], &["", "urn:oid:2.999.5"]);
        assert!(refusal(judge(&[relay.credentials()], &at_ward(&party("", "LAB")))).contains("; "));
    }
}
