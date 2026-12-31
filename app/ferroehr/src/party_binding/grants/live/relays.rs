// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The relay grants in force that list no issuer of the professionals they may
//! name, as the server's start and its health tell of them (EHDS Art. 13(4)).
//!
//! No openEHR spec governs a grant: our own design (#8589).

use std::sync::Arc;

use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};
use uuid::Uuid;

use super::{LiveGrants, in_force};
use crate::party_binding::grants::capabilities::Credentials;
use crate::party_binding::grants::operation::{
    ORIGIN, Operation, PROFESSIONAL_IDENTIFIER_ISSUER, RELAY,
};

/// What an operator does about a grant that lists no issuer.
const STEP: &str = "add to the relay capability of that ROLE one element named \
                    openehr_access::professional_identifier_issuer for each issuer of the \
                    identifiers of the professionals it relays, and to the ROLE a \
                    commit_composition capability of the origin device where the system also \
                    sends what names no clinician";

/// One `commit_composition` grant of the origin `relay` that lists no
/// `professional_identifier_issuer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlistedRelay {
    /// The `ROLE` that holds the grant.
    pub role: Uuid,
    /// The client of the system that performs the `ROLE`.
    pub client_id: String,
}

impl LiveGrants {
    /// Every relay grant in force at `now` that lists no issuer, once per
    /// client identifier of its performer, from the copy held.
    #[must_use]
    pub fn unlisted_relays(&self, now: jiff::Timestamp) -> Vec<UnlistedRelay> {
        let held = self.held();
        let ceiling = self.ceiling();
        let today = now.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        let mut out = Vec::new();
        for (client_id, client) in held.clients.values().flatten() {
            if !client.state.grants() {
                continue;
            }
            for row in held.capabilities.get(&client.party).into_iter().flatten() {
                if in_force(row, &ceiling, today, now) != Some(Operation::CommitComposition) {
                    continue;
                }
                let credentials = Credentials::of(row.credentials.as_deref());
                if credentials.words(ORIGIN).contains(&RELAY)
                    && credentials.texts(PROFESSIONAL_IDENTIFIER_ISSUER).is_empty()
                {
                    out.push(UnlistedRelay {
                        role: row.role_id,
                        client_id: client_id.clone(),
                    });
                }
            }
        }
        out
    }

    /// Logs a `warn` for each grant of [`Self::unlisted_relays`], with the step
    /// that ends it.
    pub fn log_unlisted_relays(&self) {
        for relay in self.unlisted_relays(jiff::Timestamp::now()) {
            tracing::warn!(
                role = %relay.role,
                client_id = %relay.client_id,
                step = STEP,
                "a relay grant lists no issuer of the professionals it may name, so nobody judges \
                 whether an act it stores names one; FerroEHR 6.0.0 refuses each such act"
            );
        }
    }
}

/// `relay_grants`: whether every relay grant in force lists the issuers of the
/// professionals it may name.
///
/// The acts of a grant without a list are stored, so the indicator reads
/// `DEGRADED` and never takes the instance out of rotation. It counts the grants
/// and names none, since anyone may read the health document;
/// [`LiveGrants::log_unlisted_relays`] names each.
#[derive(Debug)]
pub struct RelayGrantsHealth {
    grants: Arc<LiveGrants>,
}

impl RelayGrantsHealth {
    /// Constructs over the grants in force.
    #[must_use]
    pub fn new(grants: Arc<LiveGrants>) -> Self {
        Self { grants }
    }
}

impl HealthIndicator for RelayGrantsHealth {
    fn name(&self) -> &'static str {
        "relay_grants"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            let unlisted = self.grants.unlisted_relays(jiff::Timestamp::now()).len();
            if unlisted == 0 {
                return Outcome::up();
            }
            Outcome::degraded(format!(
                "relay grants that list no professional_identifier_issuer: {unlisted}; FerroEHR \
                 6.0.0 refuses every person's act they relay; the log of the start names each \
                 ROLE and the step"
            ))
        })
    }
}
