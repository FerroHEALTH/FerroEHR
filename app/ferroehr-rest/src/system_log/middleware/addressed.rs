// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The object a request addresses, read of its path, for the access record of
//! an operation that names none itself. No openEHR spec governs the access
//! record: our own design.

use ferroehr::ids::VoId;

/// Derives the participant-object id from the request path for operations whose
/// dispatch carries no `ResourceMeta`: template ids, qualified stored-query
/// names, demographic party uids, the physical party delete's included, and the
/// COMPOSITION or CONTRIBUTION a request that changed or served none of its
/// content addresses.
///
/// `None` for list-style operations and for ad-hoc queries, which have no single
/// object.
pub(super) fn object_id_from_path(op: &str, path: &str) -> Option<String> {
    match op {
        _ if op.starts_with("definition_template_adl1.4") => segment_after(path, "adl1.4"),
        _ if op.starts_with("definition_template_adl2") => segment_after(path, "adl2"),
        // /definition/query/{name} and /query/{name} — but never /query/aql.
        _ if op.starts_with("definition_query") => segment_after(path, "query"),
        "query_execute_stored_query"
        | "query_execute_stored_query_body"
        | "query_execute_stored_query_version"
        | "query_execute_stored_query_version_body" => segment_after(path, "query"),
        _ if op.starts_with("agent_") => segment_after(path, "agent"),
        _ if op.starts_with("group_") => segment_after(path, "group"),
        _ if op.starts_with("organisation_") => segment_after(path, "organisation"),
        _ if op.starts_with("person_") => segment_after(path, "person"),
        _ if op.starts_with("role_") => segment_after(path, "role"),
        _ if op.starts_with("versioned_party_") => segment_after(path, "versioned_party"),
        // `composition_access_delay_update` addresses the VERSIONED_COMPOSITION.
        _ if op.starts_with("composition_") || op.starts_with("versioned_composition_") => {
            segment_after(path, "composition")
                .or_else(|| segment_after(path, "versioned_composition"))
                .and_then(|segment| canonical_uid(&segment))
        }
        "contribution_get" => {
            segment_after(path, "contribution").and_then(|segment| canonical_uid(&segment))
        }
        _ => None,
    }
}

/// The uid the path segment `segment` names, as the store writes it: percent-decoded,
/// its object id in the canonical form of a UUID. `None` for one that names no object
/// this server may hold.
fn canonical_uid(segment: &str) -> Option<String> {
    // NOTE: no specification governs this: our own design; a segment that does not read as a
    // uid names no object, and the operation refuses it itself.
    let uid = urlencoding::decode(segment).ok()?;
    let object = VoId::from_uid_head(&uid).ok()?;
    Some(match uid.split_once("::") {
        Some((_, version)) => format!("{object}::{version}"),
        None => object.to_string(),
    })
}

/// Returns the path segment immediately following the first exact `marker`.
fn segment_after(path: &str, marker: &str) -> Option<String> {
    let mut segments = path.split('/').filter(|s| !s.is_empty());
    while let Some(seg) = segments.next() {
        if seg == marker {
            return segments.next().filter(|s| !s.is_empty()).map(str::to_owned);
        }
    }
    None
}
