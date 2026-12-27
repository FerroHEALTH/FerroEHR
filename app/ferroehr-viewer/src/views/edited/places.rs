// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The fields of a form found in the stored composition, and what each
//! stored value brings to its field.

use std::collections::{BTreeMap, BTreeSet};

use openehr_rm::prelude::Composition;
use openehr_rm::v1_2::model::{attribute, is_a};
use openehr_sdt::flat::attribute_keys::{KeyForm, attribute_of_key};
use openehr_sdt::flat::validation::validate_datum;
use openehr_sdt::flat::webtemplate::model::{WebTemplateInputType, WebTemplateNode};
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::{Map, Value};

use crate::cdr::carried::Stored;
use crate::cdr::compose::{FlatDocument, FlatValue};
use crate::preferences::Locale;
use crate::views::edited::keys::{
    element_of, is_bound, is_data, is_of_the_element, says_why_null, uid_key,
};
use crate::views::form::cards::Group;
use crate::views::form::kinds::below;
use crate::views::form::{Choice, Clearing, Field, Input, LockReason, Locked, text_of};
use crate::views::number::shown;

/// The values of `magnitude_status` (RM `DV_QUANTIFIED`, invariant
/// `Magnitude_status_valid`).
pub(super) const STATUSES: [&str; 6] = ["=", "<", ">", "<=", ">=", "~"];

/// The nodes of the marked copy by the FLAT keys the form names them by.
pub(super) struct Places<'v> {
    root: &'v Value,
    /// The key of the composition itself.
    id: &'v str,
    document: &'v FlatDocument,
    /// Each marked node with the nodes it stands in, the nearest first.
    nodes: BTreeMap<&'v str, Vec<&'v Value>>,
    /// The language a number is shown in.
    locale: Locale,
}

/// The value a field stands for in the stored composition.
pub(super) enum Held<'v> {
    /// None, and the form holds none either.
    Nothing,
    /// None, and the element says why.
    Null,
    /// This one.
    Value(&'v Value),
    /// One the form writes from a place that is not known.
    Unknown,
}

impl<'v> Places<'v> {
    pub(super) fn of(
        stored: &'v Stored<Composition>,
        document: &'v FlatDocument,
        id: &'v str,
        locale: Locale,
    ) -> Self {
        let mut nodes = BTreeMap::new();
        gather(stored.tree(), &mut Vec::new(), &mut nodes);
        Self {
            root: stored.tree(),
            id,
            document,
            nodes,
            locale,
        }
    }

    /// Whether `shown`, what the form writes of the document, holds each
    /// entry, section, cluster and element of the composition, and each once.
    ///
    /// The uid of an element that holds an interval is not in the document,
    /// so such an element is counted and not named.
    pub(super) fn each_once(&self, shown: &Value) -> bool {
        let mut named = BTreeSet::new();
        let once = self
            .document
            .iter()
            .filter(|(key, _)| key.ends_with("/_uid"))
            .all(|(_, mark)| named.insert(text_of(mark)));
        let mut read = 0_usize;
        count_items(shown, &mut read);
        let mut held = 0_usize;
        count_items(self.root, &mut held);
        once && read == held
            && self.nodes.iter().all(|(mark, nodes)| {
                let Some(node) = nodes.first() else {
                    return false;
                };
                named.contains(*mark) || !is_item(node) || holds_interval(node)
            })
    }

    /// The node the mark at the uid of `key` names, with those above it.
    fn marked(&self, key: &str) -> Option<&Vec<&'v Value>> {
        match self.document.get(&uid_key(key))? {
            FlatValue::Text(mark) => self.nodes.get(mark.as_str()),
            _ => None,
        }
    }

    /// The nodes `key` may name, the nearest first: the marked node, the
    /// attribute of a node above, or the nodes around a marked node below it,
    /// for an event or an activity, whose uid FLAT does not write. One that
    /// holds no such node is found by [`Self::left_empty`].
    fn around(&self, key: &str) -> Vec<&'v Value> {
        if key == self.id {
            return vec![self.root];
        }
        if let Some(nodes) = self.marked(key) {
            return nodes.clone();
        }
        if let Some(value) = self.attribute(key) {
            return vec![value];
        }
        let below_it = self.document.keys().find_map(|held| {
            let node = held.strip_suffix("/_uid")?;
            below(node, key).filter(|rest| !rest.is_empty())?;
            self.marked(node)
        });
        below_it
            .cloned()
            .or_else(|| self.left_empty(key))
            .unwrap_or_default()
    }

    /// The event or the activity `key` names once its last element is cleared:
    /// the only one of its entry the document names nothing in. `None` when
    /// more of them are empty, since nothing tells which of them `key` is.
    fn left_empty(&self, key: &str) -> Option<Vec<&'v Value>> {
        let in_document = |held: &String| below(held, key).is_some_and(|rest| !rest.is_empty());
        if !self.document.keys().any(in_document) {
            return None;
        }
        let mut above = key;
        let entry = loop {
            (above, _) = above.rsplit_once('/')?;
            if let Some(nodes) = self.marked(above) {
                break *nodes.first()?;
            }
        };
        let stands_in =
            |nodes: &[&Value], node: &Value| nodes.iter().any(|held| std::ptr::eq(*held, node));
        let named: Vec<&Vec<&Value>> = self
            .document
            .keys()
            .filter_map(|held| self.marked(held.strip_suffix("/_uid")?))
            .collect();
        let mut empty = self.nodes.values().filter(|nodes| {
            nodes.first().is_some_and(|node| {
                let class = node.get("_type").and_then(Value::as_str);
                class.is_some_and(|class| is_a(class, "EVENT") || class == "ACTIVITY")
                    && stands_in(nodes, entry)
                    && !named.iter().any(|named| stands_in(named, node))
            })
        });
        let only = empty.next()?;
        empty.next().is_none().then(|| only.clone())
    }

    /// The value of the RM attribute the last segment of `key` names on a
    /// node above it (Simplified Formats `master05`, the class tables).
    fn attribute(&self, key: &str) -> Option<&'v Value> {
        let (owner, name) = self.owner(key)?;
        owner.get(name)
    }

    /// The object that has the RM attribute the last segment of `key` names,
    /// and the name of the attribute.
    fn owner(&self, key: &str) -> Option<(&'v Value, &'static str)> {
        let (above, segment) = key.rsplit_once('/')?;
        let segment = segment.split(':').next()?;
        let (node, row) = self.around(above).into_iter().find_map(|node| {
            let class = node.get("_type")?.as_str()?;
            Some((node, attribute_of_key(class, segment, KeyForm::Step)?))
        })?;
        let mut path = row.rm_path.rsplitn(2, '/');
        let name = path.next()?;
        let owner = path
            .next()
            .into_iter()
            .flat_map(|path| path.split('/'))
            .try_fold(node, |value, step| value.get(step))?;
        Some((owner, name))
    }

    /// Whether the field `key` is an attribute the reference model asks of
    /// its object, which no version is without.
    fn is_mandatory(&self, key: &str) -> bool {
        self.owner(key).is_some_and(|(owner, name)| {
            let class = owner.get("_type").and_then(Value::as_str);
            class
                .and_then(|class| attribute(class, name))
                .is_some_and(|attribute| attribute.is_mandatory)
        })
    }

    /// The value the field `field` stands for.
    fn held(&self, field: &Field) -> Held<'v> {
        let in_document = self.document.keys().any(|key| {
            below(key, &field.key)
                .is_some_and(|rest| !is_of_the_element(rest) && !says_why_null(rest))
        });
        let element = element_of(&field.key, self.document)
            .and_then(|key| self.marked(&key)?.first().copied())
            .filter(|node| node.get("_type").and_then(Value::as_str) == Some("ELEMENT"));
        let own = element_of(&field.key, self.document).is_some_and(|key| key == field.key);
        match (element, in_document) {
            (Some(element), true) => match element.get("value") {
                Some(value) => Held::Value(value),
                None => Held::Unknown,
            },
            (Some(element), false) if own && element.get("value").is_some() => Held::Unknown,
            // One bound stands empty in an interval the element holds, and the interval is one value.
            (Some(element), false) if is_bound(&field.key) && holds_interval(element) => {
                element.get("value").map_or(Held::Unknown, Held::Value)
            }
            (Some(element), false) if element.get("null_flavour").is_some() => Held::Null,
            (_, false) => Held::Nothing,
            (None, true) => self
                .attribute(&field.key)
                .map_or(Held::Unknown, Held::Value),
        }
    }

    /// Tells `field`, of the template node `node`, what its stored value brings.
    pub(super) fn describe(&self, field: &mut Field, node: Option<&WebTemplateNode>) {
        let value = match self.held(field) {
            Held::Nothing => {
                if let Some(reason) = field.unread {
                    field.locked = Some(self.lock(field, reason));
                }
                return;
            }
            Held::Null => {
                field.goes = vec![String::from("null_flavour")];
                return;
            }
            Held::Unknown => {
                field.locked = Some(self.lock(field, LockReason::Place));
                return;
            }
            Held::Value(value) => value,
        };
        let reason = match unshown(&field.rm_type, value) {
            Ok(goes) => {
                field.goes = goes;
                if field.shows_precision(self.document) {
                    field.goes.retain(|part| part != "precision");
                }
                self.opened(field, value, node)
            }
            Err(reason) => Some(reason),
        };
        if let Some(reason) = reason {
            field.goes = Vec::new();
            field.locked = Some(self.lock(field, reason));
            return;
        }
        if value.get("magnitude_status").is_some() {
            field.status = Some(status(&field.key));
        }
        field.clearing = self.clearing(field);
        // A group left empty goes with its last value, so a required one may leave with it.
        field.mandatory = match &field.clearing {
            Some(clearing) => field.required && clearing.clusters.is_empty(),
            None => self.is_mandatory(&field.key),
        };
    }

    /// Why `field` is locked for its stored `value`. One the template node
    /// `node` refuses is named instead ([`Field::unlisted`]), and one outside a
    /// list that is open to others stays locked, since it saves as it is.
    fn opened(
        &self,
        field: &mut Field,
        value: &Value,
        node: Option<&WebTemplateNode>,
    ) -> Option<LockReason> {
        let reason = field.unshown(self.document);
        let faults = node.map_or_else(Vec::new, |node| validate_datum(value, node));
        match reason {
            Some(LockReason::Unlisted) if !faults.is_empty() => {}
            None if faults
                .iter()
                .any(|fault| fault.kind == ValidationKind::CodedValue) =>
            {
                field.foreign = terminology(value);
            }
            reason => return reason,
        }
        field.unlisted = field.refused(self.document);
        None
    }

    /// The lock of `field` for `reason`, with what it holds.
    fn lock(&self, field: &Field, reason: LockReason) -> Locked {
        Locked {
            reason,
            texts: self.texts(&field.key),
        }
    }

    /// What clearing `field` takes out, `None` for a value that is no
    /// element's.
    fn clearing(&self, field: &Field) -> Option<Clearing> {
        let key = element_of(&field.key, self.document)?;
        let nodes = self.marked(&key)?;
        let class = |node: &Value| {
            let class = node.get("_type").and_then(Value::as_str);
            class.unwrap_or_default().to_owned()
        };
        let name = |node: &Value| {
            let name = node.pointer("/name/value").and_then(Value::as_str);
            name.unwrap_or_default().to_owned()
        };
        let mut parts = field.goes.clone();
        let clusters = nodes.iter().filter(|node| class(node) == "CLUSTER");
        for node in nodes.first().into_iter().chain(clusters.clone()) {
            for part in ["links", "feeder_audit"] {
                if node.get(part).is_some() && !parts.iter().any(|held| held == part) {
                    parts.push(part.to_owned());
                }
            }
        }
        let entry = nodes.iter().find(|node| is_a(&class(node), "ENTRY"));
        Some(Clearing {
            parts,
            clusters: clusters.map(|node| name(node)).collect(),
            stays: name(entry.unwrap_or(&self.root)),
        })
    }

    /// How many elements hold a value that no field of `groups` shows, by group.
    ///
    /// Such an element counts at the entry it stands in, whichever occurrence
    /// that is, and one of an entry with no field at the first group it shares
    /// the most sections with. One of an item the form does not draw counts
    /// nowhere.
    pub(super) fn more(&self, groups: &[Group]) -> Vec<usize> {
        // The place of a key in the template: its segments, whatever their index.
        let place = |key: &str| -> Vec<String> {
            let segments = key.split('/').map(|segment| segment.split(':').next());
            segments.flatten().map(str::to_owned).collect()
        };
        let shown: BTreeSet<String> = groups
            .iter()
            .flat_map(|group| &group.fields)
            .filter_map(|field| element_of(&field.key, self.document))
            .collect();
        let places: Vec<Vec<String>> = groups.iter().map(|group| place(&group.key)).collect();
        let mut more = vec![0_usize; groups.len()];
        for key in self
            .document
            .keys()
            .filter_map(|key| key.strip_suffix("/_uid"))
            .filter(|key| !shown.contains(*key))
        {
            let node = self.marked(key).and_then(|nodes| nodes.first());
            if node.is_none_or(|node| node.get("value").is_none()) {
                continue;
            }
            let at = place(key);
            let shared = |group: &Vec<String>| {
                let pairs = group.iter().zip(&at);
                pairs.take_while(|(one, other)| one == other).count()
            };
            // The last of several maxima wins, so the groups go in reverse. The root alone is no item.
            let nearest = places
                .iter()
                .map(shared)
                .enumerate()
                .rev()
                .max_by_key(|(_, shared)| *shared)
                .filter(|(_, shared)| *shared > 1);
            if let Some(count) = nearest.and_then(|(index, _)| more.get_mut(index)) {
                *count = count.saturating_add(1);
            }
        }
        more
    }

    /// What `document` holds of the value of the field `key`, as texts: its
    /// `|value` or its bare value when it writes one, else every part.
    fn texts(&self, key: &str) -> Vec<String> {
        let one = [format!("{key}|value"), key.to_owned()];
        if let Some(value) = one.iter().find_map(|key| self.document.get(key)) {
            let status = self.document.get(&format!("{key}|magnitude_status"));
            let texts = status.into_iter().chain([value]);
            return texts.map(|value| self.text(value)).collect();
        }
        self.document
            .iter()
            .filter(|(held, _)| below(held, key).is_some_and(is_data))
            .map(|(_, value)| self.text(value))
            .filter(|text| !text.is_empty())
            .collect()
    }

    /// `value` as a person reads it.
    fn text(&self, value: &FlatValue) -> String {
        let text = text_of(value);
        match value {
            FlatValue::Decimal(_) => shown(&text, self.locale),
            _ => text,
        }
    }
}

/// The terminology of the code `value` holds.
fn terminology(value: &Value) -> Option<String> {
    let named = [
        "/defining_code/terminology_id/value",
        "/symbol/defining_code/terminology_id/value",
    ]
    .into_iter()
    .find_map(|at| value.pointer(at)?.as_str())?;
    Some(named.to_owned())
}

/// Whether `node` is an entry, a section, a cluster or an element.
pub(super) fn is_item(node: &Value) -> bool {
    node.get("_type")
        .and_then(Value::as_str)
        .is_some_and(|class| {
            ["ENTRY", "SECTION", "ITEM"]
                .into_iter()
                .any(|item| is_a(class, item))
        })
}

/// Whether the element `node` holds an interval.
pub(super) fn holds_interval(node: &Value) -> bool {
    node.pointer("/value/_type").and_then(Value::as_str) == Some("DV_INTERVAL")
}

/// Adds to `count` the entries, sections, clusters and elements of `tree`.
pub(super) fn count_items(tree: &Value, count: &mut usize) {
    if is_item(tree) {
        *count = count.saturating_add(1);
    }
    match tree {
        Value::Object(members) => members.values().for_each(|below| count_items(below, count)),
        Value::Array(entries) => entries.iter().for_each(|below| count_items(below, count)),
        _ => {}
    }
}

/// Adds every marked node of `value` to `nodes`, with those it stands in.
pub(super) fn gather<'v>(
    value: &'v Value,
    above: &mut Vec<&'v Value>,
    nodes: &mut BTreeMap<&'v str, Vec<&'v Value>>,
) {
    let node = value.get("_type").is_some();
    if node {
        above.push(value);
    }
    if value.get("archetype_node_id").is_some()
        && let Some(mark) = value
            .get("uid")
            .and_then(|uid| uid.get("value"))
            .and_then(Value::as_str)
    {
        nodes.insert(mark, above.iter().rev().copied().collect());
    }
    match value {
        Value::Object(members) => members
            .values()
            .for_each(|below| gather(below, above, nodes)),
        Value::Array(entries) => entries.iter().for_each(|below| gather(below, above, nodes)),
        _ => {}
    }
    if node {
        above.pop();
    }
}

/// The input of the `magnitude_status` of the field `key`.
pub(super) fn status(key: &str) -> Input {
    Input {
        key: format!("{key}|magnitude_status"),
        suffix: Some(String::from("magnitude_status")),
        kind: WebTemplateInputType::CodedText,
        choices: STATUSES
            .iter()
            .map(|status| Choice {
                value: (*status).to_owned(),
                label: (*status).to_owned(),
                bounds: None,
                precision: None,
            })
            .collect(),
        bounds: None,
        precision: None,
    }
}

/// The attributes the inputs of a field of the type `rm_type` write, `None`
/// for a type the form does not change once it is stored: a `DV_MULTIMEDIA`,
/// whose media type and size are of the old content, and a party.
pub(super) fn written(rm_type: &str) -> Option<&'static [&'static str]> {
    Some(match rm_type {
        "DV_CODED_TEXT" => &["value", "defining_code"],
        "DV_ORDINAL" | "DV_SCALE" => &["value", "symbol"],
        "DV_QUANTITY" => &["magnitude", "units"],
        "DV_COUNT" => &["magnitude"],
        "DV_PROPORTION" => &["numerator", "denominator", "type"],
        "DV_IDENTIFIER" => &["id", "type", "issuer", "assigner"],
        "DV_PARSABLE" => &["value", "formalism"],
        "DV_TEXT" | "DV_BOOLEAN" | "DV_DATE" | "DV_DATE_TIME" | "DV_TIME" | "DV_DURATION"
        | "DV_URI" | "DV_EHR_URI" => &["value"],
        _ => return None,
    })
}

/// The attributes of the stored `value` that a field of the type `rm_type`
/// does not show, its `magnitude_status` left out, which it does, or why the
/// field cannot carry the value.
pub(super) fn unshown(rm_type: &str, value: &Value) -> Result<Vec<String>, LockReason> {
    let shown = written(rm_type).ok_or(LockReason::Kind)?;
    let class = value.get("_type").and_then(Value::as_str);
    // A field is one bound of an interval, and the interval is one value.
    if class == Some("DV_INTERVAL") {
        return Err(LockReason::Kind);
    }
    // NOTE: RM data types: a DV_CODED_TEXT is a DV_TEXT, and its code has no place in a text field.
    if class != Some(rm_type) {
        return Err(LockReason::OtherKind);
    }
    let mut unshown: Vec<String> = value
        .as_object()
        .into_iter()
        .flat_map(Map::keys)
        .filter(|name| {
            !shown.contains(&name.as_str())
                && !matches!(name.as_str(), "_type" | "magnitude_status")
        })
        .cloned()
        .collect();
    let symbol = value.get("symbol").and_then(Value::as_object);
    unshown.extend(symbol.into_iter().flat_map(|symbol| {
        symbol
            .keys()
            .filter(|name| !matches!(name.as_str(), "_type" | "value" | "defining_code"))
            .cloned()
    }));
    let code = [
        value.get("defining_code"),
        value.pointer("/symbol/defining_code"),
    ];
    if code
        .into_iter()
        .flatten()
        .any(|code| code.get("preferred_term").is_some())
    {
        unshown.push(String::from("preferred_term"));
    }
    Ok(unshown)
}
