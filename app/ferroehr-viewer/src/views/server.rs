// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Server overview's production safeguards: every separation a
//! production deployment is expected to have made, each open, accepted by
//! name or closed, as the CDR's full status names them.

use serde::Serialize;

use crate::cdr::server::{FullStatus, Posture};

/// The full status with its safeguards, as the overview draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Standings {
    /// The full status.
    #[serde(flatten)]
    pub status: FullStatus,
    /// Every safeguard, the open ones first.
    pub safeguards: Vec<Safeguard>,
}

impl From<FullStatus> for Standings {
    fn from(status: FullStatus) -> Self {
        Self {
            safeguards: safeguards(&status.deployment),
            status,
        }
    }
}

/// The separations the CDR checks, by the token its status names them with,
/// in the order the page lists them.
const SAFEGUARDS: [&str; 14] = [
    "migrate_on_runtime_credential",
    "open_subject_namespace",
    "audit_off",
    "no_category_map",
    "shared_cluster",
    "shared_credential",
    "open_ehr_access_default",
    "auth_off",
    "rbac_off",
    "plaintext_listener",
    "plaintext_audit_feed",
    "plaintext_object_store",
    "unverified_database",
    "merges_not_followed",
    "withdrawals_not_kept",
];

/// Where one safeguard stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Standing {
    /// Not made and not accepted.
    Open,
    /// Not made and accepted by name in the configuration.
    Accepted,
    /// Made.
    Closed,
}

/// One safeguard row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Safeguard {
    /// The CDR's token for it.
    pub token: String,
    /// Where it stands.
    pub standing: Standing,
}

/// The safeguards of `posture`, the open ones first, then the accepted, then
/// the closed; a token the viewer does not know is listed by its token.
#[must_use]
pub fn safeguards(posture: &Posture) -> Vec<Safeguard> {
    let standing = |token: &str| {
        if posture.gaps.iter().any(|gap| gap == token) {
            Standing::Open
        } else if posture.accepted.iter().any(|gap| gap == token) {
            Standing::Accepted
        } else {
            Standing::Closed
        }
    };
    let unknown = posture
        .gaps
        .iter()
        .chain(&posture.accepted)
        .filter(|token| !SAFEGUARDS.contains(&token.as_str()))
        .map(String::as_str);
    let mut rows: Vec<Safeguard> = SAFEGUARDS
        .into_iter()
        .chain(unknown)
        .map(|token| Safeguard {
            token: token.to_owned(),
            standing: standing(token),
        })
        .collect();
    rows.sort_by_key(|row| row.standing);
    rows
}

#[cfg(test)]
mod tests {
    use super::{Standing, safeguards};
    use crate::cdr::server::Posture;

    #[test]
    fn open_safeguards_come_first_and_an_unknown_token_is_kept() {
        let rows = safeguards(&Posture {
            profile: String::from("sandbox"),
            gaps: vec![String::from("audit_off"), String::from("future_gap")],
            accepted: vec![String::from("shared_cluster")],
        });
        assert_eq!(rows.len(), 15);
        let first: Vec<(&str, Standing)> = rows
            .iter()
            .take(4)
            .map(|row| (row.token.as_str(), row.standing))
            .collect();
        assert_eq!(
            first,
            [
                ("audit_off", Standing::Open),
                ("future_gap", Standing::Open),
                ("shared_cluster", Standing::Accepted),
                ("migrate_on_runtime_credential", Standing::Closed),
            ]
        );
    }
}
