// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The versions of an EHR Extract gathered by the object they are of, each
//! object of one kind.

use std::collections::BTreeMap;

use crate::error::ServiceError;
use crate::ids::VoId;
use crate::versioning::Kind;
use crate::versioning::import::{ImportContainer, ImportVersion};

/// Appends `version` to the container of the object `vo_id` of `kind`, creating
/// the container on first receipt.
///
/// # Errors
/// [`ServiceError::precondition`] naming both kinds when `containers` hold the
/// object under another one.
pub(super) fn push_version(
    containers: &mut BTreeMap<VoId, ImportContainer>,
    (vo_id, kind): (VoId, Kind),
    version: ImportVersion,
) -> Result<(), ServiceError> {
    let container = containers.entry(vo_id).or_insert_with(|| ImportContainer {
        vo_id,
        kind,
        versions: Vec::new(),
    });
    if container.kind != kind {
        return Err(ServiceError::precondition(format!(
            "versioned object {vo_id} appears as both {} and {}",
            container.kind.as_str(),
            kind.as_str()
        )));
    }
    container.versions.push(version);
    Ok(())
}
