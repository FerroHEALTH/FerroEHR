// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The standalone relationships a party read shows in the party's
//! `relationships` (#7190), the answer to a read of one relationship, and the
//! access records each writes.
//!
//! RM demographic `master02-demographic_package.adoc` §Party Relationships
//! stores a relationship in its source party (`PARTY_RELATIONSHIP.Source_valid`),
//! so each read of a party, of one of its versions and the representation a
//! write returns shows the relationships of its own stored beside the ones its
//! version holds. No openEHR spec governs the read of a version container of
//! a relationship: our own design (draft access control package, conformance
//! point AC-8).

use std::collections::BTreeMap;

use axum::response::Response;
use ferroehr::access_log::member::PartyClass;
use ferroehr::ids::VoId;
use ferroehr::service::demographic::care_relationship::Revealed;
use ferroehr::service::demographic::reverse::ReverseRelationships;
use ferroehr::service::demographic::source::SourceRelationships;
use ferroehr::service::response::RawServiceResponse;
use http::{HeaderMap, StatusCode};
use openehr_its::xml::LOCATABLE_ROOT;
use openehr_rm::prelude::PartyRelationship;

use crate::negotiate;
use crate::overview::error::RestError;
use crate::overview::negotiate::resource::Tree;
use crate::state::AppState;
use crate::system_log::served::{AuditServedEhrs, AuditServedParties};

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

/// Records on `out` each party the read disclosed beside the one it
/// addressed: the revealed subjects and the source parties of
/// `reverse`, the container of each relationship of `held` that is no care
/// relationship, and each subject the care relationships of `held` reveal,
/// by its EHR or its `PERSON`.
///
/// The parties go in one list, each once, as the response holds one record of
/// the parties it served.
pub(super) fn audit(out: &mut Response, reverse: ReverseRelationships, held: SourceRelationships) {
    audit_revealed(out, reverse.revealed);
    AuditServedParties::add(out, reverse.sources);
    audit_revealed(out, held.revealed);
    AuditServedParties::add(
        out,
        held.containers
            .into_iter()
            .map(|relationship| (relationship, PartyClass::PartyRelationship)),
    );
}

/// Marks `out` with each subject a read revealed, so the audit layer writes
/// one access record for each: by its EHR, an access-log entry, or by its
/// `PERSON` when it has none.
fn audit_revealed(out: &mut Response, revealed: Revealed) {
    AuditServedEhrs::add(
        out,
        revealed
            .ehrs
            .into_iter()
            .map(|(ehr, count)| (ehr.0.to_string(), count)),
        BTreeMap::new(),
        None,
    );
    AuditServedParties::add(
        out,
        revealed
            .persons
            .into_iter()
            .map(|person| (person, PartyClass::Person)),
    );
}

/// The answer to a read of one relationship version, `body`: `204` for a
/// deletion, else the `PARTY_RELATIONSHIP` with its `ETag`, marked with each
/// subject a care relationship revealed ([`audit_care`]).
pub(super) fn relationship_read(
    h: &HeaderMap,
    body: RawServiceResponse,
    care: Option<Revealed>,
    served: negotiate::coding::Precompressed,
) -> Response {
    let mut out = if body.body.is_null() {
        negotiate::body::empty(StatusCode::NO_CONTENT)
    } else {
        negotiate::resource::read_raw_rm::<PartyRelationship>(
            h,
            body,
            LOCATABLE_ROOT,
            Tree::Demographic,
            served,
        )
    };
    audit_care(&mut out, care);
    out
}

/// Marks `out` with each subject the read of a care relationship revealed,
/// as [`audit_revealed`] does; a read of another relationship reveals none.
pub(super) fn audit_care(out: &mut Response, care: Option<Revealed>) {
    if let Some(revealed) = care {
        audit_revealed(out, revealed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A read that lists a source party and a care relationship whose subject
    /// has no EHR records both parties, and the EHR of a second subject (#7232).
    #[test]
    fn a_read_revealing_a_person_and_serving_a_source_records_both() {
        use ferroehr::ids::EhrId;

        let person = uuid::Uuid::from_u128(1);
        let source = uuid::Uuid::from_u128(3);
        let ehr = EhrId(uuid::Uuid::from_u128(2));
        let mut out = Response::new(axum::body::Body::empty());
        audit(
            &mut out,
            ReverseRelationships {
                sources: vec![(source, PartyClass::Organisation)],
                revealed: Revealed {
                    ehrs: vec![(ehr, 1)],
                    persons: vec![person],
                },
                ..ReverseRelationships::default()
            },
            SourceRelationships::default(),
        );
        let parties = out
            .extensions()
            .get::<AuditServedParties>()
            .expect("the served parties");
        assert_eq!(
            parties
                .parties()
                .iter()
                .map(|(id, class)| (*id, *class))
                .collect::<Vec<_>>(),
            [
                (person, PartyClass::Person),
                (source, PartyClass::Organisation)
            ]
        );
        let ehrs = out
            .extensions()
            .get::<AuditServedEhrs>()
            .expect("the served EHRs");
        assert_eq!(ehrs.served(), [(ehr.0.to_string(), 1)]);
    }
}
