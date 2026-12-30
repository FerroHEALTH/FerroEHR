// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The party-specific steps of the example generator: which root is a party
//! class, and the identity RM demographic §PARTY requires of every party
//! (`UML/classes/org.openehr.rm.demographic.party.adoc`).

use super::draft::Draft;
use super::{DetailLevel, child_groups, tail_attribute, walk};
use crate::flat::error::FlatError;
use crate::flat::webtemplate::model::WebTemplateNode;

/// The party class `rm_type` names, if it names one.
pub(super) fn party_class(rm_type: &str) -> Option<&'static str> {
    crate::flat::build::PARTY_CLASSES
        .into_iter()
        .find(|class| *class == rm_type)
}

/// Whether `out` holds a flat entry at `base` or under it: the node at `base`
/// itself, one of its attributes (`|`), a child (`/`) or an occurrence (`:`).
pub(super) fn emitted_under<'a>(base: &str, mut keys: impl Iterator<Item = &'a str>) -> bool {
    keys.any(|k| {
        k.strip_prefix(base)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['|', '/', ':']))
    })
}

/// Materialises one `identities` member of a party when the template walk left
/// none (RM demographic §PARTY `Identities_valid`).
///
/// # Errors
///
/// [`FlatError::NoExampleIdentity`] when the template constrains no
/// `identities` member to make one from.
pub(super) fn satisfy_party_identities(
    tree: &WebTemplateNode,
    class: &str,
    level: DetailLevel,
    out: &mut Draft,
) -> Result<(), FlatError> {
    let root = &tree.id;
    let identities: Vec<&WebTemplateNode> = child_groups(tree)
        .into_iter()
        .filter(|c| tail_attribute(&c.aql_path) == "identities")
        .collect();
    if identities
        .iter()
        .any(|c| emitted_under(&format!("{root}/{}", c.id), out.keys_since(0)))
    {
        return Ok(());
    }
    let identity = identities
        .first()
        .ok_or_else(|| FlatError::NoExampleIdentity {
            class: class.to_owned(),
        })?;
    let prefix = format!("{root}/{}", identity.flat_segment());
    walk(identity, &prefix, 0, level, true, out);
    Ok(())
}
