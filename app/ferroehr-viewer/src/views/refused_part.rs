// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The nodes an RM or archetype path leads to in a canonical object, and
//! their names in words, as the object gives them (RM `LOCATABLE.name`).

#![expect(
    clippy::disallowed_types,
    reason = "a path of the CDR leads through canonical JSON of any RM class"
)]

use serde_json::Value;

/// A node a path leads to.
#[derive(Clone)]
pub struct Place<'v> {
    /// Its JSON pointer from the object the path starts at.
    pub pointer: String,
    /// The names of the nodes the path leads through, outermost first, without
    /// the data structures.
    pub names: Vec<String>,
    /// The node.
    pub value: &'v Value,
}

impl std::fmt::Debug for Place<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Place")
            .field("pointer", &self.pointer)
            .finish_non_exhaustive()
    }
}

impl<'v> Place<'v> {
    /// The object `tree` itself, which the empty path leads to.
    fn root(tree: &'v Value) -> Self {
        Self {
            pointer: String::new(),
            names: Vec::new(),
            value: tree,
        }
    }

    /// The nodes one step further, `attribute` and the nodes `predicate` keeps.
    fn below(&self, attribute: &str, predicate: Option<&str>) -> Vec<Self> {
        let Some(value) = self.value.get(attribute) else {
            return Vec::new();
        };
        let at = format!("{}/{attribute}", self.pointer);
        let members: Vec<(String, &'v Value)> = match value {
            Value::Array(entries) => entries
                .iter()
                .enumerate()
                .map(|(index, node)| (format!("{at}/{index}"), node))
                .collect(),
            one => vec![(at, one)],
        };
        members
            .into_iter()
            .enumerate()
            .filter(|(index, (_, node))| {
                predicate.is_none_or(|predicate| is_named(node, *index, predicate))
            })
            .map(|(_, (pointer, value))| {
                let mut names = self.names.clone();
                names.extend(spoken(value).map(str::to_owned));
                Self {
                    pointer,
                    names,
                    value,
                }
            })
            .collect()
    }
}

/// The name of the node `node`.
fn name(node: &Value) -> Option<&str> {
    node.pointer("/name/value").and_then(Value::as_str)
}

/// The name of `node` for a reader: a data structure has one the form never
/// shows, such as "Tree".
///
/// NOTE: RM 1.2.0 data structures, HISTORY and `ITEM_STRUCTURE`: containers, whose values are named
/// below them.
fn spoken(node: &Value) -> Option<&str> {
    let class = node.get("_type").and_then(Value::as_str);
    let is_structure = class.is_some_and(|class| class == "HISTORY" || class.starts_with("ITEM_"));
    name(node).filter(|_| !is_structure)
}

/// The steps of `path`, each an attribute and its predicate. A name in a
/// predicate may hold a slash or a bracket, so neither ends a step there.
pub(crate) fn steps(path: &str) -> Vec<(&str, Option<&str>)> {
    let (mut quoted, mut inside) = (false, false);
    path.split(move |character: char| {
        match character {
            '\'' => quoted = !quoted,
            '[' if !quoted => inside = true,
            ']' if !quoted => inside = false,
            _ => {}
        }
        character == '/' && !inside
    })
    .filter(|step| !step.is_empty())
    .map(|step| match step.split_once('[') {
        Some((attribute, rest)) => (attribute, Some(rest.strip_suffix(']').unwrap_or(rest))),
        None => (step, None),
    })
    .collect()
}

/// Whether `node` is the one `predicate` names: at `index` of its list, or by
/// its archetype node id and, when the predicate gives one, its name.
fn is_named(node: &Value, index: usize, predicate: &str) -> bool {
    if let Ok(at) = predicate.parse::<usize>() {
        return at == index;
    }
    let id = predicate.split([',', ' ']).next().unwrap_or_default();
    let asked = predicate
        .split_once('\'')
        .map(|(_, rest)| rest.strip_suffix('\'').unwrap_or(rest));
    let held = node
        .get("archetype_node_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // NOTE: AM Identification §Referencing: `….v1` names every release of version 1 of an archetype.
    let is_release = id.contains('-')
        && held
            .strip_prefix(id)
            .is_some_and(|rest| rest.starts_with('.'));
    (held == id || is_release) && asked.is_none_or(|asked| name(node) == Some(asked))
}

/// Every node of `tree` that `path` leads to, in order.
#[must_use]
pub fn places<'v>(tree: &'v Value, path: &str) -> Vec<Place<'v>> {
    steps(path)
        .into_iter()
        .fold(vec![Place::root(tree)], |found, (attribute, predicate)| {
            found
                .iter()
                .flat_map(|place| place.below(attribute, predicate))
                .collect()
        })
}

/// The last node of `tree` on the way of `path`: a step `tree` does not hold
/// ends it, and the first of several nodes stands for them.
#[must_use]
pub fn nearest<'v>(tree: &'v Value, path: &str) -> Place<'v> {
    let mut at = Place::root(tree);
    for (attribute, predicate) in steps(path) {
        let Some(next) = at.below(attribute, predicate).into_iter().next() else {
            break;
        };
        at = next;
    }
    at
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{nearest, places};

    fn named(name: &str, node: &str) -> Value {
        json!({ "archetype_node_id": node, "name": { "value": name } })
    }

    fn tree() -> Value {
        let mut entry = named("Pulse", "openEHR-EHR-OBSERVATION.pulse.v2.0.1");
        entry["data"] = named("History", "at0001");
        entry["data"]["events"] = json!([
            named("First", "at0002"),
            named("Second/third [late]", "at0002"),
            named("Fourth", "at0002.1"),
        ]);
        json!({ "content": [named("Height", "openEHR-EHR-OBSERVATION.height.v2"), entry] })
    }

    #[test]
    fn a_path_is_told_by_the_names_on_it() {
        for (path, told) in [
            (
                "/content[openEHR-EHR-OBSERVATION.pulse.v2]/data[at0001]/events[at0002]/time",
                vec!["Pulse", "History", "First"],
            ),
            (
                "/content[1]/data/events[at0002,'Second/third [late]']/data",
                vec!["Pulse", "History", "Second/third [late]"],
            ),
            (
                "/content[1]/data/events[at0002 and name/value='Second/third [late]']",
                vec!["Pulse", "History", "Second/third [late]"],
            ),
            ("/content[at0009]/data", vec![]),
            ("/", vec![]),
        ] {
            assert_eq!(nearest(&tree(), path).names, told, "{path}");
        }
    }

    #[test]
    fn a_data_structure_is_not_told() {
        let mut element = named("Temperature", "at0004");
        element["_type"] = json!("ELEMENT");
        let mut data = named("Tree", "at0003");
        data["_type"] = json!("ITEM_TREE");
        data["items"] = json!([element]);
        let mut event = named("Any event", "at0002");
        event["data"] = data;
        let mut history = named("History", "at0001");
        history["_type"] = json!("HISTORY");
        history["events"] = json!([event]);
        let tree = json!({ "data": history });
        assert_eq!(
            nearest(&tree, "/data/events[0]/data/items[0]/value/magnitude").names,
            ["Any event", "Temperature"]
        );
    }

    #[test]
    fn a_path_leads_to_each_node_it_names() {
        let tree = tree();
        let pointers = |path: &str| -> Vec<String> {
            let found = places(&tree, path).into_iter();
            found.map(|place| place.pointer).collect()
        };
        assert_eq!(
            pointers("/content[openEHR-EHR-OBSERVATION.pulse.v2]/data[at0001]/events[at0002]"),
            ["/content/1/data/events/0", "/content/1/data/events/1"]
        );
        assert_eq!(pointers("/content[1]/protocol"), Vec::<String>::new());
    }
}
