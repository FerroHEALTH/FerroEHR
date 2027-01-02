// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The versions of an EHR Extract gathered by the object they are of, each
//! object of one kind, and the EHR a clone of it makes.

use std::collections::{BTreeMap, BTreeSet};

use openehr_rm::v1_2::ehr_extract::common::extract::Extract;
use openehr_rm::v1_2::ehr_extract::common::extract_chapter::ExtractChapter;
use serde_json::Value;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::message::received::Received;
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
        told_until: None,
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

/// The id of the EHR an import of `received` makes: `an_ehr_id`, or the source's own.
///
/// # Errors
/// As [`source_ehr_id`], when `an_ehr_id` is `None`.
pub(super) fn clone_target(
    an_ehr_id: Option<EhrId>,
    received: &Received,
) -> Result<EhrId, ServiceError> {
    an_ehr_id.map_or_else(|| source_ehr_id(received.extract()), Ok)
}

/// The EHR `received` was made of: the one its manifest names, and the one the `owner_id` of
/// each versioned object of an EHR in it names. `None` when no word is the UUID of an EHR.
///
/// # Errors
/// [`ServiceError::precondition`] when two of those words name different EHRs.
pub(super) fn made_of(received: &Received) -> Result<Option<EhrId>, ServiceError> {
    // NOTE: RM ehr_extract, EXTRACT_ENTITY_MANIFEST.ehr_id is 0..1, and the mandatory
    // X_VERSIONED_OBJECT.owner_id "identifies source EHR"; that of a party is a SYSTEM. One that
    // is no UUID names no EHR of this server.
    let owners: BTreeSet<EhrId> = received
        .canonical()
        .get("chapters")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|chapter| chapter.get("items").and_then(Value::as_array))
        .flatten()
        .filter_map(|item| item.get("item"))
        .filter(|object| {
            object
                .get("_type")
                .is_some_and(|of| of != "X_VERSIONED_PARTY")
        })
        .filter_map(|object| object.pointer("/owner_id/id/value")?.as_str()?.parse().ok())
        .collect();
    let manifest = source_ehr_id(received.extract()).ok();
    let source = manifest.or_else(|| owners.first().copied());
    if owners.iter().all(|owner| Some(*owner) == source) {
        return Ok(source);
    }
    let owners: Vec<String> = owners.iter().map(ToString::to_string).collect();
    Err(ServiceError::precondition(format!(
        "the extract names different EHRs: its manifest names {}, and the owner_id of its \
         versioned objects, read as the id of the source EHR, names {}",
        manifest.map_or_else(|| "none".to_owned(), |ehr| ehr.to_string()),
        owners.join(" and "),
    )))
}

/// The source EHR id an `import_ehr` clone reuses when no fixed id is given:
/// the `ehr_id` of the manifest entity the extract's entity chapter is keyed
/// by, or of the manifest's one entity when the content sits in a plain
/// chapter (master06 §Copying Case 1; `extract_entity_chapter.adoc`).
pub(super) fn source_ehr_id(extract: &Extract) -> Result<EhrId, ServiceError> {
    let entities = extract
        .specification
        .as_ref()
        .map_or(&[][..], |s| &*s.manifest.entities);
    let key = extract
        .chapters
        .iter()
        .flatten()
        .find_map(|chapter| match chapter {
            ExtractChapter::ExtractEntityChapter(entity) => Some(&entity.extract_id_key),
            ExtractChapter::ExtractChapter(_) => None,
        });
    let entity = match (key, entities) {
        (Some(key), _) => entities.iter().find(|e| &e.extract_id_key == key),
        (None, [only]) => Some(only),
        (None, _) => None,
    };
    let raw = entity.and_then(|e| e.ehr_id.as_deref()).ok_or_else(|| {
        ServiceError::precondition(
            "import_ehr without a fixed ehr_id requires the extract's EXTRACT_SPEC manifest \
             to name the source EHR id of its entity chapter",
        )
    })?;
    #[expect(
        clippy::map_err_ignore,
        reason = "the mapped error already echoes the rejected token; the \
                  discarded `uuid::Error` adds only its own wording, which \
                  is not part of the wire contract"
    )]
    raw.parse()
        .map_err(|_| ServiceError::precondition(format!("source ehr_id {raw:?} is not a UUID")))
}
