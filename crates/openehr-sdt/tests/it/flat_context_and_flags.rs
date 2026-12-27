// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Flat documents of the master05 mapping tables and master06 context defaults
//! on the CNF Robot `test_all_types` and `minimal_action` templates.
#![expect(clippy::panic, reason = "test fixture plumbing")]

use openehr_its::opt14;
use openehr_sdt::flat::convert::{
    composition_from_flat, composition_from_structured, composition_to_flat,
    composition_to_structured, submitted_rm_from_tree,
};
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::sim::flat::parse_flat_text;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::{Map, Value, json};

const TEMPLATES: &str =
    "../../docs/specs/openehr/CNF/tests/platform/robot/_resources/test_data_sets/valid_templates";
const NOW: &str = "2024-01-01T00:00:00Z";
const INSTRUCTION: &str = "test_all_types/test_all_types_2:0/section_2/section_3/test_all_types:0";
const INTERVAL: &str = "test_all_types/test_all_types_1:0/interval_quantity";
const ENTRY: &str = "test_all_types/test_all_types:0";
const QUANTITY: &str = "test_all_types/test_all_types:0/quantity";

fn web_template(file: &str) -> WebTemplate {
    let opt_xml = std::fs::read_to_string(format!("{TEMPLATES}/{file}"))
        .unwrap_or_else(|e| panic!("read {file}: {e}"));
    let opt = opt14::from_xml(&opt_xml).unwrap_or_else(|e| panic!("parse {file}: {e}"));
    build_web_template(&opt).unwrap_or_else(|e| panic!("build WT {file}: {e}"))
}

fn flat(pairs: &[(&str, Value)]) -> Map<String, Value> {
    let mut map = Map::new();
    for (key, value) in [
        ("ctx/language", json!("en")),
        ("ctx/territory", json!("US")),
        ("ctx/composer_name", json!("CNF Composer")),
    ] {
        map.insert(key.to_owned(), value);
    }
    for (key, value) in pairs {
        map.insert((*key).to_owned(), value.clone());
    }
    map
}

/// Every object in `value` whose `_type` is `rm_type`, depth first.
fn objects_of<'a>(value: &'a Value, rm_type: &str, out: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            if map.get("_type").and_then(Value::as_str) == Some(rm_type) {
                out.push(value);
            }
            for child in map.values() {
                objects_of(child, rm_type, out);
            }
        }
        Value::Array(items) => {
            for child in items {
                objects_of(child, rm_type, out);
            }
        }
        _ => {}
    }
}

fn the_only<'a>(composition: &'a Value, rm_type: &str) -> &'a Value {
    let mut found = Vec::new();
    objects_of(composition, rm_type, &mut found);
    match found.as_slice() {
        [only] => only,
        other => panic!(
            "expected one {rm_type}, found {}: {composition}",
            other.len()
        ),
    }
}

/// master05 §ACTIVITY: `/action_archetype_id` is a `STRING` mapped to the
/// String attribute `ACTIVITY.action_archetype_id`.
#[test]
fn activity_action_archetype_id_is_the_rm_string() {
    let wt = web_template("all_types/Test_all_types.opt");
    let doc = flat(&[
        (
            &format!("{INSTRUCTION}/narrative"),
            json!("Human readable instruction narrative"),
        ),
        (
            &format!("{INSTRUCTION}/current_activity/action_archetype_id"),
            json!("openEHR-EHR-ACTION.test_all_types.v1"),
        ),
        (
            &format!("{INSTRUCTION}/current_activity/partial_date"),
            json!("2019-03"),
        ),
    ]);
    let composition =
        composition_from_flat(&doc, &wt, NOW).unwrap_or_else(|e| panic!("convert: {e}"));
    let activity = the_only(&composition, "ACTIVITY");
    assert_eq!(
        activity["action_archetype_id"],
        json!("openEHR-EHR-ACTION.test_all_types.v1"),
        "{activity}"
    );
    let back = composition_to_flat(&composition, &wt).unwrap_or_else(|e| panic!("flatten: {e}"));
    assert_eq!(
        back.get(&format!(
            "{INSTRUCTION}/current_activity/action_archetype_id"
        )),
        Some(&json!("openEHR-EHR-ACTION.test_all_types.v1")),
        "the flat output carries the string"
    );

    let doc = flat(&[
        (
            &format!("{INSTRUCTION}/narrative"),
            json!("Human readable instruction narrative"),
        ),
        (
            &format!("{INSTRUCTION}/current_activity/partial_date"),
            json!("2019-03"),
        ),
    ]);
    let composition = composition_from_flat(&doc, &wt, NOW)
        .unwrap_or_else(|e| panic!("convert without the id: {e}"));
    assert_eq!(
        the_only(&composition, "ACTIVITY")["action_archetype_id"],
        json!("/.*/"),
        "an absent id is the match-all form"
    );
}

/// master06 §`action_ism_transition_current_state`: "set the default for
/// `ACTION.ism_transition.current_state`", "either value or code is
/// accepted"; both forms name `completed` (532).
#[test]
fn ctx_action_ism_transition_current_state_sets_the_state() {
    let wt = web_template("minimal/minimal_action.opt");
    for given in ["completed", "532"] {
        let doc = flat(&[
            ("ctx/action_ism_transition_current_state", json!(given)),
            (
                "minimal/minimal:0/multimedia",
                json!("http://med.tube.com/sample"),
            ),
            (
                "minimal/minimal:0/multimedia|mediatype",
                json!("application/pdf"),
            ),
            ("minimal/minimal:0/multimedia|size", json!(504_903_212)),
            (
                "minimal/minimal:0/time",
                json!("2019-03-22T22:26:01.127+01:00"),
            ),
        ]);
        let composition = composition_from_flat(&doc, &wt, NOW)
            .unwrap_or_else(|e| panic!("convert ({given}): {e}"));
        let action = the_only(&composition, "ACTION");
        assert_eq!(
            action["ism_transition"]["current_state"]["defining_code"]["code_string"],
            json!("532"),
            "{given}: {action}"
        );
    }
}

/// master06 §`instruction_narrative`: "set the default for
/// `INSTRUCTION.narrative`".
#[test]
fn ctx_instruction_narrative_sets_the_narrative() {
    let wt = web_template("all_types/Test_all_types.opt");
    let doc = flat(&[
        (
            "ctx/instruction_narrative",
            json!("Human readable instruction narrative"),
        ),
        (
            &format!("{INSTRUCTION}/_wf_definition|value"),
            json!("wf_definition"),
        ),
        (
            &format!("{INSTRUCTION}/_wf_definition|formalism"),
            json!("formalism"),
        ),
    ]);
    let composition =
        composition_from_flat(&doc, &wt, NOW).unwrap_or_else(|e| panic!("convert: {e}"));
    let instruction = the_only(&composition, "INSTRUCTION");
    assert_eq!(
        instruction["narrative"]["value"],
        json!("Human readable instruction narrative"),
        "{instruction}"
    );
}

/// master05 §`DV_INTERVAL`: `|lower_unbounded` and `|upper_unbounded` are
/// BOOLEAN flags, "defaults to false. only in output if true".
#[test]
fn dv_interval_unbounded_flags_round_trip() {
    let wt = web_template("all_types/Test_all_types.opt");
    let cases = [
        (
            "upper",
            vec![
                (format!("{INTERVAL}/lower|magnitude"), json!(65.42)),
                (format!("{INTERVAL}/lower|unit"), json!("mg")),
                (format!("{INTERVAL}|upper_unbounded"), json!(true)),
                (format!("{INTERVAL}|upper_included"), json!(false)),
            ],
        ),
        (
            "lower",
            vec![
                (format!("{INTERVAL}/upper|magnitude"), json!(65.42)),
                (format!("{INTERVAL}/upper|unit"), json!("mg")),
                (format!("{INTERVAL}|lower_unbounded"), json!(true)),
                (format!("{INTERVAL}|lower_included"), json!(false)),
            ],
        ),
    ];
    for (side, pairs) in cases {
        let pairs: Vec<(&str, Value)> =
            pairs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let composition = composition_from_flat(&flat(&pairs), &wt, NOW)
            .unwrap_or_else(|e| panic!("convert ({side}): {e}"));
        let interval = the_only(&composition, "DV_INTERVAL");
        assert_eq!(
            interval[format!("{side}_unbounded")],
            json!(true),
            "{interval}"
        );
        let other = if side == "upper" { "lower" } else { "upper" };
        assert_eq!(
            interval[format!("{other}_unbounded")],
            json!(false),
            "{interval}"
        );
        assert!(
            interval.get(side).is_none(),
            "an unbounded side has no limit: {interval}"
        );

        let back =
            composition_to_flat(&composition, &wt).unwrap_or_else(|e| panic!("flatten: {e}"));
        assert_eq!(
            back.get(&format!("{INTERVAL}|{side}_unbounded")),
            Some(&json!(true)),
            "written when true"
        );
        assert!(
            !back.contains_key(&format!("{INTERVAL}|{other}_unbounded")),
            "only in output if true"
        );
    }
}

/// The refusal of the one quantity of `test_all_types`, given with `extra`.
fn refusal_beside_a_quantity(extra: &[(&str, Value)]) -> String {
    let wt = web_template("all_types/Test_all_types.opt");
    let magnitude = format!("{QUANTITY}|magnitude");
    let unit = format!("{QUANTITY}|units");
    let mut pairs = vec![
        (magnitude.as_str(), json!(68.07)),
        (unit.as_str(), json!("mg")),
    ];
    composition_from_flat(&flat(&pairs), &wt, NOW)
        .unwrap_or_else(|e| panic!("the quantity alone converts: {e}"));
    pairs.extend(extra.iter().map(|(key, value)| (*key, value.clone())));
    match composition_from_flat(&flat(&pairs), &wt, NOW) {
        Ok(built) => panic!("{extra:?} was accepted: {built}"),
        Err(refused) => refused.to_string(),
    }
}

/// The tables of master05 type every suffix (master04 §Validation: "Data types
/// match expected types"), so a value of another type is refused and no default
/// stands in for it. The refusal names the key and never the value.
#[test]
fn a_value_of_another_type_is_refused_and_not_replaced_by_the_default() {
    let range = format!("{QUANTITY}/_normal_range");
    let included = format!("{range}|lower_included");
    let refused = refusal_beside_a_quantity(&[(&included, json!("false"))]);
    assert!(refused.contains("lower_included"), "{refused}");

    let participation = format!("{ENTRY}/_other_participation:0");
    let function = format!("{participation}|function");
    let refused = refusal_beside_a_quantity(&[(&function, json!(987_654))]);
    assert!(
        refused.contains("_other_participation:0|function") && !refused.contains("987654"),
        "{refused}"
    );

    let refused = refusal_beside_a_quantity(&[("ctx/composer_self", json!("true"))]);
    assert!(refused.contains("ctx/composer_self"), "{refused}");
    let refused = refusal_beside_a_quantity(&[("ctx/location", json!(7))]);
    assert!(refused.contains("ctx/location"), "{refused}");
}

/// A suffix master05 marks `Required: yes` is refused by its key when the
/// document leaves it out, and nothing is invented for it.
#[test]
fn a_missing_required_suffix_is_refused_by_name() {
    let entry = |tail: &str| format!("{ENTRY}/{tail}");
    for (given, value, missing) in [
        (
            entry("_other_participation:0|name"),
            json!("Dr. Ada"),
            "|function",
        ),
        (entry("_provider|id"), json!("199"), "|id_namespace"),
        (entry("_guideline_id|id"), json!("3445"), "|type"),
        (
            entry("_feeder_audit/originating_system_audit|version_id"),
            json!("final"),
            "/_feeder_audit/originating_system_audit|system_id",
        ),
        (
            entry("text/_mapping:0/target|code"),
            json!("21794005"),
            "|match",
        ),
        (
            format!("{QUANTITY}/_other_reference_ranges:0|upper_unbounded"),
            json!(true),
            "/meaning",
        ),
    ] {
        let text = entry("text");
        let refused = refusal_beside_a_quantity(&[(&text, json!("words")), (&given, value)]);
        assert!(
            refused.contains(missing) && refused.contains("is required"),
            "{given}: {refused}"
        );
    }
}

/// A stored `FEEDER_AUDIT_DETAILS` may hold an empty `system_id`, which the RM
/// refuses in a new one (`System_id_valid`). Both formats write it, so both read
/// it back as it is and as no missing one.
#[test]
fn an_empty_system_id_reads_back_as_it_is() {
    let wt = web_template("all_types/Test_all_types.opt");
    let text = format!("{ENTRY}/text");
    let system = format!("{ENTRY}/_feeder_audit/originating_system_audit|system_id");
    let document = flat(&[(&text, json!("words")), (&system, json!(""))]);
    let built = composition_from_flat(&document, &wt, NOW).expect("the FLAT form reads");
    let held = |composition: &Value| {
        composition["content"][0]["feeder_audit"]["originating_system_audit"]["system_id"].clone()
    };
    assert_eq!(held(&built), json!(""));
    let structured = composition_to_structured(&built, &wt).expect("the STRUCTURED form");
    let back = composition_from_structured(&structured, &wt, NOW).expect("it reads back");
    assert_eq!(held(&back), json!(""));
}

/// master05 marks `INSTRUCTION/narrative` and `ACTION/ism_transition` as
/// `Required: yes` and states no default, so a document without them is refused
/// by the key. master06 lets `ctx/` supply either.
#[test]
fn an_instruction_or_action_without_its_statement_is_refused_by_name() {
    let instruction = web_template("all_types/Test_all_types.opt");
    let date = format!("{INSTRUCTION}/current_activity/partial_date");
    let refused = composition_from_flat(&flat(&[(&date, json!("2019-03"))]), &instruction, NOW)
        .expect_err("nobody said what the instruction is about");
    assert_eq!(
        refused.to_string(),
        format!("{INSTRUCTION}/narrative is required")
    );
    let supplied = flat(&[
        (&date, json!("2019-03")),
        ("ctx/instruction_narrative", json!("Take with food")),
    ]);
    composition_from_flat(&supplied, &instruction, NOW)
        .unwrap_or_else(|e| panic!("the context supplies it: {e}"));

    let action = web_template("minimal/minimal_action.opt");
    let media = [
        (
            "minimal/minimal:0/multimedia",
            json!("http://med.tube.com/sample"),
        ),
        (
            "minimal/minimal:0/multimedia|mediatype",
            json!("application/pdf"),
        ),
        ("minimal/minimal:0/multimedia|size", json!(504_903_212)),
    ];
    let refused = composition_from_flat(&flat(&media), &action, NOW)
        .expect_err("nobody said how far the action is");
    assert_eq!(
        refused.to_string(),
        "minimal/minimal:0/ism_transition/current_state|code is required"
    );
}

/// The namespace and scheme every reference below states or takes over.
const NS: &str = "HOSPITAL-NS";

/// The FLAT key of a reference, its RM attribute, and the other suffixes it
/// requires.
type Reference = (String, &'static str, Vec<(String, Value)>);

/// Each reference master05 places on an entry or below the event context.
fn references() -> [Reference; 6] {
    let entry = |family: &str| format!("{ENTRY}/{family}");
    let context = "test_all_types/context";
    let function = |node: &str| vec![(format!("{node}|function"), json!("requester"))];
    let audit = entry("_feeder_audit/originating_system_audit");
    [
        (entry("_provider"), "provider", Vec::new()),
        (
            entry("_guideline_id"),
            "guideline_id",
            vec![(
                format!("{}|type", entry("_guideline_id")),
                json!("GUIDELINE"),
            )],
        ),
        (
            entry("_other_participation:0"),
            "other_participations",
            function(&entry("_other_participation:0")),
        ),
        (
            format!("{context}/_participation:0"),
            "participations",
            function(&format!("{context}/_participation:0")),
        ),
        (
            format!("{context}/_health_care_facility"),
            "health_care_facility",
            Vec::new(),
        ),
        (
            format!("{audit}/provider"),
            "originating_system_audit",
            vec![(format!("{audit}|system_id"), json!("lab"))],
        ),
    ]
}

/// The first reference below the attribute `attr` of `value`: an object with an
/// `id` and a `namespace`.
fn reference_under<'a>(value: &'a Value, attr: &str, inside: bool) -> Option<&'a Value> {
    match value {
        Value::Object(map) => {
            if inside && map.contains_key("namespace") && map.contains_key("id") {
                return Some(value);
            }
            map.iter()
                .find_map(|(key, child)| reference_under(child, attr, inside || key == attr))
        }
        Value::Array(items) => items
            .iter()
            .find_map(|child| reference_under(child, attr, inside)),
        _ => None,
    }
}

/// master06 §ID Namespace and Scheme: `ctx/id_namespace` and `ctx/id_scheme` are
/// the defaults of every external reference, wherever it stands, and a node's own
/// suffix wins over them; with neither, the reference is refused by its key.
#[test]
fn a_reference_takes_the_context_namespace_and_scheme_wherever_it_stands() {
    let wt = web_template("all_types/Test_all_types.opt");
    for (node, attr, required) in references() {
        let read = |more: &[(&str, Value)]| {
            let mut doc = flat(&[(&format!("{ENTRY}/count"), json!(3))]);
            doc.insert(format!("{node}|id"), json!("199"));
            doc.extend(required.iter().cloned());
            doc.extend(
                more.iter()
                    .map(|(key, value)| ((*key).to_owned(), value.clone())),
            );
            composition_from_flat(&doc, &wt, NOW)
        };
        let defaults = [
            ("ctx/id_namespace", json!(NS)),
            ("ctx/id_scheme", json!(NS)),
        ];

        let built = read(&defaults).unwrap_or_else(|e| panic!("{node}: {e}"));
        let reference = reference_under(&built, attr, false)
            .unwrap_or_else(|| panic!("{node}: no reference in {built}"));
        assert_eq!(reference["namespace"], json!(NS), "{node}");
        assert_eq!(reference["id"]["_type"], json!("GENERIC_ID"), "{node}");
        assert_eq!(reference["id"]["scheme"], json!(NS), "{node}");

        let own = if attr == "guideline_id" {
            "namespace"
        } else {
            "id_namespace"
        };
        let own = format!("{node}|{own}");
        let mut stated = defaults.to_vec();
        stated.push((&own, json!("OWN")));
        let built = read(&stated).unwrap_or_else(|e| panic!("{node}: {e}"));
        let reference = reference_under(&built, attr, false)
            .unwrap_or_else(|| panic!("{node}: no reference in {built}"));
        assert_eq!(reference["namespace"], json!("OWN"), "{node}");

        let Err(refused) = read(&[]) else {
            panic!("{node}: a reference without a namespace is refused");
        };
        assert!(
            refused.to_string().contains("namespace"),
            "{node}: {refused}"
        );
    }
}

/// The scheme of the composer is no default of the document: written beside a
/// provider whose id has none, both read back as they were.
#[test]
fn a_composers_scheme_does_not_reach_an_id_without_one() {
    const ID: &str = "11111111-1111-4111-8111-111111111111";
    let wt = web_template("all_types/Test_all_types.opt");
    let doc = flat(&[
        (&format!("{ENTRY}/count"), json!(3)),
        (&format!("{ENTRY}/_provider|name"), json!("Lab")),
        (&format!("{ENTRY}/_provider|id"), json!(ID)),
        (&format!("{ENTRY}/_provider|id_namespace"), json!(NS)),
        ("test_all_types/composer|id", json!("123")),
        ("test_all_types/composer|id_namespace", json!(NS)),
        ("test_all_types/composer|id_scheme", json!("STAFF")),
    ]);
    let built = composition_from_flat(&doc, &wt, NOW).unwrap_or_else(|e| panic!("convert: {e}"));
    let id_of = |composition: &Value, attr: &str| {
        reference_under(composition, attr, false).map(|reference| reference["id"].clone())
    };
    assert_eq!(
        id_of(&built, "composer").map(|id| id["scheme"].clone()),
        Some(json!("STAFF"))
    );
    assert_eq!(
        id_of(&built, "provider").map(|id| id["_type"].clone()),
        Some(json!("HIER_OBJECT_ID"))
    );

    let written = composition_to_flat(&built, &wt).unwrap_or_else(|e| panic!("flatten: {e}"));
    let again =
        composition_from_flat(&written, &wt, NOW).unwrap_or_else(|e| panic!("read back: {e}"));
    for attr in ["composer", "provider"] {
        assert_eq!(
            id_of(&again, attr),
            id_of(&built, attr),
            "{attr}: {written:?}"
        );
    }
}

/// A `|raw` value is a part of a sender's document, so an interval in it
/// states its `*_unbounded` flags (BASE `interval.adoc`, each `1..1`), whether
/// the document was read as text or as a parsed value.
#[test]
fn an_interval_given_whole_states_its_unbounded_flags() {
    let wt = web_template("all_types/Test_all_types.opt");
    let limit =
        |magnitude: f64| json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "mg" });
    let whole = json!({ "_type": "DV_INTERVAL", "lower": limit(1.0), "upper": limit(2.0),
        "lower_unbounded": false, "upper_unbounded": false });
    let mut partial = whole.clone();
    partial
        .as_object_mut()
        .unwrap_or_else(|| panic!("an object"))
        .remove("upper_unbounded");
    let key = format!("{INTERVAL}|raw");
    let read = |value: Value| {
        let document = flat(&[(key.as_str(), value)]);
        let text = Value::Object(document.clone()).to_string();
        let tree = parse_flat_text(text.as_bytes())
            .unwrap_or_else(|e| panic!("no JSON: {e}"))
            .unwrap_or_else(|e| panic!("no FLAT document: {e}"));
        [
            composition_from_flat(&document, &wt, NOW).map(drop),
            submitted_rm_from_tree(&tree, &wt, NOW).map(drop),
        ]
    };
    for answer in read(whole) {
        answer.unwrap_or_else(|e| panic!("a whole interval is read: {e}"));
    }
    for answer in read(partial) {
        match answer {
            Err(FlatError::RawDecode { path, source }) => {
                assert!(path.contains("interval_quantity"), "{path}");
                assert!(source.to_string().contains("upper_unbounded"), "{source}");
            }
            other => panic!("the missing flag is not refused: {other:?}"),
        }
    }
}
