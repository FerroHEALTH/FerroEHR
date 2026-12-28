// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The name of a party: where its archetype puts a name in full, how the
//! name is read and how a changed one is written back.
//!
//! No specification governs the reading: RM `PARTY.identities` holds names
//! as archetyped structures, so the nodes are those of the CDR's default
//! definitions and the rest is our own design.

use openehr_base::containers::NonEmptyVec;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::representation::element::Element;
use openehr_rm::v1_2::data_structures::representation::item::Item;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_identity::PartyIdentity;

use crate::cdr::parties::{Parts, elements, parts, text_of};
use crate::cdr::party_edit::find;
use crate::cdr::party_write::{Field, Unwritable, element, text};
use crate::cdr::patients::NameUnknown;

/// The element that holds a name in full, by `PERSON` archetype concept: the
/// node id of the identity, then of the element, the same in every version
/// of the CDR's default definitions.
///
/// The patient's is the one of the CDR's default definition.
const FULL_NAMES: [(&str, &str, &str); 2] = [
    ("openEHR-DEMOGRAPHIC-PERSON.patient.v", "id6", "id8"),
    (
        "openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v",
        "id4",
        "id6",
    ),
];

/// The identity and element nodes that hold a full name in a party of
/// `archetype`, `None` for an archetype that gives it no place.
pub(crate) fn full_name_nodes(archetype: &str) -> Option<(&'static str, &'static str)> {
    FULL_NAMES
        .into_iter()
        .find(|(concept, _, _)| archetype.starts_with(concept))
        .map(|(_, identity, element)| (identity, element))
}

/// The full name `held` carries where its archetype puts one.
fn full_name<'a>(held: &Parts<'a>) -> Option<&'a str> {
    let (identity_node, element_node) = full_name_nodes(held.archetype)?;
    held.identities
        .iter()
        .filter(|identity| identity.archetype_node_id == identity_node)
        .flat_map(|identity| elements(&identity.details))
        .filter(|element| element.archetype_node_id == element_node)
        .find_map(|element| match element.value.as_deref()? {
            DataValue::DvText(text) => Some(text_of(text)),
            _ => None,
        })
}

/// The name of `party`: the name its identities hold, else its own name.
#[must_use]
pub fn party_name(party: &Party) -> String {
    identity_name(party).unwrap_or_else(|| text_of(parts(party).name).to_owned())
}

/// The name the identities of `party` hold: the full name its archetype
/// puts there, else the texts of the first identity joined; `None` when it
/// holds none, since its own name says its type (RM `PARTY.type()`).
#[must_use]
pub fn identity_name(party: &Party) -> Option<String> {
    let held = parts(party);
    if let Some(full) = full_name(&held) {
        return Some(full.to_owned());
    }
    let words: Vec<&str> = held
        .identities
        .first()
        .map_or_else(Vec::new, |identity| elements(&identity.details))
        .into_iter()
        .filter_map(|element| match element.value.as_deref()? {
            DataValue::DvText(text) => Some(text_of(text)),
            _ => None,
        })
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// The purposes that mark a person's legal identity, in the words of RM
/// demographic `PARTY_IDENTITY.purpose` and `PARTY.identities` and in Dutch, the
/// viewer's other language, compared without case.
const LEGAL: [&str; 3] = ["legal", "legal name", "wettelijke naam"];

/// The name the person `party` is shown under, `None` when its identities
/// hold no text.
///
/// It is the name of its only identity or of the only legal one, and there
/// the full name its archetype puts, or else the one text that holds the
/// words of every other: parts alone are not joined, since their order is the
/// archetype's.
///
/// # Errors
/// Returns why no name is shown when the identities hold one these rules do
/// not settle.
pub fn legal_name(party: &Party) -> Result<Option<String>, NameUnknown> {
    let held = parts(party);
    let nodes = full_name_nodes(held.archetype);
    let identities: Vec<&PartyIdentity> = held
        .identities
        .iter()
        .filter(|identity| nodes.is_none_or(|(node, _)| identity.archetype_node_id == node))
        .collect();
    let identity = match identities.as_slice() {
        [] => return Ok(None),
        [only] => *only,
        several => {
            let mut legal = several.iter().filter(|identity| {
                LEGAL.contains(&text_of(&identity.name).trim().to_lowercase().as_str())
            });
            match (legal.next(), legal.next()) {
                (Some(only), None) => *only,
                _ => return Err(NameUnknown::Several),
            }
        }
    };
    let texts: Vec<(&str, &str)> = elements(&identity.details)
        .into_iter()
        .filter_map(|element| match element.value.as_deref()? {
            DataValue::DvText(text) => {
                Some((element.archetype_node_id.as_str(), text_of(text).trim()))
            }
            _ => None,
        })
        .filter(|(_, text)| !text.is_empty())
        .collect();
    let whole = match nodes {
        Some((_, node)) => texts.iter().find(|(at, _)| *at == node),
        None => texts
            .iter()
            .find(|(_, name)| texts.iter().all(|(_, part)| holds_words(name, part))),
    };
    match whole {
        Some((_, name)) => Ok(Some((*name).to_owned())),
        None if texts.is_empty() => Ok(None),
        None => Err(NameUnknown::Parts),
    }
}

/// The elements of `identity` that hold a text.
fn texts(identity: &PartyIdentity) -> usize {
    elements(&identity.details)
        .into_iter()
        .filter(|element| matches!(element.value.as_deref(), Some(DataValue::DvText(_))))
        .count()
}

/// Whether the form can write another name into the party `held`: where its
/// archetype puts a full name, or as the one text of its first identity.
///
/// A name in several parts of no such archetype is none: the form holds one
/// name, so it cannot tell which part the new words are.
pub(crate) fn name_is_whole(held: &Parts<'_>) -> bool {
    let tree = |identity: &PartyIdentity| matches!(identity.details, ItemStructure::ItemTree(_));
    match full_name_nodes(held.archetype) {
        Some((node, _)) => held
            .identities
            .iter()
            .any(|identity| identity.archetype_node_id == node && tree(identity)),
        None => held
            .identities
            .first()
            .is_some_and(|identity| tree(identity) && texts(identity) <= 1),
    }
}

/// Writes `name` as the one text of the first of `identities`, or adds the
/// element that holds it.
pub(crate) fn write_name(
    identities: &mut NonEmptyVec<PartyIdentity>,
    name: &str,
) -> Result<(), Unwritable> {
    let Some(ItemStructure::ItemTree(tree)) =
        identities.first_mut().map(|identity| &mut identity.details)
    else {
        return Err(Unwritable::Fixed(Field::Name));
    };
    let items = tree.items.get_or_insert_with(Vec::new);
    let is = |element: &Element| matches!(element.value.as_deref(), Some(DataValue::DvText(_)));
    let value = DataValue::DvText(text(name));
    match find(items, &is) {
        Some(held) => held.value = Some(Box::new(value)),
        None => items.push(element("at0003", "Name", value)),
    }
    Ok(())
}

/// Whether the words of `part` stand together in `name`.
fn holds_words(name: &str, part: &str) -> bool {
    let name: Vec<&str> = name.split_whitespace().collect();
    let part: Vec<&str> = part.split_whitespace().collect();
    !part.is_empty() && name.windows(part.len()).any(|words| words == part)
}

/// Writes `name` as the full name at `element_node` of the identity at
/// `identity_node`, and keeps the other parts of the name, such as the given
/// and the family name, that `name` still holds.
///
/// A part the new name no longer holds is removed: the form holds one name,
/// so the viewer cannot tell which part the new words are.
pub(crate) fn write_full_name(
    identities: &mut NonEmptyVec<PartyIdentity>,
    identity_node: &str,
    element_node: &str,
    name: &str,
) -> Result<(), Unwritable> {
    let is_full =
        |item: &Item| matches!(item, Item::Element(held) if held.archetype_node_id == element_node);
    let holds_full = |identity: &PartyIdentity| match &identity.details {
        ItemStructure::ItemTree(tree) => tree.items.iter().flatten().any(is_full),
        _ => false,
    };
    let of_node = |identity: &PartyIdentity| identity.archetype_node_id == identity_node;
    let at = identities
        .iter()
        .position(|identity| of_node(identity) && holds_full(identity))
        .or_else(|| identities.iter().position(of_node))
        .ok_or(Unwritable::Fixed(Field::Name))?;
    let Some(ItemStructure::ItemTree(tree)) =
        identities.get_mut(at).map(|identity| &mut identity.details)
    else {
        return Err(Unwritable::Fixed(Field::Name));
    };
    let items = tree.items.get_or_insert_with(Vec::new);
    items.retain(|item| match item {
        Item::Element(part) if part.archetype_node_id != element_node => {
            match part.value.as_deref() {
                Some(DataValue::DvText(held)) => holds_words(name, text_of(held)),
                _ => true,
            }
        }
        _ => true,
    });
    let value = DataValue::DvText(text(name));
    let full = items.iter_mut().find_map(|item| match item {
        Item::Element(held) if held.archetype_node_id == element_node => Some(held),
        _ => None,
    });
    match full {
        Some(held) => held.value = Some(Box::new(value)),
        None => items.insert(0, element(element_node, "Full name", value)),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
    use openehr_its::rest::generated::query::ResultSet;
    use openehr_rm::v1_2::data_types::text::dv_text::DvText;

    use super::{DataValue, Item, ItemStructure, Party, elements, parts, party_name, text_of};
    use crate::cdr::parties::PartyKind;
    use crate::cdr::party_edit::edited;
    use crate::cdr::party_write::{PartOf, Referred, Written};

    /// The party of the invented page at `index`.
    fn party(index: usize) -> Party {
        let set: ResultSet =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/parties.json"))
                .expect("a result set");
        crate::cdr::party::parties(&set)
            .expect("a page of parties")
            .into_iter()
            .nth(index)
            .expect("a party")
    }

    #[test]
    fn a_full_name_beside_its_parts_is_the_name_a_patient_has() {
        let patients = include_str!("../../tests/fixtures/cdr/patient-persons.json");
        let name = party_name(&party(6));
        assert_eq!(
            name,
            "Maximiliane-Charlotte van den Bergh-Oosterhuis de la Fontaine-Example"
        );
        assert!(patients.contains(&format!("\"value\": \"{name}\"")));
    }

    /// The person of the invented page at `index`, of `archetype`, with each
    /// element of its name called `called`.
    fn person(index: usize, archetype: &str, called: &str) -> Party {
        let Party::Person(mut person) = party(index) else {
            panic!("the party is a person");
        };
        archetype.clone_into(&mut person.archetype_node_id);
        for identity in &mut person.identities {
            let ItemStructure::ItemTree(tree) = &mut identity.details else {
                panic!("the name is a tree");
            };
            for item in tree.items.iter_mut().flatten() {
                if let Item::Element(element) = item
                    && let DvText::DvText(plain) = &mut element.name
                {
                    called.clone_into(&mut plain.value);
                }
            }
        }
        Party::Person(person)
    }

    #[test]
    fn a_full_name_is_found_by_its_node_and_not_by_what_it_is_called() {
        for version in ["v1.0.0", "v2.0.0", "v3", "v3.0.0"] {
            let archetype = format!("openEHR-DEMOGRAPHIC-PERSON.patient.{version}");
            assert_eq!(
                party_name(&person(6, &archetype, "Volledige naam")),
                party_name(&party(6)),
                "{archetype}"
            );
        }
    }

    #[test]
    fn an_archetype_that_gives_no_full_name_node_has_its_texts_joined() {
        assert_eq!(
            party_name(&person(
                2,
                "openEHR-DEMOGRAPHIC-PERSON.person.v1",
                "Full name"
            )),
            "Dr Pat Example"
        );
    }

    #[test]
    fn the_parts_of_a_name_are_joined_without_a_full_name() {
        assert_eq!(party_name(&party(2)), "Dr Pat Example");
    }

    #[test]
    fn a_party_whose_identity_holds_no_text_goes_by_its_own_name() {
        let Party::Person(mut person) = party(2) else {
            panic!("the third party is a person");
        };
        for identity in &mut person.identities {
            if let ItemStructure::ItemTree(tree) = &mut identity.details {
                tree.items = None;
            }
        }
        assert_eq!(party_name(&Party::Person(person)), "person");
    }

    /// The patient of the invented page, renamed to `name`.
    fn renamed_patient(name: &str) -> Party {
        edited(
            party(6),
            &Referred {
                uid: HierObjectId::new("1f00aa00-0000-4000-8000-000000000007").expect("a uuid"),
                kind: PartyKind::Person,
            },
            &Written {
                name: String::from(name),
                kind_text: None,
                issuer: None,
                identifier: None,
                address: None,
                part_of: PartOf::Kept,
            },
        )
        .expect("the patient is written")
    }

    /// The node and text of each part of the name of `party`.
    fn name_parts(party: &Party) -> Vec<(String, String)> {
        parts(party)
            .identities
            .iter()
            .flat_map(|identity| elements(&identity.details))
            .filter_map(|element| match element.value.as_deref()? {
                DataValue::DvText(text) => {
                    Some((element.archetype_node_id.clone(), text_of(text).to_owned()))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_renamed_patient_keeps_the_nodes_of_its_archetype_and_the_parts_that_still_hold() {
        let name = "Maximiliane-Charlotte Example";
        let changed = renamed_patient(name);
        assert_eq!(party_name(&changed), name);
        assert_eq!(
            name_parts(&changed),
            [
                (String::from("id8"), String::from(name)),
                (String::from("id9"), String::from("Maximiliane-Charlotte")),
            ]
        );
    }

    #[test]
    fn a_part_of_a_longer_word_is_no_part_of_the_name() {
        let changed = renamed_patient("Maximiliane-Charlottes Example");
        assert_eq!(
            name_parts(&changed),
            [(
                String::from("id8"),
                String::from("Maximiliane-Charlottes Example")
            )]
        );
    }
}
