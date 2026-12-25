// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored artefacts whose place in the specialisation graph is unknown,
//! and the queries whose answer one of them could make smaller (#8191).

use openehr_rm::v1_2::model;

use super::{ArchetypeKey, ArchetypeLineage, QueriedArchetype, ReferenceForm, decompose_hrid};

/// A stored artefact whose specialisation parent does not read, or whose own
/// identifier does not.
///
/// The first holds data that a query on its parent asks for, and nobody knows
/// which archetype that is. The second is named by no query and by no other
/// artefact, so no answer lacks it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unplaced {
    /// The identifier the artefact is stored under.
    pub artefact: String,
    /// The parent it declares, as written.
    pub parent: String,
    /// The interface the artefact's own identifier names, when it reads.
    pub(super) key: Option<ArchetypeKey>,
}

impl Unplaced {
    /// Whether the artefact's own identifier reads, so that a query can miss
    /// its data.
    #[must_use]
    pub const fn is_named(&self) -> bool {
        self.key.is_some()
    }
}

impl crate::memory::Weigh for Unplaced {
    fn heap(&self) -> usize {
        self.artefact
            .heap()
            .saturating_add(self.parent.heap())
            .saturating_add(self.key.heap())
    }
}

impl ArchetypeLineage {
    /// The stored artefacts whose place in the graph is unknown.
    #[must_use]
    pub fn unplaced(&self) -> &[Unplaced] {
        &self.unplaced
    }

    /// The artefact that keeps the archetype `value` from being answered in
    /// full: one that may specialise it, and nobody knows whether it does.
    ///
    /// An archetype's RM class conforms to that of its parent (AM AOM2
    /// master04.5, VSONCT), so an artefact of a class that does not conform to
    /// the queried one is no descendant. Neither is the queried archetype
    /// itself, nor one it descends from. The `-` in a concept says nothing of an
    /// AOM2-era identifier (BASE Artefact Identification §Legacy ADL 1.4
    /// Semantics); a query in the ADL 1.4 form selects such a concept by its name
    /// alone, so it has that data whatever the parent is.
    #[must_use]
    pub fn in_the_way(&self, value: &str) -> Option<&Unplaced> {
        if self.unplaced.is_empty() {
            return None;
        }
        let queried = decompose_hrid(value)?;
        self.unplaced.iter().find(|unplaced| {
            unplaced.key.as_ref().is_some_and(|key| {
                may_specialise(key, &queried.key)
                    && !self.selected_by_name(key, &queried)
                    && !self
                        .descendants(key, ReferenceForm::Interface)
                        .contains_key(&queried.key)
            })
        })
    }

    /// Whether a query for `queried` selects the data of `key` by its name, and
    /// `key` has no descendant that only the graph would lead to.
    fn selected_by_name(&self, key: &ArchetypeKey, queried: &QueriedArchetype) -> bool {
        queried.legacy_form
            && key.namespace.is_none()
            && key.entity == queried.key.entity
            && key.major == queried.key.major
            && key
                .concept
                .strip_prefix(queried.key.concept.as_str())
                .is_some_and(|rest| rest.starts_with('-'))
            && !self.children.contains_key(key)
    }
}

/// Whether an archetype of the interface `child` may specialise one of
/// `parent`, by the RM classes the two are of.
fn may_specialise(child: &ArchetypeKey, parent: &ArchetypeKey) -> bool {
    let class = |key: &ArchetypeKey| {
        key.entity
            .rsplit('-')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase()
    };
    let (of_child, of_parent) = (class(child), class(parent));
    child != parent
        && (of_child == of_parent || model::ancestors(&of_child).contains(&of_parent.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An artefact whose parent does not read stands in the way of each
    /// archetype it may specialise, by class, and of no other.
    #[test]
    fn an_unread_parent_stands_in_the_way_of_what_it_may_specialise() {
        let artefact = "openEHR-EHR-OBSERVATION.res_child.v1.0.0";
        let lineage = ArchetypeLineage::from_parent_edges([
            (artefact, "damaged"),
            (
                "openEHR-EHR-OBSERVATION.res_grandchild.v1.0.0",
                "openEHR-EHR-OBSERVATION.res_child.v1",
            ),
        ]);
        let named = |value: &str| {
            lineage
                .in_the_way(value)
                .map(|found| found.artefact.as_str())
        };
        for value in [
            "openEHR-EHR-OBSERVATION.lab_result.v1",
            "org.a::openEHR-EHR-OBSERVATION.lab_result.v2.1.0",
            "openEHR-EHR-CARE_ENTRY.any_entry.v1",
            "openEHR-EHR-ENTRY.any_entry.v1",
        ] {
            assert_eq!(named(value), Some(artefact), "{value}");
        }
        for value in [
            "openEHR-EHR-EVALUATION.diagnosis.v1",
            "openEHR-EHR-COMPOSITION.encounter.v1",
            "openEHR-EHR-POINT_EVENT.any_event.v1",
            artefact,
            "openEHR-EHR-OBSERVATION.res_grandchild.v1",
            "at0001",
        ] {
            assert_eq!(named(value), None, "{value}");
        }
    }

    /// A query in the ADL 1.4 form selects a hyphenated concept by its name, so
    /// an unread parent of that artefact takes nothing from it, unless the
    /// artefact has descendants of its own.
    #[test]
    fn a_legacy_query_has_a_hyphenated_concept_by_its_name() {
        let child = "openEHR-EHR-OBSERVATION.lab_result-hba1c.v1";
        let query = "openEHR-EHR-OBSERVATION.lab_result.v1";
        let alone = ArchetypeLineage::from_parent_edges([(child, "damaged")]);
        assert_eq!(alone.in_the_way(query), None);
        assert!(
            alone.in_the_way("openEHR-EHR-OBSERVATION.lab.v1").is_some(),
            "another concept does not select it"
        );
        let with_child = ArchetypeLineage::from_parent_edges([
            (child, "damaged"),
            ("openEHR-EHR-OBSERVATION.glycation.v1.0.0", child),
        ]);
        assert!(with_child.in_the_way(query).is_some());
    }

    /// An artefact whose own identifier does not read is named by no query, so
    /// it is kept for the operator and stands in nobody's way.
    #[test]
    fn an_artefact_with_no_readable_id_stands_in_nobodys_way() {
        let parent = "openEHR-EHR-OBSERVATION.lipid_panel.v1.0.0";
        let lineage = ArchetypeLineage::from_parent_edges([("not an hrid", parent)]);
        assert!(lineage.is_empty());
        assert_eq!(lineage.in_the_way(parent), None);
        let [unplaced] = lineage.unplaced() else {
            panic!("{:?}", lineage.unplaced());
        };
        assert_eq!(unplaced.artefact, "not an hrid");
        assert!(!unplaced.is_named());
        let key = decompose_hrid(parent).expect("an archetype id").key;
        assert!(
            lineage
                .descendants(&key, ReferenceForm::Interface)
                .is_empty()
        );
    }

    /// Every version form the HRID grammar admits reads, a release candidate
    /// among them, so no artefact an upload accepts is unplaced.
    #[test]
    fn every_version_form_of_an_artefact_reads() {
        for version in [
            "1",
            "1.2",
            "1.2.3",
            "1.2.3-rc",
            "1.2.3-rc.4",
            "1.2.3-alpha",
            "1.2.3-beta.2",
        ] {
            let artefact = format!("org.a::openEHR-EHR-OBSERVATION.hdl_result.v{version}");
            let parent = "openEHR-EHR-OBSERVATION.lipid_panel.v1";
            let lineage = ArchetypeLineage::from_parent_edges([(artefact.as_str(), parent)]);
            assert!(!lineage.is_empty(), "{version}");
            assert_eq!(lineage.unplaced(), [], "{version}");
        }
    }
}
