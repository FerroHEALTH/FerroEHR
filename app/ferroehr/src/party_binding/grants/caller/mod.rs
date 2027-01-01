// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The caller facts: what the access evaluator reads about a caller beside
//! its grants, and the care relationships of a subject.
//!
//! A `ROLE` whose `name` is a `DV_CODED_TEXT` of a terminology the
//! jurisdiction names is a role its `performer` holds while the `ROLE` is in
//! force: the role's type is its name (RM demographic
//! `org.openehr.rm.demographic.party.adoc`, `PARTY.type()` with the invariant
//! `type = name`, and `org.openehr.rm.demographic.role.adoc`). The rules of
//! the controller's `ACCESS_POLICY` name callers by such a role
//! (`ACCESS_ACTOR_SCOPE.role`), so the demographic service is the one source
//! of who holds which role. A
//! `PARTY_RELATIONSHIP` whose `name` or `details` carry a code of
//! [`CareRelationship`] is a care relationship
//! (`org.openehr.rm.demographic.party_relationship.adoc`: `source`, `target`,
//! `time_validity`), each a relationship of its own: a professional's
//! `PERSON` is the source of its membership (`member_of`) of a care team
//! (`member`), and a patient's `PERSON` the source of an `under_care_of`
//! relationship to a team or a unit, with the admission as its
//! `time_validity` ([`care_of`]). The care delivery environment, such as a hospital's ADT
//! system, writes them under a `write_care_relationship` grant
//! (BASE Architecture Overview, `master07-security.adoc` §The Problem of
//! Roles: the evaluation of "care deliverer" into identities "must be done in
//! each care delivery environment, not in the EHR").
//!
//! A `PARTY_RELATIONSHIP` of an `ORGANISATION` coded [`CareRelationship::MemberOf`]
//! is its membership of a `GROUP`, such as the providers of a region (RM
//! demographic `org.openehr.rm.demographic.group.adoc`), written under the
//! same grant. A client acting for that `ORGANISATION` acts for the `GROUP`
//! too ([`facts::CallerFacts::provider_groups`]): one level of membership, our own
//! design (#5575).
//!
//! [`store`] writes the facts in each commit's transaction and stamps the
//! parties whose facts changed, and [`crate::party_binding::grants::live`]
//! holds them on each replica beside the grants, so a request reads them with
//! no transaction of its own. Nothing is read by archetype: a role is read by
//! its coded name, every other fact by its code. No openEHR spec gives a role
//! or a relationship an access meaning: our own design (#5621).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the stored canonical party body \
              the caller facts are derived from"
)]

pub mod attestation;
pub(crate) mod bounds;
pub mod care_of;
pub mod care_ref;
pub(crate) mod closed;
pub mod facts;
pub(crate) mod kin;
pub(crate) mod member;
pub mod patient;
pub mod store;
pub mod subject;
pub(crate) mod writer;

use serde_json::Value;

use crate::versioning::tree::Tree;
use uuid::Uuid;

use crate::error::{ServiceError, Violation};
use crate::party_binding::derive::Facts;
use crate::party_binding::grants::derive::{Bound, GrantFacts};
use crate::party_binding::grants::store::Dates;
use crate::party_binding::policy_mark::{REPRESENTS, carries};
use crate::storage::error::StorageError;
use crate::versioning::Kind;
use openehr_rm::draft::access_control::terminology::kinship::Kinship;
use openehr_rm::draft::access_control::terminology::{
    CareRelationship, ForeignCode, ForeignKind, Term,
};
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;

/// What a caller fact is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum FactKind {
    /// The performer holds the role the `ROLE`'s coded name names.
    Role,
    /// The `ORGANISATION` is of the type its coded name names.
    OrganisationType,
    /// The professional is a member of the care team.
    MemberOf,
    /// The patient is in the care of the team or unit.
    UnderCareOf,
    /// The person is kin to another person.
    RelatedTo,
}

impl FactKind {
    /// Every kind, in contract order.
    const ALL: [Self; 5] = [
        Self::Role,
        Self::OrganisationType,
        Self::MemberOf,
        Self::UnderCareOf,
        Self::RelatedTo,
    ];

    /// The care relationship term the kind is read by; `None` for a role or
    /// an organisation type, which a party's coded name names in the
    /// jurisdiction's terminology.
    pub(crate) fn care(self) -> Option<CareRelationship> {
        match self {
            Self::Role | Self::OrganisationType | Self::RelatedTo => None,
            Self::MemberOf => Some(CareRelationship::MemberOf),
            Self::UnderCareOf => Some(CareRelationship::UnderCareOf),
        }
    }

    /// The kind as the side table stores it: `role` for a role,
    /// `organisation_type` for an organisation type, and the code a care
    /// relationship is read by.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Role => "role",
            Self::OrganisationType => "organisation_type",
            Self::MemberOf | Self::UnderCareOf => self.care().map_or("", |care| care.code()),
            Self::RelatedTo => Kinship::RelatedTo.code(),
        }
    }

    /// The kind stored as `code`, `None` for another code.
    pub(crate) fn of(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.code() == code)
    }
}

impl From<CareRelationship> for FactKind {
    fn from(term: CareRelationship) -> Self {
        match term {
            CareRelationship::MemberOf => Self::MemberOf,
            CareRelationship::UnderCareOf => Self::UnderCareOf,
        }
    }
}

/// What one fact names: the `CODE_PHRASE` of a role, the container a
/// membership targets, or what a care relationship states.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum FactValue {
    /// A role code of the terminology the jurisdiction names.
    Code(ForeignCode),
    /// The care team `GROUP` or the organisational unit of a membership.
    Team(Uuid),
    /// The carer, its role and the provider of a care relationship.
    Care(care_of::CareFact),
    /// The other person and the kinship of a `related_to` relationship.
    Kin(kin::KinFact),
}

/// One caller fact a body holds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CallerFact {
    /// The relationship's position; `0` for a role.
    pub(crate) ordinal: i32,
    /// What the fact is.
    pub(crate) kind: FactKind,
    /// What it names.
    pub(crate) value: FactValue,
    /// The relationship's `time_validity`; `None` for a role, which holds
    /// while its `ROLE` does.
    pub(crate) validity: Option<Value>,
    /// Always [`Bound::Open`]: no fact has a credentials bound.
    pub(crate) not_before: Bound,
    /// Always [`Bound::Open`].
    pub(crate) not_after: Bound,
    /// The party the fact is about when it is not the party its head names:
    /// each end of a `related_to` relationship; `None` for every other fact.
    pub(crate) about: Option<Uuid>,
}

/// Pushes onto `facts` the fact of `kind` the coded `name` of `body` names.
///
/// For a `ROLE` it is the role its performer holds, for an `ORGANISATION` its
/// own type, when that `name` is a `DV_CODED_TEXT` of a terminology the
/// jurisdiction names (RM demographic `PARTY.type()`, invariant
/// `type = name`). A party named in text, or by a code of
/// [`crate::party_binding::policy_mark::TERMINOLOGY`], names none, and a care
/// relationship kind names nothing here.
pub(crate) fn coded_name<'a, T: Tree<'a>>(body: T, kind: FactKind, facts: &mut GrantFacts) {
    let (class, foreign) = match kind {
        FactKind::Role => ("ROLE", ForeignKind::Role),
        FactKind::OrganisationType => ("ORGANISATION", ForeignKind::OrganisationType),
        FactKind::MemberOf | FactKind::UnderCareOf | FactKind::RelatedTo => return,
    };
    let Some(name) = body
        .get("name")
        .filter(|name| name.get_text("_type").as_deref() == Some("DV_CODED_TEXT"))
    else {
        return;
    };
    let coded: DvCodedText = match openehr_its::json::from_canonical_value(&name.to_value()) {
        Ok(coded) => coded,
        Err(error) => {
            facts.unread.push(format!(
                "{class}.name: the DV_CODED_TEXT does not read: {error}"
            ));
            return;
        }
    };
    // NOTE: our own design (#5621, #5691), a rule names a role or an organisation type only in
    // a jurisdiction's terminology, so a name coded in the access terminology names none.
    if let Ok(code) = ForeignCode::read(foreign, &coded) {
        facts.facts.push(CallerFact {
            ordinal: 0,
            kind,
            value: FactValue::Code(code),
            validity: None,
            not_before: Bound::Open,
            not_after: Bound::Open,
            about: None,
        });
    }
}

/// Pushes onto `facts` what `body`, of `kind`, holds of the care
/// relationships, and why one cannot be read: a `PARTY_RELATIONSHIP` of its
/// own is a care relationship ([`care_of`]), a membership ([`member`]) or a
/// kinship ([`kin`]), and a party holds none of them in its `relationships`
/// ([`stored_alone`]).
pub(crate) fn relationships<'a, T: Tree<'a>>(kind: Kind, body: T, facts: &mut GrantFacts) {
    if kind == Kind::PartyRelationship {
        if kin::is_kinship(body) {
            kin::read(body, facts);
            return;
        }
        match care_kind(body) {
            Some(CareRelationship::UnderCareOf) => care_of::read(body, facts),
            Some(CareRelationship::MemberOf) => member::read(body, facts),
            None => {}
        }
        return;
    }
    let held = body.get("relationships");
    for (ordinal, relationship) in held.into_iter().flat_map(Tree::items).enumerate() {
        // NOTE: a representation's refusal is the party facts' own (`derive::Facts::of`).
        if let Some(code) = stored_alone(relationship).filter(|code| *code != REPRESENTS) {
            facts.unread.push(held_alone(ordinal, code));
        }
    }
}

/// The code of `relationship`, held in a party's `relationships`, when the
/// store keeps it as a `PARTY_RELATIONSHIP` of its own: a care relationship
/// (`under_care_of`), a membership (`member_of`), a representation
/// (`represents`) or a kinship (`related_to`), the single relationship being
/// the stored unit (draft access control package, The Relationship Store).
pub(crate) fn stored_alone<'a, T: Tree<'a>>(relationship: T) -> Option<&'static str> {
    let terminology = crate::party_binding::policy_mark::TERMINOLOGY;
    if kin::is_kinship(relationship) {
        Some(Kinship::RelatedTo.code())
    } else if let Some(care) = care_kind(relationship) {
        Some(care.code())
    } else if carries(relationship, terminology, REPRESENTS) {
        Some(REPRESENTS)
    } else {
        None
    }
}

/// Why the relationship at `ordinal` of a party version, coded `code`, is
/// refused there: the store keeps it as a `PARTY_RELATIONSHIP` of its own,
/// which a party update takes out ([`stored_alone`]) and a CONTRIBUTION
/// member does not.
pub(crate) fn held_alone(ordinal: usize, code: &str) -> String {
    format!(
        "relationships[{ordinal}]: a {code} relationship is a PARTY_RELATIONSHIP of its own: a \
         party update stores it so, and a CONTRIBUTION commits it as a member of its own, as {} \
         does",
        care_of::RESOURCE
    )
}

/// The care relationship code `relationship` carries in its `name` or its
/// `details`, the first of [`CareRelationship`] in contract order.
fn care_kind<'a, T: Tree<'a>>(relationship: T) -> Option<CareRelationship> {
    CareRelationship::ALL
        .iter()
        .copied()
        .find(|term| carries(relationship, term.terminology(), term.code()))
}

/// Whether the stored `PERSON` bodies `before` and `after`, two versions of
/// one party, differ only in their care relationships: each with its `uid`
/// and every relationship carrying a [`CareRelationship`] code taken out is
/// the same tree.
///
/// A `PERSON` version holds none of them ([`stored_alone`]), so a party
/// update that carries a care writer's memberships stores them on their own
/// and commits a version equal to the one before. The party protection leaves
/// such a version to [`writer::check_care`], so a caller holding a
/// `write_care_relationship` grant rosters a provisioned professional and
/// changes nothing else (#5617). Our own design.
///
/// # Errors
/// [`StorageError::BodyDecode`] when a stored body is no JSON.
pub(crate) fn only_care_differs(before: &str, after: &str) -> Result<bool, StorageError> {
    let without_care = |body: &str| -> Result<Value, StorageError> {
        let mut value: Value = serde_json::from_str(body).map_err(StorageError::body_decode)?;
        if let Some(object) = value.as_object_mut() {
            object.remove("uid");
            if let Some(Value::Array(relationships)) = object.get_mut("relationships") {
                relationships.retain(|relationship| care_kind(relationship).is_none());
                if relationships.is_empty() {
                    object.remove("relationships");
                }
            }
        }
        Ok(value)
    };
    Ok(without_care(before)? == without_care(after)?)
}

/// Refuses the committed body `facts` when a caller fact it carries cannot be
/// read: a `ROLE` name that is a `DV_CODED_TEXT` that does not read, and a
/// care relationship that is not a `PERSON`'s or names no target of this
/// store.
///
/// # Errors
/// [`ServiceError::Unprocessable`] (`422`) naming the first such fact.
pub(crate) fn check_content(facts: Option<&Facts>) -> Result<(), ServiceError> {
    match facts.and_then(|facts| facts.grants.unread.first()) {
        Some(unread) => Err(ServiceError::content_invalid(Violation::new(format!(
            "a caller fact cannot be read: {unread}"
        )))),
        None => Ok(()),
    }
}

/// Whether `relationship` carries a code of [`CareRelationship`] in its
/// `name` or its `details`: a care relationship, which SCIM never changes.
pub(crate) fn is_care<'a, T: Tree<'a>>(relationship: T) -> bool {
    care_kind(relationship).is_some()
}

/// One membership of a care team or unit: the team or unit it targets and
/// the dates its `time_validity` holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct CareTeam {
    team: Uuid,
    dates: Dates,
}

impl CareTeam {
    /// The relationship to `team` over `dates`.
    pub(crate) fn new(team: Uuid, dates: Dates) -> Self {
        Self { team, dates }
    }

    /// The relationship to `team` from the date `from` until the first date
    /// it no longer holds, `until`, each `None` when unbounded.
    #[must_use]
    pub fn spanning(
        team: Uuid,
        from: Option<jiff::civil::Date>,
        until: Option<jiff::civil::Date>,
    ) -> Self {
        Self::new(
            team,
            Dates {
                lower: from,
                upper: until,
            },
        )
    }

    /// The container of the care team `GROUP` or the organisational unit.
    #[must_use]
    pub fn team(&self) -> Uuid {
        self.team
    }

    /// The first date it holds; `None` when unbounded.
    #[must_use]
    pub fn from(&self) -> Option<jiff::civil::Date> {
        self.dates.lower
    }

    /// The first date it no longer holds, such as the day after a
    /// discharge; `None` when unbounded.
    #[must_use]
    pub fn until(&self) -> Option<jiff::civil::Date> {
        self.dates.upper
    }

    /// Whether it holds on `day`.
    #[must_use]
    pub fn holds_on(&self, day: jiff::civil::Date) -> bool {
        self.dates.holds(day)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::writer::{care_changes, same_subjects};
    use super::*;
    use crate::party_binding::policy_mark::TERMINOLOGY;

    fn coded(terminology: &str, code: &str) -> Value {
        json!({"_type": "DV_CODED_TEXT", "value": code,
               "defining_code": {"_type": "CODE_PHRASE",
                                 "terminology_id": {"_type": "TERMINOLOGY_ID", "value": terminology},
                                 "code_string": code}})
    }

    fn element(name: &Value, value: &Value) -> Value {
        json!({"_type": "ELEMENT", "archetype_node_id": "at1", "name": name, "value": value})
    }

    fn code(terminology: &str, code: &str) -> ForeignCode {
        ForeignCode {
            terminology: terminology.to_owned(),
            code: code.to_owned(),
        }
    }

    const TEAM: &str = "0190a1bc-3a1e-72e4-b7c5-f78a24c01308";

    /// A professional's membership of a care team.
    const MEMBER: (&str, &str) = (TERMINOLOGY, "member_of");
    /// A representation.
    const REPRESENTS: (&str, &str) = (TERMINOLOGY, "represents");

    fn relationship((terminology, code): (&str, &str), target: &str) -> Value {
        json!({"_type": "PARTY_RELATIONSHIP",
               "archetype_node_id": "org.example::openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.ward.v4",
               "name": {"_type": "DV_TEXT", "value": "ward"},
               "details": {"_type": "ITEM_TREE", "archetype_node_id": "at2",
                           "items": [element(&json!({"_type": "DV_TEXT", "value": "kind"}),
                                             &coded(terminology, code))]},
               "time_validity": {"_type": "DV_INTERVAL",
                                 "lower": {"_type": "DV_DATE", "value": "2026-11-03"},
                                 "lower_unbounded": false, "upper_unbounded": true},
               "target": {"id": {"_type": "HIER_OBJECT_ID", "value": target}}})
    }

    /// A member's `PERSON` container.
    const SOURCE: &str = "0190a1bc-3a1e-72e4-b7c5-f78a24c01301";

    /// `relationship` as a `PARTY_RELATIONSHIP` of its own, whose source is
    /// the `source_type` [`SOURCE`].
    fn standalone(code: (&str, &str), source_type: &str, target: &str) -> Value {
        let mut body = relationship(code, target);
        body["source"] = json!({"id": {"_type": "HIER_OBJECT_ID", "value": SOURCE},
                                "namespace": "demographic", "type": source_type});
        body
    }

    #[test]
    fn a_role_is_read_from_the_coded_name_of_a_role() {
        let role = |name: Value| {
            json!({"_type": "ROLE",
                   "archetype_node_id": "org.example::openEHR-DEMOGRAPHIC-ROLE.nurse.v2",
                   "name": name,
                   "capabilities": [{"_type": "CAPABILITY", "credentials": {"items": [
                       element(&json!({"_type": "DV_TEXT", "value": "operation"}),
                               &coded(TERMINOLOGY, "access_demographic"))]}}]})
        };
        let facts = GrantFacts::of(Kind::Role, &role(coded("urn:example:roles", "NURSE")));
        let read: Vec<(i32, FactKind, FactValue)> = facts
            .facts
            .iter()
            .map(|fact| (fact.ordinal, fact.kind, fact.value.clone()))
            .collect();
        assert_eq!(
            read,
            vec![(
                0,
                FactKind::Role,
                FactValue::Code(code("urn:example:roles", "NURSE"))
            )]
        );
        assert!(
            facts.facts[0].validity.is_none(),
            "a role holds while its ROLE does"
        );
        assert_eq!(facts.unread, Vec::<String>::new());
        let text = GrantFacts::of(
            Kind::Role,
            &role(json!({"_type": "DV_TEXT", "value": "Nurse"})),
        );
        assert_eq!(text.facts, Vec::new(), "a ROLE named in text names no role");
        let operation = GrantFacts::of(Kind::Role, &role(coded(TERMINOLOGY, "NURSE")));
        assert_eq!(
            operation.facts,
            Vec::new(),
            "an operation code names no role"
        );
        assert_eq!(operation.unread, Vec::<String>::new());
    }

    #[test]
    fn an_organisation_type_is_read_from_the_coded_name_of_an_organisation() {
        let organisation = |name: Value| {
            json!({"_type": "ORGANISATION",
                   "archetype_node_id": "openEHR-DEMOGRAPHIC-ORGANISATION.healthcare_provider.v1",
                   "name": name})
        };
        let facts = GrantFacts::of(
            Kind::Organisation,
            &organisation(coded("urn:example:organisation-types", "HOSPITAL")),
        );
        let read: Vec<(FactKind, FactValue)> = facts
            .facts
            .iter()
            .map(|fact| (fact.kind, fact.value.clone()))
            .collect();
        assert_eq!(
            read,
            vec![(
                FactKind::OrganisationType,
                FactValue::Code(code("urn:example:organisation-types", "HOSPITAL"))
            )]
        );
        let text = GrantFacts::of(
            Kind::Organisation,
            &organisation(json!({"_type": "DV_TEXT", "value": "Hospital"})),
        );
        assert_eq!(text.facts, Vec::new(), "a name in text names no type");
        let access = GrantFacts::of(
            Kind::Organisation,
            &organisation(coded(TERMINOLOGY, "HOSPITAL")),
        );
        assert_eq!(access.facts, Vec::new(), "an access code names no type");
    }

    #[test]
    fn a_membership_is_read_by_its_code_in_any_archetype_and_never_inline() {
        let team = Uuid::parse_str(TEAM).expect("a uuid");
        let source = Uuid::parse_str(SOURCE).ok();
        let facts = GrantFacts::of(Kind::PartyRelationship, &standalone(MEMBER, "PERSON", TEAM));
        let read: Vec<(FactKind, FactValue, Option<Uuid>)> = facts
            .facts
            .iter()
            .map(|fact| (fact.kind, fact.value.clone(), fact.about))
            .collect();
        assert_eq!(
            read,
            vec![(FactKind::MemberOf, FactValue::Team(team), source)]
        );
        assert!(facts.facts[0].validity.is_some());
        let body = json!({"_type": "PERSON", "relationships": [
            relationship(MEMBER, TEAM),
            relationship(REPRESENTS, TEAM),
            relationship(MEMBER, "1.2.840.113619")
        ]});
        let inline = GrantFacts::of(Kind::Person, &body);
        assert_eq!(inline.facts, Vec::new(), "a party holds no membership");
        assert_eq!(inline.unread.len(), 2, "{:?}", inline.unread);
        assert!(inline.unread[0].starts_with("relationships[0]"));
        assert!(inline.unread[1].starts_with("relationships[2]"));
    }

    #[test]
    fn a_membership_is_read_by_the_access_code_alone() {
        let body = json!({"_type": "PERSON", "relationships": [
            relationship(("HL7_RoleClass", "MBR"), TEAM),
            relationship(("HL7_RoleClass", "MBR"), "1.2.840.113619"),
            relationship(("HL7_RoleCode", "MBR"), TEAM)
        ]});
        let facts = GrantFacts::of(Kind::Person, &body);
        assert_eq!(facts.facts, Vec::new());
        assert_eq!(facts.unread, Vec::<String>::new());
        let alone = GrantFacts::of(
            Kind::PartyRelationship,
            &standalone(("HL7_RoleClass", "MBR"), "PERSON", TEAM),
        );
        assert_eq!(alone.facts, Vec::new());
        assert_eq!(alone.unread, Vec::<String>::new());
    }

    #[test]
    fn an_organisations_member_of_is_its_membership_of_a_group() {
        let group = Uuid::parse_str(TEAM).expect("a uuid");
        let facts = GrantFacts::of(
            Kind::PartyRelationship,
            &standalone(MEMBER, "ORGANISATION", TEAM),
        );
        let read: Vec<(FactKind, FactValue)> = facts
            .facts
            .iter()
            .map(|fact| (fact.kind, fact.value.clone()))
            .collect();
        assert_eq!(read, vec![(FactKind::MemberOf, FactValue::Team(group))]);
        let unknown = GrantFacts::of(
            Kind::PartyRelationship,
            &standalone(MEMBER, "ORGANISATION", "1.2.840.113619"),
        );
        assert_eq!(unknown.facts, Vec::new());
        assert_eq!(unknown.unread.len(), 1, "{:?}", unknown.unread);
    }

    #[test]
    fn care_compares_what_relationships_say_never_their_order_or_other_facts() {
        let facts = |relationships: Vec<Value>| -> Vec<CallerFact> {
            relationships
                .iter()
                .flat_map(|body| GrantFacts::of(Kind::PartyRelationship, body).facts)
                .collect()
        };
        let relationship = |code, target| standalone(code, "PERSON", target);
        let other = "0190a1bc-3a1e-72e4-b7c5-f78a24c01309";
        let both = facts(vec![
            relationship(MEMBER, TEAM),
            relationship(MEMBER, other),
        ]);
        let swapped = facts(vec![
            relationship(REPRESENTS, TEAM),
            relationship(MEMBER, other),
            relationship(MEMBER, TEAM),
        ]);
        assert!(
            care_changes(&both, &swapped).is_empty(),
            "order and other relationships"
        );
        assert!(
            !care_changes(&both, &both[..1]).is_empty(),
            "a relationship removed"
        );
        assert!(
            !care_changes(&both[..1], &both).is_empty(),
            "a relationship added"
        );
        let mut ended = relationship(MEMBER, TEAM);
        ended["time_validity"]["upper"] = json!({"_type": "DV_DATE", "value": "2026-11-14"});
        ended["time_validity"]["upper_unbounded"] = json!(false);
        let ended = facts(vec![ended, relationship(MEMBER, other)]);
        assert!(
            !care_changes(&both, &ended).is_empty(),
            "a relationship ended"
        );
        let twice = facts(vec![relationship(MEMBER, TEAM), relationship(MEMBER, TEAM)]);
        assert!(
            !care_changes(&twice, &both[..1]).is_empty(),
            "a repeat removed"
        );
    }

    #[test]
    fn record_subjects_compare_by_reference_never_by_position() {
        let declared = |ordinal: i32, id: &str| subject::DeclaredSubject {
            ordinal,
            subject: crate::storage::access_projection::EhrSubject::new("pixm", id),
        };
        let both = [declared(0, "p-1"), declared(1, "p-2")];
        let swapped = [declared(0, "p-2"), declared(1, "p-1")];
        assert!(same_subjects(&both, &swapped));
        assert!(!same_subjects(&both, &both[..1]));
        assert!(!same_subjects(
            &both,
            &[declared(0, "p-1"), declared(1, "p-3")]
        ));
    }

    #[test]
    fn every_kind_reads_back_from_its_code() {
        for kind in FactKind::ALL {
            assert_eq!(FactKind::of(kind.code()), Some(kind));
        }
        assert_eq!(FactKind::of("represents"), None);
    }

    #[test]
    fn a_care_team_holds_within_its_dates() {
        let day = |text: &str| text.parse::<jiff::civil::Date>().expect("a date");
        let team = CareTeam::new(
            Uuid::nil(),
            Dates {
                lower: Some(day("2026-11-03")),
                upper: Some(day("2026-11-11")),
            },
        );
        assert!(team.holds_on(day("2026-11-03")) && team.holds_on(day("2026-11-10")));
        assert!(!team.holds_on(day("2026-11-11")) && !team.holds_on(day("2026-11-02")));
        assert_eq!(team.until(), Some(day("2026-11-11")));
        assert_eq!(team.from(), Some(day("2026-11-03")));
    }

    #[test]
    fn a_groups_membership_names_the_organisation_it_belongs_to() {
        let mut of_organisation = standalone(MEMBER, "GROUP", TEAM);
        of_organisation["target"]["type"] = json!("ORGANISATION");
        let mut of_group = standalone(MEMBER, "GROUP", TEAM);
        of_group["target"]["type"] = json!("GROUP");
        let organisation = Uuid::parse_str(TEAM).expect("a uuid");
        let held = GrantFacts::of(Kind::PartyRelationship, &of_organisation);
        let read: Vec<(FactKind, FactValue)> = held
            .facts
            .iter()
            .map(|fact| (fact.kind, fact.value.clone()))
            .collect();
        assert_eq!(
            read,
            vec![(FactKind::MemberOf, FactValue::Team(organisation))]
        );
        let facts = GrantFacts::of(Kind::PartyRelationship, &of_group);
        assert_eq!(facts.facts, Vec::new());
        assert_eq!(facts.unread.len(), 1, "{:?}", facts.unread);
        assert!(
            facts.unread[0].contains("ORGANISATION the GROUP belongs to"),
            "{:?}",
            facts.unread
        );
    }
}
