// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A load before and after its run: its archive opened, the erased records its
//! operator names, and what it did. No openEHR spec governs a load: our own design.

use std::collections::BTreeSet;
use std::path::PathBuf;

use uuid::Uuid;

use super::marks::{NEWEST, WITH_MARKS};
use super::{
    ARCHIVE_VERSION_FLOOR, ArchiveProgress, ArchiveReader, Declared, MANIFEST_ENTRY, Manifest,
    marks, one_at_a_time, unknown_format, unread_entry,
};
use crate::error::ServiceError;
use crate::ids::VoId;
use crate::service::FerroEhrService;
use crate::service::admin::types::{DumpLoadFailReport, ExportFormat};

/// A load whose archive is open and whose manifest this server reads, ready to
/// run ([`FerroEhrService::run_load`]).
pub struct PreparedLoad {
    pub(super) dir: PathBuf,
    pub(super) held: std::fs::File,
    pub(super) archive: ArchiveReader,
    pub(super) manifest: Manifest,
    pub(super) format: ExportFormat,
    pub(super) bring_back: BTreeSet<Uuid>,
    pub(super) marks_unknown: bool,
}

impl PreparedLoad {
    /// Loads the records of `ids` though they were erased here: EHRs, parties and
    /// relationships. Every other erased one is left out.
    #[must_use]
    pub fn bringing_back(mut self, ids: impl IntoIterator<Item = Uuid>) -> Self {
        self.bring_back.extend(ids);
        self
    }

    /// Loads, when `accepted`, an archive too that does not say which of its EHRs are under a
    /// restriction, a hold or an objection. The access log then says so of each EHR.
    #[must_use]
    pub fn with_marks_unknown(mut self, accepted: bool) -> Self {
        self.marks_unknown = accepted;
        self
    }
}

impl std::fmt::Debug for PreparedLoad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedLoad")
            .field("dir", &self.dir)
            .field("manifest", &self.manifest)
            .finish_non_exhaustive()
    }
}

/// What a finished load did.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    /// The records done.
    pub progress: ArchiveProgress,
    /// One report for each entity that did not load.
    pub reports: Vec<DumpLoadFailReport>,
    /// One report for each entity left out because it was erased here (GDPR Art. 17), and for
    /// each document of a stored EHR whose content was.
    pub erased: Vec<DumpLoadFailReport>,
    /// The erased records the operator named and the archive held.
    pub brought_back: BTreeSet<Uuid>,
    /// How many EHRs were stored from an archive that does not say which marks they carry.
    pub marks_unknown: u64,
}

/// How a record of the archive stands here when its turn comes. One that is not here
/// cannot be erased any more, so what was read then holds until it is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Standing {
    /// The store holds it.
    Held,
    /// It was erased here at this time and is not here.
    Erased(jiff::Timestamp),
    /// The store knows nothing of it.
    Unknown,
}

impl From<(bool, Option<jiff_sqlx::Timestamp>)> for Standing {
    fn from(read: (bool, Option<jiff_sqlx::Timestamp>)) -> Self {
        match read {
            (true, _) => Self::Held,
            (false, Some(at)) => Self::Erased(at.to_jiff()),
            (false, None) => Self::Unknown,
        }
    }
}

/// The register name the access record of a load that brings an erased record back
/// carries.
pub(super) const BROUGHT_BACK: &str = "erased-record-loaded";

/// The report of the `kind` `id`, left out because it was erased here at `at`.
pub(super) fn left_out(kind: &str, id: Uuid, at: jiff::Timestamp) -> DumpLoadFailReport {
    DumpLoadFailReport {
        entity_type: kind.to_owned(),
        entity_id: id.to_string(),
        dump_status: false,
        error: Some(format!(
            "erased from this repository at {at} and left out; --bring-back {id} loads it"
        )),
    }
}

/// The register name the access record of a load that left the content of an erased
/// document out carries.
pub(super) const DOCUMENT_LEFT_OUT: &str = "erased-document-left-out";

/// The report of the document `id` of a record that was loaded without its content, which
/// was erased here at `at`. No option loads it: the person it was about had it erased.
pub(super) fn document_left_out(id: VoId, at: jiff::Timestamp) -> DumpLoadFailReport {
    DumpLoadFailReport {
        entity_type: "document".to_owned(),
        entity_id: id.to_string(),
        dump_status: false,
        error: Some(format!(
            "its content was erased from this repository by {at} and is left out; its EHR is \
             loaded without it"
        )),
    }
}

impl FerroEhrService {
    /// Opens the archive of a load and reads its manifest.
    ///
    /// # Errors
    /// - `file_not_writable` — `file_sys_loc` holds no archive container, or
    ///   the server's filesystem refuses a read of it.
    /// - [`ServiceError::BadRequest`] of [`Malformed::Archive`](crate::error::refusal::Malformed::Archive)
    ///   (`400`) — the container or the manifest is truncated or does not parse,
    ///   or it declares a logical format that names no `EXPORT_FORMAT` member.
    /// - `precondition_violation` (`400`) — the archive is of a version before
    ///   6 (an `archive_version` below the floor this server reads), or of a newer one
    ///   than this server knows.
    pub fn prepare_load(file_sys_loc: &str) -> Result<PreparedLoad, ServiceError> {
        let dir = PathBuf::from(file_sys_loc);
        // The caller names no format, so the container is detected from what the
        // location holds (module docs).
        let mut archive = ArchiveReader::open(&dir)?;
        let held = one_at_a_time::hold_archive(&match &archive {
            ArchiveReader::Directory { dir } => dir.join(MANIFEST_ENTRY),
            ArchiveReader::Zip { path, .. } | ArchiveReader::SevenZip { path, .. } => path.clone(),
        })?;
        let manifest_bytes = archive.read(MANIFEST_ENTRY)?;
        let unread = |e| unread_entry(&dir, MANIFEST_ENTRY, e);
        // The version first: an older manifest lacks members the present one has.
        let Declared { archive_version } =
            serde_json::from_slice(&manifest_bytes).map_err(unread)?;
        if archive_version < ARCHIVE_VERSION_FLOOR {
            return Err(ServiceError::precondition(format!(
                "archive declares archive_version {archive_version}, and this server reads \
                 {ARCHIVE_VERSION_FLOOR} and above: a FerroEHR version before 6 wrote it"
            )));
        }
        // A newer archive holds what this server would leave out in silence.
        if archive_version > NEWEST {
            return Err(ServiceError::precondition(format!(
                "archive declares archive_version {archive_version}, and this server reads up to \
                 {NEWEST}: a newer FerroEHR version wrote it, so load it with that one"
            )));
        }
        let manifest: Manifest = if archive_version < WITH_MARKS {
            marks::manifest_before(&manifest_bytes)
        } else {
            serde_json::from_slice(&manifest_bytes)
        }
        .map_err(unread)?;

        // The manifest's format member says which payload form the segments carry.
        let format: ExportFormat = manifest
            .format
            .parse()
            .map_err(|()| unknown_format(&dir, &manifest.format))?;
        Ok(PreparedLoad {
            dir,
            held,
            archive,
            manifest,
            format,
            bring_back: BTreeSet::new(),
            marks_unknown: false,
        })
    }
}
