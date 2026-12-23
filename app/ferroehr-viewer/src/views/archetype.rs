// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An archetype page's props: its header, the nodes of its definition in
//! tree order with what each constrains, the templates that use it and its
//! description.
//!
//! The facts are the archetype object model's (AM 2 AOM, `ARCHETYPE`,
//! `C_OBJECT`, `ARCHETYPE_TERMINOLOGY`, `RESOURCE_DESCRIPTION`), an ADL 1.4
//! source read into the same model. A node is an object whose code the
//! terminology defines; what lies between a node and the next is what the
//! node constrains. No specification governs the page: our own design.

use std::collections::BTreeSet;
use std::fmt::Display;

use openehr_adl::assemble::parse_artefact;
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::{
    AuthoredArchetype, AuthoredArchetypeData,
};
use openehr_am::v2_4::aom2::constraint_model::c_attribute::CAttribute;
use openehr_am::v2_4::aom2::constraint_model::c_attribute_tuple::CAttributeTuple;
use openehr_am::v2_4::aom2::constraint_model::c_complex_object::CComplexObject;
use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;
use openehr_am::v2_4::aom2::constraint_model::c_primitive_object::CPrimitiveObject;
use openehr_am::v2_4::aom2::terminology::archetype_term::ArchetypeTerm;
use openehr_am::v2_4::aom2::terminology::archetype_terminology::ArchetypeTerminology;
use openehr_base::prelude::Interval;
use serde::Serialize;

use crate::cdr::dashboard::Adl;
use crate::views::archetypes::Row;
use crate::views::part::Part;

/// A range a node constrains its value to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bounds {
    /// The unit the range is of, for a quantity.
    pub unit: Option<String>,
    /// The lower bound.
    pub min: Option<String>,
    /// The upper bound.
    pub max: Option<String>,
    /// Whether the lower bound itself is left out.
    pub min_open: bool,
    /// Whether the upper bound itself is left out.
    pub max_open: bool,
}

/// A term of an external terminology a node is bound to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    /// The terminology.
    pub terminology: String,
    /// The code, or the URI the archetype names it by.
    pub code: String,
}

/// One node of the definition, in tree order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    /// How deep it lies, the root at `0`.
    pub depth: usize,
    /// Its code.
    pub code: String,
    /// Its term in the archetype's original language.
    pub name: String,
    /// The term's description.
    pub description: String,
    /// The attribute of the root it lies in, when that is not `data`.
    pub part: Option<String>,
    /// Its RM type, or the types of an `ELEMENT`'s value.
    pub rm_types: Vec<String>,
    /// Its occurrences, `None` when an ADL 2 source leaves them to the RM.
    pub occurrences: Option<String>,
    /// Whether it is a slot another archetype fills.
    pub slot: bool,
    /// The path of the node it repeats.
    pub repeats: Option<String>,
    /// The units its value is given in.
    pub units: Vec<String>,
    /// The ranges its value lies in.
    pub ranges: Vec<Bounds>,
    /// The texts, codes or patterns its value is one of.
    pub values: Vec<String>,
    /// The external terms it is bound to.
    pub bindings: Vec<Binding>,
}

/// What an archetype says of itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Description {
    /// Its purpose, in its original language.
    pub purpose: Option<String>,
    /// Its author, by name and organisation.
    pub author: Option<String>,
    /// The languages its terms are in.
    pub languages: Vec<String>,
    /// Its licence.
    pub licence: Option<String>,
}

/// An archetype as its page draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Definition {
    /// Its nodes in tree order.
    pub nodes: Vec<Node>,
    /// What it says of itself.
    pub description: Description,
}

/// One template that uses the archetype.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    /// The template id.
    pub id: String,
    /// The compositions that use it, `None` when the CDR did not answer.
    pub compositions: Option<u64>,
}

/// The header of the page and the templates that use the archetype.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    /// The archetype as the list draws it.
    pub archetype: Row,
    /// The templates that use it.
    pub templates: Vec<User>,
}

/// The archetype page's props.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchetypePage {
    /// The archetype id.
    pub id: String,
    /// The header.
    pub header: Part<Header>,
    /// The definition, `None` when the header did not read.
    pub definition: Option<Part<Definition>>,
}

/// A terminology code constraint by the terminology it names and its codes.
///
/// An ADL 1.4 source writes `terminology::code, code; assumed` (ADL 1.4
/// `master09` §Custom Syntax), an ADL 2 source one at- or ac-code
/// (ADL 2 `master04.5` §Formal Terminology Constraint).
fn codes(constraint: &str) -> (Option<&str>, Vec<&str>) {
    let inner = constraint.trim_start_matches('[').trim_end_matches(']');
    let (terminology, list) = match inner.split_once("::") {
        Some((terminology, list)) => (Some(terminology.trim()), list),
        None => (None, inner),
    };
    let list = list.split_once(';').map_or(list, |(codes, _)| codes);
    (
        terminology.filter(|terminology| *terminology != "local"),
        list.split(',')
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .collect(),
    )
}

/// What reads the nodes of one archetype.
struct Reader<'a> {
    /// Its terms.
    terminology: &'a ArchetypeTerminology,
    /// Its original language.
    language: &'a str,
    /// Its release.
    adl: Adl,
    /// The nodes read so far.
    nodes: Vec<Node>,
}

impl<'a> Reader<'a> {
    /// The term of `code` in the original language.
    fn term(&self, code: &str) -> Option<&'a ArchetypeTerm> {
        self.terminology.term_definition(self.language, code)
    }

    /// The external terms `code` is bound to, by the code itself or a path
    /// that ends at it (ADL 1.4 `master08` §`Term_bindings` Section).
    fn bindings(&self, code: &str) -> Vec<Binding> {
        let ending = format!("[{code}]");
        self.terminology
            .term_bindings
            .iter()
            .flatten()
            .flat_map(|(terminology, bound)| {
                bound
                    .iter()
                    .filter(|(key, _)| *key == code || key.ends_with(&ending))
                    .map(move |(_, target)| {
                        let target = target.trim_start_matches('[').trim_end_matches(']');
                        Binding {
                            terminology: terminology.clone(),
                            code: target
                                .split_once("::")
                                .map_or(target, |(_, code)| code)
                                .to_owned(),
                        }
                    })
            })
            .collect()
    }

    /// The texts of a terminology code constraint: a local code's term, the
    /// members of a value set, and an external code with its terminology.
    fn terms(&self, constraint: &str) -> Vec<String> {
        let (terminology, codes) = codes(constraint);
        codes
            .into_iter()
            .flat_map(|code| {
                if let Some(terminology) = terminology {
                    return vec![format!("{terminology}::{code}")];
                }
                let members = self
                    .terminology
                    .value_sets
                    .as_ref()
                    .and_then(|sets| sets.get(code));
                match members {
                    Some(set) => set.members.iter().map(|member| self.text(member)).collect(),
                    None => vec![self.text(code)],
                }
            })
            .collect()
    }

    /// The term of `code`, or the code itself when no term defines it.
    fn text(&self, code: &str) -> String {
        self.term(code)
            .map_or_else(|| code.to_owned(), |term| term.text.clone())
    }

    /// Adds what the primitive `object` constrains to `node`.
    fn primitive(&self, node: &mut Node, object: &CPrimitiveObject, unit: Option<&str>) {
        match object {
            CPrimitiveObject::CInteger(c) => ranges(node, c.constraint.as_deref(), unit),
            CPrimitiveObject::CReal(c) => ranges(node, c.constraint.as_deref(), unit),
            CPrimitiveObject::CString(c) => {
                node.values.extend(c.constraint.iter().flatten().cloned());
            }
            CPrimitiveObject::CTerminologyCode(c) => {
                node.values.extend(self.terms(&c.constraint));
            }
            CPrimitiveObject::CDate(c) => node.values.extend(c.pattern_constraint.clone()),
            CPrimitiveObject::CTime(c) => node.values.extend(c.pattern_constraint.clone()),
            CPrimitiveObject::CDateTime(c) => node.values.extend(c.pattern_constraint.clone()),
            CPrimitiveObject::CDuration(c) => node.values.extend(c.pattern_constraint.clone()),
            CPrimitiveObject::CBoolean(_) => {}
        }
    }

    /// Adds what `tuple` constrains to `node`: a quantity's units with the
    /// range of each, or an ordinal's symbols (AM 2 AOM `master04.3`
    /// §Second Order Constraints).
    fn tuple(&self, node: &mut Node, tuple: &CAttributeTuple) {
        let names: Vec<&str> = tuple
            .members
            .iter()
            .flatten()
            .map(|member| member.rm_attribute_name.as_str())
            .collect();
        for row in tuple.tuples.iter().flatten() {
            let member = |name: &str| {
                names
                    .iter()
                    .zip(row.members.iter())
                    .find_map(|(held, object)| (*held == name).then_some(object))
            };
            if let Some(CPrimitiveObject::CString(units)) = member("units") {
                let unit = units.constraint.iter().flatten().next();
                node.units.extend(unit.cloned());
                if let Some(magnitude) = member("magnitude") {
                    self.primitive(node, magnitude, unit.map(String::as_str));
                }
            } else if let Some(symbol) = member("symbol") {
                self.primitive(node, symbol, None);
            }
        }
    }

    /// Reads the objects of `attributes`: those the terminology defines
    /// become nodes at `depth`, and the others are what the node `holder`
    /// constrains.
    fn attributes(
        &mut self,
        attributes: &[CAttribute],
        holder: usize,
        depth: usize,
        part: Option<&str>,
    ) {
        for attribute in attributes {
            let name = attribute.rm_attribute_name.as_str();
            // NOTE: RM 1.2.0 DV_QUANTITY (AM 1.4 C_DV_QUANTITY.property): what the quantity measures, which
            // its units say to a reader, and no value it may take.
            if name == "property" {
                continue;
            }
            let part = if depth == 1 && name != "data" {
                Some(name)
            } else {
                part
            };
            for object in attribute.children.iter().flatten() {
                self.object(object, name, holder, depth, part);
            }
        }
    }

    /// Reads `object`, a child of the attribute `attribute`.
    fn object(
        &mut self,
        object: &CObject,
        attribute: &str,
        holder: usize,
        depth: usize,
        part: Option<&str>,
    ) {
        if let CObject::CComplexObjectProxy(proxy) = object {
            // The target's last code names a proxy the terminology does not.
            let target = proxy.target_path.rsplit_once('[').map_or("", |(_, code)| {
                code.split([']', ',']).next().unwrap_or_default()
            });
            let code = if self.term(&proxy.node_id).is_some() {
                proxy.node_id.as_str()
            } else {
                target
            };
            if self.term(code).is_some() {
                let mut node = self.node(object, code, depth, part);
                node.repeats = Some(proxy.target_path.clone());
                self.nodes.push(node);
            }
            return;
        }
        let (at, below) = if self.term(object.node_id()).is_some() {
            let mut node = self.node(object, object.node_id(), depth, part);
            node.slot = matches!(object, CObject::ArchetypeSlot(_));
            self.nodes.push(node);
            (self.nodes.len().saturating_sub(1), depth.saturating_add(1))
        } else {
            // NOTE: RM data_structures §ELEMENT.value is a DATA_VALUE, a complex object; a primitive
            // under `value` is what a data value holds, such as `DV_DURATION.value`.
            if attribute == "value"
                && matches!(object, CObject::CComplexObject(_))
                && let Some(node) = self.nodes.get_mut(holder)
            {
                let value = object.rm_type_name().to_owned();
                if node.rm_types.iter().any(|name| name == "ELEMENT") {
                    node.rm_types.clear();
                }
                if !node.rm_types.contains(&value) {
                    node.rm_types.push(value);
                }
            }
            (holder, depth)
        };
        match object {
            CObject::CComplexObject(complex) => {
                self.constraints(at, tuples(complex));
                self.attributes(complex.attributes().unwrap_or_default(), at, below, part);
            }
            CObject::ArchetypeSlot(_) | CObject::CComplexObjectProxy(_) => {}
            CObject::CBoolean(c) => self.leaf(at, &CPrimitiveObject::CBoolean(c.clone())),
            CObject::CDate(c) => self.leaf(at, &CPrimitiveObject::CDate(c.clone())),
            CObject::CDateTime(c) => self.leaf(at, &CPrimitiveObject::CDateTime(c.clone())),
            CObject::CDuration(c) => self.leaf(at, &CPrimitiveObject::CDuration(c.clone())),
            CObject::CInteger(c) => self.leaf(at, &CPrimitiveObject::CInteger(c.clone())),
            CObject::CReal(c) => self.leaf(at, &CPrimitiveObject::CReal(c.clone())),
            CObject::CString(c) => self.leaf(at, &CPrimitiveObject::CString(c.clone())),
            CObject::CTerminologyCode(c) => {
                self.leaf(at, &CPrimitiveObject::CTerminologyCode(c.clone()));
            }
            CObject::CTime(c) => self.leaf(at, &CPrimitiveObject::CTime(c.clone())),
        }
    }

    /// Adds what the primitive `object` constrains to the node at `at`.
    fn leaf(&mut self, at: usize, object: &CPrimitiveObject) {
        self.change(at, |reader, node| reader.primitive(node, object, None));
    }

    /// Adds what `tuples` constrain to the node at `at`.
    fn constraints(&mut self, at: usize, tuples: &[CAttributeTuple]) {
        self.change(at, |reader, node| {
            for tuple in tuples {
                reader.tuple(node, tuple);
            }
        });
    }

    /// Changes the node at `at` with `change`, which reads the terms.
    fn change(&mut self, at: usize, change: impl FnOnce(&Self, &mut Node)) {
        let Some(mut node) = self.nodes.get_mut(at).map(std::mem::take) else {
            return;
        };
        change(self, &mut node);
        if let Some(slot) = self.nodes.get_mut(at) {
            *slot = node;
        }
    }

    /// The node of `object` under `code`.
    fn node(&self, object: &CObject, code: &str, depth: usize, part: Option<&str>) -> Node {
        let term = self.term(code);
        Node {
            depth,
            code: code.to_owned(),
            name: self.text(code),
            description: term.map_or_else(String::new, |term| term.description.clone()),
            part: part.map(str::to_owned),
            rm_types: vec![object.rm_type_name().to_owned()],
            occurrences: match (object.occurrences(), self.adl) {
                (Some(occurrences), _) => Some(format!(
                    "{}..{}",
                    occurrences.lower.unwrap_or_default(),
                    occurrences
                        .upper
                        .filter(|_| !occurrences.upper_unbounded)
                        .map_or_else(|| String::from("*"), |upper| upper.to_string())
                )),
                // NOTE: ADL 1.4 master05-cadl §Occurrences: "The default occurrences, if none is
                // mentioned, is {1..1}".
                (None, Adl::Adl14) => Some(String::from("1..1")),
                (None, Adl::Adl2) => None,
            },
            bindings: self.bindings(code),
            ..Node::default()
        }
    }
}

/// The attribute tuples of `object`.
fn tuples(object: &CComplexObject) -> &[CAttributeTuple] {
    match object {
        CComplexObject::CComplexObject(data) => data.attribute_tuples.as_deref(),
        CComplexObject::CArchetypeRoot(root) => root.attribute_tuples.as_deref(),
    }
    .unwrap_or_default()
}

/// Adds the bounded `intervals` to `node`, of `unit` for a quantity.
fn ranges<T: Display>(node: &mut Node, intervals: Option<&[Interval<T>]>, unit: Option<&str>) {
    for interval in intervals.unwrap_or_default() {
        let bounds = Bounds {
            unit: unit.map(str::to_owned),
            min: interval.lower().map(ToString::to_string),
            max: interval.upper().map(ToString::to_string),
            min_open: interval.lower().is_some() && !interval.lower_included(),
            max_open: interval.upper().is_some() && !interval.upper_included(),
        };
        if bounds.min.is_some() || bounds.max.is_some() {
            node.ranges.push(bounds);
        }
    }
}

/// What `archetype` says of itself.
fn describe(archetype: &AuthoredArchetypeData) -> Description {
    let language = &archetype.original_language.code_string;
    let mut languages: BTreeSet<&str> = archetype
        .terminology
        .languages_available()
        .into_iter()
        .collect();
    languages.remove(language.as_str());
    let mut description = Description {
        languages: std::iter::once(language.as_str())
            .chain(languages)
            .map(str::to_owned)
            .collect(),
        ..Description::default()
    };
    if let Some(resource) = &archetype.description {
        let author: Vec<&str> = ["name", "organisation"]
            .into_iter()
            .filter_map(|key| resource.original_author.get(key))
            .map(String::as_str)
            .filter(|part| !part.is_empty())
            .collect();
        description.author = (!author.is_empty()).then(|| author.join(", "));
        description.licence.clone_from(&resource.licence);
        description.purpose = resource
            .details
            .as_ref()
            .and_then(|details| details.get(language))
            .map(|details| details.purpose.clone());
    }
    description
}

impl Definition {
    /// The definition the ADL source `text` of `adl` states, `None` when it
    /// does not read as an authored archetype.
    #[must_use]
    pub fn of(text: &str, adl: Adl) -> Option<Self> {
        let dialect = match adl {
            Adl::Adl14 => Dialect::Adl14,
            Adl::Adl2 => Dialect::Adl2,
        };
        // NOTE: the page shows the source's faults as an unread definition; the CDR validated it.
        let Archetype::AuthoredArchetype(authored) = parse_artefact(text, dialect).ok()? else {
            return None;
        };
        let AuthoredArchetype::AuthoredArchetype(archetype) = *authored else {
            return None;
        };
        let mut reader = Reader {
            terminology: &archetype.terminology,
            language: &archetype.original_language.code_string,
            adl,
            nodes: Vec::new(),
        };
        let root = CObject::CComplexObject(archetype.definition.clone());
        reader.object(&root, "", 0, 0, None);
        Some(Self {
            nodes: reader.nodes,
            description: describe(&archetype),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Adl, Binding, Bounds, Definition, Node, codes};

    fn blood_pressure() -> Definition {
        Definition::of(
            include_str!(
                "../../../../corpus/archetypes/ckm/adl14/openEHR-EHR-OBSERVATION.blood_pressure.v2.adl"
            ),
            Adl::Adl14,
        )
        .expect("the archetype reads")
    }

    fn node<'a>(definition: &'a Definition, code: &str) -> &'a Node {
        definition
            .nodes
            .iter()
            .find(|node| node.code == code)
            .unwrap_or_else(|| panic!("no node {code}"))
    }

    #[test]
    fn the_nodes_run_in_tree_order_under_the_root() {
        let definition = blood_pressure();
        let head: Vec<(usize, &str, &str)> = definition
            .nodes
            .iter()
            .take(5)
            .map(|node| (node.depth, node.code.as_str(), node.name.as_str()))
            .collect();
        assert_eq!(
            head,
            [
                (0, "at0000", "Blood pressure"),
                (1, "at0001", "History"),
                (2, "at0006", "Any event"),
                (3, "at0003", "blood pressure"),
                (4, "at0004", "Systolic"),
            ]
        );
    }

    #[test]
    fn a_quantity_names_its_units_and_the_range_of_each() {
        let definition = blood_pressure();
        let systolic = node(&definition, "at0004");
        assert_eq!(systolic.rm_types, ["DV_QUANTITY"]);
        assert_eq!(systolic.occurrences.as_deref(), Some("0..1"));
        assert_eq!(systolic.units, ["mm[Hg]"]);
        assert_eq!(systolic.values.len(), 0, "the property is no value");
        assert_eq!(
            systolic.ranges,
            [Bounds {
                unit: Some(String::from("mm[Hg]")),
                min: Some(String::from("0")),
                max: Some(String::from("1000")),
                min_open: false,
                max_open: true,
            }]
        );
        assert!(systolic.description.starts_with("Peak systemic arterial"));
    }

    #[test]
    fn a_pattern_inside_a_data_value_names_no_type() {
        let definition = blood_pressure();
        let average = node(&definition, "at1042");
        assert_eq!(average.rm_types, ["INTERVAL_EVENT"]);
        assert!(
            definition
                .nodes
                .iter()
                .flat_map(|node| &node.rm_types)
                .all(|name| name.chars().all(|c| c.is_ascii_uppercase() || c == '_')),
            "every type is an RM class"
        );
    }

    #[test]
    fn a_coded_text_lists_the_terms_of_its_codes() {
        let definition = blood_pressure();
        let position = node(&definition, "at0008");
        assert_eq!(position.part, None, "the state lies in an event");
        assert!(position.values.iter().any(|value| value == "Sitting"));
        let cuff = node(&definition, "at0013");
        assert_eq!(cuff.part.as_deref(), Some("protocol"));
        assert!(cuff.values.iter().any(|value| value == "Adult"), "{cuff:?}");
    }

    #[test]
    fn the_description_names_the_purpose_the_author_and_the_languages() {
        let description = blood_pressure().description;
        assert!(
            description
                .purpose
                .is_some_and(|purpose| purpose.starts_with("To record"))
        );
        assert!(description.author.is_some());
        assert_eq!(
            description.languages.first().map(String::as_str),
            Some("en")
        );
        assert!(
            description
                .languages
                .iter()
                .any(|language| language == "nl")
        );
    }

    #[test]
    fn a_term_constraint_splits_into_its_terminology_and_codes() {
        assert_eq!(
            codes("[local::at0168, at0169; at0168]"),
            (None, vec!["at0168", "at0169"])
        );
        assert_eq!(codes("[openehr::433]"), (Some("openehr"), vec!["433"]));
        assert_eq!(codes("ac1"), (None, vec!["ac1"]));
    }

    #[test]
    fn an_adl2_archetype_reads_its_value_sets_and_bindings() {
        let definition = Definition::of(
            include_str!("../../tests/fixtures/cdr/archetype.adls"),
            Adl::Adl2,
        )
        .expect("the archetype reads");
        let side = node(&definition, "id3");
        assert_eq!(side.rm_types, ["DV_CODED_TEXT"]);
        assert_eq!(side.values, ["Left", "Right"]);
        assert_eq!(side.occurrences.as_deref(), Some("0..1"));
        assert_eq!(
            side.bindings,
            [Binding {
                terminology: String::from("SNOMED-CT"),
                code: String::from("http://snomed.info/id/272741003"),
            }]
        );
    }

    #[test]
    fn a_text_that_is_no_archetype_does_not_read() {
        assert_eq!(Definition::of("not an archetype", Adl::Adl14), None);
    }
}
