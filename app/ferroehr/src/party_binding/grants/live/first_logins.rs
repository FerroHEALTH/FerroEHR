// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `create_at_login` grants in force that name no identity provider, group
//! or role, as the server's start tells of them, and the issuers whose
//! professionals a grant names.
//!
//! No openEHR spec governs when a login creates a party: our own design.

use uuid::Uuid;

use super::{LiveGrants, in_force};
use crate::party_binding::grants::admission::Admission;
use crate::party_binding::grants::capabilities::Credentials;
use crate::party_binding::grants::operation::Operation;

/// What an operator does about a grant that names nobody.
const STEP: &str = "add to the create_at_login capability of that ROLE an element named \
                    openehr_access::admit_group, admit_role or admit_idp that only professionals \
                    meet";

/// One `create_at_login` grant that declares an assurance level alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnnamedAdmission {
    /// The `ROLE` that holds the grant.
    pub role: Uuid,
    /// The token issuers whose logins it admits.
    pub issuers: Vec<String>,
}

impl LiveGrants {
    /// Every `create_at_login` grant in force at `now` that names no identity
    /// provider, group or role ([`Admission::names_who`]), from the copy held.
    #[must_use]
    pub fn unnamed_admissions(&self, now: jiff::Timestamp) -> Vec<UnnamedAdmission> {
        let held = self.held();
        let ceiling = self.ceiling();
        let today = now.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        held.capabilities
            .values()
            .flatten()
            .filter(|row| in_force(row, &ceiling, today, now) == Some(Operation::CreateAtLogin))
            .filter_map(|row| {
                // NOTE: `admission::check` refuses the commit of credentials that do not
                // read, and `admissions` never honours a stored one; our own design.
                let admission =
                    Admission::read(Credentials::of(row.credentials.as_deref())).ok()?;
                (!admission.names_who()).then(|| UnnamedAdmission {
                    role: row.role_id,
                    issuers: admission.issuers().to_vec(),
                })
            })
            .collect()
    }

    /// Whether a grant in force at `now` names who the professionals among the
    /// logins of the token issuer `issuer` are.
    #[must_use]
    pub fn names_professionals_of(&self, issuer: &str, now: jiff::Timestamp) -> bool {
        self.admissions(issuer, now)
            .iter()
            .any(Admission::names_who)
    }

    /// Logs a `warn` for each grant of [`Self::unnamed_admissions`], with the
    /// step that ends it.
    pub fn log_unnamed_admissions(&self) {
        for admission in self.unnamed_admissions(jiff::Timestamp::now()) {
            tracing::warn!(
                role = %admission.role,
                issuers = %admission.issuers.join(", "),
                step = STEP,
                "a create_at_login grant declares an assurance level and names no identity \
                 provider, group or role, so it creates only a login whose fhirUser names a \
                 Practitioner or a PractitionerRole"
            );
        }
    }
}
