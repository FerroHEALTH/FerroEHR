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
//! The members are written into one canonical object, which sorts them as
//! RFC 8785 §3.2.3 does, and the object then passes the column step of
//! `index::without_columns`, so the row is the one the cut of the whole form
//! gives. How an entry is stored is our own design; no openEHR
//! spec governs it.

use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::v1_2::common::change_control::canonical_serializer_impl::{
    CanonicalObject, canonical_object_without, canonical_to_string,
};
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::representation::item::Item;

use super::index::{IndexColumns, without_columns};
use super::{EMPTY_TREE, ITEM_SHARED, SHARED_DETAILS};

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
    let mut row = CanonicalObject::default();
    row.member("uid", uid)?;
    row.member("system_id", system_id)?;
    row.member("time_recorded", time_recorded)?;
    if let Some(occurred) = occurred {
        row.member("occurred", occurred)?;
    }
    if let Some(delivered) = outcome.delivered {
        row.member_written("outcome", |out| own_count(out, "delivered", delivered))?;
    }
    if let Some(ehr_id) = ehr_id {
        row.member("ehr_id", ehr_id)?;
    }
    if let Some(items) = items.as_deref().filter(|items| !items.is_empty()) {
        match items {
            [item] if item.categories.as_ref().is_some_and(|c| !c.is_empty()) => {
                let own = canonical_object_without(item, &[ITEM_SHARED])?;
                row.member_written("items", |out| {
                    out.push('[');
                    out.push_str(&own);
                    out.push(']');
                    Ok::<(), serde_json::Error>(())
                })?;
            }
            _ => row.member("items", items)?,
        }
    }
    if let Some(rows) = query.as_ref().and_then(|query| query.rows) {
        row.member_written("query", |out| own_count(out, "rows", rows))?;
    }
    if let Some(channel) = channel {
        row.member("channel", channel)?;
    }
    match other_details
        .as_ref()
        .map(row_details)
        .transpose()?
        .flatten()
    {
        Some(RowDetails::Tree(own)) => row.member("other_details", &own)?,
        Some(RowDetails::Cut(kept)) => row.member_canonical("other_details", &kept),
        None => {}
    }
    without_columns(&row.finish()?, index)
}

/// Writes to `out` the object holding the one count `name`, as the row keeps
/// the member of a split object it counts.
fn own_count(out: &mut String, name: &str, count: i32) -> Result<(), serde_json::Error> {
    use std::fmt::Write as _;
    write!(out, "{{\"{name}\":{count}}}").map_err(serde::ser::Error::custom)
}

/// The access details the row keeps, when it keeps any.
enum RowDetails<'e> {
    /// The tree of the elements of an `ITEM_TREE` whose id-codes the shared
    /// part does not keep, written in the row's own canonical object.
    Tree(OwnItems<'e>),
    /// The kept tree of a details structure of another class, cut from its
    /// canonical form.
    Cut(String),
}

/// The items of an `ITEM_TREE` the row keeps, serialized as the tree
/// `{"items": [...]}` with no copy of them.
struct OwnItems<'e>(&'e [Item]);

/// Whether the details element `item` is one the shared part keeps.
fn is_shared(item: &Item) -> bool {
    let node = match item {
        Item::Element(element) => &element.archetype_node_id,
        Item::Cluster(cluster) => &cluster.archetype_node_id,
    };
    SHARED_DETAILS.contains(&node.as_str())
}

impl serde::Serialize for OwnItems<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct as _;
        /// The items as one array, the shared ones left out.
        struct Own<'e>(&'e [Item]);
        impl serde::Serialize for Own<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_seq(self.0.iter().filter(|item| !is_shared(item)))
            }
        }
        let mut tree = serializer.serialize_struct("ITEM_TREE", 1)?;
        tree.serialize_field(super::ITEMS, &Own(self.0))?;
        tree.end()
    }
}

/// The access details the row keeps: the tree of the elements whose
/// id-codes the shared part does not keep; `None` when it keeps none.
fn row_details(details: &ItemStructure) -> Result<Option<RowDetails<'_>>, serde_json::Error> {
    let ItemStructure::ItemTree(tree) = details else {
        return Ok(row_details_of_text(&canonical_to_string(details)?)?.map(RowDetails::Cut));
    };
    let items = tree.items.as_deref().unwrap_or_default();
    Ok(items
        .iter()
        .any(|item| !is_shared(item))
        .then_some(RowDetails::Tree(OwnItems(items))))
}

/// [`row_details`] of a details structure of another class, cut from its
/// canonical form as the whole form's cut cuts it.
fn row_details_of_text(text: &str) -> Result<Option<String>, serde_json::Error> {
    let tree = super::members(text).ok_or_else(|| serde::ser::Error::custom(super::NO_OBJECT))?;
    let (_, kept) =
        super::details(&tree).ok_or_else(|| serde::ser::Error::custom(super::NO_OBJECT))?;
    Ok((kept != EMPTY_TREE).then_some(kept))
}
