// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The paths of an AQL query over `ACCESS_LOG_ENTRY` (#5131), typed against
//! the draft's class table and the RM's, and read out of an entry's view.
//!
//! An attribute path names RM attributes from the entry down, as AQL paths do
//! (QUERY `master03-syntax.adoc` §Identified paths); each step resolves on the
//! class the previous step reached, or on one of its concrete descendants, and
//! a formal generic parameter resolves to the argument its attribute binds
//! (`occurred: DV_INTERVAL<DV_DATE_TIME>`). A path that crosses a container
//! reads one of its items per row ([`super::elements`]), and a predicate on a
//! step (§Predicates) keeps the items it holds for (the module `predicate`). No
//! openEHR spec governs AQL over the access log: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "an entry's view is its ITS-JSON form, the subject view among them, which no \
              generated type carries"
)]

use openehr_query::ast::{IdentifiedPath, PathPart};
use openehr_rm::draft::access_log::model::TABLE;
use openehr_rm::v1_2::model::{self, Container, RmAttribute, RmClass, RmTypeRef};
use serde_json::Value;

use super::elements::Place;
use super::{LogCondition, LogQueryError, predicate};

/// The class the access log is queried as.
pub const ACCESS_LOG_ENTRY: &str = "ACCESS_LOG_ENTRY";

/// What a path's last step reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leaf {
    /// A `String`, `Uri` or `Character`.
    Text,
    /// An `Integer`, `Integer64`, `Real` or `Double`.
    Number,
    /// A `Boolean`.
    Boolean,
    /// An object, or the entry itself.
    Object,
}

/// A typed attribute path from the entry.
#[derive(Debug, Clone, PartialEq)]
pub struct LogPath {
    /// The attribute names, the entry's first; empty for the entry itself.
    pub steps: Vec<String>,
    /// The number of steps to each list the path crosses, ascending. A step
    /// with a predicate is one, whose items are those the predicate holds for.
    pub lists: Vec<usize>,
    /// The predicate of each step that has one, by the number of steps to it,
    /// ascending: a condition whose paths start at the entry and read the
    /// item the step reaches.
    pub predicates: Vec<(usize, LogCondition)>,
    /// What the last step reaches.
    pub leaf: Leaf,
    /// The path as the query wrote it, its variable kept.
    pub text: String,
}

/// A list a path crosses: the steps to it, and the predicates on them.
#[derive(Debug, Clone, PartialEq)]
pub struct LogList {
    /// The attribute names from the entry to the list.
    pub steps: Vec<String>,
    /// The predicates on those steps, as in [`LogPath::predicates`].
    pub predicates: Vec<(usize, LogCondition)>,
}

impl LogList {
    /// The predicate its items meet, and the list without it.
    pub(super) fn held_to(&self) -> Option<(&LogCondition, Self)> {
        let ((depth, condition), before) = self.predicates.split_last()?;
        (*depth == self.steps.len()).then(|| {
            let bare = Self {
                steps: self.steps.clone(),
                predicates: before.to_vec(),
            };
            (condition, bare)
        })
    }
}

/// The list the first `end` of `steps` reach, with the `predicates` on them.
pub(super) fn list_at(
    steps: &[String],
    predicates: &[(usize, LogCondition)],
    end: usize,
) -> LogList {
    LogList {
        steps: steps.iter().take(end).cloned().collect(),
        predicates: predicates
            .iter()
            .filter(|(depth, _)| *depth <= end)
            .cloned()
            .collect(),
    }
}

impl LogPath {
    /// The steps as string slices.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.steps.iter().map(String::as_str).collect()
    }

    /// Each list the path crosses, the outermost first.
    pub fn crossed(&self) -> impl Iterator<Item = LogList> {
        self.lists
            .iter()
            .map(|end| list_at(&self.steps, &self.predicates, *end))
    }

    /// What this path reaches in `view`, reading the elements at `places`
    /// of the lists it crosses: the value, `null` where it reaches nothing.
    #[must_use]
    pub fn read(&self, view: &Value, places: &[Place]) -> Value {
        let mut reached = view;
        for (at, step) in self.steps.iter().enumerate() {
            let Some(value) = reached.get(step) else {
                return Value::Null;
            };
            reached = match places.iter().find(|(depth, _)| *depth == at + 1) {
                // A step with a predicate that reaches one object has that object at its place 0.
                Some((_, place)) => match place.and_then(|place| match value.as_array() {
                    Some(list) => list.get(place),
                    None => (place == 0).then_some(value),
                }) {
                    Some(element) => element,
                    None => return Value::Null,
                },
                None => value,
            };
        }
        reached.clone()
    }
}

/// `path`, written over `variable`, typed against the entry's classes, the
/// parameters its predicates name added to `params`.
///
/// # Errors
/// [`LogQueryError::UnknownVariable`] for a path over another variable,
/// [`LogQueryError::PathPredicate`] for a predicate on the variable,
/// [`LogQueryError::UnknownAttribute`] for a step no class it can reach
/// declares, and what a predicate does not compare.
pub(super) fn resolve(
    path: &IdentifiedPath,
    variable: &str,
    params: &mut Vec<String>,
) -> Result<LogPath, LogQueryError> {
    let text = path.column_path_with_variable();
    if path.root != variable {
        return Err(LogQueryError::UnknownVariable(path.root.clone()));
    }
    if path.predicate.is_some() {
        return Err(LogQueryError::PathPredicate(text));
    }
    let entry = Walk {
        on: Reached::Class {
            class: class(ACCESS_LOG_ENTRY).ok_or(LogQueryError::NoModel)?,
            arguments: &[],
        },
        steps: Vec::new(),
        lists: Vec::new(),
        predicates: Vec::new(),
    };
    let parts = path.path.as_ref().map_or(&[][..], |p| p.parts.as_slice());
    Ok(entry.follow(parts, params)?.path(text))
}

/// A path being typed, up to the step reached.
#[derive(Clone)]
pub(super) struct Walk {
    /// What the last step reached.
    on: Reached,
    /// As [`LogPath::steps`].
    steps: Vec<String>,
    /// As [`LogPath::lists`].
    lists: Vec<usize>,
    /// As [`LogPath::predicates`].
    predicates: Vec<(usize, LogCondition)>,
}

impl Walk {
    /// This walk followed along `parts`.
    ///
    /// # Errors
    /// As [`resolve`].
    pub(super) fn follow(
        mut self,
        parts: &[PathPart],
        params: &mut Vec<String>,
    ) -> Result<Self, LogQueryError> {
        for part in parts {
            let Reached::Class { class, arguments } = self.on else {
                return Err(LogQueryError::UnknownAttribute {
                    attribute: part.name.clone(),
                    class: self.on.name().to_owned(),
                });
            };
            let found =
                attribute(class, &part.name).ok_or_else(|| LogQueryError::UnknownAttribute {
                    attribute: part.name.clone(),
                    class: class.name.to_owned(),
                })?;
            self.steps.push(part.name.clone());
            let depth = self.steps.len();
            if found.container != Container::None || part.predicate.is_some() {
                self.lists.push(depth);
            }
            self.on = reached(class, arguments, found)?;
            if let Some(written) = &part.predicate {
                let condition = predicate::condition(written, &self, params)?;
                self.predicates.push((depth, condition));
            }
        }
        Ok(self)
    }

    /// The path this walk followed, written `text`.
    pub(super) fn path(self, text: String) -> LogPath {
        LogPath {
            leaf: self.on.leaf(),
            steps: self.steps,
            lists: self.lists,
            predicates: self.predicates,
            text,
        }
    }
}

/// What a step reached: a class with its generic arguments, or a primitive.
#[derive(Clone, Copy)]
enum Reached {
    /// A class of the draft or the RM.
    Class {
        /// The class.
        class: &'static RmClass,
        /// The arguments its formal generic parameters are bound to.
        arguments: &'static [RmTypeRef],
    },
    /// A primitive type, by name.
    Primitive(&'static str),
}

impl Reached {
    /// The name of what was reached.
    fn name(self) -> &'static str {
        match self {
            Self::Class { class, .. } => class.name,
            Self::Primitive(name) => name,
        }
    }

    /// What a path ending here reaches.
    fn leaf(self) -> Leaf {
        match self.name() {
            "Integer" | "Integer64" | "Real" | "Double" => Leaf::Number,
            "Boolean" => Leaf::Boolean,
            _ if matches!(self, Self::Primitive(_)) => Leaf::Text,
            _ => Leaf::Object,
        }
    }
}

/// What `found`, an attribute of `class` whose generic parameters `arguments`
/// bind, reaches.
fn reached(
    class: &'static RmClass,
    arguments: &'static [RmTypeRef],
    found: &'static RmAttribute,
) -> Result<Reached, LogQueryError> {
    let bound = found.formal.and_then(|formal| {
        let position = class.generic_params.iter().position(|p| p.name == formal)?;
        arguments.get(position)
    });
    let (name, arguments) = bound.map_or((found.declared_type, found.type_params), |argument| {
        (argument.name, argument.params)
    });
    if model::is_primitive(name) {
        return Ok(Reached::Primitive(name));
    }
    let class = class_named(name)?;
    Ok(Reached::Class { class, arguments })
}

/// The class `name` names, of the draft or the RM.
fn class(name: &str) -> Option<&'static RmClass> {
    TABLE
        .classes
        .iter()
        .find(|class| class.name == name)
        .or_else(|| model::class(name))
}

/// The class `name` names.
///
/// # Errors
/// [`LogQueryError::NoModel`] when neither table holds it.
fn class_named(name: &str) -> Result<&'static RmClass, LogQueryError> {
    class(name).ok_or(LogQueryError::NoModel)
}

/// The attribute `name` of `on`, or of the first of its concrete descendants
/// that declares it.
fn attribute(on: &'static RmClass, name: &str) -> Option<&'static RmAttribute> {
    let own = |class: &'static RmClass| class.attributes.iter().find(|a| a.name == name);
    own(on).or_else(|| {
        on.descendants
            .iter()
            .filter_map(|descendant| class(descendant))
            .find_map(own)
    })
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;

    use super::*;

    /// The first column of the query `aql`, typed.
    fn path(aql: &str) -> Result<LogPath, LogQueryError> {
        let query = parse_str(aql).expect("parses");
        let path = query
            .select
            .columns
            .first()
            .and_then(|column| match &column.column {
                openehr_query::ast::ColumnExpr::Path(path) => Some(path.clone()),
                _ => None,
            })
            .expect("a path column");
        resolve(&path, "l", &mut Vec::new())
    }

    #[test]
    fn the_paths_the_design_names_resolve() {
        let party = path("SELECT l/accessor/party/external_ref/id/value FROM ACCESS_LOG_ENTRY l")
            .expect("resolves");
        assert_eq!(party.leaf, Leaf::Text);
        assert_eq!(party.lists, [0; 0]);
        let version =
            path("SELECT l/items/version_id/value FROM ACCESS_LOG_ENTRY l").expect("resolves");
        assert_eq!(version.lists, [1], "items is a list");
        assert_eq!(version.leaf, Leaf::Text);
        assert!(
            path("SELECT l/link/sequence FROM ACCESS_LOG_ENTRY l").is_err(),
            "a record carries no link (#6242)"
        );
        assert!(
            path("SELECT l/is_emergency FROM ACCESS_LOG_ENTRY l").is_err(),
            "an entry carries no emergency mark of its own (#6587)"
        );
        assert_eq!(
            path("SELECT l/authorisations/reason FROM ACCESS_LOG_ENTRY l")
                .expect("resolves")
                .leaf,
            Leaf::Text
        );
        assert_eq!(
            path("SELECT l FROM ACCESS_LOG_ENTRY l")
                .expect("resolves")
                .leaf,
            Leaf::Object
        );
    }

    #[test]
    fn a_generic_parameter_resolves_to_its_argument() {
        let lower = path("SELECT l/occurred/lower/value FROM ACCESS_LOG_ENTRY l")
            .expect("DV_INTERVAL<DV_DATE_TIME>");
        assert_eq!(lower.leaf, Leaf::Text);
    }

    #[test]
    fn an_unknown_step_is_refused() {
        assert!(matches!(
            path("SELECT l/accessor/nickname FROM ACCESS_LOG_ENTRY l"),
            Err(LogQueryError::UnknownAttribute { .. })
        ));
        assert!(matches!(
            path("SELECT x/uid/value FROM ACCESS_LOG_ENTRY l"),
            Err(LogQueryError::UnknownVariable(_))
        ));
        assert!(matches!(
            path("SELECT l[uid/value='x']/items FROM ACCESS_LOG_ENTRY l"),
            Err(LogQueryError::PathPredicate(_))
        ));
    }

    /// A predicate on a step is a condition on the item the step reaches, a
    /// step to one object included (QUERY `AqlParser.g4`, `pathPart`, #8439).
    #[test]
    fn a_predicate_on_a_step_is_typed_as_a_condition() {
        let version = path(
            "SELECT l/items[rm_type = 'COMPOSITION' OR was_delivered = $given]/version_id/value \
             FROM ACCESS_LOG_ENTRY l",
        )
        .expect("resolves");
        assert_eq!(version.lists, [1]);
        let [(1, LogCondition::Or(left, right))] = version.predicates.as_slice() else {
            panic!("one predicate: {version:?}");
        };
        for (side, last) in [(left, "rm_type"), (right, "was_delivered")] {
            let LogCondition::Compare { path, .. } = side.as_ref() else {
                panic!("a comparison: {side:?}");
            };
            assert_eq!(path.names(), ["items", last]);
        }
        let single =
            path("SELECT l/accessor[kind/defining_code/code_string = 'x'] FROM ACCESS_LOG_ENTRY l")
                .expect("resolves");
        assert_eq!(single.lists, [1]);
        for refused in [
            "l/items[nickname = 'x']",
            "l/items[version_id = 'x']",
            "l/items[rm_type = rm_type]",
        ] {
            let aql = ["SELECT", refused, "FROM ACCESS_LOG_ENTRY l"].join(" ");
            assert!(path(&aql).is_err(), "{refused}");
        }
    }

    #[test]
    fn a_path_reads_through_lists() {
        let view = serde_json::json!({
            "items": [{"version_id": {"value": "a::s::1"}}, {"version_id": {"value": "b::s::2"}}],
            "ehr_id": {"value": "e"}
        });
        let version =
            path("SELECT l/items/version_id/value FROM ACCESS_LOG_ENTRY l").expect("resolves");
        for (place, expected) in [
            (Some(0), serde_json::json!("a::s::1")),
            (Some(1), serde_json::json!("b::s::2")),
            (None, Value::Null),
        ] {
            assert_eq!(version.read(&view, &[(1, place)]), expected);
        }
        let ehr = path("SELECT l/ehr_id/value FROM ACCESS_LOG_ENTRY l").expect("resolves");
        assert_eq!(ehr.read(&view, &[]), serde_json::json!("e"));
        let absent = path("SELECT l/query/language FROM ACCESS_LOG_ENTRY l").expect("resolves");
        assert_eq!(absent.read(&view, &[]), Value::Null);
    }
}
