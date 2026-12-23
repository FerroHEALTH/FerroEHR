// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The fields of a form that stand for one node of a composition.
//!
//! An element whose template allows several kinds of value has a field for
//! each kind, and holds one of them (RM `ELEMENT.value`, 0..1). A template
//! may also hold one node twice, with one path and one name, and then a
//! stored value does not say which of the two it is.

use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};

use crate::views::form::{Field, Form, LockReason};

/// What `key` has after `prefix`, when it is `prefix`, one of its suffixes or
/// a key below it.
pub(crate) fn below<'k>(key: &'k str, prefix: &str) -> Option<&'k str> {
    key.strip_prefix(prefix)
        .filter(|rest| rest.is_empty() || rest.starts_with(['|', '/']))
}

/// The nodes of a template that share a node of the composition, by their
/// FLAT keys.
#[derive(Default)]
pub(super) struct Shared {
    /// For each element of several kinds of value, the key of each kind.
    kinds: Vec<Vec<String>>,
    /// Each node that has an earlier one of its path and name beside it.
    twins: Vec<String>,
    /// Each kind of value of an element with an earlier kind of its class, such
    /// as a second type of interval: FLAT reads a stored one as the first.
    shadowed: Vec<String>,
    /// The name of the element of each kind of value and each bound of an
    /// interval, which have no name of their own.
    names: Vec<(String, String)>,
}

impl Shared {
    pub(super) fn of(wt: &WebTemplate) -> Self {
        let mut shared = Self::default();
        shared.gather(&wt.tree, &wt.tree.id, None);
        shared
    }

    fn gather(&mut self, node: &WebTemplateNode, key: &str, element: Option<&str>) {
        let name = node.localized_name.as_deref().or(element);
        if let Some(element) = element.filter(|_| node.localized_name.is_none()) {
            self.names.push((key.to_owned(), element.to_owned()));
        }
        // The nodes below an element or an interval are of its one value.
        let is_value = node.rm_type == "ELEMENT" || node.rm_type.starts_with("DV_INTERVAL");
        let element = name.filter(|_| is_value);
        let keys: Vec<String> = node
            .children
            .iter()
            .map(|child| format!("{key}/{}", child.flat_segment()))
            .collect();
        let mut paths = Vec::new();
        for (child, key) in node.children.iter().zip(&keys) {
            if node.rm_type != "ELEMENT" && paths.contains(&&child.aql_path) {
                self.twins.push(key.clone());
            }
            paths.push(&child.aql_path);
            self.gather(child, key, element);
        }
        if node.rm_type == "ELEMENT" && keys.len() > 1 {
            let mut classes = Vec::new();
            for (child, key) in node.children.iter().zip(&keys) {
                let class = child.rm_type.split('<').next();
                if classes.contains(&class) {
                    self.shadowed.push(key.clone());
                }
                classes.push(class);
            }
            self.kinds.push(keys);
        }
    }

    /// Tells `field` the other `keys` of the form that are of its element,
    /// whether it is the second of two alike, and the name it goes by.
    pub(super) fn describe(&self, field: &mut Field, keys: &[String]) {
        let is_under = |key: &str, node: &String| below(key, node).is_some();
        let element = self
            .kinds
            .iter()
            .find_map(|kinds| Some((kinds, kinds.iter().find(|kind| is_under(&field.key, kind))?)));
        if let Some((kinds, own)) = element {
            let others = || kinds.iter().filter(|kind| *kind != own);
            field.other_kinds = keys
                .iter()
                .filter(|key| others().any(|kind| is_under(key, kind)))
                .cloned()
                .collect();
        }
        if let Some((_, name)) = self.names.iter().find(|(key, _)| *key == field.key) {
            field.label.clone_from(name);
        }
        let is_one_of = |nodes: &[String]| nodes.iter().any(|node| is_under(&field.key, node));
        field.unread = if is_one_of(&self.twins) {
            Some(LockReason::Twin)
        } else {
            is_one_of(&self.shadowed).then_some(LockReason::Kind)
        };
    }
}

/// Puts the lower bound of each interval of `fields` before its upper one: the
/// Web Template may have them the other way round.
pub(super) fn from_before_to(fields: &mut [Field]) {
    for at in 1..fields.len() {
        if let Some([first, second]) = fields.get_mut(at.saturating_sub(1)..=at)
            && let Some(interval) = first.key.strip_suffix("/upper")
            && second.key.strip_suffix("/lower") == Some(interval)
        {
            std::mem::swap(first, second);
        }
    }
}

/// The last field of `form` that is given a value while its element has one of
/// another kind: `is_given` says which fields are given one, and `has_value`
/// which have one after that.
pub(crate) fn taken(
    form: &Form,
    is_given: impl Fn(&Field) -> bool,
    has_value: impl Fn(&Field) -> bool,
) -> Option<&Field> {
    let holding: Vec<&String> = form
        .fields()
        .filter(|field| has_value(field))
        .map(|field| &field.key)
        .collect();
    form.fields()
        .filter(|field| is_given(field))
        .filter(|field| field.other_kinds.iter().any(|key| holding.contains(&key)))
        .last()
}
