// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party as the party form writes it: the parts the form holds, a new
//! party built from them, the same parts written into a stored party, and
//! the Demographic API calls that commit either.
//!
//! ITS-REST 1.1.0 Demographic API: `POST {api}demographic/{kind}` creates a
//! party and `PUT {api}demographic/{kind}/{uid_based_id}` with `If-Match`
//! commits its next version. The CDR assigns a new party's container id and
//! refuses a create that carries a relationship, so the form's "part of" is
//! the `PUT` after a create (book `beyond-core/demographics.md`). The RM
//! classes are RM demographic and data structures; where each part sits in
//! the party, and the archetype node ids it carries, is our own design: the
//! CDR has no demographic archetype store and checks a party against the RM
//! alone.

use http::{Method, StatusCode};
use openehr_base::containers::NonEmptyVec;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::item_structure::item_tree::ItemTree;
use openehr_rm::v1_2::data_structures::representation::cluster::Cluster;
use openehr_rm::v1_2::data_structures::representation::element::Element;
use openehr_rm::v1_2::data_structures::representation::item::Item;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::data_types::text::dv_text::{DvText, DvTextData};
use openehr_rm::v1_2::demographic::address::Address;
use openehr_rm::v1_2::demographic::agent::Agent;
use openehr_rm::v1_2::demographic::contact::Contact;
use openehr_rm::v1_2::demographic::group::Group;
use openehr_rm::v1_2::demographic::organisation::Organisation;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_identity::PartyIdentity;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use openehr_rm::v1_2::demographic::person::Person;
use openehr_rm::v1_2::demographic::role::Role;
use openehr_term::codes::VersionLifecycleState;

use crate::cdr::composition::VersionUid;
use crate::cdr::lifecycle::{VERSION, version_header};
use crate::cdr::parties::PartyKind;
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The namespace of a reference to a party of the demographic store.
const DEMOGRAPHIC: &str = "demographic";

/// The name of the relationship "part of" writes.
pub const PART_OF: &str = "Part of";

/// The name of the details element that holds a party's type.
pub(crate) const TYPE: &str = "Type";

/// The name of the address element.
pub(crate) const ADDRESS: &str = "Address";

/// The archetype of the relationship "part of" writes.
const RELATIONSHIP: &str = "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.generic_relationship.v1";

/// The archetype of the cluster that holds an identifier.
const IDENTIFIER: &str = "openEHR-DEMOGRAPHIC-CLUSTER.person_identifier.v2";

/// A party the form refers to: its container id and its class.
#[derive(Debug, Clone, PartialEq)]
pub struct Referred {
    /// The versioned-object id.
    pub uid: HierObjectId,
    /// Its class.
    pub kind: PartyKind,
}

impl Referred {
    /// The `PARTY_REF` of the party.
    pub(crate) fn reference(&self) -> PartyRef {
        PartyRef {
            namespace: String::from(DEMOGRAPHIC),
            r#type: String::from(self.kind.class()),
            id: ObjectId::HierObjectId(self.uid.clone()),
        }
    }
}

/// What the form says of the party a party is part of, or of the actor that
/// performs a role.
#[derive(Debug, Clone, PartialEq)]
pub enum PartOf {
    /// The one the stored party names, whether or not the form can list it.
    Kept,
    /// None, chosen as such.
    Nobody,
    /// This one.
    Named(Referred),
}

/// The parts of a party the form holds.
#[derive(Clone, PartialEq)]
pub struct Written {
    /// Its name.
    pub name: String,
    /// Its type, the details element `Type`.
    pub kind_text: Option<String>,
    /// The issuer of its identifier.
    pub issuer: Option<String>,
    /// Its identifier; `None` keeps a person's stored one and removes
    /// another party's.
    pub identifier: Option<String>,
    /// Its address.
    pub address: Option<String>,
    /// The party it is part of, or for a role the actor that performs it.
    pub part_of: PartOf,
}

impl std::fmt::Debug for Written {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Written")
            .field("identifier", &self.identifier.is_some())
            .field("part_of", &self.part_of)
            .finish_non_exhaustive()
    }
}

/// Why the form's parts cannot be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Unwritable {
    /// A role names no actor that performs it (RM `ROLE.performer`).
    #[error("a role names the actor that performs it")]
    NoPerformer,
    /// The stored party holds this part in a shape the form cannot write
    /// without dropping what it holds.
    #[error("the form cannot carry the party's {0:?}")]
    Fixed(Field),
}

/// A part of a stored party, by its field of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Field {
    /// The name.
    Name,
    /// The type.
    KindText,
    /// The issuer of the identifier, and the identifier.
    Identifier,
    /// The address.
    Address,
}

/// A plain text.
pub(crate) fn text(value: &str) -> DvText {
    DvText::DvText(DvTextData {
        value: value.to_owned(),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
    })
}

/// An element named `name` holding `value`.
pub(crate) fn element(node: &str, name: &str, value: DataValue) -> Item {
    Item::Element(Box::new(Element {
        name: text(name),
        archetype_node_id: node.to_owned(),
        uid: None,
        links: None,
        archetype_details: None,
        feeder_audit: None,
        null_flavour: None,
        value: Some(Box::new(value)),
        null_reason: None,
    }))
}

/// A tree named `name` holding `items`.
pub(crate) fn tree(node: &str, name: &str, items: Vec<Item>) -> ItemStructure {
    ItemStructure::ItemTree(Box::new(ItemTree {
        name: text(name),
        archetype_node_id: node.to_owned(),
        uid: None,
        links: None,
        archetype_details: None,
        feeder_audit: None,
        items: Some(items),
    }))
}

/// The identity that holds `name`.
fn identity(name: &str) -> PartyIdentity {
    PartyIdentity {
        name: text("Identity"),
        archetype_node_id: String::from("at0001"),
        uid: None,
        links: None,
        archetype_details: None,
        feeder_audit: None,
        details: tree(
            "at0002",
            "Details",
            vec![element("at0003", "Name", DataValue::DvText(text(name)))],
        ),
    }
}

/// The cluster that holds an identifier.
pub(crate) fn identifier_cluster(issuer: Option<&str>, id: &str) -> Item {
    Item::Cluster(Box::new(Cluster {
        name: text("Identifier"),
        archetype_node_id: String::from(IDENTIFIER),
        uid: None,
        links: None,
        archetype_details: None,
        feeder_audit: None,
        items: NonEmptyVec::of(element(
            "at0001",
            "Identifier",
            DataValue::DvIdentifier(DvIdentifier {
                issuer: issuer.map(str::to_owned),
                assigner: None,
                id: id.to_owned(),
                r#type: None,
            }),
        )),
    }))
}

/// The contact that holds `address`.
pub(crate) fn contact(address: &str) -> Contact {
    Contact {
        name: text("Contact"),
        archetype_node_id: String::from("at0200"),
        uid: None,
        links: None,
        archetype_details: None,
        feeder_audit: None,
        addresses: NonEmptyVec::of(Address {
            name: text(ADDRESS),
            archetype_node_id: String::from("openEHR-DEMOGRAPHIC-ADDRESS.address.v1"),
            uid: None,
            links: None,
            archetype_details: None,
            feeder_audit: None,
            details: tree(
                "at0201",
                ADDRESS,
                vec![element("at0202", ADDRESS, DataValue::DvText(text(address)))],
            ),
        }),
        time_validity: None,
    }
}

/// The relationship `name` from `source` to `target` over `validity`.
pub(crate) fn relationship(
    source: &Referred,
    target: &Referred,
    name: &str,
    validity: Option<DvInterval<DvDate>>,
) -> PartyRelationship {
    PartyRelationship {
        name: text(name),
        archetype_node_id: String::from(RELATIONSHIP),
        uid: None,
        links: None,
        archetype_details: None,
        feeder_audit: None,
        details: None,
        target: target.reference(),
        time_validity: validity.map(Box::new),
        source: source.reference(),
    }
}

/// The details a new party holds: its type and its identifier.
fn details(written: &Written) -> Option<ItemStructure> {
    let mut items = Vec::new();
    if let Some(kind_text) = &written.kind_text {
        items.push(element("at0110", TYPE, DataValue::DvText(text(kind_text))));
    }
    if let Some(identifier) = &written.identifier {
        items.push(identifier_cluster(written.issuer.as_deref(), identifier));
    }
    (!items.is_empty()).then(|| tree("at0100", "Details", items))
}

/// A new party of `kind` holding `written`, without the relationship "part
/// of", which the CDR takes only once the party exists.
///
/// # Errors
/// Returns [`Unwritable::NoPerformer`] for a role that names no actor.
pub fn new_party(kind: PartyKind, written: &Written) -> Result<Party, Unwritable> {
    let name = text(kind.class().to_lowercase().as_str());
    let archetype = format!("openEHR-DEMOGRAPHIC-{}.{}.v1", kind.class(), kind.segment());
    let identities = NonEmptyVec::of(identity(&written.name));
    let contacts = written
        .address
        .as_deref()
        .map(|line| NonEmptyVec::of(contact(line)));
    let details = details(written);
    macro_rules! actor {
        ($class:ident) => {
            $class {
                name,
                archetype_node_id: archetype,
                uid: None,
                links: None,
                archetype_details: None,
                feeder_audit: None,
                identities,
                contacts,
                details,
                relationships: None,
                languages: None,
                roles: None,
            }
        };
    }
    Ok(match kind {
        PartyKind::Person => Party::Person(Box::new(actor!(Person))),
        PartyKind::Organisation => Party::Organisation(Box::new(actor!(Organisation))),
        PartyKind::Group => Party::Group(Box::new(actor!(Group))),
        PartyKind::Agent => Party::Agent(Box::new(actor!(Agent))),
        PartyKind::Role => Party::Role(Box::new(Role {
            name,
            archetype_node_id: archetype,
            uid: None,
            links: None,
            archetype_details: None,
            feeder_audit: None,
            identities,
            contacts,
            details,
            relationships: None,
            time_validity: None,
            performer: match &written.part_of {
                PartOf::Named(actor) => actor.reference(),
                PartOf::Kept | PartOf::Nobody => return Err(Unwritable::NoPerformer),
            },
            capabilities: None,
        })),
    })
}

impl Cdr {
    /// Creates `party` and answers it as the CDR committed it
    /// (`POST {api}demographic/{kind}`, `Prefer: return=representation`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `201`, a `422` for a
    /// party the RM refuses among them, and the errors of the call.
    pub async fn create_party(
        &self,
        credential: &Credential,
        kind: PartyKind,
        party: &Party,
    ) -> Result<Party, CdrError> {
        let mut request = Request::new(Method::POST, format!("/demographic/{}", kind.segment()));
        request
            .header("Prefer", "return=representation")
            .and_then(|()| request.json_body(party, None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        decode(
            &self
                .answer(&self.api, request, credential, StatusCode::CREATED)
                .await?,
        )
    }

    /// Commits `party` as the version after `replaces`, in the lifecycle
    /// state `state` (`PUT {api}demographic/{kind}/{uid_based_id}` with `If-Match`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `412` of a
    /// version that is no longer the latest and the `422` of a party the RM
    /// refuses among them, and the errors of the call.
    pub async fn update_party(
        &self,
        credential: &Credential,
        kind: PartyKind,
        replaces: &VersionUid,
        party: &Party,
        state: VersionLifecycleState,
    ) -> Result<Party, CdrError> {
        let mut request = Request::new(
            Method::PUT,
            format!("/demographic/{}/{}", kind.segment(), replaces.object()),
        );
        request
            .header("If-Match", &format!("\"{replaces}\""))
            .and_then(|()| request.header("Prefer", "return=representation"))
            .and_then(|()| request.header(VERSION, &version_header(state)))
            .and_then(|()| request.json_body(party, None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.send(request, credential).await
    }
}

#[cfg(test)]
mod tests {
    use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
    use openehr_rm::v1_2::demographic::party::Party;

    use super::{PartOf, Referred, Unwritable, Written, new_party};
    use crate::cdr::parties::{PartyKind, elements, identifier, parts, text_of};
    use crate::cdr::party_name::party_name;

    fn referred(uid: &str, kind: PartyKind) -> Referred {
        Referred {
            uid: HierObjectId::new(uid).expect("a uuid"),
            kind,
        }
    }

    fn written() -> Written {
        Written {
            name: String::from("Ward 5"),
            kind_text: Some(String::from("Care unit")),
            issuer: Some(String::from("acme.unit")),
            identifier: Some(String::from("W5")),
            address: Some(String::from("Building B, floor 5")),
            part_of: PartOf::Named(referred(
                "1f00aa00-0000-4000-8000-000000000001",
                PartyKind::Organisation,
            )),
        }
    }

    /// The text of the element named `name` among `party`'s details.
    fn detail(party: &Party, name: &str) -> Option<String> {
        let held = parts(party);
        held.details.and_then(|details| {
            elements(details)
                .into_iter()
                .find(|element| text_of(&element.name) == name)
                .and_then(|element| element.value.as_deref())
                .map(|value| format!("{value:?}"))
        })
    }

    #[test]
    fn a_new_group_holds_every_part_but_its_relationship() {
        let party = new_party(PartyKind::Group, &written()).expect("a group is written");
        let held = parts(&party);
        assert_eq!(held.class, PartyKind::Group);
        assert_eq!(party_name(&party), "Ward 5");
        let found = held.details.and_then(identifier).expect("an identifier");
        assert_eq!(
            (found.issuer.as_deref(), found.id.as_str()),
            (Some("acme.unit"), "W5")
        );
        assert!(detail(&party, "Type").is_some_and(|value| value.contains("Care unit")));
        assert_eq!(held.contacts.len(), 1);
        assert!(
            held.relationships.is_empty(),
            "the CDR takes a relationship only once the party exists"
        );
        assert!(held.uid.is_none());
    }

    #[test]
    fn a_new_role_is_performed_by_the_party_it_names() {
        let party = new_party(PartyKind::Role, &written()).expect("a role is written");
        let Party::Role(role) = party else {
            panic!("a role");
        };
        assert_eq!(role.performer.r#type, "ORGANISATION");
        assert_eq!(
            new_party(
                PartyKind::Role,
                &Written {
                    part_of: PartOf::Nobody,
                    ..written()
                }
            ),
            Err(Unwritable::NoPerformer)
        );
    }
}
