// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a dump and a load say of the marks that bind a record (#8828): how many records of
//! an archive carry one, and what an archive that does not hold them is answered.
//!
//! GDPR Art. 18(2) leaves of a restricted record only its storage, and Art. 19 has each
//! recipient told of the restriction, so the marks travel with the record. No openEHR spec
//! governs either: our own design.

use std::collections::BTreeMap;
use std::path::Path;

use serde::de::Error as _;
use serde_json::value::RawValue;

use super::{ArchiveProgress, EhrRecord, Manifest, unread_entry};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::dump_repo::marks::{self, MarkRows};

/// The first `archive_version` whose EHRs carry their marks. The even member of the pair
/// carries blobs, as the pair before it.
pub(super) const WITH_MARKS: u32 = 5;

/// The newest `archive_version` this server knows.
pub(super) const NEWEST: u32 = WITH_MARKS + 1;

/// The register name of the access record of an EHR that was loaded without its marks.
pub(super) const UNKNOWN: &str = "loaded-with-unknown-marks";

/// How many EHRs of a dump carry a mark in force.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Marked {
    /// Under a restriction of processing, whole or in part (GDPR Art. 18).
    pub restricted: u64,
    /// With a result kept from the person (Regulation (EU) 2025/327 Art. 3(3)).
    pub withheld: u64,
    /// With an objection to research that stands (GDPR Art. 21(6)).
    pub objected: u64,
}

impl Marked {
    /// Counts the EHR with the marks `rows`, as they stand at `now`.
    pub(super) fn count(&mut self, rows: &MarkRows, now: jiff::Timestamp) {
        self.restricted += u64::from(rows.restricts());
        self.withheld += u64::from(rows.withholds(now));
        self.objected += u64::from(rows.objects());
    }
}

/// What a finished dump wrote.
#[derive(Debug, Clone, Copy, Default)]
pub struct Dumped {
    /// The records done.
    pub progress: ArchiveProgress,
    /// How many of its EHRs carry a mark in force.
    pub marked: Marked,
    /// How many of its EHRs were erased and came back with a restored backup: a replay held
    /// each under a restriction until a person erases it again.
    pub erased_before: u64,
}

/// Refuses an archive of the version `declared` that does not hold the marks of its EHRs,
/// unless the operator said that it is loaded all the same.
///
/// # Errors
/// [`ServiceError::BadRequest`] with what to do.
pub(super) fn refuse_unmarked(declared: u32, accepted: bool) -> Result<(), ServiceError> {
    if declared >= WITH_MARKS || accepted {
        return Ok(());
    }
    Err(ServiceError::precondition(format!(
        "archive declares archive_version {declared}, whose EHRs do not say that they are under \
         a restriction of processing, that a result is held from the person, or that the person \
         objected to research: loaded, each would be open to every reader. Dump the source again \
         with this version of FerroEHR, or load it with --marks-unknown and set the marks again"
    )))
}

/// The manifest of an archive before [`WITH_MARKS`], which names its EHR segments
/// `segments`.
///
/// # Errors
/// The manifest does not parse, or lacks a member.
pub(super) fn manifest_before(bytes: &[u8]) -> Result<Manifest, serde_json::Error> {
    let mut members: BTreeMap<String, Box<RawValue>> = serde_json::from_slice(bytes)?;
    let segments = members
        .remove("segments")
        .ok_or_else(|| serde_json::Error::missing_field("segments"))?;
    members.insert("ehr_segments".to_owned(), segments);
    serde_json::from_slice(&serde_json::to_vec(&members)?)
}

/// Refuses a record of `segment` without the marks an archive of the version `declared`
/// holds.
///
/// # Errors
/// The [`ServiceError::BadRequest`] of a damaged entry.
pub(super) fn refuse_lost(
    record: &EhrRecord,
    declared: u32,
    (dir, segment): (&Path, &str),
) -> Result<(), ServiceError> {
    if record.marks.is_some() || declared < WITH_MARKS {
        return Ok(());
    }
    let lost = serde_json::Error::missing_field("marks");
    Err(unread_entry(dir, segment, lost))
}

impl FerroEhrService {
    /// What the report says of an EHR the store holds already, which a load leaves as it is:
    /// with the marks the archive has for it and the store has not, since it stands open to
    /// whom they keep out.
    ///
    /// # Errors
    /// A failure of the store.
    pub(super) async fn held_already(
        &self,
        ehr_id: EhrId,
        archived: Option<&MarkRows>,
    ) -> Result<String, ServiceError> {
        let here = "an EHR with this id already exists";
        let Some(archived) = archived else {
            return Ok(here.to_owned());
        };
        let stored = marks::read(&mut *acquire(&self.pool).await?, ehr_id).await?;
        let lacking = archived.lacking_in(&stored, jiff::Timestamp::now());
        if lacking.is_empty() {
            return Ok(here.to_owned());
        }
        let lacking: Vec<String> = lacking.into_iter().collect();
        Ok(format!(
            "{here}, and a load changes nothing of it: it lacks what the archive says of it, {}. \
             Set each again",
            lacking.join(", ")
        ))
    }
}
