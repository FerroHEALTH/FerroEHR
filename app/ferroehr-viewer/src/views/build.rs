// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The query builder's props: the templates to build from and the data
//! points of one, each with its archetype root and its path from there.

use openehr_its::rest::generated::definition::TemplateMetadata;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};
use serde::Serialize;

/// The data value types a data point may have, each with the attribute an
/// AQL path compares; the builder offers no other node.
// NOTE: openEHR RM 1.1.0 data_types: a quantity and a count compare by magnitude, an ordinal by
// its number and the others by their `value`, a coded text by its rubric.
const VALUES: [(&str, &str); 8] = [
    ("DV_QUANTITY", "magnitude"),
    ("DV_COUNT", "magnitude"),
    ("DV_ORDINAL", "value"),
    ("DV_CODED_TEXT", "value"),
    ("DV_TEXT", "value"),
    ("DV_DATE_TIME", "value"),
    ("DV_DATE", "value"),
    ("DV_BOOLEAN", "value"),
];

/// One template the CDR holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    /// The template id.
    pub id: String,
    /// The concept of its root archetype.
    pub concept: String,
}

impl From<TemplateMetadata> for Template {
    fn from(template: TemplateMetadata) -> Self {
        Self {
            id: template.template_id,
            concept: template.concept,
        }
    }
}

/// The archetype root a data point lies under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Root {
    /// The root's RM type, such as `OBSERVATION`.
    pub rm_type: String,
    /// The root's archetype id.
    pub archetype_id: String,
    /// The root's name in the template.
    pub label: String,
}

/// One data point of a template a query can read or compare.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    /// The point's path from the template root, unique within the template.
    pub key: String,
    /// The point's json id, the name its column takes.
    pub id: String,
    /// The point's name in the template.
    pub label: String,
    /// The data value type.
    pub rm_type: String,
    /// The archetype root the point lies under.
    pub root: Root,
    /// The point's path from its root to its data value.
    pub path: String,
    /// The attribute of the data value a condition compares.
    pub compared: String,
    /// The units a quantity takes, in the template's order.
    pub units: Vec<String>,
}

/// The template a query is built from: its id, its root archetype and its
/// data points in the template's order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Built {
    /// The template id.
    pub id: String,
    /// The archetype id of its `COMPOSITION`.
    pub composition: String,
    /// Its data points.
    pub points: Vec<Point>,
}

/// The name of `node` in the template.
fn label(node: &WebTemplateNode) -> String {
    node.localized_name
        .clone()
        .or_else(|| node.name.clone())
        .unwrap_or_else(|| node.id.clone())
}

/// Whether `node` is an archetype root.
fn is_root(node: &WebTemplateNode) -> bool {
    node.node_id
        .as_deref()
        .is_some_and(|id| id.starts_with("openEHR-"))
}

/// Collects the data points under `node`, whose nearest archetype root is
/// `root` at the template path `at`.
fn collect(node: &WebTemplateNode, root: &Root, at: &str, points: &mut Vec<Point>) {
    if node.in_context == Some(true) || node.id == "null_flavour" {
        return;
    }
    let (root, at) = if is_root(node) {
        (
            Root {
                rm_type: node.rm_type.clone(),
                archetype_id: node.node_id.clone().unwrap_or_default(),
                label: label(node),
            },
            node.aql_path.as_str(),
        )
    } else {
        (root.clone(), at)
    };
    let compared = VALUES
        .iter()
        .find(|(rm_type, _)| *rm_type == node.rm_type)
        .map(|(_, compared)| *compared);
    if let Some(compared) = compared {
        let path = node
            .aql_path
            .strip_prefix(at)
            .unwrap_or(&node.aql_path)
            .trim_start_matches('/')
            .to_owned();
        points.push(Point {
            key: node.aql_path.clone(),
            id: node.id.clone(),
            label: label(node),
            rm_type: node.rm_type.clone(),
            root: root.clone(),
            path,
            compared: compared.to_owned(),
            units: node
                .inputs
                .iter()
                .filter(|input| input.suffix.as_deref() == Some("unit"))
                .flat_map(|input| input.list.iter().map(|listed| listed.value.clone()))
                .collect(),
        });
        return;
    }
    for child in &node.children {
        collect(child, &root, at, points);
    }
}

impl From<WebTemplate> for Built {
    fn from(template: WebTemplate) -> Self {
        let tree = template.tree;
        let root = Root {
            rm_type: tree.rm_type.clone(),
            archetype_id: tree.node_id.clone().unwrap_or_default(),
            label: label(&tree),
        };
        let mut points = Vec::new();
        for child in &tree.children {
            collect(child, &root, &tree.aql_path, &mut points);
        }
        Self {
            id: template.template_id,
            composition: root.archetype_id,
            points,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Built;
    use openehr_its::opt14;
    use openehr_sdt::flat::webtemplate::builder::build_web_template;

    #[test]
    fn the_points_lie_under_their_nearest_archetype_root() {
        let opt = opt14::from_xml(include_str!(
            "../../../../corpus/templates/ckm/vital-signs.opt"
        ))
        .expect("the corpus vital signs template reads as OPT 1.4");
        let built = Built::from(build_web_template(&opt).expect("a web template"));
        assert_eq!(built.composition, "openEHR-EHR-COMPOSITION.encounter.v1");
        let systolic = built
            .points
            .iter()
            .find(|point| point.id == "systolic")
            .expect("the systolic point");
        assert_eq!(
            systolic.root.archetype_id,
            "openEHR-EHR-OBSERVATION.blood_pressure.v2"
        );
        assert_eq!(
            systolic.path,
            "data[at0001]/events[at0006]/data[at0003]/items[at0004]/value"
        );
        assert_eq!(systolic.compared, "magnitude");
        assert_eq!(systolic.units, vec!["mm[Hg]"]);
        assert!(
            built
                .points
                .iter()
                .all(|point| point.id != "null_flavour" && point.id != "language"),
            "no context node and no null flavour is a data point"
        );
    }
}
