// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The binding form of an ADL 1.4 archetype slot once it enters ADL 2.
//!
//! A slot keeps the semantics of the language its defining archetype was
//! written in. ADL 1.4 binds a lone `include` or `exclude` list
//! (`ADL1.4/master05-cadl.adoc` §Archetype Slots: the constraints "must be met
//! by archetypes in order to fill the slot"), where ADL 2 reads a lone list
//! as a recommendation (`ADL2/master04.3-cadl_complex_types.adoc` §Formal
//! Semantics of include and exclude Constraints). ADL 2 states the hard form
//! itself: "To make it a hard constraint, the following would be needed: …
//! `exclude archetype_id/value ∈ {/.*/}`". So a 1.4 slot with a lone list
//! gains the open opposite list where the 1.4 artefact enters the ADL 2
//! model, and every ADL 2 evaluator then reads it as binding.

use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_am::v2_4::aom2::constraint_model::archetype_slot::ArchetypeSlot;
use openehr_am::v2_4::aom2::constraint_model::c_complex_object::CComplexObject;
use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;
use openehr_am::v2_4::beom::core::assertion::Assertion;

/// The open slot assertion, which matches every archetype id.
const OPEN: &str = "archetype_id/value matches {/.*/}";

/// The open assertion as the slot parser builds it, so a bound slot prints as
/// an authored one would.
#[expect(
    clippy::expect_used,
    reason = "OPEN is a constant the slot grammar accepts, which \
              open_assertion_parses_as_one_assertion proves"
)]
fn open_assertion() -> Assertion {
    crate::rules::parse_slot_assertions(OPEN, crate::codes::NodeCoding::At)
        .ok()
        .and_then(|mut list| list.pop())
        .expect("the open slot assertion should always parse")
}

/// Gives every open slot of `archetype` that carries only an `include` or only
/// an `exclude` list the open opposite list, the ADL 2 hard form of the 1.4
/// binding reading.
///
/// NOTE: no specification governs this: our own design; ADL 2 and AM give no
/// rule for a 1.4 slot used in ADL 2, so the 1.4 reading travels in ADL 2's form.
pub(crate) fn bind_lone_lists(archetype: &mut Archetype) {
    if let Archetype::AuthoredArchetype(authored) = archetype {
        let definition = match authored.as_mut() {
            AuthoredArchetype::AuthoredArchetype(d) => &mut d.definition,
            AuthoredArchetype::Template(t) => &mut t.definition,
            AuthoredArchetype::OperationalTemplate(o) => &mut o.definition,
        };
        bind_in(definition);
    }
}

/// [`bind_lone_lists`] over one definition tree.
pub(crate) fn bind_in(definition: &mut CComplexObject) {
    let CComplexObject::CComplexObject(data) = definition else {
        return;
    };
    for child in data
        .attributes
        .iter_mut()
        .flatten()
        .flat_map(|attribute| attribute.children.iter_mut().flatten())
    {
        match child {
            CObject::ArchetypeSlot(slot) => bind_slot(slot),
            CObject::CComplexObject(complex) => bind_in(complex),
            _ => {}
        }
    }
}

/// Adds the open opposite list to a slot with exactly one list; a closed slot,
/// one with no list and one with both are left as they are.
fn bind_slot(slot: &mut ArchetypeSlot) {
    if slot.is_closed {
        return;
    }
    let stated = |list: &Option<Vec<Assertion>>| !list.as_ref().is_none_or(Vec::is_empty);
    match (stated(&slot.includes), stated(&slot.excludes)) {
        (true, false) => slot.excludes = Some(vec![open_assertion()]),
        (false, true) => slot.includes = Some(vec![open_assertion()]),
        (true, true) | (false, false) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{OPEN, open_assertion};

    #[test]
    fn open_assertion_parses_as_one_assertion() {
        let list = crate::rules::parse_slot_assertions(OPEN, crate::codes::NodeCoding::At)
            .expect("the open assertion parses");
        assert_eq!(list.len(), 1);
        assert_eq!(
            crate::rules::slot_assertion_regex(&open_assertion()),
            Some(".*")
        );
    }
}
