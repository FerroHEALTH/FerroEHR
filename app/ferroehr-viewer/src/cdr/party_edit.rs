// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the party form changes of a stored party: each part the form shows
//! is compared with the party, and only a part that differs is written.
//!
//! No specification governs the form: our own design. RM demographic, `PARTY`
//! gives a party more than the form holds, so a part the form cannot carry is
//! named to the form and never written.

use openehr_base::containers::NonEmptyVec;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::representation::element::Element;
use openehr_rm::v1_2::data_structures::representation::item::Item;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;
use openehr_rm::v1_2::demographic::address::Address;
use openehr_rm::v1_2::demographic::contact::Contact;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_identity::PartyIdentity;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;

use crate::cdr::parties::{Parts, PartyKind, elements, identifier, parts, text_of};
use crate::cdr::party_name::{
    full_name_nodes, name_is_whole, party_name, write_full_name, write_name,
};
use crate::cdr::party_write::{
    ADDRESS, Field, PART_OF, PartOf, Referred, TYPE, Unwritable, Written, contact, element,
    identifier_cluster, relationship, text, tree,
};

/// The parts of a stored party the form writes into.
pub(crate) struct Editable<'a> {
    identities: &'a mut NonEmptyVec<PartyIdentity>,
    contacts: &'a mut Option<NonEmptyVec<Contact>>,
    details: &'a mut Option<ItemStructure>,
    pub(crate) relationships: &'a mut Option<NonEmptyVec<PartyRelationship>>,
    performer: Option<&'a mut PartyRef>,
}

/// The parts of `party` the form writes into.
pub(crate) fn editable(party: &mut Party) -> Editable<'_> {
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

/// Whether `element` is named `name` and holds a text.
fn holds_text(element: &Element, name: &str) -> bool {
    text_of(&element.name) == name && matches!(element.value.as_deref(), Some(DataValue::DvText(_)))
}

/// Whether `element` holds a `DV_IDENTIFIER`.
fn holds_identifier(element: &Element) -> bool {
    matches!(element.value.as_deref(), Some(DataValue::DvIdentifier(_)))
}

/// The text of the first element named `name` that holds one, at any depth
/// of `structure`.
pub(crate) fn named_text(structure: &ItemStructure, name: &str) -> Option<String> {
    elements(structure)
        .into_iter()
        .find(|element| holds_text(element, name))
        .and_then(|element| match element.value.as_deref() {
            Some(DataValue::DvText(text)) => Some(text_of(text).to_owned()),
            _ => None,
        })
}

/// The first address text of `contacts`, as the form shows it.
pub(crate) fn address_text(contacts: &[Contact]) -> Option<String> {
    contacts
        .iter()
        .flat_map(|contact| contact.addresses.iter())
        .find_map(|address| named_text(&address.details, ADDRESS))
}

/// The type of a party with `details`, as the form shows it.
pub(crate) fn type_text(details: Option<&ItemStructure>) -> Option<String> {
    details.and_then(|details| named_text(details, TYPE))
}

/// Whether the form can write a text named `name` into `structure`: a tree
/// that holds none, or holds it as a text.
fn writable(structure: &ItemStructure, name: &str) -> bool {
    let mut named = elements(structure)
        .into_iter()
        .filter(|element| text_of(&element.name) == name)
        .peekable();
    matches!(structure, ItemStructure::ItemTree(_))
        && (named.peek().is_none() || named.any(|element| holds_text(element, name)))
}

/// The parts of the party `held` whose stored shape the form cannot carry.
/// The form names them and lets nobody change them.
pub(crate) fn fixed(held: &Parts<'_>) -> Vec<Field> {
    let details = held.details;
    let addresses = || {
        held.contacts
            .iter()
            .flat_map(|contact| contact.addresses.iter())
    };
    let named_address = |address: &&Address| {
        elements(&address.details)
            .into_iter()
            .any(|element| text_of(&element.name) == ADDRESS)
    };
    [
        (Field::Name, name_is_whole(held)),
        (
            Field::KindText,
            details.is_none_or(|details| writable(details, TYPE)),
        ),
        (
            Field::Identifier,
            details.is_none_or(|details| matches!(details, ItemStructure::ItemTree(_))),
        ),
        (
            Field::Address,
            addresses()
                .find(named_address)
                .is_none_or(|address| writable(&address.details, ADDRESS)),
        ),
    ]
    .into_iter()
    .filter_map(|(field, carried)| (!carried).then_some(field))
    .collect()
}

/// The items of the details tree of a party, made when it has no details.
fn detail_items(
    details: &mut Option<ItemStructure>,
    field: Field,
) -> Result<&mut Vec<Item>, Unwritable> {
    let structure = details.get_or_insert_with(|| tree("at0100", "Details", Vec::new()));
    match structure {
        ItemStructure::ItemTree(tree) => Ok(tree.items.get_or_insert_with(Vec::new)),
        _ => Err(Unwritable::Fixed(field)),
    }
}

/// The first element among `items`, and the clusters they hold, that `is`
/// keeps.
pub(crate) fn find<'a>(
    items: &'a mut [Item],
    is: &impl Fn(&Element) -> bool,
) -> Option<&'a mut Element> {
    items.iter_mut().find_map(|item| match item {
        Item::Element(element) => is(element).then_some(&mut **element),
        Item::Cluster(cluster) => find(&mut cluster.items, is),
    })
}

/// Removes the element [`find`] finds, and each cluster that holds nothing
/// else. Answers whether there was one.
fn remove(items: &mut Vec<Item>, is: &impl Fn(&Element) -> bool) -> bool {
    for at in 0..items.len() {
        let emptied = match items.get_mut(at) {
            Some(Item::Element(element)) if is(element) => true,
            Some(Item::Cluster(cluster)) => {
                let mut held = cluster.items.clone().into_vec();
                if !remove(&mut held, is) {
                    continue;
                }
                match NonEmptyVec::new(held) {
                    Ok(rest) => {
                        cluster.items = rest;
                        return true;
                    }
                    Err(_) => true,
                }
            }
            _ => continue,
        };
        if emptied {
            items.remove(at);
            return true;
        }
    }
    false
}

/// Writes the type: sets the `Type` element, adds one, or removes it.
fn write_type(items: &mut Vec<Item>, kind_text: Option<&str>) {
    let is = |element: &Element| holds_text(element, TYPE);
    match (find(items, &is), kind_text) {
        (Some(held), Some(value)) => held.value = Some(Box::new(DataValue::DvText(text(value)))),
        (None, Some(value)) => items.push(element("at0110", TYPE, DataValue::DvText(text(value)))),
        (_, None) => {
            remove(items, &is);
        }
    }
}

/// The first stored identifier among `items`.
fn stored_identifier(items: &mut [Item]) -> Option<&mut DvIdentifier> {
    match find(items, &holds_identifier)?.value.as_deref_mut()? {
        DataValue::DvIdentifier(stored) => Some(stored),
        _ => None,
    }
}

/// Writes the address into the first address text of `contacts`, adds a
/// contact that holds it, or removes it with each address and contact that
/// holds nothing else.
fn write_address(contacts: &mut Option<NonEmptyVec<Contact>>, address: Option<&str>) {
    let is = |element: &Element| holds_text(element, ADDRESS);
    let mut held: Vec<Contact> = contacts.take().map_or_else(Vec::new, NonEmptyVec::into_vec);
    let mut written = false;
    for at in 0..held.len() {
        let Some(stored) = held.get_mut(at) else {
            break;
        };
        let mut addresses = stored.addresses.clone().into_vec();
        for place in 0..addresses.len() {
            let Some(ItemStructure::ItemTree(tree)) =
                addresses.get_mut(place).map(|stored| &mut stored.details)
            else {
                continue;
            };
            let Some(items) = tree.items.as_mut() else {
                continue;
            };
            if let Some(value) = address {
                if let Some(element) = find(items, &is) {
                    element.value = Some(Box::new(DataValue::DvText(text(value))));
                    written = true;
                }
            } else if remove(items, &is) {
                written = true;
                if items.is_empty() {
                    addresses.remove(place);
                }
            }
            if written {
                break;
            }
        }
        if written {
            match NonEmptyVec::new(addresses) {
                Ok(rest) => stored.addresses = rest,
                Err(_) => drop(held.remove(at)),
            }
            break;
        }
    }
    if let (false, Some(value)) = (written, address) {
        held.push(contact(value));
    }
    *contacts = NonEmptyVec::new(held).ok();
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

/// Writes `written` into the stored `party` whose container is `source`.
///
/// Each part the form shows is compared with what the party holds, and only
/// a part that differs is written, so an untouched part stays exactly as it
/// was stored, its code, its mappings and its null flavour included.
///
/// # Errors
/// Returns [`Unwritable::Fixed`] for a change of a part the form cannot carry, and
/// [`Unwritable::NoPerformer`] when a role would lose its performer.
pub fn edited(mut party: Party, source: &Referred, written: &Written) -> Result<Party, Unwritable> {
    let shown = parts(&party);
    let unwritable = fixed(&shown);
    let person = shown.class == PartyKind::Person;
    let full = full_name_nodes(shown.archetype);
    let differs = |held: Option<&str>, posted: Option<&str>| {
        held.map(str::trim).filter(|text| !text.is_empty()) != posted
    };
    let held_identifier = shown.details.and_then(identifier);
    let held_issuer = held_identifier
        .as_ref()
        .and_then(|held| held.issuer.as_deref());
    let held_id = held_identifier.as_ref().map(|held| held.id.as_str());
    let rename = party_name(&party).trim() != written.name;
    let retype = differs(
        type_text(shown.details).as_deref(),
        written.kind_text.as_deref(),
    );
    let readdress = differs(
        address_text(shown.contacts).as_deref(),
        written.address.as_deref(),
    );
    let reissue = differs(held_issuer, written.issuer.as_deref());
    // The form shows a person's identifier by its last characters, so an empty one keeps it.
    let id = match written.identifier.as_deref() {
        None if person => held_id.map(str::to_owned),
        posted => posted.map(str::to_owned),
    };
    let reidentify = differs(held_id, id.as_deref()) || (reissue && id.is_some());
    for (changed, field) in [
        (rename, Field::Name),
        (retype, Field::KindText),
        (reidentify, Field::Identifier),
        (readdress, Field::Address),
    ] {
        if changed && unwritable.contains(&field) {
            return Err(Unwritable::Fixed(field));
        }
    }

    let held = editable(&mut party);
    if rename {
        match full {
            Some((identity_node, element_node)) => {
                write_full_name(held.identities, identity_node, element_node, &written.name)?;
            }
            None => write_name(held.identities, &written.name)?,
        }
    }
    if retype {
        write_type(
            detail_items(held.details, Field::KindText)?,
            written.kind_text.as_deref(),
        );
    }
    if reidentify {
        let items = detail_items(held.details, Field::Identifier)?;
        match (id, stored_identifier(items)) {
            (Some(id), Some(stored)) => {
                stored.id = id;
                if reissue {
                    stored.issuer.clone_from(&written.issuer);
                }
            }
            (Some(id), None) => items.push(identifier_cluster(written.issuer.as_deref(), &id)),
            (None, _) => {
                remove(items, &holds_identifier);
            }
        }
    }
    if (retype || reidentify)
        && matches!(held.details, Some(ItemStructure::ItemTree(tree)) if tree.items.as_ref().is_none_or(Vec::is_empty))
    {
        *held.details = None;
    }
    if readdress {
        write_address(held.contacts, written.address.as_deref());
    }
    match (held.performer, &written.part_of) {
        (_, PartOf::Kept) => {}
        (Some(performer), PartOf::Named(actor)) => *performer = actor.reference(),
        (Some(_), PartOf::Nobody) => return Err(Unwritable::NoPerformer),
        (None, PartOf::Named(target)) => write_part_of(held.relationships, source, Some(target)),
        (None, PartOf::Nobody) => write_part_of(held.relationships, source, None),
    }
    Ok(party)
}

#[cfg(test)]
mod tests {
    use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
    use openehr_its::rest::generated::query::ResultSet;
    use openehr_rm::v1_2::demographic::party::Party;

    use super::edited;
    use crate::cdr::parties::{PartyKind, elements, identifier, parts, text_of};
    use crate::cdr::party::parties;
    use crate::cdr::party_name::party_name;
    use crate::cdr::party_write::{Field, PART_OF, PartOf, Referred, Unwritable, Written};
    use crate::views::party_form::Draft;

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
                identifier: Some(String::from("W4")),
                address: Some(String::from("Building C")),
                part_of: PartOf::Named(target),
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
            "the identifier the form posts as it was stays"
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
                part_of: PartOf::Nobody,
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
    /// What `party` becomes when its form is opened and saved with nothing
    /// changed, as canonical JSON beside `party`'s own.
    fn saved_untouched(party: &Party) -> (String, String) {
        let draft = Draft::of(party);
        let source = referred("1f00aa00-0000-4000-8000-000000000003", draft.kind);
        let written = Written {
            name: draft.name.trim().to_owned(),
            kind_text: draft.kind_text,
            issuer: draft.issuer,
            identifier: draft.identifier,
            address: draft.address,
            part_of: PartOf::Kept,
        };
        let saved = edited(party.clone(), &source, &written).expect("the party is written");
        (
            openehr_its::json::to_canonical_json(&saved),
            openehr_its::json::to_canonical_json(party),
        )
    }

    /// The stored organisation with `item` as the one item of its details.
    fn detailed(item: &str) -> Party {
        let mut party = stored(0);
        let item: openehr_rm::v1_2::data_structures::representation::item::Item =
            serde_json::from_str(item).expect("an ITEM");
        *super::detail_items(super::editable(&mut party).details, Field::KindText)
            .expect("a tree") = vec![item];
        party
    }

    #[test]
    fn every_stored_party_saved_untouched_is_the_party() {
        for row in 0..11 {
            let (saved, stored) = saved_untouched(&stored(row));
            assert_eq!(saved, stored, "the party at row {row}");
        }
    }

    #[test]
    fn a_coded_type_saved_untouched_stays_coded() {
        let party = detailed(
            r#"{"_type":"ELEMENT","archetype_node_id":"at0110","name":{"_type":"DV_TEXT","value":"Type"},"value":{"_type":"DV_CODED_TEXT","value":"Ward","defining_code":{"_type":"CODE_PHRASE","terminology_id":{"_type":"TERMINOLOGY_ID","value":"local"},"code_string":"at0111"}}}"#,
        );
        let (saved, stored) = saved_untouched(&party);
        assert_eq!(saved, stored);
    }

    #[test]
    fn a_type_of_a_null_flavour_saved_untouched_stays() {
        let party = detailed(
            r#"{"_type":"ELEMENT","archetype_node_id":"at0110","name":{"_type":"DV_TEXT","value":"Type"},"null_flavour":{"_type":"DV_CODED_TEXT","value":"unknown","defining_code":{"_type":"CODE_PHRASE","terminology_id":{"_type":"TERMINOLOGY_ID","value":"openehr"},"code_string":"253"}}}"#,
        );
        let (saved, stored) = saved_untouched(&party);
        assert_eq!(saved, stored);
    }

    #[test]
    fn an_identifier_of_an_assigner_alone_saved_untouched_gets_no_issuer() {
        let party = detailed(
            r#"{"_type":"ELEMENT","archetype_node_id":"at0001","name":{"_type":"DV_TEXT","value":"Identifier"},"value":{"_type":"DV_IDENTIFIER","assigner":"acme.assign","id":"X-1"}}"#,
        );
        let (saved, stored) = saved_untouched(&party);
        assert_eq!(saved, stored);
    }

    /// An element called `name` that holds the canonical JSON `value`.
    fn held(name: &str, value: &str) -> String {
        format!(
            r#"{{"_type":"ELEMENT","archetype_node_id":"at0110","name":{{"_type":"DV_TEXT","value":"{name}"}},{value}}}"#
        )
    }

    /// `item` inside a cluster.
    fn clustered(item: &str) -> String {
        format!(
            r#"{{"_type":"CLUSTER","archetype_node_id":"at0300","name":{{"_type":"DV_TEXT","value":"Kept together"}},"items":[{item}]}}"#
        )
    }

    /// A coded text.
    const CODED: &str = r#""value":{"_type":"DV_CODED_TEXT","value":"Ward","defining_code":{"_type":"CODE_PHRASE","terminology_id":{"_type":"TERMINOLOGY_ID","value":"local"},"code_string":"at0111"},"mappings":[{"_type":"TERM_MAPPING","match":"=","target":{"_type":"CODE_PHRASE","terminology_id":{"_type":"TERMINOLOGY_ID","value":"SNOMED-CT"},"code_string":"225746001"}}]}"#;

    /// No value, with the reason it is missing.
    const UNKNOWN: &str = r#""null_flavour":{"_type":"DV_CODED_TEXT","value":"unknown","defining_code":{"_type":"CODE_PHRASE","terminology_id":{"_type":"TERMINOLOGY_ID","value":"openehr"},"code_string":"253"}}"#;

    /// The stored organisation with one contact, whose address holds `item`.
    fn addressed(item: &str) -> Party {
        let mut party = stored(0);
        let item: super::Item = serde_json::from_str(item).expect("an ITEM");
        let mut contact = crate::cdr::party_write::contact("");
        for address in &mut contact.addresses {
            address.details =
                crate::cdr::party_write::tree("at0201", "Address", vec![item.clone()]);
        }
        *super::editable(&mut party).contacts = Some(super::NonEmptyVec::of(contact));
        party
    }

    #[test]
    fn a_part_in_any_stored_shape_saved_untouched_stays() {
        for party in [
            detailed(&clustered(&held("Type", CODED))),
            detailed(&clustered(&held("Type", UNKNOWN))),
            addressed(&held("Address", CODED)),
            addressed(&held("Address", UNKNOWN)),
            addressed(&clustered(&held("Address", CODED))),
            addressed(&held("Street", CODED)),
        ] {
            let (saved, stored) = saved_untouched(&party);
            assert_eq!(saved, stored);
        }
    }

    /// What the form posts of `party` with nothing changed.
    fn posted(party: &Party) -> Written {
        let draft = Draft::of(party);
        Written {
            name: draft.name,
            kind_text: draft.kind_text,
            issuer: draft.issuer,
            identifier: draft.identifier,
            address: draft.address,
            part_of: PartOf::Kept,
        }
    }

    /// `party` saved with `written`, a party of the hospital's id.
    fn saved(party: Party, written: &Written) -> Result<Party, Unwritable> {
        let source = referred(
            "1f00aa00-0000-4000-8000-000000000001",
            PartyKind::Organisation,
        );
        edited(party, &source, written)
    }

    #[test]
    fn a_changed_type_changes_nothing_else() {
        let party = addressed(&held("Address", CODED));
        let mut written = posted(&party);
        written.kind_text = Some(String::from("Clinic"));
        let changed = saved(party.clone(), &written).expect("the party is written");
        assert!(detail(&changed, "Type").is_some_and(|value| value.contains("Clinic")));
        let (before, after) = (parts(&party), parts(&changed));
        assert_eq!(after.contacts, before.contacts);
        assert_eq!(after.identities, before.identities);
        assert_eq!(after.relationships, before.relationships);
        assert_eq!(
            after.details.and_then(identifier),
            before.details.and_then(identifier)
        );
    }

    #[test]
    fn a_type_in_a_cluster_is_changed_where_it_stands() {
        let party = detailed(&clustered(&held("Type", CODED)));
        let mut written = posted(&party);
        written.kind_text = Some(String::from("Clinic"));
        let changed = saved(party, &written).expect("the party is written");
        let types = parts(&changed).details.map_or(0, |details| {
            elements(details)
                .into_iter()
                .filter(|element| text_of(&element.name) == "Type")
                .count()
        });
        assert_eq!(types, 1);
    }

    #[test]
    fn a_cleared_address_and_a_cleared_identifier_are_removed() {
        let party = addressed(&held("Address", CODED));
        let mut written = posted(&party);
        assert!(written.identifier.is_some() && written.address.is_some());
        written.address = None;
        written.identifier = None;
        written.issuer = None;
        let changed = saved(party, &written).expect("the party is written");
        let after = parts(&changed);
        assert_eq!(after.contacts, []);
        assert!(after.details.and_then(identifier).is_none());
    }

    #[test]
    fn an_empty_identifier_keeps_a_persons_own() {
        let person = stored(2);
        let mut written = posted(&person);
        assert_eq!(written.identifier, None, "the form shows its end alone");
        written.kind_text = Some(String::from("Physician"));
        let changed = edited(
            person.clone(),
            &referred("1f00aa00-0000-4000-8000-000000000003", PartyKind::Person),
            &written,
        )
        .expect("the person is written");
        assert_eq!(
            parts(&changed).details.and_then(identifier),
            parts(&person).details.and_then(identifier)
        );
    }

    #[test]
    fn a_part_the_form_cannot_carry_is_named_and_refused() {
        let unknown = detailed(&held("Type", UNKNOWN));
        assert_eq!(Draft::of(&unknown).fixed, [Field::KindText]);
        let mut written = posted(&unknown);
        written.kind_text = Some(String::from("Clinic"));
        assert_eq!(
            saved(unknown, &written),
            Err(Unwritable::Fixed(Field::KindText))
        );
        let person = stored(2);
        assert_eq!(
            Draft::of(&person).fixed,
            [Field::Name],
            "a name in three parts"
        );
        let mut written = posted(&person);
        written.name = String::from("Dr Pat Sample");
        assert_eq!(saved(person, &written), Err(Unwritable::Fixed(Field::Name)));
    }

    /// The access rules read a care relationship by its coded name and its
    /// period, so an edit of another part keeps both whole.
    #[test]
    fn a_care_relationship_keeps_its_codes_and_its_period_through_an_edit() {
        let coded = r#"{"_type":"PARTY_RELATIONSHIP","archetype_node_id":"openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.under_care_of.v2","uid":{"_type":"HIER_OBJECT_ID","value":"1e5f2a96-3b7c-4d8e-9f01-a2b3c4d5e6f7"},"name":{"_type":"DV_CODED_TEXT","value":"under_care_of","defining_code":{"_type":"CODE_PHRASE","terminology_id":{"_type":"TERMINOLOGY_ID","value":"openehr_access"},"code_string":"under_care_of"},"mappings":[{"_type":"TERM_MAPPING","match":"=","target":{"_type":"CODE_PHRASE","terminology_id":{"_type":"TERMINOLOGY_ID","value":"local"},"code_string":"care"}}]},"source":{"_type":"PARTY_REF","namespace":"demographic","type":"PERSON","id":{"_type":"HIER_OBJECT_ID","value":"1f00aa00-0000-4000-8000-000000000001"}},"target":{"_type":"PARTY_REF","namespace":"demographic","type":"GROUP","id":{"_type":"HIER_OBJECT_ID","value":"1f00aa00-0000-4000-8000-000000000002"}},"time_validity":{"_type":"DV_INTERVAL","lower":{"_type":"DV_DATE","value":"2026-12-16"},"upper":{"_type":"DV_DATE","value":"2026-12-31"},"lower_unbounded":false,"upper_unbounded":false,"lower_included":false,"upper_included":true}}"#;
        let mut party = stored(0);
        *super::editable(&mut party).relationships = Some(super::NonEmptyVec::of(
            serde_json::from_str(coded).expect("a PARTY_RELATIONSHIP"),
        ));
        let mut written = posted(&party);
        written.address = Some(String::from("Building C"));
        written.part_of = PartOf::Named(referred(
            "1f00aa00-0000-4000-8000-000000000006",
            PartyKind::Organisation,
        ));
        let changed = saved(party.clone(), &written).expect("the party is written");
        let after = parts(&changed).relationships;
        assert_eq!(after.len(), 2, "part of stands beside it");
        assert_eq!(after.first(), parts(&party).relationships.first());
    }
}
