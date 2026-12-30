// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The mandatory SECTIONs of an example that hold no content.

use openehr_rm::v1_2::access::RmObject;
use openehr_rm::v1_2::paths::RmPath;

use super::for_each_in_tree;
use crate::flat::error::FlatError;
use crate::flat::identity::{recorded_archetype_id, stamp_archetype_details};
use crate::flat::instance::matches;
use crate::flat::room::Room;
use crate::flat::typed::{self, Build as _};
use crate::flat::webtemplate::model::WebTemplateNode;

/// The most empty SECTIONs one example is given (no openEHR spec governs this: our
/// own resource bound). A lower bound of occurrences is a handful in a real template.
pub const MAX_EMPTY_SECTIONS: usize = 1_000;

/// Adds the occurrences a content-less mandatory SECTION is short of, up to
/// its lower bound (`SECTION.items` is optional), `room` at most in all.
pub(super) fn fill_content_less_sections(
    composition: &mut dyn RmObject,
    node: &WebTemplateNode,
    rm_version: &str,
    room: &Room,
) -> Result<(), FlatError> {
    for child in &node.children {
        if child.rm_type == "SECTION" && child.children.is_empty() {
            insert_missing_occurrences(composition, child, rm_version, room)?;
        }
        fill_content_less_sections(composition, child, rm_version, room)?;
    }
    Ok(())
}

/// Inserts empty instances of `node` under every owner its `aql_path` reaches
/// until each holds the node's occurrences lower bound.
///
/// # Errors
/// [`FlatError::ExampleTooLarge`] before the first one that `room` has no place for.
fn insert_missing_occurrences(
    composition: &mut dyn RmObject,
    node: &WebTemplateNode,
    rm_version: &str,
    room: &Room,
) -> Result<(), FlatError> {
    let Some(min) = node
        .min
        .and_then(|m| usize::try_from(m).ok())
        .filter(|m| *m >= 1)
    else {
        return Ok(());
    };
    // NOTE: no openEHR spec governs example generation — a path that does not
    // parse locates nothing, so nothing is inserted.
    let Ok(path) = node.aql_path.parse::<RmPath>() else {
        return Ok(());
    };
    let Some((last, owner)) = path.segments.split_last() else {
        return Ok(());
    };
    let name = last
        .predicate
        .name_value
        .clone()
        .or_else(|| node.localized_name.clone())
        .or_else(|| node.name.clone())
        .unwrap_or_else(|| node.id.clone());
    let mut instance = typed::make(&node.rm_type, [("name", typed::o(typed::dv_text(&name)?))])?;
    if let Some(id) = recorded_archetype_id(node) {
        instance.put("archetype_node_id", typed::s(id))?;
    }
    stamp_archetype_details(&mut *instance, node, false, "", rm_version)?;
    for_each_in_tree(composition, owner, &mut |obj| {
        // An owner under construction gives no members for a container nothing was put in.
        let present = obj.items(&last.attribute).map_or(0, |items| {
            items
                .filter(|item| matches(&last.predicate, typed::view(*item)))
                .count()
        });
        if !room.take(min.saturating_sub(present)) {
            return Err(FlatError::ExampleTooLarge {
                path: node.aql_path.clone(),
                limit: MAX_EMPTY_SECTIONS,
                of: "empty SECTIONs",
            });
        }
        for _ in present..min {
            obj.push_obj(&last.attribute, instance.clone_box())?;
        }
        Ok(())
    })
}
