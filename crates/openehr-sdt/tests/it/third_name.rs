// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! A node under the id of siblings that all have a fixed name, whose own name
//! is none of theirs.
//!
//! An attribute with objects takes no node that conforms to none of them (AOM 1.4
//! `c_attribute.adoc`, `any_allowed`), and the name is a constraint of each.

use openehr_base::v1_3::base_types::identification::archetype_id::ArchetypeId;
use openehr_its::opt14;
use openehr_its::opt14::types::{
    ArchetypeTerm, CArchetypeRoot, CAttribute, CCodePhrase, CComplexObject, CMultipleAttribute,
    CObject, CSingleAttribute, Cardinality, Intervalofinteger,
};
use openehr_sdt::flat::convert::{composition_from_flat, composition_to_flat};
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::validation::{
    validate_archetype_conformance, validate_archetype_conformance_incomplete, validate_composition,
};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use openehr_sdt::rm_instance::{ValidationKind, ValidationMessage};
use serde_json::{Value, json};

use crate::common::{compositions, opt_files, web_templates};

use super::allowed_instances::{REPEATED, assert_rows, baseline, repeated, with_named_events};
use super::named_beside_slot::{content_changed, seat, with_named_entries};
use super::renamed_nodes::{
    bounds, count_element, data, elements, elements_changed, found, items, kinds, name_of, naming,
    set_elements, text_of,
};

/// At most one.
fn once() -> Intervalofinteger {
    bounds(0, Some(1))
}

/// It is refused, whatever it holds and whatever stands beside it.
#[test]
fn a_node_under_a_third_name_is_refused() {
    let wt = elements(&[(&["X"], once()), (&["Y"], bounds(0, Some(2)))]);
    let refused = [ValidationKind::Unexpected];
    assert_eq!(found(&wt, &[("Z", 1)]), refused, "alone");
    assert_eq!(found(&wt, &[("X", 1), ("Z", 1)]), refused, "beside X");
    assert_eq!(found(&wt, &[("X", 1), ("Y", 1), ("Y", 2)]), []);
}

/// The refusal names the node and the names the template has, and not the one stated,
/// which is content. A draft may lack a node and not hold one the template has no place for.
#[test]
fn the_refusal_names_the_allowed_names_and_holds_for_a_draft() {
    let wt = elements(&[(&["X"], once()), (&["Y"], once())]);
    let mut record = with_named_events(&wt, &["Baseline"]);
    set_elements(&mut record, &[("Invented", 1)]);
    for messages in [
        validate_archetype_conformance(&record, &wt),
        validate_archetype_conformance_incomplete(&record, &wt),
    ] {
        let [message] = &*messages else {
            panic!("one finding: {messages:?}");
        };
        assert!(message.message.contains("'at0004'"), "{message:?}");
        assert!(message.message.ends_with("'X', 'Y'"), "{message:?}");
        assert!(!message.message.contains("Invented"), "{message:?}");
    }
}

/// A list of strings "constrains the runtime value" of its attribute (ADL 1.4
/// `master05-cadl.adoc` §List of Strings), for a node alone under its id too. That it names
/// every string it takes is what `list_open` says of the other kind (AOM 1.4 `c_string.adoc`).
#[test]
fn a_closed_list_holds_the_name_of_a_node_alone() {
    let refused = [ValidationKind::Unexpected];
    let one = elements(&[(&["X"], once())]);
    assert_eq!(found(&one, &[("X", 1)]), []);
    assert_eq!(found(&one, &[("Z", 1)]), refused);
    let two = elements(&[(&["X", "Y"], bounds(0, Some(2)))]);
    assert_eq!(found(&two, &[("X", 1), ("Y", 1)]), []);
    assert_eq!(found(&two, &[("Y", 1), ("Z", 1)]), refused);
}

/// The name is judged beside the count and the content, each in a finding of its own.
#[test]
fn a_node_alone_under_another_name_is_still_counted_and_checked() {
    let one = elements(&[(&["X"], once())]);
    let mut kinds = found(&one, &[("X", 1), ("Z", 1)]);
    kinds.sort_by_key(|kind| format!("{kind:?}"));
    assert_eq!(
        kinds,
        [ValidationKind::Occurrences, ValidationKind::Unexpected]
    );
    assert_eq!(
        found(&one, &[("Z", 99)]).len(),
        1 + found(&one, &[("X", 99)]).len()
    );
}

/// A list of several names need not hold the rubric of the archetype, by which a node is
/// built, so the example takes the names of the list, the root included.
#[test]
fn the_example_takes_the_names_of_a_closed_list() {
    let rows: [(&[&str], _); 2] = [(&["A", "B"], bounds(1, Some(1))), (&["C"], once())];
    let (root, _) = named_root(&["Transfer report", "Letter"], false);
    for wt in [elements(&rows), root] {
        for level in [
            DetailLevel::Required,
            DetailLevel::Medium,
            DetailLevel::Complete,
        ] {
            let record = example_composition(&wt, level)
                .unwrap_or_else(|e| panic!("the example builds: {e}"));
            assert_eq!(
                validate_archetype_conformance(&record, &wt),
                [],
                "{level:?}"
            );
        }
    }
}

/// What the example hands out of each template of the seed, a commit takes.
#[test]
fn no_example_of_a_shipped_template_is_refused() {
    let pack = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/templates/ckm");
    let mut files = opt_files(std::path::Path::new(pack));
    files.retain(|path| path.parent() == Some(std::path::Path::new(pack)));
    assert!(files.len() >= 15, "only {} templates", files.len());
    let mut refused = Vec::new();
    for path in files {
        let file = path.display();
        let xml = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{file}: {e}"));
        let opt = opt14::from_xml(&xml).unwrap_or_else(|e| panic!("{file}: {e}"));
        let wt = build_web_template(&opt).unwrap_or_else(|e| panic!("{file}: {e}"));
        for level in [
            DetailLevel::Required,
            DetailLevel::Medium,
            DetailLevel::Complete,
        ] {
            let record = example_composition(&wt, level).unwrap_or_else(|e| panic!("{file}: {e}"));
            for finding in validate_composition(&record, &wt) {
                refused.push(format!("{file} {level:?}: {finding:?}"));
            }
        }
    }
    assert!(refused.is_empty(), "{}", refused.join("\n"));
}

/// No path tells two siblings of several names each apart, so a name of either is taken, and
/// any other where one of them has a free name.
#[test]
fn siblings_of_one_path_take_the_names_of_each() {
    let rows: [(&[&str], _); 2] = [(&["A", "B"], once()), (&["C", "D"], once())];
    let closed = elements(&rows);
    assert_eq!(found(&closed, &[("B", 1), ("D", 1)]), []);
    assert_eq!(found(&closed, &[("Z", 1)]), [ValidationKind::Unexpected]);
    for open in [0, 1] {
        let wt = elements_changed(&rows, |elements| {
            let Some(CObject::CComplexObject(element)) = elements.get_mut(open) else {
                panic!("the element");
            };
            let name = element.attributes.first_mut();
            text_of(name.unwrap_or_else(|| panic!("its name"))).list_open = Some(true);
        });
        assert_eq!(found(&wt, &[("Z", 1)]), [], "{open}");
    }
}

#[test]
fn a_closed_list_holds_a_node_beside_a_sibling_of_several_names() {
    let wt = elements(&[(&["X"], once()), (&["X", "Y"], bounds(0, Some(2)))]);
    assert_eq!(found(&wt, &[("X", 1), ("Y", 1)]), []);
    assert_eq!(found(&wt, &[("Z", 1)]), [ValidationKind::Unexpected]);
}

/// A sibling whose name is free takes the nodes of every other name.
#[test]
fn a_name_is_free_beside_a_sibling_without_a_list() {
    let wt = elements_changed(&[(&["X"], once()), (&["Y"], once())], |elements| {
        let Some(CObject::CComplexObject(second)) = elements.last_mut() else {
            panic!("the second element");
        };
        second.attributes.remove(0);
    });
    assert_eq!(found(&wt, &[("X", 1), ("Z", 1)]), []);
}

/// An open list "is not considered exhaustive" (AOM 1.4 `c_string.adoc`, `list_open`).
#[test]
fn an_open_list_leaves_the_name_of_a_node_alone_free() {
    for texts in [&["X"][..], &["X", "Y"]] {
        let wt = elements_changed(&[(texts, once())], |elements| {
            let Some(CObject::CComplexObject(element)) = elements.first_mut() else {
                panic!("the element");
            };
            let name = element.attributes.first_mut();
            text_of(name.unwrap_or_else(|| panic!("its name"))).list_open = Some(true);
        });
        assert_eq!(found(&wt, &[("Z", 1)]), [], "{texts:?}");
    }
}

/// The objects of `name` are alternatives (AOM 1.4 `c_attribute.adoc`, `children`), so a
/// free text beside a closed list leaves the name free.
#[test]
fn a_free_text_beside_a_closed_list_leaves_the_name_free() {
    let wt = elements_changed(&[(&["X"], once())], |elements| {
        let Some(CObject::CComplexObject(element)) = elements.first_mut() else {
            panic!("the element");
        };
        let Some(CAttribute::CSingleAttribute(name)) = element.attributes.first_mut() else {
            panic!("its name");
        };
        let mut free = name.children[0].clone();
        if let CObject::CComplexObject(text) = &mut free {
            text.attributes.clear();
        }
        name.children.push(free);
    });
    assert_eq!(found(&wt, &[("Z", 1)]), []);
}

/// The fixture with the name of its root held to `texts`, and an example of it.
fn named_root(texts: &[&str], open: bool) -> (WebTemplate, Value) {
    let mut opt = opt14::from_xml(REPEATED).unwrap_or_else(|e| panic!("parse: {e}"));
    let mut name = None;
    repeated(|events| name = Some(name_of(&baseline(events).attributes)));
    let mut name = naming(name.unwrap_or_else(|| panic!("a name")), texts);
    text_of(&mut name).list_open = open.then_some(true);
    opt.definition.attributes.push(name);
    let wt = build_web_template(&opt).unwrap_or_else(|e| panic!("build: {e}"));
    let record = with_named_events(&wt, &["Baseline"]);
    (wt, record)
}

/// The name of the composition is judged by the same rule.
#[test]
fn a_closed_list_holds_the_name_of_the_root() {
    for texts in [&["Heart report"][..], &["Lung report", "Heart report"]] {
        let (wt, mut record) = named_root(texts, false);
        record["name"] = json!({ "_type": "DV_TEXT", "value": "Heart report" });
        assert_eq!(kinds(&record, &wt), [], "{texts:?}");
        record["name"]["value"] = json!("Invented");
        for messages in [
            validate_archetype_conformance(&record, &wt),
            validate_archetype_conformance_incomplete(&record, &wt),
        ] {
            let [message] = &*messages else {
                panic!("one finding: {messages:?}");
            };
            assert_eq!(message.path, "/name");
            assert!(message.message.contains("'Heart report'"), "{message:?}");
            assert!(!message.message.contains("Invented"), "{message:?}");
        }
    }
}

#[test]
fn an_open_list_leaves_the_name_of_the_root_free() {
    let (wt, mut record) = named_root(&["Heart report"], true);
    record["name"] = json!({ "_type": "DV_TEXT", "value": "Mine" });
    assert_eq!(kinds(&record, &wt), []);
}

/// A draft may lack a mandatory attribute, as `name` is (RM common
/// `master06-change_control_package.adoc` §Incomplete Content).
#[test]
fn a_draft_without_a_name_is_not_refused_for_it() {
    let (wt, mut record) = named_root(&["Heart report"], false);
    if let Some(root) = record.as_object_mut() {
        root.remove("name");
    }
    assert_eq!(validate_archetype_conformance_incomplete(&record, &wt), []);
}

/// `ISM_TRANSITION` is no `LOCATABLE` and has no name (RM `ism_transition.adoc`), so a
/// constraint on one asks nothing of it.
#[test]
fn a_transition_is_not_refused_for_a_name() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/templates/ckm/international-patient-summary.opt"
    );
    let xml = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read: {e}"));
    let opt = opt14::from_xml(&xml).unwrap_or_else(|e| panic!("parse: {e}"));
    let wt = &build_web_template(&opt).unwrap_or_else(|e| panic!("build: {e}"));
    let record = example_composition(wt, DetailLevel::Complete)
        .unwrap_or_else(|e| panic!("the example builds: {e}"));
    assert!(
        record.to_string().contains("ISM_TRANSITION"),
        "the example has one"
    );
    let found = validate_archetype_conformance(&record, wt);
    let refused = |finding: &ValidationMessage| finding.kind == ValidationKind::Unexpected;
    assert!(!found.iter().any(refused), "{found:?}");
}

/// A name that states the archetype's own term is judged by its code: its words may be
/// those of another language.
#[test]
fn a_name_that_states_a_term_is_judged_by_its_code() {
    const TEMPLATE: &str = include_str!("../../../../corpus/templates/ckm/eprescription-fhir.opt");
    const EXAMPLE: &str =
        include_str!("../../../../corpus/templates/ckm/eprescription-fhir.example.json");
    const DATE: &str = "/content/0/activities/0/description/items/8/items/0/items/1";
    let opt = opt14::from_xml(TEMPLATE).unwrap_or_else(|e| panic!("parse: {e}"));
    let wt = build_web_template(&opt).unwrap_or_else(|e| panic!("build: {e}"));
    let read = |words: &str, code: &str, value: &Value| {
        let mut record: Value =
            serde_json::from_str(EXAMPLE).unwrap_or_else(|e| panic!("read: {e}"));
        let date = record.pointer_mut(DATE);
        let date = date.unwrap_or_else(|| panic!("the example holds the date"));
        assert_eq!(date["name"]["value"], "Date discontinued");
        assert_eq!(date["name"]["defining_code"]["code_string"], "at0012");
        date["name"]["value"] = json!(words);
        date["name"]["defining_code"]["code_string"] = json!(code);
        date["value"] = value.clone();
        kinds(&record, &wt)
    };
    let at = json!({ "_type": "DV_DATE_TIME", "value": "2022-02-03T04:05:06Z" });
    let count = json!({ "_type": "DV_COUNT", "magnitude": 1 });
    let own = read("Date discontinued", "at0012", &at);
    assert_eq!(read("Datum gestopt", "at0012", &at), own);
    assert!(read("Datum gestopt", "at0012", &count).len() > own.len());
    let another = read("Datum gestopt", "at0011", &at);
    assert_eq!(another.len(), own.len() + 1, "{another:?}");
}

/// A template with the entries "Seated" and "Standing", with an open slot beside them
/// that takes their archetype or without one.
fn seated_and_standing(slot: bool) -> WebTemplate {
    content_changed(|content| {
        seat(content, 0, Some(1));
        let Some(CObject::CArchetypeRoot(mut second)) = content.children.first().cloned() else {
            panic!("the fixture constrains an entry");
        };
        let name = name_of(&second.attributes);
        second.attributes.retain(|a| *a != name);
        second.attributes.push(naming(name, &["Standing"]));
        if !slot {
            content.children.truncate(1);
        }
        content.children.push(CObject::CArchetypeRoot(second));
    })
}

/// An open slot beside the siblings takes the entry, and without one it is refused.
#[test]
fn an_entry_under_a_third_name_goes_to_a_slot_or_is_refused() {
    let slotted = seated_and_standing(true);
    let record = with_named_entries(&slotted, &["Seated", "Lying"]);
    assert_eq!(kinds(&record, &slotted), []);
    let closed = seated_and_standing(false);
    let record = with_named_entries(&closed, &["Seated", "Standing"]);
    assert_eq!(kinds(&record, &closed), []);
    let record = with_named_entries(&closed, &["Seated", "Lying"]);
    assert_eq!(kinds(&record, &closed), [ValidationKind::Unexpected]);
}

/// An event too, though the Web Template folds one of the two away.
#[test]
fn an_event_under_a_third_name_is_refused() {
    assert_rows(
        "a baseline beside follow-ups",
        &repeated(|_| ()),
        &[
            (&["Baseline", "Follow up"], &[]),
            (&["Baseline", "Discharge"], &[ValidationKind::Unexpected]),
        ],
    );
}

/// A number behind a name makes it another name.
#[test]
fn a_numbered_name_is_another_name() {
    let wt = elements(&[(&["X"], bounds(0, None)), (&["Y"], once())]);
    assert_eq!(found(&wt, &[("X", 1), ("X", 2)]), []);
    let numbered = found(&wt, &[("X", 1), ("X #2", 2)]);
    assert_eq!(numbered, [ValidationKind::Unexpected]);
}

/// A list of names left open "is not considered exhaustive" (AOM 1.4 `c_string.adoc`,
/// `list_open`), so its node takes the names no sibling has, and holds them to its rules.
#[test]
fn an_open_list_of_names_takes_any_other() {
    let wt = elements_changed(&[(&["X"], once()), (&["Y"], once())], |elements| {
        let Some(CObject::CComplexObject(first)) = elements.first_mut() else {
            panic!("the first element");
        };
        let name = first.attributes.first_mut();
        text_of(name.unwrap_or_else(|| panic!("its name"))).list_open = Some(true);
    });
    assert_eq!(found(&wt, &[("X", 1), ("Y", 1)]), []);
    assert_eq!(found(&wt, &[("Z", 1), ("Y", 1)]), []);
    let twice = [ValidationKind::Occurrences];
    assert_eq!(found(&wt, &[("X", 1), ("Z", 1)]), twice);
    assert_eq!(found(&wt, &[("Z", 99)]), found(&wt, &[("X", 99)]));
    assert_eq!(found(&wt, &[("Z", 99)]).len(), 1);
}

/// The objects of an attribute of one value are alternatives (AOM 1.4
/// `c_attribute.adoc`, `children`), and a value under no name of theirs is none of them.
#[test]
fn a_value_under_a_third_name_is_refused() {
    let wt = repeated(|events| {
        events.children.truncate(1);
        let event = baseline(events);
        let name = name_of(&event.attributes);
        items(event).children = vec![CObject::CComplexObject(count_element(
            &name,
            &["X"],
            once(),
        ))];
        let trees = data(event);
        let Some(CObject::CComplexObject(tree)) = trees.first().cloned() else {
            panic!("the fixture constrains the event's tree");
        };
        *trees = ["A", "B"]
            .map(|text| {
                let mut tree: CComplexObject = tree.clone();
                tree.occurrences = once();
                tree.attributes.push(naming(name.clone(), &[text]));
                CObject::CComplexObject(tree)
            })
            .into();
    });
    let holding = |name: &str, count: i64| {
        let mut record = with_named_events(&wt, &["Baseline"]);
        set_elements(&mut record, &[("X", count)]);
        let tree = record.pointer_mut("/content/0/data/events/0/data/name/value");
        *tree.unwrap_or_else(|| panic!("the example names the tree")) = json!(name);
        kinds(&record, &wt)
    };
    for name in ["A", "B"] {
        assert_eq!(holding(name, 1), [], "{name}");
        assert_eq!(holding(name, 99).len(), 1, "{name}");
    }
    assert_eq!(holding("C", 1), [ValidationKind::Unexpected]);
}

/// Two containers folded under one path give each name once: two siblings of one name
/// are told apart by nothing, and the refusal lists no name twice.
#[test]
fn containers_under_one_path_give_each_name_once() {
    let folded = |names: [&str; 2]| {
        repeated(|events| {
            events.children.truncate(1);
            let event = baseline(events);
            let name = name_of(&event.attributes);
            items(event).children = names
                .map(|text| CObject::CComplexObject(count_element(&name, &[text], once())))
                .into();
            events.children.push(events.children[0].clone());
        })
    };
    for (names, listed) in [(["X", "X"], ": 'X'"), (["X", "Y"], ": 'X', 'Y'")] {
        let wt = folded(names);
        let mut record = with_named_events(&wt, &["Baseline"]);
        set_elements(&mut record, &[("Z", 1)]);
        let refused = validate_archetype_conformance(&record, &wt);
        assert!(!refused.is_empty(), "the element is refused");
        for finding in &refused {
            assert!(finding.message.ends_with(listed), "{finding:?}");
        }
    }
}

/// The `items` of a container that holds `element`.
fn one_item(element: CComplexObject) -> CAttribute {
    CAttribute::CMultipleAttribute(CMultipleAttribute {
        rm_attribute_name: "items".to_owned(),
        existence: bounds(1, Some(1)),
        children: vec![CObject::CComplexObject(element)],
        cardinality: Cardinality {
            is_ordered: false,
            is_unique: false,
            interval: bounds(1, None),
        },
    })
}

/// The terms a template names an archetype's root by are those of that archetype.
#[test]
fn the_name_of_a_root_is_judged_by_its_own_terms() {
    const ID: &str = "openEHR-EHR-CLUSTER.organ.v1";
    let term = |code: &str, text: &str| ArchetypeTerm {
        code: code.to_owned(),
        items: [("text".to_owned(), text.to_owned())].into_iter().collect(),
    };
    let wt = elements_changed(&[(&["X"], once())], |elements| {
        let Some(CObject::CComplexObject(element)) = elements.pop() else {
            panic!("the element");
        };
        *elements = ["Heart", "Lung"]
            .map(|text| {
                let mut name = naming(name_of(&element.attributes), &[text]);
                let CAttribute::CSingleAttribute(own) = &mut name else {
                    panic!("a name is one value");
                };
                let Some(CObject::CComplexObject(value)) = own.children.first_mut() else {
                    panic!("a name is a text");
                };
                value.rm_type_name = "DV_CODED_TEXT".to_owned();
                value
                    .attributes
                    .push(CAttribute::CSingleAttribute(CSingleAttribute {
                        rm_attribute_name: "defining_code".to_owned(),
                        existence: bounds(1, Some(1)),
                        children: vec![CObject::CCodePhrase(CCodePhrase {
                            rm_type_name: "CODE_PHRASE".to_owned(),
                            occurrences: bounds(1, Some(1)),
                            node_id: String::new(),
                            assumed_value: None,
                            terminology_id: None,
                            code_list: vec!["at0001".to_owned(), "at0002".to_owned()],
                        })],
                    }));
                CObject::CArchetypeRoot(CArchetypeRoot {
                    rm_type_name: "CLUSTER".to_owned(),
                    occurrences: once(),
                    node_id: "at0000".to_owned(),
                    attributes: vec![name, one_item(element.clone())],
                    archetype_id: ArchetypeId {
                        value: ID.to_owned(),
                    },
                    template_id: None,
                    term_definitions: vec![term("at0001", "Heart"), term("at0002", "Lung")],
                    term_bindings: Vec::new(),
                })
            })
            .into();
    });
    let named = |names: &[(&str, &str)]| {
        let mut record = with_named_events(&wt, &["Baseline"]);
        set_elements(&mut record, &[("X", 1)]);
        let items = record.pointer_mut("/content/0/data/events/0/data/items");
        let items = items.unwrap_or_else(|| panic!("the event holds items"));
        let element = items[0].clone();
        *items = names
            .iter()
            .map(|(words, code)| {
                json!({
                    "_type": "CLUSTER",
                    "archetype_node_id": ID,
                    "archetype_details": {
                        "_type": "ARCHETYPED",
                        "archetype_id": { "_type": "ARCHETYPE_ID", "value": ID },
                        "rm_version": "1.1.0"
                    },
                    "name": {
                        "_type": "DV_CODED_TEXT",
                        "value": words,
                        "defining_code": {
                            "_type": "CODE_PHRASE",
                            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                            "code_string": code
                        }
                    },
                    "items": [element]
                })
            })
            .collect();
        kinds(&record, &wt)
    };
    assert_eq!(named(&[("Heart", "at0001"), ("Lung", "at0002")]), []);
    assert_eq!(named(&[("Herz", "at0001"), ("Lunge", "at0002")]), []);
    let third = named(&[("Leber", "at0003")]);
    assert_eq!(third, [ValidationKind::Unexpected]);
    let twice = [ValidationKind::Occurrences];
    assert_eq!(named(&[("Heart", "at0001"), ("Herz", "at0001")]), twice);
    assert_eq!(
        named(&[("Heart", "at0001"), ("Heart", "at0002")]),
        twice,
        "the text of a sibling is its name, whatever the code"
    );
}

/// A container sent whole in FLAT brings its own names (ITS-REST simplified formats
/// `master04`, on raw canonical JSON).
#[test]
fn a_container_sent_raw_is_held_to_the_names() {
    let wt = elements(&[(&["X"], once()), (&["Y"], once())]);
    let mut record = with_named_events(&wt, &["Baseline"]);
    let entry = wt
        .tree
        .children
        .iter()
        .find(|child| child.rm_type == "OBSERVATION");
    let entry = entry.unwrap_or_else(|| panic!("the template has an entry"));
    let key = format!("{}/{}", wt.tree.id, entry.id);
    set_elements(&mut record, &[("X", 1)]);
    let mut document =
        composition_to_flat(&record, &wt).unwrap_or_else(|e| panic!("the example is read: {e}"));
    document.retain(|path, _| !path.starts_with(&key));
    for (name, expected) in [("X", &[][..]), ("Z", &[ValidationKind::Unexpected])] {
        set_elements(&mut record, &[(name, 1)]);
        document.insert(format!("{key}:0|raw"), record["content"][0].clone());
        let built = composition_from_flat(&document, &wt, "2026-01-01T00:00:00Z")
            .unwrap_or_else(|e| panic!("{name} is built: {e}"));
        assert_eq!(kinds(&built, &wt), expected, "{name}");
    }
}

/// The virology example of the openEHR SDK names its analyte "Probe", the virus "Blut" and the
/// result "Wert"; its template closes each of the three lists on other names.
#[test]
fn the_virology_example_is_refused_for_three_names_of_its_result() {
    const EXAMPLE: &str = "virology_finding_with_specimen.json";
    let templates = web_templates();
    let examples = compositions();
    let example = examples.iter().find(|(file, ..)| file == EXAMPLE);
    let (_, id, record) = example.unwrap_or_else(|| panic!("{EXAMPLE} is vendored"));
    let wt = templates
        .get(id)
        .unwrap_or_else(|| panic!("no template {id}"));
    let mut named: Vec<String> = validate_archetype_conformance(record, wt)
        .into_iter()
        .map(|finding| finding.message)
        .filter(|message| message.contains("has a name the template gives none"))
        .collect();
    named.sort();
    let refused = |node: &str, names: &str| {
        format!(
            "node '{node}' under 'items' has a name the template gives none of the nodes \
             of that id: {names}"
        )
    };
    assert_eq!(
        named,
        [
            refused("at0001", "'Nachweis', 'Viruslast (ct-Wert)'"),
            refused("at0024", "'Virus'"),
            refused(
                "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
                "'Pro Virus'"
            ),
        ]
    );
}
