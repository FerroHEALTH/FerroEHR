// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The facility a system's COMPOSITION names, against those its grants cover
//! (EHDS Art. 13(4)).

use serde_json::Value;

use crate::error::{ServiceError, Violation};
use crate::party_binding::grants::capabilities::Credentials;
use crate::party_binding::grants::operation::{FACILITY_PARTS, SCOPES};
use crate::versioning::content_facts::ContentFacts;

/// One facility a grant covers: an identifier issuer with the identifier,
/// or with a prefix of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Facility<'a> {
    issuer: &'a str,
    id: Option<&'a str>,
    prefix: Option<&'a str>,
}

impl Facility<'_> {
    /// Whether the facility identifier `id` of `issuer` is this facility.
    fn covers(&self, issuer: &str, id: &str) -> bool {
        self.issuer == issuer
            && (self.id == Some(id) || self.prefix.is_some_and(|prefix| id.starts_with(prefix)))
    }
}

/// The facilities `grant` covers: each element coded `facility` whose value
/// is a `DV_IDENTIFIER`, and each `CLUSTER` coded `facility` holding an
/// `issuer` with an `identifier` or an `identifier_prefix`.
fn facilities(grant: Credentials<'_>) -> Vec<Facility<'_>> {
    let identified = grant.named(SCOPES[1]).into_iter().filter_map(|item| {
        let value = item.get("value")?;
        (value.get("_type").and_then(Value::as_str) == Some("DV_IDENTIFIER")).then_some(())?;
        Some(Facility {
            issuer: value.get("issuer")?.as_str()?,
            id: Some(value.get("id")?.as_str()?),
            prefix: None,
        })
    });
    let clustered = grant.clusters(SCOPES[1]).into_iter().filter_map(|cluster| {
        Some(Facility {
            issuer: cluster.texts(FACILITY_PARTS[0]).first().copied()?,
            id: cluster.texts(FACILITY_PARTS[1]).first().copied(),
            prefix: cluster.texts(FACILITY_PARTS[2]).first().copied(),
        })
    });
    identified.chain(clustered).collect()
}

/// The facility `facts` names that a grant of `admitting` covers.
pub(super) fn covered<'a>(
    admitting: &[Credentials<'_>],
    facts: &ContentFacts<'a>,
) -> Option<(&'a str, &'a str)> {
    let listed: Vec<Facility<'_>> = admitting.iter().copied().flat_map(facilities).collect();
    facts
        .facility
        .iter()
        .copied()
        .find(|(issuer, id)| listed.iter().any(|facility| facility.covers(issuer, id)))
}

/// Refuses a COMPOSITION naming no facility of the grants `admitting`: in
/// `EVENT_CONTEXT.health_care_facility`, or with no context in
/// `feeder_audit.originating_system_audit.location`.
pub(super) fn admit_facility(
    admitting: &[Credentials<'_>],
    facts: &ContentFacts<'_>,
) -> Result<(), ServiceError> {
    if let Some((issuer, id)) = covered(admitting, facts) {
        crate::system_log::access_context::record_facility(issuer, id);
        return Ok(());
    }
    Err(ServiceError::content_invalid(
        Violation::new(
            "carries no identifier of a facility a commit_composition grant of the client \
             covers (openehr_access::facility); the server writes no facility (EHDS \
             Art. 13(4))",
        )
        .with_path(facts.facility_path),
    ))
}
