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
use jiff::civil::Date;
use openehr_base::containers::NonEmptyVec;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_its::rest::client::{ClientError, Request, path_segment};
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

use crate::cdr::parties::{PartyKind, party_name, text_of};
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The namespace of a reference to a party of the demographic store.
const DEMOGRAPHIC: &str = "demographic";

/// The name of the relationship "part of" writes.
pub const PART_OF: &str = "Part of";

/// The name of the details element that holds a party's type.
const TYPE: &str = "Type";

/// The name of the address element.
const ADDRESS: &str = "Address";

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
    fn reference(&self) -> PartyRef {
        PartyRef {
            namespace: String::from(DEMOGRAPHIC),
            r#type: String::from(self.kind.class()),
            id: ObjectId::HierObjectId(self.uid.clone()),
        }
    }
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
    /// Its identifier; `None` keeps the stored one.
    pub identifier: Option<String>,
    /// Its address.
    pub address: Option<String>,
    /// The party it is part of, or for a role the actor that performs it.
    pub part_of: Option<Referred>,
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
    /// The stored party's details are no tree, so the form cannot place its
    /// type or identifier without dropping what they hold.
    #[error("the party's details are no item tree")]
    Details,
}

/// A plain text.
fn text(value: &str) -> DvText {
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
fn element(node: &str, name: &str, value: DataValue) -> Item {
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
fn tree(node: &str, name: &str, items: Vec<Item>) -> ItemStructure {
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
fn identifier_cluster(issuer: Option<&str>, id: &str) -> Item {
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
fn contact(address: &str) -> Contact {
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
fn relationship(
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
            performer: written
                .part_of
                .as_ref()
                .ok_or(Unwritable::NoPerformer)?
                .reference(),
            capabilities: None,
        })),
    })
}

/// The parts of a stored party the form writes into.
struct Editable<'a> {
    identities: &'a mut NonEmptyVec<PartyIdentity>,
    contacts: &'a mut Option<NonEmptyVec<Contact>>,
    details: &'a mut Option<ItemStructure>,
    relationships: &'a mut Option<NonEmptyVec<PartyRelationship>>,
    performer: Option<&'a mut PartyRef>,
}

/// The parts of `party` the form writes into.
fn editable(party: &mut Party) -> Editable<'_> {
    macro_rules! actor {
        ($actor:expr) => {
            Editable {
                identities: &mut $actor.identities,
                contacts: &mut $actor.contacts,
                details: &mut $actor.details,
                relationships: &mut $actor.relationships,
                performer: None,
            }
        };
    }
    match party {
        Party::Person(person) => actor!(person),
        Party::Organisation(organisation) => actor!(organisation),
        Party::Group(group) => actor!(group),
        Party::Agent(agent) => actor!(agent),
        Party::Role(role) => Editable {
            identities: &mut role.identities,
            contacts: &mut role.contacts,
            details: &mut role.details,
            relationships: &mut role.relationships,
            performer: Some(&mut role.performer),
        },
    }
}

/// The top-level items of the details tree of a party, made when it has no
/// details.
fn detail_items(details: &mut Option<ItemStructure>) -> Result<&mut Vec<Item>, Unwritable> {
    let structure = details.get_or_insert_with(|| tree("at0100", "Details", Vec::new()));
    match structure {
        ItemStructure::ItemTree(tree) => Ok(tree.items.get_or_insert_with(Vec::new)),
        _ => Err(Unwritable::Details),
    }
}

/// Whether `item` is the element named `name`.
fn named(item: &Item, name: &str) -> bool {
    matches!(item, Item::Element(element) if text_of(&element.name) == name)
}

/// The first `DV_IDENTIFIER` among `items` and the clusters they hold.
fn first_identifier(items: &mut [Item]) -> Option<&mut DvIdentifier> {
    items.iter_mut().find_map(|item| match item {
        Item::Element(element) => match element.value.as_deref_mut() {
            Some(DataValue::DvIdentifier(identifier)) => Some(identifier),
            _ => None,
        },
        Item::Cluster(cluster) => first_identifier(&mut cluster.items),
    })
}

/// Writes the type: sets the `Type` element, adds one, or removes it.
fn write_type(items: &mut Vec<Item>, kind_text: Option<&str>) {
    let at = items.iter().position(|item| named(item, TYPE));
    match (at, kind_text) {
        (Some(at), Some(value)) => {
            if let Some(Item::Element(element)) = items.get_mut(at) {
                element.value = Some(Box::new(DataValue::DvText(text(value))));
            }
        }
        (Some(at), None) => drop(items.remove(at)),
        (None, Some(value)) => items.push(element("at0110", TYPE, DataValue::DvText(text(value)))),
        (None, None) => {}
    }
}

/// Writes the address into the first address of the first contact, or adds
/// a contact that holds it.
fn write_address(contacts: &mut Option<NonEmptyVec<Contact>>, address: &str) {
    let value = || Some(Box::new(DataValue::DvText(text(address))));
    let held = contacts.as_mut().and_then(|contacts| {
        contacts.iter_mut().find_map(|contact| {
            contact
                .addresses
                .iter_mut()
                .find_map(|stored| match &mut stored.details {
                    ItemStructure::ItemTree(tree) => tree
                        .items
                        .iter_mut()
                        .flatten()
                        .find(|item| named(item, ADDRESS)),
                    _ => None,
                })
        })
    });
    if let Some(Item::Element(element)) = held {
        element.value = value();
        return;
    }
    match contacts {
        Some(contacts) => contacts.push(contact(address)),
        None => *contacts = Some(NonEmptyVec::of(contact(address))),
    }
}

/// Writes "part of": points the relationship at `target`, adds it, or
/// removes it when `target` is `None`.
fn write_part_of(
    relationships: &mut Option<NonEmptyVec<PartyRelationship>>,
    source: &Referred,
    target: Option<&Referred>,
) {
    let mut held: Vec<PartyRelationship> = relationships.take().map_or_else(Vec::new, Vec::from);
    let at = held
        .iter()
        .position(|relationship| text_of(&relationship.name) == PART_OF);
    match (at, target) {
        (Some(at), Some(target)) => {
            if let Some(relationship) = held.get_mut(at) {
                relationship.target = target.reference();
            }
        }
        (Some(at), None) => drop(held.remove(at)),
        (None, Some(target)) => held.push(relationship(source, target, PART_OF, None)),
        (None, None) => {}
    }
    *relationships = NonEmptyVec::new(held).ok();
}

/// The first and last days a relationship holds, either end open when `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    /// The first day.
    pub from: Option<Date>,
    /// The last day.
    pub to: Option<Date>,
}

impl Period {
    /// The `time_validity` of the period, `None` when both ends are open. An
    /// open end is not included (BASE `Interval`, the invariants
    /// `Lower_included_valid` and `Upper_included_valid`).
    fn validity(self) -> Option<DvInterval<DvDate>> {
        let day = |date: Date| DvDate {
            normal_status: None,
            normal_range: None,
            other_reference_ranges: None,
            magnitude_status: None,
            accuracy: None,
            value: date.to_string(),
        };
        (self.from.is_some() || self.to.is_some()).then(|| DvInterval {
            lower: self.from.map(day),
            upper: self.to.map(day),
            lower_unbounded: self.from.is_none(),
            upper_unbounded: self.to.is_none(),
            lower_included: self.from.is_some(),
            upper_included: self.to.is_some(),
        })
    }
}

/// Adds the relationship `name` with `target` over `period` to the stored
/// `party` whose container is `source`, keeping everything it holds.
#[must_use]
pub fn related(
    mut party: Party,
    source: &Referred,
    target: &Referred,
    name: &str,
    period: Period,
) -> Party {
    let added = relationship(source, target, name, period.validity());
    match editable(&mut party).relationships {
        Some(held) => held.push(added),
        none => *none = Some(NonEmptyVec::of(added)),
    }
    party
}

/// Writes `written` into the stored `party` whose container is `source`,
/// keeping every part the form does not hold.
///
/// # Errors
/// Returns [`Unwritable::Details`] when the type or the identifier has to
/// go into details that are no tree, and [`Unwritable::NoPerformer`] when a
/// role would lose its performer.
pub fn edited(mut party: Party, source: &Referred, written: &Written) -> Result<Party, Unwritable> {
    let rename = party_name(&party) != written.name;
    let held = editable(&mut party);
    if rename {
        let first = held.identities.iter_mut().next();
        if let Some(first) = first {
            *first = PartyIdentity {
                details: identity(&written.name).details,
                ..first.clone()
            };
        }
    }
    let items = detail_items(held.details)?;
    write_type(items, written.kind_text.as_deref());
    if let Some(identifier) = &written.identifier {
        match first_identifier(items) {
            Some(stored) => {
                stored.id.clone_from(identifier);
                stored.issuer.clone_from(&written.issuer);
            }
            None => items.push(identifier_cluster(written.issuer.as_deref(), identifier)),
        }
    }
    if items.is_empty() {
        *held.details = None;
    }
    if let Some(address) = &written.address {
        write_address(held.contacts, address);
    }
    match held.performer {
        Some(performer) => {
            *performer = written
                .part_of
                .as_ref()
                .ok_or(Unwritable::NoPerformer)?
                .reference();
        }
        None => write_part_of(held.relationships, source, written.part_of.as_ref()),
    }
    Ok(party)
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

    /// Commits `party` as the version after `replaces` of the party `uid`
    /// (`PUT {api}demographic/{kind}/{uid_based_id}` with `If-Match`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `412` of a
    /// version that is no longer the latest and the `422` of a party the RM
    /// refuses among them, and the errors of the call.
    pub async fn update_party(
        &self,
        credential: &Credential,
        kind: PartyKind,
        uid: &str,
        replaces: &str,
        party: &Party,
    ) -> Result<Party, CdrError> {
        let mut request = Request::new(
            Method::PUT,
            format!("/demographic/{}/{}", kind.segment(), path_segment(&uid)),
        );
        request
            .header("If-Match", &format!("\"{replaces}\""))
            .and_then(|()| request.header("Prefer", "return=representation"))
            .and_then(|()| request.json_body(party, None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.send(request, credential).await
    }
}

#[cfg(test)]
mod tests {
    use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
    use openehr_its::rest::generated::query::ResultSet;
    use openehr_rm::v1_2::demographic::party::Party;

    use super::{PART_OF, Referred, Unwritable, Written, edited, new_party};
    use crate::cdr::parties::{PartyKind, elements, identifier, parts, party_name, text_of};
    use crate::cdr::party::parties;

    /// The invented party at `row` of the list fixture.
    fn stored(row: usize) -> Party {
        let set: ResultSet =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/parties.json"))
                .expect("the fixture is a result set");
        parties(&set)
            .expect("every row is a party")
            .swap_remove(row)
    }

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
            part_of: Some(referred(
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
                    part_of: None,
                    ..written()
                }
            ),
            Err(Unwritable::NoPerformer)
        );
    }

    #[test]
    fn an_edit_writes_the_form_and_keeps_the_rest() {
        let ward = stored(1);
        let source = referred("1f00aa00-0000-4000-8000-000000000002", PartyKind::Group);
        let target = referred(
            "1f00aa00-0000-4000-8000-000000000006",
            PartyKind::Organisation,
        );
        let changed = edited(
            ward.clone(),
            &source,
            &Written {
                name: String::from("Ward 4"),
                kind_text: Some(String::from("Day unit")),
                issuer: Some(String::from("acme.unit")),
                identifier: None,
                address: Some(String::from("Building C")),
                part_of: Some(target),
            },
        )
        .expect("the ward is written");
        let (before, after) = (parts(&ward), parts(&changed));
        assert_eq!(
            after.identities, before.identities,
            "an unchanged name keeps its identity"
        );
        assert!(detail(&changed, "Type").is_some_and(|value| value.contains("Day unit")));
        assert_eq!(
            after.details.and_then(identifier).map(|found| found.id),
            Some(String::from("W4")),
            "no identifier keeps the stored one"
        );
        assert_eq!(after.languages, before.languages);
        assert_eq!(after.relationships.len(), before.relationships.len());
        let part_of = after
            .relationships
            .iter()
            .find(|relationship| text_of(&relationship.name) == PART_OF)
            .expect("a part of");
        assert_eq!(
            crate::cdr::parties::id_text(&part_of.target.id),
            "1f00aa00-0000-4000-8000-000000000006"
        );
        let addresses = format!("{:?}", after.contacts);
        assert!(addresses.contains("Building C") && addresses.contains("+31 20 555 0104"));
    }

    #[test]
    fn an_edit_renames_and_drops_the_type_and_part_of_it_no_longer_holds() {
        let ward = stored(1);
        let source = referred("1f00aa00-0000-4000-8000-000000000002", PartyKind::Group);
        let changed = edited(
            ward,
            &source,
            &Written {
                name: String::from("Ward 4 east"),
                kind_text: None,
                issuer: None,
                identifier: None,
                address: None,
                part_of: None,
            },
        )
        .expect("the ward is written");
        assert_eq!(party_name(&changed), "Ward 4 east");
        assert!(detail(&changed, "Type").is_none());
        let after = parts(&changed);
        assert!(
            !after
                .relationships
                .iter()
                .any(|relationship| text_of(&relationship.name) == PART_OF)
        );
        assert_eq!(after.relationships.len(), 3);
    }
}
