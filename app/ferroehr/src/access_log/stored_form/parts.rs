// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's canonical form and its row and shared parts, with no JSON value
//! of the record built (#5849).
//!
//! The record is written once, by the canonical serializer of `openehr-rm`,
//! with the members `skip` names left out. Its parts are then cut from that
//! text: RFC 8785 sorts every object's members by name (§3.2.3), so the
//! members a part keeps, taken in the order of the whole form, are already in
//! the order the part's own canonical form puts them, and each part is the
//! whole form's member texts joined anew. The members are routed as the
//! split of the record's JSON value routes them, the reference the tests hold
//! the parts to. How a record is stored is our own design; no openEHR spec
//! governs it.

use std::cmp::Ordering;

use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::v1_2::common::change_control::canonical_serializer_impl::canonical_object_without;
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentified;
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use serde::Serialize;

use super::{ACCESSED, DETAILS, ITEM_SHARED, ITEMS, NODE, SHARED, SHARED_DETAILS, SPLIT};

pub mod assemble;
pub mod facts;
pub mod index;
pub mod row;

/// A record's canonical form and its stored parts, each in its canonical
/// form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parts {
    /// The whole record.
    pub whole: String,
    /// The row part.
    pub row: String,
    /// The shared part; `None` for a record that keeps none, such as a
    /// tombstone.
    pub shared: Option<String>,
}

/// Returns the canonical form of `record`, its top-level members named in
/// `skip` left out, and the stored parts cut from it.
///
/// # Errors
/// A [`serde_json::Error`] when `record` does not serialise to a canonical
/// form or is no object.
pub fn parts<T: Serialize + ?Sized>(record: &T, skip: &[&str]) -> Result<Parts, serde_json::Error> {
    let whole = canonical_object_without(record, skip)?;
    let (row, shared) = Cut::of(&whole)?.parts(None)?;
    Ok(Parts { whole, row, shared })
}

/// A record's canonical form read into its top-level members, which its
/// parts and its derived columns are cut from.
#[derive(Debug)]
pub struct Cut<'w> {
    /// Each top-level member's quoted name and value text, in order.
    top: Vec<(&'w str, &'w str)>,
}

impl<'w> Cut<'w> {
    /// Reads the canonical form `whole` of a record.
    ///
    /// # Errors
    /// A [`serde_json::Error`] when `whole` is no canonical object.
    pub fn of(whole: &'w str) -> Result<Self, serde_json::Error> {
        Ok(Self {
            top: members(whole).ok_or_else(|| serde::ser::Error::custom(NO_OBJECT))?,
        })
    }

    /// The row part and the shared part, each in its canonical form, cut in
    /// one pass; with `index`, the row part as the writer stores it, without
    /// the members those index columns give back
    /// ([`index::without_columns`]).
    ///
    /// # Errors
    /// A [`serde_json::Error`] when the access details do not read back.
    pub fn parts(
        &self,
        index: Option<&index::IndexColumns<'_>>,
    ) -> Result<(String, Option<String>), serde_json::Error> {
        let keep = |row: &mut Object, name: &str, value: &str| match index {
            Some(index) => index::keep(row, name, value, index),
            None => row.push(name, value),
        };
        let size: usize = self
            .top
            .iter()
            .map(|(name, value)| name.len() + value.len() + 2)
            .sum();
        let mut row = Object::with_capacity(size);
        let mut shared = Object::with_capacity(size);
        for &(name, value) in &self.top {
            if SHARED.iter().any(|kept| is_name(name, kept)) {
                shared.push(name, value);
            } else if let Some((_, own_keys)) = SPLIT.iter().find(|(split, _)| is_name(name, split))
                && let Some(inner) = members(value)
            {
                let mut own = Object::default();
                let mut common = Object::default();
                for (key, member) in inner {
                    if own_keys.iter().any(|own_key| is_name(key, own_key)) {
                        own.push(key, member);
                    } else {
                        common.push(key, member);
                    }
                }
                if !own.is_empty() {
                    keep(&mut row, name, &own.finish());
                }
                shared.push(name, &common.finish());
            } else if is_name(name, DETAILS)
                && let Some(tree) = members(value)
            {
                let (envelope, kept) =
                    details(&tree).ok_or_else(|| serde::ser::Error::custom(NO_OBJECT))?;
                shared.push(name, &envelope);
                // NOTE: our own design (#6322), a row with no access details of its own keeps no
                // empty tree; the reader joins the shared envelope alone.
                if kept != EMPTY_TREE {
                    keep(&mut row, name, &kept);
                }
            } else if is_name(name, ACCESSED)
                && let Some(own) = cut_item(&mut shared, name, value)
            {
                keep(&mut row, name, &own);
            } else {
                keep(&mut row, name, value);
            }
        }
        let shared = (!shared.is_empty()).then(|| shared.finish());
        Ok((row.finish(), shared))
    }

    /// Whether the record has the top-level member `name`.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        last_named(&self.top, name).is_some()
    }

    /// Returns the string at the member path `path`, as a JSON pointer of
    /// member names reads the record's JSON value: `None` when a member is
    /// absent or the value there is no string.
    ///
    /// # Errors
    /// A [`serde_json::Error`] when the string there does not read back.
    pub fn text_at(&self, path: &[&str]) -> Result<Option<String>, serde_json::Error> {
        let Some((first, rest)) = path.split_first() else {
            return Ok(None);
        };
        let Some(mut value) = last_named(&self.top, first) else {
            return Ok(None);
        };
        for step in rest {
            // NOTE: a step into a value that is no object, or to an absent
            // member, finds no text, as a JSON pointer reads it.
            let Some(found) = member(value, step) else {
                return Ok(None);
            };
            value = found;
        }
        string_text(value)
    }
}

/// Whether the top-level member `name` with the canonical value `value` is
/// one a column of the record gives back exactly.
fn column_member(name: &str, value: &str) -> bool {
    if is_name(name, "_type") {
        return true;
    }
    if is_name(name, "uid") || is_name(name, "ehr_id") {
        return typed_value(value, "HIER_OBJECT_ID")
            .is_some_and(|id| super::column_uuid(&id).is_some());
    }
    if is_name(name, "time_recorded") {
        return typed_value(value, "DV_DATE_TIME").is_some_and(|at| super::column_instant(&at));
    }
    false
}

/// The `value` of the canonical object `text` when it holds that string and
/// a `_type` of `kind` and nothing else.
fn typed_value(text: &str, kind: &str) -> Option<String> {
    let mut found = (None, None);
    let mut count = 0_usize;
    let mut members = Members::of(text)?;
    for (name, value) in members.by_ref() {
        count += 1;
        if is_name(name, "_type") {
            found.0 = Some(value);
        } else if is_name(name, "value") {
            found.1 = Some(value);
        }
    }
    if !members.complete || count != 2 {
        return None;
    }
    let kind_text = found.0?;
    if kind_text
        .strip_prefix('"')
        .and_then(|k| k.strip_suffix('"'))
        != Some(kind)
    {
        return None;
    }
    string_text(found.1?).ok().flatten()
}

/// The string the canonical value `value` holds; `None` when it holds no
/// string.
///
/// # Errors
/// A [`serde_json::Error`] when an escaped string does not read back.
fn string_text(value: &str) -> Result<Option<String>, serde_json::Error> {
    match value
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
    {
        Some(inner) if !inner.contains('\\') => Ok(Some(inner.to_owned())),
        Some(_) => serde_json::from_str(value).map(Some),
        None => Ok(None),
    }
}

/// The value of the last member named `plain` of the canonical object
/// `object`, read without collecting its members; `None` when it has none
/// or is no object.
fn member<'t>(object: &'t str, plain: &str) -> Option<&'t str> {
    let mut members = Members::of(object)?;
    let mut found = None;
    for (name, value) in members.by_ref() {
        if is_name(name, plain) {
            found = Some(value);
        }
    }
    members.complete.then_some(found).flatten()
}

/// The members of a canonical object, read one at a time: each its quoted
/// name and its value's text. `complete` says whether the object read to its
/// closing brace.
struct Members<'t> {
    text: &'t str,
    at: usize,
    done: bool,
    complete: bool,
}

impl<'t> Members<'t> {
    /// The members of `text`; `None` when it does not open an object.
    fn of(text: &'t str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.first() != Some(&b'{') {
            return None;
        }
        let empty = bytes.get(1) == Some(&b'}');
        Some(Self {
            text,
            at: 1,
            done: empty,
            complete: empty && bytes.len() == 2,
        })
    }
}

impl<'t> Iterator for Members<'t> {
    type Item = (&'t str, &'t str);

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        self.done = true;
        let bytes = self.text.as_bytes();
        let name_end = string_end(bytes, self.at)?;
        let name = self.text.get(self.at..name_end)?;
        if bytes.get(name_end) != Some(&b':') {
            return None;
        }
        let value_start = name_end + 1;
        let value_end = value_end(bytes, value_start)?;
        let value = self.text.get(value_start..value_end)?;
        match bytes.get(value_end) {
            Some(b',') => {
                self.at = value_end + 1;
                self.done = false;
            }
            Some(b'}') if value_end + 1 == bytes.len() => self.complete = true,
            _ => {}
        }
        Some((name, value))
    }
}

/// The value of the last member of `members` named `plain`.
fn last_named<'t>(members: &[(&'t str, &'t str)], plain: &str) -> Option<&'t str> {
    members
        .iter()
        .rev()
        .find(|(name, _)| is_name(name, plain))
        .map(|(_, value)| *value)
}

/// The row's details tree when it holds no element of its own.
const EMPTY_TREE: &str = "{\"items\":[]}";

/// Why a record has no parts: it is no object, or its canonical form does
/// not read back.
const NO_OBJECT: &str = "a stored record's canonical form is no object";

/// The details tree `tree` cut in two: the envelope with the shared elements,
/// and the row's tree of the other elements, each in its canonical form.
fn details(tree: &[(&str, &str)]) -> Option<(String, String)> {
    let mut own = Vec::new();
    let mut common = Vec::new();
    let items = tree
        .iter()
        .find(|(name, _)| is_name(name, ITEMS))
        .and_then(|(_, value)| elements(value));
    for element in items.unwrap_or_default() {
        if shared_detail(element) {
            common.push(element);
        } else {
            own.push(element);
        }
    }
    let common = array(&common);
    let size: usize = tree
        .iter()
        .map(|(name, value)| name.len() + value.len() + 2)
        .sum();
    let mut envelope = Object::with_capacity(size);
    let mut placed = false;
    for (name, value) in tree {
        if is_name(name, ITEMS) {
            continue;
        }
        if !placed && name_order(name, ITEMS)? == Ordering::Greater {
            envelope.push_named(ITEMS, &common);
            placed = true;
        }
        envelope.push(name, value);
    }
    if !placed {
        envelope.push_named(ITEMS, &common);
    }
    let own = array(&own);
    let mut kept = Object::with_capacity(own.len() + 12);
    kept.push_named(ITEMS, &own);
    Some((envelope.finish(), kept.finish()))
}

/// The only item of the accessed items `items` when it holds
/// [`ITEM_SHARED`], read with no copy; `None` for any other items.
fn only_item_shares(items: &str) -> Option<&str> {
    let bytes = items.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let end = value_end(bytes, 1)?;
    if end + 1 != bytes.len() || bytes.get(end) != Some(&b']') {
        return None;
    }
    let item = items.get(1..end)?;
    let mut members = Members::of(item)?;
    members
        .by_ref()
        .any(|(name, _)| is_name(name, ITEM_SHARED))
        .then_some(item)
}

/// Writes the accessed items `items`, when they are one item holding
/// [`ITEM_SHARED`], as the member `name` of the shared part with that member
/// alone, and returns the row's items, the item without it; `None` for any
/// other items.
fn cut_item(shared: &mut Object, name: &str, items: &str) -> Option<String> {
    let item = only_item_shares(items)?;
    let mut own = String::with_capacity(item.len() + 2);
    shared.open(name);
    let mut own_first = true;
    let mut common_first = true;
    for (member, value) in Members::of(item).into_iter().flatten() {
        let (out, first) = if is_name(member, ITEM_SHARED) {
            (&mut shared.out, &mut common_first)
        } else {
            (&mut own, &mut own_first)
        };
        out.push_str(if *first { "[{" } else { "," });
        *first = false;
        out.push_str(member);
        out.push(':');
        out.push_str(value);
    }
    for (out, first) in [(&mut own, own_first), (&mut shared.out, common_first)] {
        out.push_str(if first { "[{}]" } else { "}]" });
    }
    Some(own)
}

/// Whether the canonical element `element` is a shared access detail: an
/// object whose id-code is one the shared part keeps.
fn shared_detail(element: &str) -> bool {
    members(element).is_some_and(|members| {
        members.iter().any(|(name, value)| {
            is_name(name, NODE)
                && SHARED_DETAILS.iter().any(|code| {
                    value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) == Some(*code)
                })
        })
    })
}

/// Whether the canonical name `name`, quotes included, is `plain`, a name
/// with nothing to escape.
fn is_name(name: &str, plain: &str) -> bool {
    name.strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'))
        == Some(plain)
}

/// The order of the canonical name `name` against `plain` by the UTF-16 code
/// units of the names they write (RFC 8785 §3.2.3); `None` when `name` is no
/// JSON string.
fn name_order(name: &str, plain: &str) -> Option<Ordering> {
    let decoded: String = serde_json::from_str(name).ok()?;
    Some(decoded.encode_utf16().cmp(plain.encode_utf16()))
}

/// The canonical array of the canonical forms `elements`.
fn array(elements: &[&str]) -> String {
    let mut out = String::with_capacity(
        elements
            .iter()
            .map(|element| element.len() + 1)
            .sum::<usize>()
            + 2,
    );
    out.push('[');
    for (index, element) in elements.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(element);
    }
    out.push(']');
    out
}

/// A canonical object written member by member, in the order of a canonical
/// form it is cut from.
#[derive(Debug, Default)]
struct Object {
    out: String,
}

impl Object {
    /// An object whose text takes `capacity` bytes before it grows.
    fn with_capacity(capacity: usize) -> Self {
        Self {
            out: String::with_capacity(capacity),
        }
    }

    /// Adds the member whose canonical name, quotes included, is `name`.
    fn push(&mut self, name: &str, value: &str) {
        self.out.push(if self.out.is_empty() { '{' } else { ',' });
        self.out.push_str(name);
        self.out.push(':');
        self.out.push_str(value);
    }

    /// Opens the member whose canonical name, quotes included, is `name`,
    /// whose value the caller writes to `out` next.
    fn open(&mut self, name: &str) {
        self.out.push(if self.out.is_empty() { '{' } else { ',' });
        self.out.push_str(name);
        self.out.push(':');
    }

    /// Adds the member `plain`, a name with nothing to escape.
    fn push_named(&mut self, plain: &str, value: &str) {
        self.out.push(if self.out.is_empty() { '{' } else { ',' });
        self.out.push('"');
        self.out.push_str(plain);
        self.out.push_str("\":");
        self.out.push_str(value);
    }

    /// Whether no member was added.
    fn is_empty(&self) -> bool {
        self.out.is_empty()
    }

    /// The object's canonical form.
    fn finish(mut self) -> String {
        if self.out.is_empty() {
            self.out.push('{');
        }
        self.out.push('}');
        self.out
    }
}

/// The members of the canonical object `text`, each as its quoted name and
/// its value's text; `None` when `text` is no object.
fn members(text: &str) -> Option<Vec<(&str, &str)>> {
    let mut members = Members::of(text)?;
    let mut collected: Vec<(&str, &str)> = Vec::with_capacity(16);
    collected.extend(members.by_ref());
    members.complete.then_some(collected)
}

/// The elements of the canonical array `text`; `None` when `text` is no
/// array.
fn elements(text: &str) -> Option<Vec<&str>> {
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let mut elements = Vec::new();
    let mut at = 1;
    if bytes.get(at) == Some(&b']') {
        return (at + 1 == bytes.len()).then_some(elements);
    }
    loop {
        let end = value_end(bytes, at)?;
        elements.push(text.get(at..end)?);
        match bytes.get(end) {
            Some(b',') => at = end + 1,
            Some(b']') if end + 1 == bytes.len() => return Some(elements),
            _ => return None,
        }
    }
}

/// The index just past the string that starts at `at`.
fn string_end(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes.get(at) != Some(&b'"') {
        return None;
    }
    let mut index = at + 1;
    loop {
        match bytes.get(index)? {
            b'"' => return Some(index + 1),
            b'\\' => index += 2,
            _ => index += 1,
        }
    }
}

/// The index just past the value that starts at `at`.
fn value_end(bytes: &[u8], at: usize) -> Option<usize> {
    match bytes.get(at)? {
        b'"' => string_end(bytes, at),
        b'{' | b'[' => {
            let mut depth = 0_usize;
            let mut index = at;
            loop {
                match bytes.get(index)? {
                    b'"' => {
                        index = string_end(bytes, index)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(index + 1);
                        }
                    }
                    _ => {}
                }
                index += 1;
            }
        }
        _ => {
            let mut index = at;
            while let Some(byte) = bytes.get(index) {
                if matches!(byte, b',' | b'}' | b']') {
                    break;
                }
                index += 1;
            }
            Some(index)
        }
    }
}

/// The columns the log derives from a record's content, as the text at the
/// paths the record's ITS-JSON form holds them, which the database casts.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Derived {
    /// `_type`.
    pub record_type: Option<String>,
    /// `uid/value`.
    pub uid: Option<String>,
    /// `time_recorded/value`.
    pub time_recorded: Option<String>,
    /// `ehr_id/value`.
    pub ehr_id: Option<String>,
    /// `action/defining_code/terminology_id/value`.
    pub action_terminology: Option<String>,
    /// `action/defining_code/code_string`.
    pub action_code: Option<String>,
    /// `outcome/result/defining_code/terminology_id/value`.
    pub result_terminology: Option<String>,
    /// `outcome/result/defining_code/code_string`.
    pub result_code: Option<String>,
    /// `accessor/party/external_ref/id/value`.
    pub party_id: Option<String>,
    /// `retention/retain_until/value`.
    pub retain_until: Option<String>,
    /// `time_removed/value`, a tombstone's.
    pub time_removed: Option<String>,
}

impl Derived {
    /// The derived columns of the record whose canonical form `cut` read.
    ///
    /// # Errors
    /// A [`serde_json::Error`] when a string there does not read back.
    pub fn of(cut: &Cut<'_>) -> Result<Self, serde_json::Error> {
        Ok(Self {
            record_type: cut.text_at(&["_type"])?,
            uid: cut.text_at(&["uid", "value"])?,
            time_recorded: cut.text_at(&["time_recorded", "value"])?,
            ehr_id: cut.text_at(&["ehr_id", "value"])?,
            action_terminology: cut.text_at(&[
                "action",
                "defining_code",
                "terminology_id",
                "value",
            ])?,
            action_code: cut.text_at(&["action", "defining_code", "code_string"])?,
            result_terminology: cut.text_at(&[
                "outcome",
                "result",
                "defining_code",
                "terminology_id",
                "value",
            ])?,
            result_code: cut.text_at(&["outcome", "result", "defining_code", "code_string"])?,
            party_id: cut.text_at(&["accessor", "party", "external_ref", "id", "value"])?,
            retain_until: cut.text_at(&["retention", "retain_until", "value"])?,
            time_removed: cut.text_at(&["time_removed", "value"])?,
        })
    }
}

impl Derived {
    /// The derived columns of `entry`, read from its typed members, as
    /// [`Self::of`] reads them from its canonical form.
    #[must_use]
    pub fn of_entry(entry: &AccessLogEntry) -> Self {
        let code = |text: &DvCodedText| {
            (
                Some(text.defining_code.terminology_id.value.clone()),
                Some(text.defining_code.code_string.clone()),
            )
        };
        let (action_terminology, action_code) = code(&entry.action);
        let (result_terminology, result_code) = code(&entry.outcome.result);
        let external_ref = match &entry.accessor.party {
            PartyProxy::PartySelf(party) => party.external_ref.as_deref(),
            PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(party)) => {
                party.external_ref.as_deref()
            }
            PartyProxy::PartyIdentified(PartyIdentified::PartyRelated(party)) => {
                party.external_ref.as_deref()
            }
        };
        Self {
            record_type: Some(crate::access_log::entry::LOG_ENTRY.to_owned()),
            uid: Some(entry.uid.value().to_owned()),
            time_recorded: Some(entry.time_recorded.value.clone()),
            ehr_id: entry.ehr_id.as_ref().map(|id| id.value().to_owned()),
            action_terminology,
            action_code,
            result_terminology,
            result_code,
            party_id: external_ref
                .map(|reference| crate::validation::versioned::object_id_value(&reference.id))
                .map(str::to_owned),
            retain_until: entry
                .retention
                .retain_until
                .as_ref()
                .map(|date| date.value.clone()),
            time_removed: None,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
