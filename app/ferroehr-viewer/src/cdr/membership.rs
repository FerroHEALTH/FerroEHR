// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A professional's membership of a care team or unit.
//!
//! It is a `PARTY_RELATIONSHIP` the CDR stores on its own, coded `member_of`
//! of `openehr_access`, from the professional's `PERSON` to the team's
//! `GROUP` or the unit's `ORGANISATION` (draft access control package, The
//! Relationship Store). The access policy counts it for as long as its
//! `time_validity` holds. It is written at
//! `{ext}demographic/party_relationship`, the CDR's own extension.

use http::{Method, StatusCode};
use jiff::civil::Date;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::representation::element::Element;
use openehr_rm::v1_2::data_structures::representation::item::Item;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use uuid::Uuid;

use crate::cdr::care_edit::take_role;
use crate::cdr::care_write::{
    ACCESS, CareRole, DEMOGRAPHIC, access, archetyped, days, details, element, plain,
};
use crate::cdr::parties::{PartyKind, elements, object_id};
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The archetype FerroEHR ships for a membership of a care team.
const ARCHETYPE: &str = "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.member_of.v1";

/// The version of [`ARCHETYPE`] a membership is valid against.
const TEMPLATE: &str = "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.member_of.v1.0.1";

/// The archetype the CDR writes a membership with that an identity provider
/// keeps over SCIM.
const PROVISIONED: &str = "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.membership.v1";

/// The code of a membership in the access terminology.
const MEMBER_OF: &str = "member_of";

/// The node of [`ARCHETYPE`] that holds the member's role in the team.
const ROLE: &str = "id6";

/// A membership to add.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMembership {
    /// The professional's `PERSON`.
    pub member: Uuid,
    /// The team or unit.
    pub team: Uuid,
    /// The team's class.
    pub kind: PartyKind,
    /// The role in the team.
    pub role: Option<CareRole>,
    /// The first day.
    pub from: Date,
    /// The last day, open when `None`.
    pub until: Option<Date>,
}

/// The reference to the CDR's own party `uid` of `kind`.
fn reference(uid: Uuid, kind: PartyKind) -> PartyRef {
    PartyRef {
        namespace: DEMOGRAPHIC.to_owned(),
        r#type: kind.class().to_owned(),
        id: ObjectId::HierObjectId(HierObjectId::from(uid)),
    }
}

/// The element that holds `role`.
fn role_element(role: &CareRole) -> Item {
    element(
        ROLE,
        plain("Role in the team"),
        DataValue::DvText(crate::cdr::care_write::coded(
            &role.text,
            &role.code,
            &role.terminology,
        )),
    )
}

impl NewMembership {
    /// The relationship as the create takes it.
    #[must_use]
    pub fn relationship(&self) -> PartyRelationship {
        let mut items = vec![element(
            "id3",
            plain("Care relationship code"),
            DataValue::DvText(access(MEMBER_OF)),
        )];
        items.extend(self.role.as_ref().map(role_element));
        PartyRelationship {
            // NOTE: RM demographic, PARTY_RELATIONSHIP.type() is its name, so the code that makes
            // it a membership stands there as it does in the one the CDR provisions.
            name: access(MEMBER_OF),
            archetype_node_id: ARCHETYPE.to_owned(),
            uid: None,
            links: None,
            archetype_details: Some(Box::new(archetyped(ARCHETYPE, TEMPLATE))),
            feeder_audit: None,
            details: Some(details(items)),
            target: reference(self.team, self.kind),
            time_validity: Some(Box::new(days(self.from, self.until))),
            source: reference(self.member, PartyKind::Person),
        }
    }
}

/// Whether `text` is the code of a membership.
fn codes_a_membership(text: &DvText) -> bool {
    matches!(text, DvText::DvCodedText(coded)
        if coded.defining_code.code_string == MEMBER_OF
            && coded.defining_code.terminology_id.value == ACCESS)
}

/// The versioned-object id of `relationship` when it is a person's
/// membership, which its `name` or its `details` code.
#[must_use]
pub fn membership_uid(relationship: &PartyRelationship) -> Option<&str> {
    let coded = codes_a_membership(&relationship.name)
        || relationship.details.as_ref().is_some_and(|held| {
            elements(held).into_iter().any(|element| {
                matches!(element.value.as_deref(), Some(DataValue::DvText(value)) if codes_a_membership(value))
            })
        });
    (coded && relationship.source.r#type == PartyKind::Person.class())
        .then(|| relationship.uid.as_ref().map(|uid| object_id(uid.value())))
        .flatten()
}

/// Whether an identity provider keeps `relationship` over SCIM.
///
/// The CDR writes those with an archetype of their own and removes them when
/// the provider does, so a change made here would not hold.
#[must_use]
pub fn provisioned(relationship: &PartyRelationship) -> bool {
    relationship.archetype_node_id == PROVISIONED
}

/// Whether `relationship` is of the archetype whose role the viewer writes;
/// another system's membership holds its own elements.
#[must_use]
pub fn takes_a_role(relationship: &PartyRelationship) -> bool {
    relationship.archetype_node_id == ARCHETYPE
}

/// The role `relationship` says the member has in the team.
#[must_use]
pub fn role(relationship: &PartyRelationship) -> Option<&DvText> {
    let held = relationship
        .details
        .as_ref()
        .filter(|_| takes_a_role(relationship))?;
    elements(held)
        .into_iter()
        .find(|element| element.archetype_node_id == ROLE)
        .and_then(|element| match element.value.as_deref()? {
            DataValue::DvText(text) => Some(text),
            _ => None,
        })
}

/// Gives the member of `relationship` the role `chosen`, or none.
///
/// A role written as plain text, which the form cannot choose, stays while
/// none is chosen, and so does every role of another system's archetype.
#[must_use]
pub fn with_role(
    mut relationship: PartyRelationship,
    chosen: Option<&CareRole>,
) -> PartyRelationship {
    if !takes_a_role(&relationship) {
        return relationship;
    }
    let plain_text = matches!(role(&relationship), Some(DvText::DvText(_)));
    let Some(ItemStructure::ItemTree(tree)) = relationship.details.as_mut() else {
        return relationship;
    };
    let items = tree.items.get_or_insert_default();
    let held =
        |item: &Item| matches!(item, Item::Element(element) if element.archetype_node_id == ROLE);
    match chosen {
        Some(role) => {
            let stored: Option<&mut Element> = items.iter_mut().find_map(|item| match item {
                Item::Element(element) if element.archetype_node_id == ROLE => Some(&mut **element),
                _ => None,
            });
            match stored {
                Some(element) => take_role(element, role),
                None => items.push(role_element(role)),
            }
        }
        None if plain_text => {}
        None => items.retain(|item| !held(item)),
    }
    relationship
}

impl Cdr {
    /// Adds `membership` (`POST {ext}demographic/party_relationship`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `201`: the `403` of a
    /// caller who may not write memberships and the `422` of an end the CDR
    /// holds no party for among them, and the errors of the call.
    pub async fn add_membership(
        &self,
        credential: &Credential,
        membership: &NewMembership,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(
            Method::POST,
            String::from("/demographic/party_relationship"),
        );
        request
            .header("Prefer", "return=minimal")
            .and_then(|()| request.json_body(&membership.relationship(), None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.extensions, request, credential, StatusCode::CREATED)
            .await
            .map(drop)
    }

    /// Reads the latest version of the relationship `uid`
    /// (`GET {ext}demographic/party_relationship/{uid}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of a
    /// relationship the CDR does not hold and the `204` of a deleted one
    /// among them, and the errors of the call.
    pub async fn relationship(
        &self,
        credential: &Credential,
        uid: Uuid,
    ) -> Result<PartyRelationship, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("/demographic/party_relationship/{uid}"),
        );
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use openehr_rm::v1_2::data_types::text::dv_text::DvText;
    use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
    use uuid::Uuid;

    use super::{
        NewMembership, PROVISIONED, membership_uid, provisioned, role, takes_a_role, with_role,
    };
    use crate::cdr::care_write::{CareRole, PARTICIPATION, plain};
    use crate::cdr::parties::PartyKind;

    /// An invented role.
    fn consultant() -> CareRole {
        CareRole {
            text: String::from("consultant"),
            code: String::from("CON"),
            terminology: PARTICIPATION.to_owned(),
        }
    }

    /// An invented membership with `role`, as the CDR stores it.
    fn stored(role: Option<CareRole>) -> PartyRelationship {
        let sent = NewMembership {
            member: Uuid::from_u128(1),
            team: Uuid::from_u128(2),
            kind: PartyKind::Group,
            role,
            from: date(2026, 12, 23),
            until: None,
        }
        .relationship();
        let body = serde_json::to_string(&sent).expect("a body").replacen(
            '{',
            r#"{"uid":{"_type":"OBJECT_VERSION_ID","value":"6f00ff00-0000-4000-8000-000000000001::example.cdr::1"},"#,
            1,
        );
        serde_json::from_str(&body).expect("a PARTY_RELATIONSHIP")
    }

    /// The code of the role `relationship` holds.
    fn code(relationship: &PartyRelationship) -> Option<&str> {
        match role(relationship)? {
            DvText::DvCodedText(coded) => Some(coded.defining_code.code_string.as_str()),
            DvText::DvText(_) => None,
        }
    }

    #[test]
    fn a_new_membership_is_one_the_access_policy_counts() {
        let one = stored(None);
        assert_eq!(
            Some("6f00ff00-0000-4000-8000-000000000001"),
            membership_uid(&one)
        );
        assert_eq!("PERSON", one.source.r#type);
        assert_eq!("GROUP", one.target.r#type);
        assert!(takes_a_role(&one) && !provisioned(&one) && role(&one).is_none());
    }

    #[test]
    fn a_plain_name_and_a_teams_own_membership_are_no_persons_membership() {
        let mut plainly = stored(None);
        plainly.name = plain("member of");
        plainly.details = None;
        assert_eq!(None, membership_uid(&plainly));
        let mut teams = stored(None);
        teams.source.r#type = String::from("GROUP");
        assert_eq!(None, membership_uid(&teams));
    }

    #[test]
    fn a_membership_its_details_code_is_one_too() {
        let mut rostered = stored(None);
        rostered.name = plain("care");
        assert!(membership_uid(&rostered).is_some());
    }

    #[test]
    fn a_role_is_given_replaced_and_taken_away() {
        let given = with_role(stored(None), Some(&consultant()));
        assert_eq!(Some("CON"), code(&given));
        assert_eq!(given, with_role(given.clone(), Some(&consultant())));
        assert_eq!(stored(None), with_role(given, None));
    }

    #[test]
    fn a_role_the_form_cannot_choose_stays_until_another_is_chosen() {
        let json = serde_json::to_string(&stored(Some(consultant()))).expect("a body");
        let plain_role: PartyRelationship = serde_json::from_str(&json).expect("a relationship");
        let mut plain_role = plain_role;
        if let Some(super::ItemStructure::ItemTree(tree)) = plain_role.details.as_mut() {
            for item in tree.items.iter_mut().flatten() {
                if let super::Item::Element(element) = item
                    && element.archetype_node_id == super::ROLE
                {
                    element.value = Some(Box::new(super::DataValue::DvText(plain("shift lead"))));
                }
            }
        }
        assert_eq!(plain_role, with_role(plain_role.clone(), None));
        assert_eq!(
            Some("CON"),
            code(&with_role(plain_role, Some(&consultant())))
        );
    }

    #[test]
    fn another_systems_membership_keeps_its_own_elements() {
        let mut theirs = stored(None);
        theirs.archetype_node_id = PROVISIONED.to_owned();
        assert!(provisioned(&theirs));
        assert_eq!(theirs, with_role(theirs.clone(), Some(&consultant())));
    }
}
