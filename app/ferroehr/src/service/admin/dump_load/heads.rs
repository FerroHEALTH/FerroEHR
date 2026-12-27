// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The version of each archived object a load puts in force, which its checks
//! read before it writes anything: the one the head row then names
//! ([`crate::versioning::latest`]). No openEHR spec governs the archive: our own
//! design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 3): EHR-Extract/dump-load compose over \
              verbatim stored content (RM common master06 §Copying)"
)]

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use crate::ids::VoId;
use crate::storage::dump_repo::{AuditRow, VersionRecord};
use crate::versioning::latest::{Stored, added_last};
use crate::versioning::object_version_id::TreeId;

/// The latest version of each object in `versions`, whose commit audits are
/// among `audits`, in the order of the objects' ids.
pub(super) fn heads<'a>(
    versions: &'a [VersionRecord],
    audits: &[AuditRow],
) -> Vec<&'a VersionRecord> {
    let times: HashMap<_, _> = audits
        .iter()
        .map(|audit| (audit.id, audit.time_committed.as_str()))
        .collect();
    let mut objects: BTreeMap<VoId, Vec<&VersionRecord>> = BTreeMap::new();
    for version in versions {
        objects.entry(version.vo_id).or_default().push(version);
    }
    objects
        .into_values()
        .filter_map(|versions| {
            let stored: Vec<Stored> = versions.iter().map(|v| place(v, &times)).collect();
            let latest = added_last(&stored)?;
            versions.into_iter().find(|v| v.sys_version == latest)
        })
        .collect()
}

/// The archived `version` as [`added_last`] compares it.
fn place(version: &VersionRecord, times: &HashMap<uuid::Uuid, &str>) -> Stored {
    // NOTE: our own design, the load refuses a record whose version names no audit, or one without
    // an instant, so such a version only needs an order here.
    let committed_at = times
        .get(&version.commit_audit_id)
        .and_then(|time| time.parse().ok())
        .unwrap_or(jiff::Timestamp::MIN);
    Stored::new(
        version.sys_version,
        committed_at,
        TreeId::from_columns(
            version.trunk_version,
            version.branch_number,
            version.branch_version,
        ),
        version.creating_system_id.clone(),
        version
            .wrapped_original
            .as_ref()
            .and_then(|wrapped| wrapped.pointer("/commit_audit/time_committed/value"))
            .and_then(Value::as_str),
    )
}
