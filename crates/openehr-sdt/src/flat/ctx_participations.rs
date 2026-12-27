// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The participations the `ctx/` keys of a simplified document state (ITS-REST
//! `simplified_formats/master06-context_information.adoc` §Participation), read
//! in for [`crate::flat::ctx::resolve`].

#![expect(
    clippy::disallowed_types,
    reason = "a `ctx/` datum of the simplified wire is a JSON scalar (ITS-REST Simplified \
              Formats) (#1694, #6003)"
)]

use std::collections::BTreeMap;

use openehr_rm::v1_2::access;
use serde_json::Value;

use crate::flat::ctx::{CtxDefaults, group_code, party_identified};
use crate::flat::error::FlatError;
use crate::flat::refs::{PARTICIPATION_ID, party_ref};
use crate::flat::sim::SimNode;
use crate::flat::typed::{self, Build, Obj, o, s};

/// master06 §Participation: build a `PARTICIPATION` per index from the parallel
/// `participation_name`/`_function`/`_mode`/`_id`/`_identifiers` families.
pub(super) fn resolve_participations(
    ctx: &SimNode,
    d: &CtxDefaults,
) -> Result<Vec<Obj>, FlatError> {
    let occ = |name: &str, i: usize| {
        ctx.children
            .get(name)
            .and_then(|c| c.occurrences.get(i))
            .filter(|o| !o.is_empty())
    };
    let text = |name: &str, i: usize| match occ(name, i) {
        Some(node) => node
            .text("")
            .map_err(|e| e.under(|| format!("ctx/{name}:{i}"))),
        None => Ok(None),
    };
    let max = [
        "participation_name",
        "participation_function",
        "participation_mode",
        "participation_id",
        "participation_identifiers",
    ]
    .iter()
    .filter_map(|n| ctx.children.get(*n).map(|c| c.occurrences.len()))
    .max()
    .unwrap_or(0);

    let mut out = Vec::new();
    for i in 0..max {
        let name = occ("participation_name", i).and_then(SimNode::bare);
        let function = text("participation_function", i)?;
        let mode = text("participation_mode", i)?;
        let id = text("participation_id", i)?;
        let identifiers = occ("participation_identifiers", i)
            .map(|n| participation_identifiers(n, i))
            .transpose()?
            .unwrap_or_default();

        if name.is_none()
            && function.is_none()
            && mode.is_none()
            && id.is_none()
            && identifiers.is_empty()
        {
            continue;
        }

        // `PARTICIPATION.function` is 1..1 (`org.openehr.rm.common.participation.adoc`),
        // so a participation without one is refused by name.
        let Some(function) = function else {
            return Err(FlatError::MissingRequiredSuffix {
                key: format!("ctx/participation_function:{i}"),
            });
        };
        let mut p = typed::make(
            "PARTICIPATION",
            [("function", o(typed::dv_text(function)?))],
        )?;
        // `PARTICIPATION.performer` is 1..1, and only the sender knows who took part.
        if name.is_none() && id.is_none() && identifiers.is_empty() {
            return Err(FlatError::MissingRequiredSuffix {
                key: format!("ctx/participation_name:{i}"),
            });
        }
        // The performer is a PARTY_IDENTIFIED (master06 §Participation); its
        // identifiers make it identified even without a name.
        let performer = if identifiers.is_empty() {
            party_identified(name, id, PARTICIPATION_ID, d, "PERSON")?
        } else {
            let mut performer = access::construct("PARTY_IDENTIFIED")?;
            if let Some(n) = name {
                performer.put_datum("name", n)?;
            }
            if let Some(id) = id {
                performer.put(
                    "external_ref",
                    o(party_ref(id, PARTICIPATION_ID, d, "PERSON")?),
                )?;
            }
            for identifier in identifiers {
                performer.push_obj("identifiers", identifier)?;
            }
            performer
        };
        p.put("performer", o(performer))?;
        if let Some(m) = mode {
            let key = format!("participation_mode:{i}");
            p.put("mode", o(group_code("participation_mode", m, &key)?))?;
        }
        out.push(p);
    }
    Ok(out)
}

/// The performer identifiers of one participation, in the compact or the
/// non-compact master06 form.
fn participation_identifiers(node: &SimNode, index: usize) -> Result<Vec<Obj>, FlatError> {
    // Compact bare form (master06 §Participation example, index 0).
    let compact = node
        .text("")
        .map_err(|e| e.under(|| format!("ctx/participation_identifiers:{index}")))?;
    if let Some(compact) = compact {
        return parse_compact_identifiers(compact, index);
    }
    // Non-compact form: `|<field>:j` attrs grouped by `j`.
    let mut by_index: BTreeMap<u32, Vec<(&str, &Value)>> = BTreeMap::new();
    for (key, value) in &node.attrs {
        let Some((field, j)) = key.split_once(':') else {
            continue;
        };
        let Ok(j) = j.parse::<u32>() else { continue };
        if !matches!(field, "id" | "issuer" | "assigner" | "type") {
            continue;
        }
        by_index.entry(j).or_default().push((field, value));
    }
    by_index
        .into_iter()
        .map(|(j, fields)| {
            crate::flat::map::parties::identifier_from_fields(&fields, || {
                format!("ctx/participation_identifiers:{index}|id:{j}")
            })
        })
        .collect()
}

/// Parses the compact `"issuer::assigner::id::TYPE;…"` list (master06
/// §Participation), four parts per entry.
fn parse_compact_identifiers(compact: &str, index: usize) -> Result<Vec<Obj>, FlatError> {
    let mut out = Vec::new();
    for entry in compact.split(';').filter(|s| !s.is_empty()) {
        let parts: Vec<&str> = entry.split("::").collect();
        let [issuer, assigner, id, id_type] = parts.as_slice() else {
            return Err(FlatError::InvalidValue {
                path: format!("ctx/participation_identifiers:{index}"),
                reason: "each compact identifier must be issuer::assigner::id::type".to_owned(),
            });
        };
        if id.is_empty() {
            return Err(FlatError::InvalidValue {
                path: format!("ctx/participation_identifiers:{index}"),
                reason: "each compact identifier needs its id".to_owned(),
            });
        }
        let mut identifier = access::construct("DV_IDENTIFIER")?;
        // A part left empty states nothing, so the attribute stays unset.
        for (field, part) in [
            ("issuer", issuer),
            ("assigner", assigner),
            ("id", id),
            ("type", id_type),
        ] {
            if !part.is_empty() {
                identifier.put(field, s(*part))?;
            }
        }
        out.push(identifier);
    }
    Ok(out)
}
