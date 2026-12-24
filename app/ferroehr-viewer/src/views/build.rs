// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The query builder's props: the templates to build from and the data
//! points of one, each with the entry it is read from and its path from there.

use std::collections::{BTreeMap, BTreeSet};

use openehr_its::rest::generated::definition::TemplateMetadata;
use openehr_rm::v1_2::paths::{PathSegment, RmPath};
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

/// The classes with a `subject` an entry can be of (RM 1.2.0 `ehr`, Entry
/// package); a query names each entry it reads by its own variable.
const ENTRIES: [&str; 5] = [
    "OBSERVATION",
    "EVALUATION",
    "INSTRUCTION",
    "ACTION",
    "ADMIN_ENTRY",
];

/// The object of the `FROM` clause a data point is read from: an entry, or
/// the composition itself, whose key is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Root {
    /// The entry's path in the template, unique within it.
    pub key: String,
    /// The entry's RM type, such as `OBSERVATION`.
    pub rm_type: String,
    /// What tells the entry apart, as an AQL predicate without its brackets:
    /// its archetype and its name, or the names it has not.
    pub predicate: String,
    /// The sections around it, outermost first, each an AQL class expression.
    pub within: Vec<String>,
    /// Its AQL path from the composition.
    pub path: String,
}

/// One code of a coded text whose codes the template lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    /// The code.
    pub code: String,
    /// Its text in the template's language, else the code.
    pub label: String,
}

/// One data point of a template a query can read or compare.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    /// What names the point, unique within the template: its path, and its
    /// type where the template allows several there.
    pub key: String,
    /// The point's json id, the name its column takes.
    pub id: String,
    /// The point's name in the template.
    pub label: String,
    /// Where it lies: its nearest archetype and its entry, and what else
    /// tells it from a point of the same name.
    pub place: String,
    /// The data value type.
    pub rm_type: String,
    /// The object the point is read from.
    pub root: Root,
    /// The point's AQL path from its root to its data value.
    pub path: String,
    /// The AQL path from the root to the point's `EVENT`, when it has one.
    pub event: Option<String>,
    /// The attribute of the data value a condition compares.
    pub compared: String,
    /// The units a quantity takes, in the template's order; none for a
    /// template that leaves them open.
    pub units: Vec<String>,
    /// The codes a coded text takes, when the template lists them all.
    pub choices: Vec<Choice>,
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
    /// How many data points of each other type the template has, which the
    /// builder does not offer.
    pub left_out: BTreeMap<String, usize>,
}

/// The name of `node` in the template.
fn label(node: &WebTemplateNode) -> String {
    node.localized_name
        .clone()
        .or_else(|| node.name.clone())
        .unwrap_or_else(|| node.id.clone())
}

/// `text` as an AQL string literal (AQL 1.1.0, `AqlLexer.g4` `STRING`).
fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// `name` with `predicate` in brackets behind it, when there is one.
fn written(name: &str, predicate: &str) -> String {
    if predicate.is_empty() {
        name.to_owned()
    } else {
        format!("{name}[{predicate}]")
    }
}

/// The steps of a template path, or none when it does not read as a path.
fn steps(path: &str) -> Option<Vec<PathSegment>> {
    if path.is_empty() {
        return Some(Vec::new());
    }
    // NOTE: a path that does not read legitimately makes no query; its point counts as left out.
    path.parse::<RmPath>().ok().map(|path| path.segments)
}

/// The names the template gives siblings of one node id, by their path
/// without that name.
#[derive(Default)]
struct Names(BTreeMap<String, BTreeSet<String>>);

impl Names {
    /// The path of `step` below `at` without its name.
    fn unnamed(at: &str, step: &PathSegment) -> String {
        let id = step.predicate.archetype_node_id.as_deref();
        format!("{at}/{}[{}]", step.attribute, id.unwrap_or_default())
    }

    /// The path of `step` below `at`, its name with it.
    fn path(at: &str, step: &PathSegment) -> String {
        let name = step.predicate.name_value.as_deref();
        format!("{}{}", Self::unnamed(at, step), name.unwrap_or_default())
    }

    /// Takes the names in the paths of `node` and everything under it.
    fn read(&mut self, node: &WebTemplateNode) {
        let mut at = String::new();
        for step in steps(&node.aql_path).unwrap_or_default() {
            if let Some(name) = &step.predicate.name_value {
                let siblings = self.0.entry(Self::unnamed(&at, &step)).or_default();
                siblings.insert(name.clone());
            }
            at = Self::path(&at, &step);
        }
        for child in &node.children {
            self.read(child);
        }
    }

    /// The AQL predicate of each step of `path`, without its brackets and
    /// empty for a step without one.
    ///
    /// A named node is asked for by its name. One without a name stands for
    /// every name but those its siblings have.
    // NOTE: AQL 1.1.0 "Node predicate": `[id, 'name']` is short for the node id and `name/value`.
    fn predicates(&self, path: &[PathSegment]) -> Vec<String> {
        let mut at = String::new();
        path.iter()
            .map(|step| {
                let siblings = self.0.get(&Self::unnamed(&at, step));
                at = Self::path(&at, step);
                let id = step.predicate.archetype_node_id.clone().unwrap_or_default();
                match &step.predicate.name_value {
                    Some(name) => format!("{id}, {}", literal(name)),
                    None => siblings.into_iter().flatten().fold(id, |id, name| {
                        format!("{id} and name/value != {}", literal(name))
                    }),
                }
            })
            .collect()
    }
}

/// Where the walk through a template stands: the object a point there is
/// read from, how many steps of a path lead to it, and the names on the way.
#[derive(Clone, Default)]
struct Place {
    root: Root,
    depth: usize,
    sections: Vec<String>,
    entry: Option<String>,
    archetype: Option<String>,
}

/// The data points of a template as the walk through it finds them.
#[derive(Default)]
struct Walk {
    names: Names,
    keys: BTreeSet<String>,
    points: Vec<(Point, Vec<String>)>,
    left_out: BTreeMap<String, usize>,
}

impl Walk {
    /// The place below `node`, which lies at `place`.
    fn below(&self, node: &WebTemplateNode, mut place: Place) -> Place {
        let archetyped = node
            .node_id
            .as_deref()
            .is_some_and(|id| id.starts_with("openEHR-"));
        if node.rm_type == "SECTION" {
            place.sections.push(label(node));
        } else if ENTRIES.contains(&node.rm_type.as_str()) {
            place.entry = Some(label(node));
            place.archetype = None;
            let path = steps(&node.aql_path).unwrap_or_default();
            let mut predicates = self.names.predicates(&path);
            let from_composition: Vec<String> = path
                .iter()
                .zip(&predicates)
                .map(|(step, predicate)| written(&step.attribute, predicate))
                .collect();
            if let Some(predicate) = predicates.pop().filter(|text| !text.is_empty()) {
                place.depth = path.len();
                place.root = Root {
                    key: node.aql_path.clone(),
                    rm_type: node.rm_type.clone(),
                    predicate,
                    path: from_composition.join("/"),
                    // NOTE: RM 1.2.0 COMPOSITION.content and SECTION.items: only sections lie
                    // between a composition and its entry.
                    within: predicates
                        .into_iter()
                        .map(|predicate| written("SECTION", &predicate))
                        .collect(),
                };
            }
        } else if archetyped {
            place.archetype = Some(label(node));
        }
        place
    }

    /// Takes the data point `node` at `place`, compared by `compared`.
    fn take(&mut self, node: &WebTemplateNode, place: &Place, compared: &str) {
        let Some(path) = steps(&node.aql_path) else {
            self.leave_out(node);
            return;
        };
        // A choice of types gives several points one path.
        let typed = format!("{} {}", node.aql_path, node.rm_type);
        let key = if self.keys.insert(node.aql_path.clone()) {
            node.aql_path.clone()
        } else if self.keys.insert(typed.clone()) {
            typed
        } else {
            return;
        };
        let steps: Vec<String> = path
            .iter()
            .zip(self.names.predicates(&path))
            .skip(place.depth)
            .map(|(step, predicate)| written(&step.attribute, &predicate))
            .collect();
        let event = path
            .iter()
            .skip(place.depth)
            .position(|step| step.attribute == "events")
            .and_then(|at| steps.get(..=at))
            .map(|steps| steps.join("/"));
        let within: Vec<&str> = [&place.archetype, &place.entry]
            .into_iter()
            .filter_map(Option::as_deref)
            .collect();
        let point = Point {
            key,
            id: node.id.clone(),
            label: label(node),
            place: within.join(" · "),
            rm_type: node.rm_type.clone(),
            root: place.root.clone(),
            path: steps.join("/"),
            event,
            compared: compared.to_owned(),
            units: node
                .inputs
                .iter()
                .filter(|input| input.suffix.as_deref() == Some("unit"))
                .flat_map(|input| input.list.iter().map(|listed| listed.value.clone()))
                .collect(),
            choices: node
                .inputs
                .iter()
                .filter(|input| {
                    node.rm_type == "DV_CODED_TEXT"
                        && input.suffix.as_deref() == Some("code")
                        && input.list_open != Some(true)
                })
                .flat_map(|input| &input.list)
                .map(|listed| Choice {
                    code: listed.value.clone(),
                    label: listed.label.clone().unwrap_or_else(|| listed.value.clone()),
                })
                .collect(),
        };
        self.points.push((point, place.sections.clone()));
    }

    /// Counts the data point `node`, which the builder does not offer.
    fn leave_out(&mut self, node: &WebTemplateNode) {
        let count = self.left_out.entry(node.rm_type.clone()).or_default();
        *count = count.saturating_add(1);
    }

    /// Takes the data points under `node`, which lies at `place`.
    fn collect(&mut self, node: &WebTemplateNode, place: Place) {
        if node.in_context == Some(true) || node.id == "null_flavour" {
            return;
        }
        let compared = VALUES
            .iter()
            .find(|(rm_type, _)| *rm_type == node.rm_type)
            .map(|(_, compared)| *compared);
        if let Some(compared) = compared {
            self.take(node, &place, compared);
        } else if node.children.is_empty() && node.rm_type.starts_with("DV_") {
            self.leave_out(node);
        } else {
            let place = self.below(node, place);
            for child in &node.children {
                self.collect(child, place.clone());
            }
        }
    }

    /// The points, those of one name and place told apart by their sections
    /// and then by their type.
    fn told_apart(self) -> Vec<Point> {
        let (mut points, sections): (Vec<Point>, Vec<Vec<String>>) =
            self.points.into_iter().unzip();
        let types = points.iter().map(|point| vec![point.rm_type.clone()]);
        for more in [sections, types.collect()] {
            let mut seen: BTreeMap<(String, String), usize> = BTreeMap::new();
            for point in &points {
                let count = seen
                    .entry((point.label.clone(), point.place.clone()))
                    .or_default();
                *count = count.saturating_add(1);
            }
            for (point, more) in points.iter_mut().zip(more) {
                let named = (point.label.clone(), point.place.clone());
                if seen.get(&named).is_some_and(|count| *count > 1) {
                    let place = std::iter::once(named.1).chain(more);
                    point.place = place
                        .filter(|name| !name.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ");
                }
            }
        }
        points
    }
}

impl From<WebTemplate> for Built {
    fn from(template: WebTemplate) -> Self {
        let tree = template.tree;
        let mut walk = Walk::default();
        walk.names.read(&tree);
        for child in &tree.children {
            walk.collect(child, Place::default());
        }
        Self {
            id: template.template_id,
            composition: tree.node_id.unwrap_or_default(),
            left_out: std::mem::take(&mut walk.left_out),
            points: walk.told_apart(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Built, Point};
    use openehr_its::opt14;
    use openehr_sdt::flat::webtemplate::builder::build_web_template;
    use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};

    #[test]
    fn the_points_lie_under_their_entry() {
        let built = Built::from(read(include_str!(
            "../../../../corpus/templates/ckm/vital-signs.opt"
        )));
        assert_eq!(built.composition, "openEHR-EHR-COMPOSITION.encounter.v1");
        let systolic = built
            .points
            .iter()
            .find(|point| point.id == "systolic")
            .expect("the systolic point");
        assert_eq!(systolic.root.rm_type, "OBSERVATION");
        assert_eq!(
            systolic.root.predicate,
            "openEHR-EHR-OBSERVATION.blood_pressure.v2"
        );
        assert_eq!(systolic.root.within, Vec::<String>::new());
        assert_eq!(
            systolic.root.path,
            "content[openEHR-EHR-OBSERVATION.blood_pressure.v2]"
        );
        assert_eq!(
            systolic.path,
            "data[at0001]/events[at0006]/data[at0003]/items[at0004]/value"
        );
        assert_eq!(
            systolic.event.as_deref(),
            Some("data[at0001]/events[at0006]")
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

    /// The web template of the operational template `opt`.
    fn read(opt: &str) -> WebTemplate {
        let opt = opt14::from_xml(opt).expect("the template reads as OPT 1.4");
        build_web_template(&opt).expect("a web template")
    }

    /// A node of an invented web template.
    fn node(
        id: &str,
        rm_type: &str,
        node_id: &str,
        path: &str,
        children: Vec<WebTemplateNode>,
    ) -> WebTemplateNode {
        let mut node = WebTemplateNode::new(rm_type.to_owned(), path.to_owned());
        node.id = id.to_owned();
        node.name = Some(id.to_owned());
        node.node_id = Some(node_id.to_owned());
        node.children = children;
        node
    }

    /// The builder's view of a template of `children`.
    fn built(children: Vec<WebTemplateNode>) -> Built {
        let mut template = read(include_str!("../../tests/fixtures/two-observations.opt"));
        template.tree = node(
            "report",
            "COMPOSITION",
            "openEHR-EHR-COMPOSITION.report.v1",
            "",
            children,
        );
        Built::from(template)
    }

    /// An entry of the pulse archetype at `path` with one rate.
    fn pulse(id: &str, path: &str) -> WebTemplateNode {
        let rate = format!("{path}/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value");
        let rate = node("rate", "DV_COUNT", "at0004", &rate, Vec::new());
        node(
            id,
            "OBSERVATION",
            "openEHR-EHR-OBSERVATION.pulse.v2",
            path,
            vec![rate],
        )
    }

    /// The page's query cases and the deployment probe start from the same
    /// fixture (`resources/js/lib/build.test.ts`).
    #[test]
    fn a_template_with_one_observation_under_two_names_reads_as_the_pages_fixture() {
        let template = read(include_str!("../../tests/fixtures/two-observations.opt"));
        let written = serde_json::to_string_pretty(&Built::from(template)).expect("the props");
        assert_eq!(
            written,
            include_str!("../../tests/fixtures/two-observations.json").trim_end()
        );
    }

    fn predicates(points: &[Point]) -> Vec<&str> {
        points
            .iter()
            .map(|point| point.root.predicate.as_str())
            .collect()
    }

    #[test]
    fn entries_of_one_archetype_are_told_apart_by_their_names() {
        let path = |name: &str| format!("/content[openEHR-EHR-OBSERVATION.pulse.v2{name}]");
        let built = built(vec![
            pulse("Pulse", &path("")),
            pulse("Pulse at rest", &path(",'Pulse at rest'")),
            pulse("Patient's pulse", &path(",'Patient's pulse'")),
        ]);
        assert_eq!(
            predicates(&built.points),
            [
                "openEHR-EHR-OBSERVATION.pulse.v2 and name/value != 'Patient\\'s pulse' \
                 and name/value != 'Pulse at rest'",
                "openEHR-EHR-OBSERVATION.pulse.v2, 'Pulse at rest'",
                "openEHR-EHR-OBSERVATION.pulse.v2, 'Patient\\'s pulse'",
            ]
        );
        let places: Vec<&str> = built.points.iter().map(|p| p.place.as_str()).collect();
        assert_eq!(places, ["Pulse", "Pulse at rest", "Patient's pulse"]);
    }

    #[test]
    fn an_entry_in_two_sections_is_read_in_its_own() {
        let section = |id: &str, name: &str| {
            let path = format!("/content[openEHR-EHR-SECTION.adhoc.v1,'{name}']");
            let entry = pulse(
                "Pulse",
                &format!("{path}/items[openEHR-EHR-OBSERVATION.pulse.v2]"),
            );
            node(
                id,
                "SECTION",
                "openEHR-EHR-SECTION.adhoc.v1",
                &path,
                vec![entry],
            )
        };
        let built = built(vec![
            section("Admission", "Admission"),
            section("Discharge", "Discharge"),
        ]);
        let within: Vec<&[String]> = built
            .points
            .iter()
            .map(|p| p.root.within.as_slice())
            .collect();
        assert_eq!(
            within,
            [
                ["SECTION[openEHR-EHR-SECTION.adhoc.v1, 'Admission']"],
                ["SECTION[openEHR-EHR-SECTION.adhoc.v1, 'Discharge']"],
            ]
        );
        assert_eq!(
            built.points.first().map(|p| p.root.path.as_str()),
            Some(
                "content[openEHR-EHR-SECTION.adhoc.v1, 'Admission']\
                 /items[openEHR-EHR-OBSERVATION.pulse.v2]"
            )
        );
        let places: Vec<&str> = built.points.iter().map(|p| p.place.as_str()).collect();
        assert_eq!(places, ["Pulse · Admission", "Pulse · Discharge"]);
    }

    #[test]
    fn a_choice_of_types_is_two_points_and_other_types_are_counted() {
        let entry = "/content[openEHR-EHR-OBSERVATION.lab.v1]";
        let value = format!("{entry}/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value");
        let types = ["DV_COUNT", "DV_TEXT", "DV_PROPORTION", "DV_DURATION"];
        let result = |rm_type| node("result", rm_type, "at0004", &value, Vec::new());
        let children = types.into_iter().map(result).collect();
        let built = built(vec![node(
            "Lab",
            "OBSERVATION",
            "openEHR-EHR-OBSERVATION.lab.v1",
            entry,
            children,
        )]);
        let places: Vec<&str> = built.points.iter().map(|p| p.place.as_str()).collect();
        assert_eq!(places, ["Lab · DV_COUNT", "Lab · DV_TEXT"]);
        let [first, second] = built.points.as_slice() else {
            panic!("two points: {:?}", built.points);
        };
        assert_ne!(first.key, second.key);
        assert_eq!(
            built.left_out.into_iter().collect::<Vec<_>>(),
            [
                (String::from("DV_DURATION"), 1),
                (String::from("DV_PROPORTION"), 1)
            ]
        );
    }
}
