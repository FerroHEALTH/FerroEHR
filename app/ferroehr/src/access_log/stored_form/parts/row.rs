// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An entry's row part written from its typed members, with no shared part
//! written and no text read back (#7103).
//!
//! Each member the row keeps is written by the canonical writer from the
//! entry's own value, routed as [`super::Cut::parts`] routes the members of
//! the whole form: the shared members left out, the delivered count and the
//! row count of the outcome and the query, the access details whose id-codes
//! the shared part does not keep, and an only item without its categories.
//! The members then pass the column step of `index::without_columns` in the
//! order RFC 8785 §3.2.3 sorts them, so the row is the one the cut of the
//! whole form gives. How an entry is stored is our own design; no openEHR
//! spec governs it.

use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::draft::access_log::access_log::accessed_item::AccessedItem;
use openehr_rm::v1_2::common::change_control::canonical_serializer_impl::{
    canonical_object_without, canonical_to_string,
};
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::representation::item::Item;

use super::index::{IndexColumns, keep};
use super::{EMPTY_TREE, ITEM_SHARED, Object, SHARED_DETAILS};

/// The row part of `entry` as the writer stores it under the index columns
/// `index`: the row [`super::Cut::parts`] cuts from its whole form.
///
/// # Errors
/// A [`serde_json::Error`] when a member has no canonical form.
pub fn row_part(
    entry: &AccessLogEntry,
    index: &IndexColumns<'_>,
) -> Result<String, serde_json::Error> {
    // NOTE: our own design, every member is named, so a member the draft adds is routed here
    // before it compiles.
    let AccessLogEntry {
        uid,
        system_id,
        time_recorded,
        occurred,
        action: _,
        operation: _,
        outcome,
        accessor: _,
        ehr_id,
        items,
        query,
        purposes: _,
        authorisations: _,
        channel,
        security_labels: _,
        retention: _,
        other_details,
    } = entry;
    let mut members: Vec<(&'static str, String)> = Vec::with_capacity(10);
    members.push(("uid", canonical_to_string(uid)?));
    members.push(("system_id", canonical_to_string(system_id)?));
    members.push(("time_recorded", canonical_to_string(time_recorded)?));
    if let Some(occurred) = occurred {
        members.push(("occurred", canonical_to_string(occurred)?));
    }
    if let Some(delivered) = outcome.delivered {
        members.push(("outcome", own_count("delivered", delivered)?));
    }
    if let Some(ehr_id) = ehr_id {
        members.push(("ehr_id", canonical_to_string(ehr_id)?));
    }
    if let Some(items) = items.as_deref().filter(|items| !items.is_empty()) {
        members.push(("items", row_items(items)?));
    }
    if let Some(rows) = query.as_ref().and_then(|query| query.rows) {
        members.push(("query", own_count("rows", rows)?));
    }
    if let Some(channel) = channel {
        members.push(("channel", canonical_to_string(channel)?));
    }
    if let Some(details) = other_details
        && let Some(kept) = row_details(details)?
    {
        members.push(("other_details", kept));
    }
    members.sort_unstable_by_key(|(name, _)| *name);
    let mut row = Object::with_capacity(members.iter().map(|(_, text)| text.len() + 16).sum());
    for (name, value) in &members {
        keep(&mut row, &format!("\"{name}\""), value, index);
    }
    Ok(row.finish())
}

/// The object holding the one count `name`, as the row keeps the member of
/// a split object it counts.
fn own_count(name: &str, count: i32) -> Result<String, serde_json::Error> {
    Ok(format!("{{\"{name}\":{}}}", canonical_to_string(&count)?))
}

/// The accessed items as the row keeps them: an only item that holds
/// categories without them, any other items whole.
fn row_items(items: &[AccessedItem]) -> Result<String, serde_json::Error> {
    match items {
        [item] if item.categories.as_ref().is_some_and(|c| !c.is_empty()) => Ok(format!(
            "[{}]",
            canonical_object_without(item, &[ITEM_SHARED])?
        )),
        _ => canonical_to_string(items),
    }
}

/// The access details the row keeps: the tree of the elements whose
/// id-codes the shared part does not keep; `None` when it keeps none.
fn row_details(details: &ItemStructure) -> Result<Option<String>, serde_json::Error> {
    let ItemStructure::ItemTree(tree) = details else {
        return row_details_of_text(&canonical_to_string(details)?);
    };
    let mut own = String::from("[");
    for item in tree.items.as_deref().unwrap_or_default() {
        let node = match item {
            Item::Element(element) => &element.archetype_node_id,
            Item::Cluster(cluster) => &cluster.archetype_node_id,
        };
        if SHARED_DETAILS.contains(&node.as_str()) {
            continue;
        }
        if own.len() > 1 {
            own.push(',');
        }
        own.push_str(&canonical_to_string(item)?);
    }
    own.push(']');
    let mut kept = Object::with_capacity(own.len() + 12);
    kept.push_named(super::ITEMS, &own);
    let kept = kept.finish();
    Ok((kept != EMPTY_TREE).then_some(kept))
}

/// [`row_details`] of a details structure of another class, cut from its
/// canonical form as the whole form's cut cuts it.
fn row_details_of_text(text: &str) -> Result<Option<String>, serde_json::Error> {
    let tree = super::members(text).ok_or_else(|| serde::ser::Error::custom(super::NO_OBJECT))?;
    let (_, kept) =
        super::details(&tree).ok_or_else(|| serde::ser::Error::custom(super::NO_OBJECT))?;
    Ok((kept != EMPTY_TREE).then_some(kept))
}
