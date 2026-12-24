// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A template page's props: the header every tab shares, the template's
//! nodes in tree order with what each constrains, the facts of its web
//! template and its source.
//!
//! A node's FLAT path is the web template ids from the root joined by `/`
//! (ITS-REST Simplified Formats, "FLAT format"). No specification governs
//! the page: our own design.

use std::fmt::Write as _;

use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::cdr::template::{Bound, Range, WebNode, WebTemplate};
use crate::views::part::Part;
use crate::views::templates::Row;

/// The tab a template page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Tab {
    /// The tree of nodes.
    Tree,
    /// The web template.
    Web,
    /// The source.
    Source,
}

/// A range as text, each bound as the web template states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Span {
    /// The lower bound.
    pub min: Option<String>,
    /// The upper bound.
    pub max: Option<String>,
}

/// One unit a quantity takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unit {
    /// The unit, as the template writes it.
    pub code: String,
    /// The range its magnitudes have, `None` for any.
    pub range: Option<Span>,
}

/// One node of the template, in tree order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    /// Its depth below the root, the root at 0.
    pub depth: usize,
    /// Its name.
    pub name: String,
    /// Its RM type.
    pub rm_type: String,
    /// Its occurrences, as `min..max` with `*` for unbounded.
    pub occurrences: String,
    /// Its path from the template's root.
    pub aql_path: String,
    /// Its FLAT path.
    pub flat_path: String,
    /// Whether it is an archetype root.
    pub archetype: bool,
    /// Whether it is a leaf a composition fills, one that has inputs.
    pub leaf: bool,
    /// The units a quantity takes, each with the range of its magnitudes.
    pub units: Vec<Unit>,
    /// The labels of the codes a coded value takes.
    pub codes: Vec<String>,
    /// The range of its value, `None` for a quantity, whose units have theirs.
    pub range: Option<Span>,
}

/// The facts of a web template the Web template tab shows beside its paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebFacts {
    /// The template it describes.
    pub template_id: String,
    /// The web template format version.
    pub version: Option<String>,
    /// The default language.
    pub default_language: Option<String>,
    /// Every language it carries.
    pub languages: Vec<String>,
}

/// A template's source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    /// The format it is in, `opt` or `adl2`.
    pub format: &'static str,
    /// Its text.
    pub text: String,
    /// Its size in bytes.
    pub bytes: usize,
    /// The SHA-256 of its bytes, in hex.
    pub sha256: String,
}

impl Source {
    /// The source `text` in `format`.
    #[must_use]
    pub fn of(format: &'static str, text: String) -> Self {
        let digest = Sha256::digest(text.as_bytes());
        Self {
            format,
            bytes: text.len(),
            sha256: digest.iter().fold(String::new(), |mut hex, byte| {
                let _ = write!(hex, "{byte:02x}");
                hex
            }),
            text,
        }
    }
}

/// A template page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplatePage {
    /// The tab it shows.
    pub tab: Tab,
    /// The template's id, as the address names it.
    pub id: String,
    /// The header.
    pub header: Part<Row>,
    /// The nodes, on the Tree and Web template tabs.
    pub nodes: Option<Part<Vec<Node>>>,
    /// The web template's facts, on the Web template tab.
    pub web: Option<WebFacts>,
    /// The source, on its tab.
    pub source: Option<Part<Source>>,
}

/// The text of `bound`.
fn bound_text(bound: &Bound) -> String {
    match bound {
        Bound::Number(number) => number.to_string(),
        Bound::Text(text) => text.clone(),
    }
}

/// The span of `range`.
fn span(range: &Range) -> Span {
    Span {
        min: range.min.as_ref().map(bound_text),
        max: range.max.as_ref().map(bound_text),
    }
}

/// The occurrences of `node` as `min..max`.
fn occurrences(node: &WebNode) -> String {
    let max = if node.max < 0 {
        String::from("*")
    } else {
        node.max.to_string()
    };
    format!("{}..{max}", node.min.unwrap_or(0))
}

/// The node row of `node` at `depth` under the FLAT path `parent`, then its
/// children's.
fn walk(node: &WebNode, depth: usize, parent: &str, into: &mut Vec<Node>) {
    let flat_path = if parent.is_empty() {
        node.id.clone()
    } else {
        format!("{parent}/{}", node.id)
    };
    let unit = node
        .inputs
        .iter()
        .find(|input| input.suffix.as_deref() == Some("unit"));
    let coded = node
        .inputs
        .iter()
        .find(|input| input.kind == "CODED_TEXT" && input.suffix.as_deref() != Some("unit"));
    let whole = node
        .inputs
        .iter()
        .find_map(|input| input.validation.as_ref())
        .and_then(|validation| validation.range.as_ref())
        .map(span);
    let mut units: Vec<Unit> = unit.map_or_else(Vec::new, |unit| {
        unit.list
            .iter()
            .map(|code| Unit {
                code: code.value.clone(),
                range: code
                    .validation
                    .as_ref()
                    .and_then(|validation| validation.range.as_ref())
                    .map(span),
            })
            .collect()
    });
    // The range of the magnitude holds for the units only where none states its own.
    if units.iter().all(|unit| unit.range.is_none()) {
        for unit in &mut units {
            unit.range.clone_from(&whole);
        }
    }
    into.push(Node {
        depth,
        name: node
            .localized_name
            .clone()
            .or_else(|| node.name.clone())
            .unwrap_or_else(|| node.id.clone()),
        rm_type: node.rm_type.clone(),
        occurrences: occurrences(node),
        aql_path: if node.aql_path.is_empty() {
            String::from("/")
        } else {
            node.aql_path.clone()
        },
        archetype: node
            .node_id
            .as_deref()
            .is_some_and(|id| !id.starts_with("at") && !id.starts_with("id")),
        leaf: !node.inputs.is_empty(),
        range: whole.filter(|_| units.is_empty()),
        units,
        codes: coded.map_or_else(Vec::new, |coded| {
            coded
                .list
                .iter()
                .map(|code| code.label.clone().unwrap_or_else(|| code.value.clone()))
                .collect()
        }),
        flat_path: flat_path.clone(),
    });
    for child in &node.children {
        walk(child, depth.saturating_add(1), &flat_path, into);
    }
}

/// The nodes of `template` in tree order.
#[must_use]
pub fn nodes(template: &WebTemplate) -> Vec<Node> {
    let mut found = Vec::new();
    walk(&template.tree, 0, "", &mut found);
    found
}

impl WebFacts {
    /// The facts of `template`.
    #[must_use]
    pub fn of(template: &WebTemplate) -> Self {
        Self {
            template_id: template.template_id.clone(),
            version: template.version.clone(),
            default_language: template.default_language.clone(),
            languages: template.languages.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Source, Span, Unit, nodes};
    use crate::cdr::template::WebTemplate;

    fn template() -> WebTemplate {
        serde_json::from_str(include_str!("../../tests/fixtures/cdr/web-template.json"))
            .expect("the fixture is a web template")
    }

    #[test]
    fn the_nodes_run_in_tree_order_with_their_flat_paths() {
        let found = nodes(&template());
        let paths: Vec<(usize, &str)> = found
            .iter()
            .map(|node| (node.depth, node.flat_path.as_str()))
            .collect();
        assert_eq!(
            paths,
            [
                (0, "example_vital_signs"),
                (1, "example_vital_signs/blood_pressure"),
                (2, "example_vital_signs/blood_pressure/systolic"),
                (2, "example_vital_signs/blood_pressure/diastolic"),
                (2, "example_vital_signs/blood_pressure/position"),
                (1, "example_vital_signs/pulse"),
                (2, "example_vital_signs/pulse/rate"),
                (1, "example_vital_signs/pulse_at_rest"),
                (1, "example_vital_signs/comment"),
            ]
        );
        assert_eq!(found.first().map(|root| root.aql_path.as_str()), Some("/"));
    }

    #[test]
    fn a_quantity_names_its_units_and_its_range() {
        let found = nodes(&template());
        let systolic = found.get(2).expect("a systolic node");
        assert!(systolic.leaf);
        assert!(!systolic.archetype);
        assert_eq!(systolic.occurrences, "0..1");
        assert_eq!(
            systolic.units,
            [Unit {
                code: String::from("mm[Hg]"),
                range: Some(Span {
                    min: Some(String::from("0")),
                    max: Some(String::from("1000")),
                }),
            }]
        );
        assert_eq!(systolic.range, None);
        assert!(found.get(1).is_some_and(|pressure| pressure.archetype));
        let position = found.get(4).expect("a position node");
        assert_eq!(
            position.codes,
            ["Standing", "Sitting", "Reclining", "Lying"]
        );
        assert_eq!(position.range, None);
    }

    /// The units of a quantity whose inputs are `inputs`, each with its range.
    fn units_of(inputs: &str) -> Vec<(String, Option<Span>)> {
        let template: WebTemplate = serde_json::from_str(&format!(
            r#"{{"templateId": "Invented.v1", "tree": {{"id": "weight", "rmType": "DV_QUANTITY",
                "max": 1, "aqlPath": "", "inputs": {inputs}}}}}"#
        ))
        .expect("a web template");
        let found = nodes(&template);
        let node = found.first().expect("the one node");
        assert_eq!(node.range, None, "the units hold the ranges");
        node.units
            .iter()
            .map(|unit| (unit.code.clone(), unit.range.clone()))
            .collect()
    }

    #[test]
    fn each_unit_has_its_own_range_and_the_magnitudes_only_where_none_has() {
        let to = |max: &str| {
            Some(Span {
                min: Some(String::from("0")),
                max: Some(max.to_owned()),
            })
        };
        let own = units_of(
            r#"[{"suffix": "magnitude", "type": "DECIMAL",
                 "validation": {"range": {"min": 0, "max": 300}}},
                {"suffix": "unit", "type": "CODED_TEXT", "list": [
                 {"value": "kg", "validation": {"range": {"min": 0, "max": 300}}},
                 {"value": "[lb_av]", "validation": {"range": {"min": 0, "max": 660}}},
                 {"value": "g"}]}]"#,
        );
        assert_eq!(
            own,
            [
                (String::from("kg"), to("300")),
                (String::from("[lb_av]"), to("660")),
                (String::from("g"), None),
            ]
        );
        let shared = units_of(
            r#"[{"suffix": "magnitude", "type": "DECIMAL",
                 "validation": {"range": {"min": 0, "max": 300}}},
                {"suffix": "unit", "type": "CODED_TEXT", "list": [{"value": "kg"}, {"value": "g"}]}]"#,
        );
        assert_eq!(
            shared,
            [
                (String::from("kg"), to("300")),
                (String::from("g"), to("300")),
            ]
        );
    }

    #[test]
    fn a_source_carries_its_size_and_digest() {
        let source = Source::of("opt", String::from("abc"));
        assert_eq!(source.bytes, 3);
        assert_eq!(
            source.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
