// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The standalone relationships a party read shows in the party's
//! `relationships` (#7190), and the access records it writes for them.
//!
//! RM demographic `master02-demographic_package.adoc` §Party Relationships
//! stores a relationship in its source party (`PARTY_RELATIONSHIP.Source_valid`),
//! so each read of a party, of one of its versions and the representation a
//! write returns shows the relationships of its own stored beside the ones its
//! version holds. No openEHR spec governs the read of a version container of
//! a relationship: our own design (draft access control package, conformance
//! point AC-8).

use axum::response::Response;
use ferroehr::ids::VoId;
use ferroehr::service::demographic::care_relationship::Revealed;
use ferroehr::service::demographic::reverse::ReverseRelationships;
use ferroehr::service::demographic::source::SourceRelationships;

use crate::overview::error::RestError;
use crate::state::AppState;

/// Reads the standalone relationships whose source is the party `vo_id`, as
/// they stood at `at` (now when `None`), and shows them in its canonical
/// `body` ([`show`]).
///
/// # Errors
/// The read's own refusals.
pub(super) async fn hold(
    state: &AppState,
    vo_id: VoId,
    at: Option<jiff::Timestamp>,
    body: &mut serde_json::Value,
) -> Result<SourceRelationships, RestError> {
    let held = state
        .backend()
        .party_source_relationships(vo_id, at)
        .await?;
    show(&held, body);
    Ok(held)
}

/// Adds the bodies `held` shows to the `relationships` of the canonical party
/// `body`, after the ones its version holds; a party with none gets no
/// member, the attribute being `0..1` and never empty
/// (`PARTY.Relationships_validity`).
pub(super) fn show(held: &SourceRelationships, body: &mut serde_json::Value) {
    if held.is_empty() {
        return;
    }
    let serde_json::Value::Object(map) = body else {
        return;
    };
    let list = map
        .entry("relationships")
        .or_insert_with(|| serde_json::Value::Array(Vec::new()));
    if let serde_json::Value::Array(list) = list {
        list.extend(held.bodies.iter().cloned());
    }
}

/// Marks `out` with one access record per party the read disclosed beside
/// the one it addressed: the source parties and the revealed subjects of
/// `reverse`, the container of each relationship of `held` that is no care
/// relationship, and each subject the care relationships of `held` reveal,
/// by its EHR or its `PERSON`.
///
/// The parties go in one list, as the response holds one record of the
/// parties it served.
pub(super) fn audit(out: &mut Response, reverse: ReverseRelationships, held: SourceRelationships) {
    let ReverseRelationships {
        sources,
        revealed: from_reverse,
        ..
    } = reverse;
    let mut parties = sources;
    let mut ehrs: Vec<(ferroehr::ids::EhrId, u64)> = Vec::new();
    for revealed in [from_reverse, held.revealed] {
        let Revealed {
            ehrs: revealed_ehrs,
            persons,
        } = revealed;
        for (ehr, count) in revealed_ehrs {
            match ehrs.iter_mut().find(|(held, _)| *held == ehr) {
                Some((_, total)) => *total = total.saturating_add(count),
                None => ehrs.push((ehr, count)),
            }
        }
        for party in persons.iter().map(ToString::to_string) {
            if !parties.contains(&party) {
                parties.push(party);
            }
        }
    }
    for party in held.containers {
        if !parties.contains(&party) {
            parties.push(party);
        }
    }
    super::party::audit_served(
        out,
        ReverseRelationships {
            sources: parties,
            revealed: Revealed {
                ehrs,
                persons: Vec::new(),
            },
            ..ReverseRelationships::default()
        },
    );
}
