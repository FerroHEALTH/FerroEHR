// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

#![allow(
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    let_underscore_drop,
    reason = "integration-test assertions, diagnostics and fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]
//! Tests for the generated static RM attribute/type model (`openehr_rm::v1_2::model`,
//! the AQL planner's oracle). These assert behaviour the
//! planner relies on: inheritance-aware attribute resolution, descendant/ancestor
//! sets, container multiplicity, and the node-codec structure classification.

use openehr_rm::v1_2::model::{
    Container, PRIMITIVE_TYPES_PACKAGE, ancestors, attribute, attributes, class, classes,
    conforms_to_ordered, descendants, is_a, is_foundation_type, is_primitive, is_structure_root,
};

#[test]
fn inherited_attribute_resolves_through_the_hierarchy() {
    // LOCATABLE.name resolves for OBSERVATION (ancestor-flattened attributes).
    let name = attribute("OBSERVATION", "name").expect("OBSERVATION.name");
    assert_eq!(name.declared_type, "DV_TEXT");
    assert_eq!(name.container, Container::None);
    assert!(name.is_mandatory);

    // OBSERVATION.data : HISTORY (single, mandatory).
    let data = attribute("OBSERVATION", "data").expect("OBSERVATION.data");
    assert_eq!(data.declared_type, "HISTORY");
    assert_eq!(data.container, Container::None);

    // The flattened attribute set includes both own and inherited attributes.
    let names: Vec<&str> = attributes("OBSERVATION").map(|a| a.name).collect();
    assert!(names.contains(&"name")); // inherited from LOCATABLE
    assert!(names.contains(&"data")); // own
}

#[test]
fn event_context_is_pathable_not_locatable() {
    // EVENT_CONTEXT inherits PATHABLE, not LOCATABLE, so `name` does NOT resolve.
    assert!(class("EVENT_CONTEXT").is_some());
    assert!(
        attribute("EVENT_CONTEXT", "name").is_none(),
        "EVENT_CONTEXT must not inherit LOCATABLE.name"
    );
    assert!(is_a("EVENT_CONTEXT", "PATHABLE"));
    assert!(!is_a("EVENT_CONTEXT", "LOCATABLE"));
}

#[test]
fn entry_descendants_are_the_concrete_entry_subtypes() {
    let d = descendants("ENTRY");
    for c in [
        "OBSERVATION",
        "EVALUATION",
        "INSTRUCTION",
        "ACTION",
        "ADMIN_ENTRY",
    ] {
        assert!(d.contains(&c), "descendants(ENTRY) missing {c}: {d:?}");
    }
    // ENTRY and CARE_ENTRY are abstract → excluded from the concrete descendant set.
    assert!(!d.contains(&"ENTRY"));
    assert!(!d.contains(&"CARE_ENTRY"));
}

#[test]
fn is_a_walks_the_ancestor_chain() {
    assert!(is_a("DV_CODED_TEXT", "DATA_VALUE"));
    assert!(is_a("DV_CODED_TEXT", "DV_TEXT"));
    assert!(is_a("DV_CODED_TEXT", "DV_CODED_TEXT")); // reflexive
    assert!(!is_a("DV_TEXT", "DV_CODED_TEXT")); // not the other way

    // ancestors() exposes the transitive chain.
    let anc = ancestors("OBSERVATION");
    for a in [
        "CARE_ENTRY",
        "ENTRY",
        "CONTENT_ITEM",
        "LOCATABLE",
        "PATHABLE",
    ] {
        assert!(
            anc.contains(&a),
            "ancestors(OBSERVATION) missing {a}: {anc:?}"
        );
    }
}

#[test]
fn container_multiplicity_is_recorded() {
    let content = attribute("COMPOSITION", "content").expect("COMPOSITION.content");
    assert_eq!(content.container, Container::List);
    assert_eq!(content.declared_type, "CONTENT_ITEM");

    // A generic list attribute reduces to its item root, tagged List.
    let events = attribute("HISTORY", "events").expect("HISTORY.events");
    assert_eq!(events.container, Container::List);
    assert_eq!(events.declared_type, "EVENT");
}

#[test]
fn generic_parameters_resolve_to_their_bound() {
    // DV_INTERVAL<T: DV_ORDERED>: `lower`/`upper` are the bare param T → DV_ORDERED,
    // and the model keeps the parameter they are written as.
    let lower = attribute("DV_INTERVAL", "lower").expect("DV_INTERVAL.lower");
    assert_eq!(lower.declared_type, "DV_ORDERED");
    assert_eq!(lower.formal, Some("T"));
    // A class binding (X_VERSIONED_COMPOSITION : X_VERSIONED_OBJECT<COMPOSITION>)
    // is recorded as the bound class, with no formal parameter left.
    let versions =
        attribute("X_VERSIONED_COMPOSITION", "versions").expect("X_VERSIONED_COMPOSITION.versions");
    assert!(versions.type_params.iter().all(|p| p.formal.is_none()));
    assert_eq!(
        attribute("DV_QUANTITY", "magnitude").map(|a| a.formal),
        Some(None)
    );
    let upper = attribute("DV_INTERVAL", "upper").expect("DV_INTERVAL.upper");
    assert_eq!(upper.declared_type, "DV_ORDERED");
}

/// RM `UML/classes/org.openehr.rm.data_types.reference_range.adoc` heads the
/// class `REFERENCE_RANGE<T>`, and its range is the one attribute `T` reaches
/// (the generator restores `DV_INTERVAL<T>`, tracker issue #5196); likewise
/// `IMPORTED_VERSION<T>.item` is an `ORIGINAL_VERSION<T>`. Both generations.
#[test]
fn an_elided_generic_argument_is_restored_in_both_generations() {
    macro_rules! restored {
        ($($model:ident)::+) => {{
            let range = $($model)::+::attribute("REFERENCE_RANGE", "range")
                .expect("REFERENCE_RANGE.range");
            assert_eq!(range.declared_type, "DV_INTERVAL");
            let args: Vec<(&str, Option<&str>)> =
                range.type_params.iter().map(|p| (p.name, p.formal)).collect();
            assert_eq!(args, [("DV_ORDERED", Some("T"))]);
            let item = $($model)::+::attribute("IMPORTED_VERSION", "item")
                .expect("IMPORTED_VERSION.item");
            assert_eq!(item.declared_type, "ORIGINAL_VERSION");
            let args: Vec<(&str, Option<&str>)> =
                item.type_params.iter().map(|p| (p.name, p.formal)).collect();
            assert_eq!(args, [("Any", Some("T"))]);
        }};
    }
    restored!(openehr_rm::v1_1::model);
    restored!(openehr_rm::v1_2::model);
}

#[test]
fn is_structure_root_matches_the_node_codec() {
    // Mirrors ferroehr::storage::codec::STRUCTURE_TYPES.
    for t in [
        "COMPOSITION",
        "EHR_STATUS",
        "FOLDER",
        "EVENT_CONTEXT",
        "SECTION",
        "OBSERVATION",
        "EVALUATION",
        "INSTRUCTION",
        "ACTION",
        "ACTIVITY",
        "HISTORY",
        "POINT_EVENT",
        "INTERVAL_EVENT",
        "ITEM_TREE",
        "CLUSTER",
        "ELEMENT",
        "FEEDER_AUDIT",
    ] {
        assert!(is_structure_root(t), "{t} should be a structure root");
    }
    // Data values, references, demographics, and EHR itself are NOT node roots.
    for t in [
        "DV_TEXT",
        "DV_CODED_TEXT",
        "CODE_PHRASE",
        "PARTY_IDENTIFIED",
        "EHR",
        "DV_QUANTITY",
    ] {
        assert!(!is_structure_root(t), "{t} should NOT be a structure root");
    }
}

/// The primitive types are model classes in the BASE `primitive_types` package:
/// the BASE `foundation_types` master03 §Overview table (`Octet`, `Character`,
/// `Boolean`, `Integer`, `Integer64`, `Real`, `Double`, `String`) plus `Uri`
/// and, since BASE 1.3.0 (SPECBASE-49), `Hrid`, the `String` subtypes the
/// package also declares. The abstract markers of the
/// same package (`Ordered`, `Numeric`, …) are not primitives.
#[test]
fn the_primitives_are_the_concrete_classes_of_the_primitive_types_package() {
    let mut primitives: Vec<&str> = classes()
        .filter(|c| is_primitive(c.name))
        .map(|c| c.name)
        .collect();
    primitives.sort_unstable();
    assert_eq!(
        primitives,
        [
            "Boolean",
            "Character",
            "Double",
            "Hrid",
            "Integer",
            "Integer64",
            "Octet",
            "Real",
            "String",
            "Uri"
        ]
    );
    for marker in ["Ordered", "Numeric", "Ordered_Numeric", "Comparable"] {
        let c = class(marker).expect("the marker is a model class");
        assert_eq!(c.package, PRIMITIVE_TYPES_PACKAGE, "{marker}");
        assert!(c.is_abstract && !is_primitive(marker), "{marker}");
    }
    assert!(!is_primitive("DV_TEXT") && !is_primitive("Iso8601_date_time"));
    assert_eq!(
        class("OBSERVATION").map(|c| c.package),
        Some("org.openehr.rm.composition.content.entry")
    );
}

/// `Ordered` conformance follows the BMM ancestry: `DV_ORDERED` and every
/// subtype, the ordered primitives (`Integer` through `Ordered_Numeric`), and
/// the ISO 8601 types; never `Boolean`, `DV_TEXT` or `DV_BOOLEAN`.
#[test]
fn ordered_conformance_follows_the_bmm_ancestry() {
    for ordered in [
        "Ordered",
        "DV_ORDERED",
        "DV_QUANTITY",
        "DV_COUNT",
        "DV_DATE_TIME",
        "DV_ORDINAL",
        "DV_SCALE",
        "DV_PROPORTION",
        "Integer",
        "Integer64",
        "Real",
        "Double",
        "String",
        "Uri",
        "Character",
        "Octet",
        "Iso8601_date_time",
    ] {
        assert!(conforms_to_ordered(ordered), "{ordered}");
    }
    for unordered in ["Boolean", "DV_TEXT", "DV_BOOLEAN", "DV_CODED_TEXT", "Any"] {
        assert!(!conforms_to_ordered(unordered), "{unordered}");
    }
    assert!(ancestors("DV_ORDERED").contains(&"Ordered"));
    assert!(ancestors("Integer").contains(&"Ordered_Numeric"));
    // Every concrete descendant of `DV_ORDERED` conforms, by construction.
    for d in descendants("DV_ORDERED") {
        assert!(conforms_to_ordered(d), "{d}");
    }
}

/// A reference-typed attribute names the class the RM text says it points to,
/// through inheritance, and none where the text leaves the target open.
#[test]
fn reference_attributes_name_their_rm_target() {
    let target = |class: &str, attr: &str| {
        attribute(class, attr)
            .unwrap_or_else(|| panic!("{class}.{attr} is in the model"))
            .ref_target
    };
    assert_eq!(target("EHR", "ehr_status"), Some("EHR_STATUS"));
    assert_eq!(target("EHR", "ehr_access"), Some("EHR_ACCESS"));
    assert_eq!(target("EHR", "compositions"), Some("VERSIONED_COMPOSITION"));
    assert_eq!(target("EHR", "contributions"), Some("CONTRIBUTION"));
    assert_eq!(target("EHR", "directory"), Some("FOLDER"));
    assert_eq!(target("EHR", "tags"), Some("ITEM_TAG"));
    // Inherited from VERSION.
    assert_eq!(
        target("ORIGINAL_VERSION", "contribution"),
        Some("CONTRIBUTION")
    );
    assert_eq!(
        target("PARTY_RELATIONSHIP", "target"),
        Some("VERSIONED_PARTY")
    );
    assert_eq!(
        target("INSTRUCTION_DETAILS", "instruction_id"),
        Some("INSTRUCTION")
    );
    // The text names no single class.
    assert_eq!(target("VERSIONED_COMPOSITION", "owner_id"), None);
    assert_eq!(target("FOLDER", "items"), None);
    // Not a reference.
    assert_eq!(target("EHR", "ehr_id"), None);
    // Every named target is a model class, and only reference-typed
    // attributes carry one.
    for c in classes() {
        for a in c.attributes {
            if let Some(t) = a.ref_target {
                assert!(class(t).is_some(), "{}.{} → {t}", c.name, a.name);
                assert!(is_a(a.declared_type, "OBJECT_REF"), "{}.{}", c.name, a.name);
            }
        }
    }
}

/// The foundation types are the classes of the BASE `foundation_types`
/// packages: value types, never RM content.
#[test]
fn foundation_types_are_the_base_foundation_packages() {
    for t in [
        "Any",
        "Integer",
        "String",
        "Ordered",
        "List",
        "Interval",
        "Iso8601_date_time",
    ] {
        assert!(is_foundation_type(t), "{t}");
    }
    for t in [
        "DV_TEXT",
        "OBJECT_REF",
        "CODE_PHRASE",
        "PROPORTION_KIND",
        "OBSERVATION",
    ] {
        assert!(!is_foundation_type(t), "{t}");
    }
}

#[test]
fn every_class_and_enumeration_is_found_by_its_name_and_no_other() {
    for name in classes().map(|c| c.name) {
        assert_eq!(class(name).map(|c| c.name), Some(name));
    }
    for name in openehr_rm::v1_1::model::classes().map(|c| c.name) {
        assert_eq!(
            openehr_rm::v1_1::model::class(name).map(|c| c.name),
            Some(name)
        );
    }
    for absent in [
        "",
        "X",
        "observation",
        "OBSERVATIOM",
        "OBSERVATION ",
        "DV_TEXTX",
    ] {
        assert!(class(absent).is_none(), "{absent}");
        assert!(openehr_rm::v1_1::model::class(absent).is_none(), "{absent}");
    }
    let kind = openehr_rm::v1_2::model::enumeration("PROPORTION_KIND").expect("PROPORTION_KIND");
    assert_eq!(kind.name, "PROPORTION_KIND");
    assert!(openehr_rm::v1_2::model::enumeration("PROPORTION_KINDS").is_none());
    assert!(openehr_rm::v1_2::model::enumeration("PROPORTION_KINE").is_none());
}

#[test]
fn a_function_with_parameters_carries_its_signature_through_inheritance() {
    // RM `DV_ORDERED.is_strictly_comparable_to(other: DV_ORDERED): Boolean`,
    // inherited by `DV_QUANTITY`.
    let f = openehr_rm::v1_2::model::function("DV_QUANTITY", "is_strictly_comparable_to")
        .expect("DV_QUANTITY inherits is_strictly_comparable_to");
    let [other] = f.parameters else {
        panic!("one parameter: {:?}", f.parameters);
    };
    assert_eq!(other.name, "other");
    assert_eq!(other.param_type.name, "DV_ORDERED");
    assert_eq!(f.result.name, "Boolean");
    assert!(!f.is_nullable);
    let quantity = class("DV_QUANTITY").expect("DV_QUANTITY");
    assert!(quantity.function("is_strictly_comparable_to").is_some());
    // A function with no parameters is a function too, beside its computed
    // attribute row.
    assert!(quantity.functions.iter().any(|f| f.parameters.is_empty()));
}

/// A refusal names the type the attribute declares, and at the root of a tree
/// the class of what stands there.
#[test]
fn a_refusal_names_what_was_declared() {
    use openehr_rm::v1_2::access::{AccessError, RmValue, construct, finish};
    use openehr_rm::v1_2::data_types::basic::dv_boolean::DvBoolean;

    let mut wrong = construct("DV_BOOLEAN").expect("a concrete class");
    wrong
        .set("value", RmValue::String("synthetic".to_owned()))
        .expect("the attribute is declared");
    let refused = finish::<DvBoolean>(wrong).expect_err("a text is no flag");
    assert!(
        matches!(
            &refused,
            AccessError::NotConforming { rm_type: "DV_BOOLEAN", attribute, declared: "Boolean", .. }
                if attribute == "value"
        ),
        "{refused}"
    );

    let other = construct("CLUSTER").expect("a concrete class");
    let refused = finish::<DvBoolean>(other).expect_err("a CLUSTER is no DV_BOOLEAN");
    assert!(
        matches!(
            &refused,
            AccessError::NotConforming { rm_type: "CLUSTER", attribute, declared: "CLUSTER", .. }
                if attribute.is_empty()
        ),
        "{refused}"
    );
}
