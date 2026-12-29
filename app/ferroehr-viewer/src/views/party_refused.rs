// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The coded values of a stored party its template does not allow, and what
//! the party form offers instead.
//!
//! The CDR judges the whole of a party a client sends, so one refused code
//! stops every change of it. The form names each and changes one only when the
//! person says so. No specification governs how a client edits a party: our own
//! design (#8278).

#![expect(
    clippy::disallowed_types,
    reason = "a template judges canonical JSON, whatever the class of the party"
)]

use std::collections::{BTreeMap, BTreeSet};

use openehr_its::json::{from_canonical_value, to_canonical_value};
use openehr_rm::v1_2::demographic::party::Party;
use openehr_sdt::flat::validation::validate_datum;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateCodedValue, WebTemplateNode};
use openehr_sdt::rm_instance::validate_party;
use serde::Serialize;
use serde_json::{Value, json};

use crate::cdr::faults::Fault;
use crate::cdr::party_write::{ADDRESS, PART_OF, TYPE};
use crate::views::refused_part::{Place, nearest, places};

/// One value the form offers for a refused one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Offer {
    /// Its code.
    pub value: String,
    /// Its text.
    pub label: String,
}

/// A coded value of a stored party its template does not allow.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct RefusedPart {
    /// The JSON pointer of its element in the stored version.
    pub key: String,
    /// The names of the nodes it stands in and its own.
    pub names: Vec<String>,
    /// The stored value: its text and its code.
    pub held: String,
    /// The values the template allows there.
    pub offers: Vec<Offer>,
    /// Whether the template allows the party without the element.
    pub clearable: bool,
}

impl std::fmt::Debug for RefusedPart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RefusedPart")
            .field("key", &self.key)
            .field("offers", &self.offers.len())
            .field("clearable", &self.clearable)
            .finish_non_exhaustive()
    }
}

/// A refused part with the data value each of its offers writes, by its code.
struct Found {
    part: RefusedPart,
    values: BTreeMap<String, Value>,
}

/// The nodes of `node` and below it that hold a coded value, by their path.
/// The alternatives of one element share theirs.
fn coded<'t>(node: &'t WebTemplateNode, into: &mut BTreeMap<&'t str, Vec<&'t WebTemplateNode>>) {
    if matches!(
        node.rm_type.as_str(),
        "DV_CODED_TEXT" | "DV_ORDINAL" | "DV_SCALE"
    ) {
        into.entry(&node.aql_path).or_default().push(node);
    }
    for child in &node.children {
        coded(child, into);
    }
}

/// The data value of the class of `node` that `listed`, an entry of its list,
/// stands for.
fn written(
    node: &WebTemplateNode,
    terminology: Option<&str>,
    listed: &WebTemplateCodedValue,
) -> Option<Value> {
    let terminology = listed
        .terminology
        .as_deref()
        .or(terminology)
        .unwrap_or("local");
    let coded = json!({
        "_type": "DV_CODED_TEXT",
        "value": listed.label.as_deref().unwrap_or(&listed.value),
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
            "code_string": listed.value,
        },
    });
    match node.rm_type.as_str() {
        "DV_CODED_TEXT" => Some(coded),
        "DV_ORDINAL" => {
            Some(json!({ "_type": "DV_ORDINAL", "value": listed.ordinal?, "symbol": coded }))
        }
        "DV_SCALE" => Some(json!({ "_type": "DV_SCALE", "value": listed.scale?, "symbol": coded })),
        _ => None,
    }
}

/// The text of the coded value or the symbol `value` holds, and its code.
fn told(value: &Value) -> String {
    let coded = value.get("symbol").unwrap_or(value);
    let text = coded.get("value").and_then(Value::as_str);
    let code = coded
        .pointer("/defining_code/code_string")
        .and_then(Value::as_str);
    match (text, code) {
        (Some(text), Some(code)) => format!("{text} ({code})"),
        (one, other) => one.or(other).unwrap_or_default().to_owned(),
    }
}

/// Removes the element at `pointer` from `party`, with each cluster it leaves
/// empty (RM `CLUSTER.items` is `1..*`). Answers whether it could.
fn remove(party: &mut Value, pointer: &str) -> bool {
    let Some((list, index)) = pointer.rsplit_once('/') else {
        return false;
    };
    let Some(Value::Array(items)) = party.pointer_mut(list) else {
        return false;
    };
    let Some(index) = index.parse().ok().filter(|index| *index < items.len()) else {
        return false;
    };
    items.remove(index);
    if !items.is_empty() {
        return true;
    }
    let Some((owner, attribute)) = list.rsplit_once('/') else {
        return false;
    };
    let is_cluster = party
        .pointer(&format!("{owner}/_type"))
        .and_then(Value::as_str)
        == Some("CLUSTER");
    if is_cluster {
        return remove(party, owner);
    }
    let Some(Value::Object(members)) = party.pointer_mut(owner) else {
        return false;
    };
    members.remove(attribute);
    true
}

/// Whether `party`, which `wt` refuses `faults` times, has one fault less
/// without the element at `pointer`.
fn is_clearable(party: &Value, wt: &WebTemplate, faults: usize, pointer: &str) -> bool {
    let mut without = party.clone();
    remove(&mut without, pointer)
        && validate_party(&without, wt).len() < faults
        && from_canonical_value::<Party>(&without).is_ok()
}

/// What the lists of `nodes`, the alternatives of one element, allow: each
/// offer in their order, and the data value it writes by its code.
fn allowed(nodes: &[&WebTemplateNode]) -> (Vec<Offer>, BTreeMap<String, Value>) {
    let mut offers = Vec::new();
    let mut values = BTreeMap::new();
    let inputs = nodes
        .iter()
        .flat_map(|node| node.inputs.iter().map(move |input| (*node, input)));
    for (node, input) in inputs {
        for listed in &input.list {
            let Some(value) = written(node, input.terminology.as_deref(), listed) else {
                continue;
            };
            if validate_datum(&value, node).is_empty()
                && values.insert(listed.value.clone(), value).is_none()
            {
                offers.push(Offer {
                    value: listed.value.clone(),
                    label: listed.label.clone().unwrap_or_else(|| listed.value.clone()),
                });
            }
        }
    }
    (offers, values)
}

/// The coded values of `party` that `wt` does not allow.
fn found(party: &Value, wt: &WebTemplate) -> Vec<Found> {
    let mut nodes = BTreeMap::new();
    coded(&wt.tree, &mut nodes);
    let mut faults = None;
    let mut found = Vec::new();
    for (path, nodes) in nodes {
        for place in places(party, path) {
            let class = place.value.get("_type").and_then(Value::as_str);
            let mut of_class = nodes
                .iter()
                .filter(|node| class == Some(node.rm_type.as_str()))
                .peekable();
            let (Some(key), true) = (
                place.pointer.strip_suffix("/value"),
                of_class.peek().is_some(),
            ) else {
                continue;
            };
            if of_class.any(|node| validate_datum(place.value, node).is_empty()) {
                continue;
            }
            let (offers, values) = allowed(&nodes);
            let faults = *faults.get_or_insert_with(|| validate_party(party, wt).len());
            found.push(Found {
                part: RefusedPart {
                    key: key.to_owned(),
                    names: place.names,
                    held: told(place.value),
                    offers,
                    clearable: is_clearable(party, wt, faults, key),
                },
                values,
            });
        }
    }
    found
}

/// The coded values of `party` that `wt` does not allow, with what the form
/// offers for each.
#[must_use]
pub fn refused_parts(party: &Party, wt: &WebTemplate) -> Vec<RefusedPart> {
    found(&to_canonical_value(party), wt)
        .into_iter()
        .map(|found| found.part)
        .collect()
}

/// The numbers and names of the steps of the JSON pointer `pointer`, in the
/// order the elements stand in.
fn order(pointer: &str) -> Vec<(usize, &str)> {
    pointer
        .split('/')
        .map(|step| step.parse().map_or((0, step), |index| (index, "")))
        .collect()
}

/// `party` with the value of each refused part of `replaced` changed into the
/// one of the code it names, and without each of `cleared`.
///
/// # Errors
/// Answers the key of a part that is not refused, or that the template
/// does not allow the change of.
pub fn repaired(
    party: &Party,
    wt: &WebTemplate,
    replaced: &BTreeMap<String, String>,
    cleared: &[String],
) -> Result<Party, String> {
    let mut tree = to_canonical_value(party);
    let mut refused: BTreeMap<String, Found> = found(&tree, wt)
        .into_iter()
        .map(|found| (found.part.key.clone(), found))
        .collect();
    for (key, code) in replaced {
        let value = refused
            .get_mut(key)
            .and_then(|found| found.values.remove(code));
        match (tree.pointer_mut(&format!("{key}/value")), value) {
            (Some(held), Some(value)) => *held = value,
            _ => return Err(key.clone()),
        }
    }
    // The last goes first, so a removal moves none of those still to go.
    let mut cleared: Vec<&String> = cleared.iter().collect();
    cleared.sort_by(|one, other| order(other).cmp(&order(one)));
    cleared.dedup();
    for key in cleared {
        let may_go = refused.get(key).is_some_and(|found| found.part.clearable);
        if replaced.contains_key(key) || !may_go || !remove(&mut tree, key) {
            return Err(key.clone());
        }
    }
    from_canonical_value(&tree).map_err(|_unreadable| String::new())
}

/// The most refused places one answer names.
const PLACES: usize = 5;

/// The most characters of the CDR's words on one of them.
const WORDS: usize = 300;

/// What the form says of a party the CDR refused the content of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// The fields that show a refused node, by the form's names.
    pub fields: BTreeSet<&'static str>,
    /// Each refused place: its names, then what the CDR says is wrong there.
    pub places: Vec<String>,
}

/// The field of the form that shows the node at `place` of the party `tree`.
fn field_of(tree: &Value, place: &Place<'_>) -> Option<&'static str> {
    let last = place.names.last().map(String::as_str);
    let mut steps = place.pointer.split('/').skip(1);
    match (steps.next()?, last) {
        ("identities", _) if steps.any(|step| step == "details") => Some("name"),
        ("details", _) if is_identifier(tree, place) => Some("identifier"),
        ("details", Some(TYPE)) => Some("kindText"),
        ("contacts", Some(ADDRESS)) => Some("address"),
        ("performer", _) => Some("partOf"),
        ("relationships", _) if place.names.iter().any(|name| name == PART_OF) => Some("partOf"),
        _ => None,
    }
}

/// Whether `place` of `tree` is an identifier, an element that holds one, or a
/// part of one.
fn is_identifier(tree: &Value, place: &Place<'_>) -> bool {
    let is_one = |class: Option<&Value>| class.is_some_and(|class| class == "DV_IDENTIFIER");
    is_one(place.value.pointer("/value/_type"))
        || place
            .pointer
            .match_indices('/')
            .map(|(end, _)| place.pointer.get(..end).unwrap_or_default())
            .chain([place.pointer.as_str()])
            .any(|above| is_one(tree.pointer(&format!("{above}/_type"))))
}

/// What the form says of `faults`, the CDR's violations of `party`.
///
/// The words of the CDR can quote the refused value, which the person who
/// edits the party sees on the form already. An identifier they see by its
/// last characters alone, so a fault of one is named without those words.
#[must_use]
pub fn told_faults(party: &Party, faults: &[Fault]) -> Told {
    let tree = to_canonical_value(party);
    let mut told = Told {
        fields: BTreeSet::new(),
        places: Vec::new(),
    };
    for fault in faults {
        let place = nearest(&tree, &fault.path);
        told.fields.extend(field_of(&tree, &place));
        let mut line = place.names.join(" › ");
        if !is_identifier(&tree, &place) {
            let words = fault
                .detail
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if !line.is_empty() {
                line.push_str(": ");
            }
            line.extend(words.chars().take(WORDS));
        }
        if !line.is_empty() && !told.places.contains(&line) {
            told.places.push(line);
        }
    }
    told.places.truncate(PLACES);
    told
}

#[cfg(test)]
mod tests {
    use openehr_its::rest::generated::query::ResultSet;

    use super::told_faults;
    use crate::cdr::faults::Fault;
    use crate::cdr::party::parties;

    /// The form shows a person's identifier by its last characters, so the
    /// words of the CDR on one are not shown.
    #[test]
    fn a_fault_of_an_identifier_is_named_without_the_words_of_the_cdr() {
        let set: ResultSet =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/parties.json"))
                .expect("the fixture is a result set");
        let ward = parties(&set).expect("every row is a party").swap_remove(1);
        for part in ["", "/value", "/value/id"] {
            let fault = Fault {
                path: format!("/details[at0100]/items[0]/items[at0001]{part}"),
                detail: String::from("W4 is no identifier"),
            };
            let told = told_faults(&ward, &[fault]);
            assert_eq!(told.places, ["details › identifier › identifier"], "{part}");
            assert!(told.fields.contains("identifier"), "{part}");
        }
    }
}
