// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The dump and the load of a repository: every EHR and party to a file-system
//! archive and back.
//!
//! A filesystem fault answers `file_not_writable` and a malformed archive a
//! `400` naming the entry ([`ArchiveDefect`]).
//!
//! No openEHR spec defines an on-disk archive format, a
//! container set, or a container-detection rule; the layout below is our own
//! design/extension.
//!
//! Export walks the greenfield storage and writes the entry set
//! (`manifest.json`, `segment-NNNN.json`, `blobs/<hex>`,
//! `versions/<version_uid>.xml`) to `file_sys_loc`, splitting the skeleton
//! segments at `segment_split_size` kb. The entries are identical whichever
//! container carries them: `compression_format` absent gives loose files, `zip`
//! gives DEFLATE members of one `archive.zip`. A load receives no container
//! choice and detects it: a `manifest.json` in the directory is the loose form,
//! else `archive.zip`, else `archive.7z`.
//!
//! [`ExportSpec`]'s `logical_format` governs the exported CONTENT, so only the
//! payload changes between the two [`ExportFormat`] members. The envelope stays JSON in both, the published
//! ITS-XML bundles declaring no global element for `EHR`, `CONTRIBUTION` or a
//! standalone `AUDIT_DETAILS`. `openehr_canonical_json` (the default) keeps each
//! version's canonical JSON inline in the skeleton's `body`;
//! `openehr_canonical_xml` externalizes it as `body_entry:
//! "versions/<version_uid>.xml"`, a complete `ORIGINAL_VERSION` document under
//! `ALL/Version.xsd`'s `<version>` root (RM common master06 §Version and its
//! Subtypes) in the nsv1 lineage, never split. A logically-deleted version
//! stores no content, so it gets neither document nor `body_entry`. The
//! manifest's `format` member tells a load which form the archive holds.
//!
//! What a dump holds of an EHR is EHR-scoped: `ehr`, `audit`, `contribution`,
//! `version`, `node`, `ehr_folder` (the `EHR.folders` membership rows — RM
//! ehr master04 §Folders), `item_tag`, and any archive markers. Global
//! DEFINITION artefacts (templates via `version.template_id`, `stored_query`)
//! and demographic parties are not carried; a `COMPOSITION` committed against an
//! absent template is refused on load and reported per EHR, and one the archived
//! system had imported loads under the name it states.
//!
//! Load re-persists each EHR verbatim (preserved ids and times) through the same
//! codec, so a read after load reassembles byte-equal canonical JSON, and it
//! synthesizes nothing: no missing `EHR_ACCESS` is minted, RM ehr master04 §EHR
//! Creation governing creation rather than restore. The promoted `ehr` column
//! projection is the one re-derived datum. A duplicate EHR id is reported in a
//! `DUMP_LOAD_FAIL_REPORT` and skipped. The verbatim row insert is a storage
//! seam ([`crate::storage::version_repo::import::insert_versions_verbatim`]).
//!
//! NOTE: `vo_attestation` rows carry their `at_committal` flag because an
//! at-committal attestation is inside the version's signed canonical form (RM
//! common master06 §Digital Signature), so a restored version's `signature`
//! verifies only if its attestations restore with it.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 3): EHR-Extract/dump-load compose over \
              verbatim stored content (RM common master06 §Copying)"
)]

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use openehr_its::xml::runtime::{FromXml, Namespace, ToXml};
use openehr_rm::prelude::{
    Agent, Composition, EhrAccess, EhrStatus, Folder, Group, Organisation, OriginalVersion, Person,
    Role,
};
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use serde::de::DeserializeOwned;

use crate::db::acquire::acquire;
use crate::db::domain::Domain;
use crate::db::parent_statistics;
use crate::error::ServiceError;
use crate::error::refusal::{ArchiveDefect, Clash, Malformed, Refusal};
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::admin::types::{
    CompressionFormat, DumpLoadFailReport, ExportFormat, ExportSpec,
};
use crate::storage::dump_repo::write::StoredAudit;
use crate::storage::dump_repo::{
    self, ArchiveRow, AttestationRow, AuditRow, ContributionRow, EhrRow, FolderRankRow, ItemTagRow,
    NoticeRow, Scope, VersionRecord,
};
use crate::storage::error::StorageError;
use crate::storage::{node_write, version_repo};
use crate::system_log::event::EventActionCode;
use crate::versioning::Kind;
use crate::versioning::audit::AuditInput;
use crate::versioning::object_version_id::{TreeId, object_version_id};
use crate::versioning::released::ReleasedComposition;
use crate::versioning::wire::{OriginalVersionParts, build_original_version, contribution_ref};

/// Lifecycle-state code of a logically-deleted version (RM common master06
/// §Logical Deletion) — such versions store no `node` rows, so their exported
/// `body` is `null`.
const DELETED_LIFECYCLE: &str = crate::versioning::lifecycle::state::DELETED;

/// The lowest `archive_version` this server can read.
///
/// Archives `1` and `2` carry a validity interval and no `committed_at`, so
/// they are refused by version.
const ARCHIVE_VERSION_FLOOR: u32 = 3;

/// The archive manifest (`manifest.json`) — enough to read the segments back.
#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    /// The [`ExportFormat`] member the export was written in, by its name.
    /// A load is given no format, so this is what tells it whether the segments carry
    /// inline JSON payloads or `versions/*.xml` entry references.
    format: String,
    /// Archive schema version (this module's on-disk contract).
    ///
    /// `1` and `2` carry a validity interval and are refused
    /// ([`ARCHIVE_VERSION_FLOOR`]); `3` and `4` carry the commit instant. The
    /// even member of each pair carries blobs.
    archive_version: u32,
    /// When the reading of the repository began and ended, by the clock of
    /// the database.
    ///
    /// Each record was read at a moment between the two, so the
    /// archive is no one moment of a repository in use. An archive of 6.0.0-rc15
    /// or before does not say.
    read_from: Option<String>,
    read_until: Option<String>,
    /// The requested segment split size in kb.
    segment_split_size_kb: i32,
    /// Number of EHR records across all segments.
    ehr_count: usize,
    /// Segment file names, in order.
    segments: Vec<String>,
    /// Externalized `DV_MULTIMEDIA` blob keys carried in the `blobs/` subdir.
    /// Empty when externalization is off or no version references external
    /// media.
    blobs: Vec<String>,
    /// The demographic wave's shared entry (`demographic-commons.json`) —
    /// contribution rows + their audits for the ehr-less scope. `null`
    /// for a repository with no standalone demographic content.
    #[serde(deserialize_with = "Option::deserialize")]
    demographic_commons: Option<String>,
    /// The demographic wave's per-container segment files, in order. Empty
    /// when the repository holds no ehr-less containers.
    demographic_segments: Vec<String>,
}

/// What the manifest of every archive version says.
#[derive(Deserialize)]
struct Declared {
    /// As in [`Manifest`].
    archive_version: u32,
}

/// The demographic wave's shared rows: the ehr-less contributions and their
/// commit audits (a demographic contribution may commit several containers,
/// so these cannot live in any one container's record).
#[derive(Debug, Serialize, Deserialize)]
struct DemographicCommons {
    audits: Vec<AuditRow>,
    contributions: Vec<ContributionRow>,
}

/// One ehr-less demographic container's exported bundle (RM demographic
/// master02 §Versioning Semantics: every Party is stored in its own Version
/// container). Mirrors [`EhrRecord`] minus the EHR-scoped parts; the
/// per-version commit audits ride the record so the XML externalization can
/// build each `ORIGINAL_VERSION` envelope without the commons.
#[derive(Debug, Serialize, Deserialize)]
struct DemographicRecord {
    vo_id: VoId,
    kind: String,
    audits: Vec<AuditRow>,
    #[serde(deserialize_with = "whole_versions")]
    versions: Vec<VersionRecord>,
    attestations: Vec<AttestationRow>,
    item_tags: Vec<ItemTagRow>,
    archives: Vec<ArchiveRow>,
}

/// One EHR's full exported content bundle.
#[derive(Debug, Serialize, Deserialize)]
struct EhrRecord {
    ehr: EhrRow,
    audits: Vec<AuditRow>,
    contributions: Vec<ContributionRow>,
    #[serde(deserialize_with = "whole_versions")]
    versions: Vec<VersionRecord>,
    /// `EHR.folders` membership: (`rank`, `vo_id`) per folder hierarchy (RM ehr
    /// §EHR Class `Directory_in_folders`; ranks are append-only).
    folder_ranks: Vec<FolderRankRow>,
    item_tags: Vec<ItemTagRow>,
    archives: Vec<ArchiveRow>,
    /// Every `vo_attestation` row of the EHR's versioned objects (RM common
    /// master06 §Attestation), in commit order.
    attestations: Vec<AttestationRow>,
    /// What the commits accepted without anyone checking it (#8189). `default`
    /// tolerates archives dumped before notices were kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    notices: Vec<NoticeRow>,
}

/// Reads the versions of a record, each of which holds its content.
///
/// A version that is not logically deleted has it inline or names the entry
/// that has it (RM common master06 §Logical Deletion); one with neither lost
/// it, and would load as if it had been deleted.
fn whole_versions<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<VersionRecord>, D::Error> {
    let versions = Vec::<VersionRecord>::deserialize(deserializer)?;
    let without = versions.iter().find(|version| {
        version.lifecycle_state != DELETED_LIFECYCLE
            && version.body.is_null()
            && version.body_entry.is_none()
    });
    match without {
        Some(version) => Err(serde::de::Error::custom(format!(
            "version {} of {} holds neither its content nor the entry that has it",
            version.sys_version, version.vo_id
        ))),
        None => Ok(versions),
    }
}

/// How far a dump or a load is: what it has written or read so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArchiveProgress {
    /// The EHRs done, those a load reported and skipped included.
    pub ehrs: u64,
    /// The EHRs the repository held when a dump began, or the archive's
    /// manifest names.
    pub ehrs_total: Option<u64>,
    /// The demographic containers done.
    pub parties: u64,
}

/// What a running dump or load tells its progress to. It is called between
/// records, so it must not block.
pub type OnProgress<'a> = &'a (dyn Fn(ArchiveProgress) + Send + Sync);

/// A dump whose location is open and holds no archive, ready to run
/// ([`FerroEhrService::run_export`]).
pub struct PreparedExport {
    dir: PathBuf,
    held: std::fs::File,
    archive: ArchiveWriter,
    format: ExportFormat,
    segment_split_size_kb: i32,
}

impl std::fmt::Debug for PreparedExport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedExport")
            .field("dir", &self.dir)
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}

/// A load whose archive is open and whose manifest this server reads, ready to
/// run ([`FerroEhrService::run_load`]).
pub struct PreparedLoad {
    dir: PathBuf,
    held: std::fs::File,
    archive: ArchiveReader,
    manifest: Manifest,
    format: ExportFormat,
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
}

/// The wire message of every filesystem-access failure of these operations.
const LOCATION_MESSAGE: &str =
    "the configured archive location could not be read or written; see the server log";

/// Build a `file_not_writable` [`ServiceError`] for a failed filesystem access to
/// `path`.
fn file_not_writable(path: &Path, err: &std::io::Error) -> ServiceError {
    tracing::error!(
        path = %path.display(),
        error = %err,
        "dump/load: archive location access failed → file_not_writable"
    );
    ServiceError::fault(LOCATION_MESSAGE)
}

/// The `400` refusing the caller's archive because `entry` cannot be read,
/// with `cause` as its source and the server-side `path` traced beside it.
fn archive_refusal(
    path: &Path,
    entry: &str,
    cause: impl std::error::Error + Send + Sync + 'static,
) -> ServiceError {
    tracing::warn!(
        path = %path.display(),
        entry,
        error = %cause,
        "dump/load: an archive entry is malformed → bad request"
    );
    ServiceError::BadRequest(
        Refusal::new(
            Malformed::Archive(ArchiveDefect::Entry(entry.to_owned())),
            format!("archive entry {entry} is not readable as part of this export archive"),
        )
        .with_source(cause),
    )
}

/// The `400` refusing a manifest whose `format` member names no export format.
fn unknown_format(path: &Path, declared: &str) -> ServiceError {
    tracing::warn!(path = %path.display(), declared, "dump/load: unknown archive format → bad request");
    ServiceError::BadRequest(Refusal::new(
        Malformed::Archive(ArchiveDefect::Format(declared.to_owned())),
        format!(
            "the archive manifest declares the logical format {declared:?}, which names no \
             export format this server reads"
        ),
    ))
}

/// Whether an I/O failure reading an entry is the archive's defect (absent,
/// truncated or undecodable bytes) rather than the server's filesystem.
fn io_is_archive_defect(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::NotFound
            | std::io::ErrorKind::InvalidData
            | std::io::ErrorKind::UnexpectedEof
    )
}

/// An I/O failure reading `entry` at `path`: the archive's `400` when the
/// entry is absent or undecodable, else the location's `file_not_writable`.
fn entry_io_fault(path: &Path, entry: &str, err: std::io::Error) -> ServiceError {
    if io_is_archive_defect(&err) {
        archive_refusal(path, entry, err)
    } else {
        file_not_writable(path, &err)
    }
}

/// The archive manifest entry name (both containers).
const MANIFEST_ENTRY: &str = "manifest.json";
/// The demographic wave's shared entry (contributions + their audits).
const DEMOGRAPHIC_COMMONS_ENTRY: &str = "demographic-commons.json";
/// The packed container's file name inside `file_sys_loc`.
const ZIP_ENTRY_FILE: &str = "archive.zip";
/// The packed 7z container entry (compression `7z`).
const SEVENZ_ENTRY_FILE: &str = "archive.7z";
/// The names [`ArchiveWriter::finish`] gives up: a load opens none of them.
const MANIFEST_PARTIAL: &str = "manifest.json.partial";
const ZIP_PARTIAL: &str = "archive.zip.partial";
const SEVENZ_PARTIAL: &str = "archive.7z.partial";
/// The entry-name prefix of an externalized `DV_MULTIMEDIA` blob.
#[cfg(feature = "multimedia")]
const BLOB_PREFIX: &str = "blobs/";
/// The entry-name prefix of an externalized version payload document
/// (`EXPORT_FORMAT.openehr_canonical_xml`).
const VERSIONS_PREFIX: &str = "versions/";
/// The ITS-XML global element a `VERSION` document is written under — the
/// published-element fact is stated once, in the crate owning the schemas
/// (`openehr_its::xml::PUBLISHED_ROOTS`: `version` over the abstract
/// `VERSION`, so the instance names its concrete type with `xsi:type` — the
/// reason the archive serializes through
/// [`openehr_its::xml::runtime::to_xml_declared`]).
const VERSION_ROOT_TAG: &str = "version";
/// That element's declared (abstract) XSD type, from the same table.
const VERSION_ROOT_TYPE: &str = "VERSION";

/// Where an export's entries land. The entry NAMES are identical in both
/// containers (see the module docs); only the packaging differs.
///
/// The name a load looks for appears at [`ArchiveWriter::finish`] alone, so an
/// export that stops before it leaves no archive.
enum ArchiveWriter {
    /// Loose files under `file_sys_loc` (no `compression_format`).
    Directory { dir: PathBuf },
    /// One `archive.zip` under `file_sys_loc` (compression `zip`).
    Zip {
        path: PathBuf,
        zip: Box<zip::ZipWriter<std::fs::File>>,
    },
    /// One `archive.7z` under `file_sys_loc` (compression `7z`).
    SevenZip {
        path: PathBuf,
        writer: Box<sevenz_rust2::ArchiveWriter<std::fs::File>>,
    },
}

impl ArchiveWriter {
    /// Create the container for `compression`, making `dir` if needed.
    ///
    /// # Errors
    /// The `409` of a `dir` that holds an archive already, whose entries this
    /// export would mix with its own, and `file_not_writable`.
    fn create(dir: &Path, compression: Option<CompressionFormat>) -> Result<Self, ServiceError> {
        if [MANIFEST_ENTRY, ZIP_ENTRY_FILE, SEVENZ_ENTRY_FILE]
            .iter()
            .any(|entry| dir.join(entry).exists())
        {
            return Err(ServiceError::conflict(
                "the location already holds an archive; name another one",
            ));
        }
        std::fs::create_dir_all(dir).map_err(|e| file_not_writable(dir, &e))?;
        match compression {
            None => Ok(Self::Directory {
                dir: dir.to_path_buf(),
            }),
            Some(CompressionFormat::Zip) => {
                let path = dir.join(ZIP_PARTIAL);
                let file =
                    std::fs::File::create(&path).map_err(|e| file_not_writable(&path, &e))?;
                Ok(Self::Zip {
                    path,
                    zip: Box::new(zip::ZipWriter::new(file)),
                })
            }
            Some(CompressionFormat::SevenZip) => {
                let path = dir.join(SEVENZ_PARTIAL);
                let writer = sevenz_rust2::ArchiveWriter::create(&path)
                    .map_err(|e| sevenz_fault(&path, "create", &e))?;
                Ok(Self::SevenZip {
                    path,
                    writer: Box::new(writer),
                })
            }
        }
    }

    /// Write one archive entry.
    fn write(&mut self, name: &str, bytes: &[u8]) -> Result<(), ServiceError> {
        match self {
            Self::Directory { dir } => {
                let path = dir.join(name);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| file_not_writable(parent, &e))?;
                }
                std::fs::write(&path, bytes).map_err(|e| file_not_writable(&path, &e))
            }
            Self::Zip { path, zip } => {
                let options = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated);
                zip.start_file(name, options)
                    .map_err(|e| zip_fault(path, "start entry", &e))?;
                zip.write_all(bytes)
                    .map_err(|e| file_not_writable(path, &e))
            }
            Self::SevenZip { path, writer } => {
                let entry = sevenz_rust2::ArchiveEntry::new_file(name);
                writer
                    .push_archive_entry(entry, Some(bytes))
                    .map(|_| ())
                    .map_err(|e| sevenz_fault(path, &format!("write entry {name}"), &e))
            }
        }
    }

    /// Moves the file `source`, written beside the archive, into it as the
    /// entry `name`.
    ///
    /// # Errors
    /// `file_not_writable`.
    fn take_file(&mut self, name: &str, source: &Path) -> Result<(), ServiceError> {
        let open = || std::fs::File::open(source).map_err(|e| file_not_writable(source, &e));
        match self {
            Self::Directory { dir } => {
                let path = dir.join(name);
                return std::fs::rename(source, &path).map_err(|e| file_not_writable(&path, &e));
            }
            Self::Zip { path, zip } => {
                let options = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated);
                zip.start_file(name, options)
                    .map_err(|e| zip_fault(path, "start entry", &e))?;
                std::io::copy(&mut open()?, zip.as_mut())
                    .map_err(|e| file_not_writable(path, &e))?;
            }
            Self::SevenZip { path, writer } => {
                let entry = sevenz_rust2::ArchiveEntry::new_file(name);
                writer
                    .push_archive_entry(entry, Some(open()?))
                    .map_err(|e| sevenz_fault(path, &format!("write entry {name}"), &e))?;
            }
        }
        std::fs::remove_file(source).map_err(|e| file_not_writable(source, &e))
    }

    /// Write `manifest` as the last entry, close the container and give the
    /// archive the name a load looks for.
    fn finish(mut self, manifest: &[u8]) -> Result<(), ServiceError> {
        let entry = match &self {
            Self::Directory { .. } => MANIFEST_PARTIAL,
            Self::Zip { .. } | Self::SevenZip { .. } => MANIFEST_ENTRY,
        };
        self.write(entry, manifest)?;
        let (partial, name) = match self {
            Self::Directory { dir } => (dir.join(MANIFEST_PARTIAL), MANIFEST_ENTRY),
            Self::Zip { path, zip } => {
                zip.finish().map_err(|e| zip_fault(&path, "finish", &e))?;
                (path, ZIP_ENTRY_FILE)
            }
            Self::SevenZip { path, writer } => {
                writer.finish().map_err(|e| file_not_writable(&path, &e))?;
                (path, SEVENZ_ENTRY_FILE)
            }
        };
        let archive = partial.with_file_name(name);
        std::fs::rename(&partial, &archive).map_err(|e| file_not_writable(&archive, &e))
    }
}

/// The read side of [`ArchiveWriter`], with the container DETECTED from what
/// `file_sys_loc` holds (a load is given no format — see the module docs).
enum ArchiveReader {
    Directory {
        dir: PathBuf,
    },
    Zip {
        path: PathBuf,
        zip: Box<zip::ZipArchive<std::fs::File>>,
    },
    SevenZip {
        path: PathBuf,
        reader: Box<sevenz_rust2::ArchiveReader<std::fs::File>>,
    },
}

impl ArchiveReader {
    /// Open the archive under `dir`: the loose form when it holds a
    /// `manifest.json`, else the packed `archive.zip`. When neither exists the
    /// manifest read failure is reported against the loose path, so the error
    /// names the entry a caller expects.
    fn open(dir: &Path) -> Result<Self, ServiceError> {
        if dir.join(MANIFEST_ENTRY).is_file() {
            return Ok(Self::Directory {
                dir: dir.to_path_buf(),
            });
        }
        let path = dir.join(ZIP_ENTRY_FILE);
        if path.is_file() {
            let file = std::fs::File::open(&path).map_err(|e| file_not_writable(&path, &e))?;
            let zip =
                zip::ZipArchive::new(file).map_err(|e| zip_read_fault(&path, ZIP_ENTRY_FILE, e))?;
            return Ok(Self::Zip {
                path,
                zip: Box::new(zip),
            });
        }
        let path = dir.join(SEVENZ_ENTRY_FILE);
        if path.is_file() {
            let reader = sevenz_rust2::ArchiveReader::open(&path, sevenz_rust2::Password::empty())
                .map_err(|e| sevenz_read_fault(&path, SEVENZ_ENTRY_FILE, e))?;
            return Ok(Self::SevenZip {
                path,
                reader: Box::new(reader),
            });
        }
        let manifest_path = dir.join(MANIFEST_ENTRY);
        Err(file_not_writable(
            &manifest_path,
            &std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!(
                    "no archive at {} (no {MANIFEST_ENTRY}, no {ZIP_ENTRY_FILE}, \
                     no {SEVENZ_ENTRY_FILE})",
                    dir.display()
                ),
            ),
        ))
    }

    /// Read one archive entry.
    fn read(&mut self, name: &str) -> Result<Vec<u8>, ServiceError> {
        match self {
            Self::Directory { dir } => {
                let path = dir.join(name);
                std::fs::read(&path).map_err(|e| entry_io_fault(&path, name, e))
            }
            Self::Zip { path, zip } => {
                let mut entry = zip
                    .by_name(name)
                    .map_err(|e| zip_read_fault(path, name, e))?;
                let mut bytes = Vec::new();
                entry
                    .read_to_end(&mut bytes)
                    .map_err(|e| entry_io_fault(path, name, e))?;
                Ok(bytes)
            }
            Self::SevenZip { path, reader } => reader
                .read_file(name)
                .map_err(|e| sevenz_read_fault(path, name, e)),
        }
    }
}

/// Builds a `file_not_writable` [`ServiceError`] for a 7z container fault, the same
/// error the loose form raises.
fn sevenz_fault(path: &Path, what: &str, err: &sevenz_rust2::Error) -> ServiceError {
    tracing::error!(
        path = %path.display(),
        operation = what,
        error = %err,
        "dump/load: 7z container fault → file_not_writable"
    );
    ServiceError::fault(LOCATION_MESSAGE)
}

/// Builds a `file_not_writable` [`ServiceError`] for a ZIP container fault, the same
/// error the loose form raises.
fn zip_fault(path: &Path, what: &str, err: &zip::result::ZipError) -> ServiceError {
    tracing::error!(
        path = %path.display(),
        operation = what,
        error = %err,
        "dump/load: zip container fault → file_not_writable"
    );
    ServiceError::fault(LOCATION_MESSAGE)
}

/// A ZIP read of `entry` that failed: the archive's `400` unless the
/// container's own I/O failed for a server reason.
fn zip_read_fault(path: &Path, entry: &str, err: zip::result::ZipError) -> ServiceError {
    match err {
        zip::result::ZipError::Io(io) => entry_io_fault(path, entry, io),
        other => archive_refusal(path, entry, other),
    }
}

/// A 7z read of `entry` that failed: the archive's `400` unless the
/// container's own I/O failed for a server reason.
fn sevenz_read_fault(path: &Path, entry: &str, err: sevenz_rust2::Error) -> ServiceError {
    match err {
        sevenz_rust2::Error::Io(io, _) | sevenz_rust2::Error::FileOpen(io, _)
            if !io_is_archive_defect(&io) =>
        {
            file_not_writable(path, &io)
        }
        other => archive_refusal(path, entry, other),
    }
}

// ── the openehr_canonical_xml payload form ───────────────────────────────────

/// The archive entry name carrying one version's `ORIGINAL_VERSION` document.
///
/// The name is the version's own `OBJECT_VERSION_ID` (BASE
/// `base_types/master05-identification_package.adoc` §Syntaxes), so the entry
/// list shows the openEHR identity of every payload. No openEHR spec defines an
/// archive layout — our own design/extension.
///
/// # Errors
/// [`ServiceError`] `exception` when the composed name would escape the flat
/// `versions/` entry space. Only a deployment whose configured
/// `server.system_id` carries a path separator can reach this (the id is
/// server configuration, never client input, and is already validated
/// non-empty and `::`-free), and it would scatter the archive across
/// directories instead of writing the declared entry set.
fn version_entry_name(version_uid: &str) -> Result<String, ServiceError> {
    if version_uid.contains('/') || version_uid.contains('\\') {
        tracing::error!(
            version_uid,
            "dump/load: a version id carries a path separator"
        );
        return Err(ServiceError::fault(
            "a version cannot be externalized: its creating system id carries a path separator, \
             which no archive entry name may contain",
        ));
    }
    Ok(format!("{VERSIONS_PREFIX}{version_uid}.xml"))
}

/// Reassembles one archived version's `ORIGINAL_VERSION` envelope as canonical
/// openEHR JSON, through the builder the served version read uses
/// ([`build_original_version`]).
///
/// `audit` is the `audit` row the version's `commit_audit_id` names (RM common
/// master06 §Version and its Subtypes: `VERSION.commit_audit` 1..1), used only
/// for a locally created version; an imported one renders the wrapped
/// original's own foreign provenance (§Committal and Audits). Of the
/// `attestations`, the at-committal ones render inside the signed form and the
/// after-committal ones append outside it (RM common master06 §Attestation /
/// §Digital Signature).
///
/// # Errors
/// [`ServiceError::Internal`] when the archived audit carries a commit time
/// that is not an RFC 3339 instant, or an imported record's wrapped original is
/// missing a mandatory `VERSION` attribute; the [`AuditInput::canonical`]
/// rejection when the committer is not a canonical `PARTY_PROXY`.
fn original_version_envelope(
    v: &VersionRecord,
    audit: &AuditRow,
    attestations: &[&AttestationRow],
) -> Result<Value, ServiceError> {
    // An archived `other_input_version_uids` that does not decode is a corrupt
    // record, not an absent merge list: restoring without the merge inputs
    // would rewrite history (RM common master06 §Distributed Versioning).
    let other_input_version_uids: Vec<String> = v
        .other_input_version_uids
        .as_ref()
        .map(|value| serde_json::from_value(value.clone()))
        .transpose()
        .map_err(|e| {
            ServiceError::internal(
                "archived other_input_version_uids is not a list of version uids",
                e,
            )
        })?
        .unwrap_or_default();
    let tree = TreeId::from_columns(v.trunk_version, v.branch_number, v.branch_version);
    // An IMPORTED_VERSION row's document is the WRAPPED original — its own
    // foreign contribution / commit_audit / signature — because that, not the
    // local wrapper, is what an `<version>` document of this version is
    // (RM common master06 §Committal and Audits); the local act rides the
    // record's own columns and is restored from them on load.
    let (contribution, commit_audit, signature) = if let Some(wrapped) = &v.wrapped_original {
        (
            wrapped.get("contribution").cloned().ok_or_else(|| {
                ServiceError::exception(format!(
                    "version {} of {} is imported but its wrapped ORIGINAL_VERSION carries no \
                     contribution",
                    v.sys_version, v.vo_id
                ))
            })?,
            wrapped.get("commit_audit").cloned().ok_or_else(|| {
                ServiceError::exception(format!(
                    "version {} of {} is imported but its wrapped ORIGINAL_VERSION carries no \
                     commit_audit",
                    v.sys_version, v.vo_id
                ))
            })?,
            wrapped
                .get("signature")
                .and_then(Value::as_str)
                .map(str::to_owned),
        )
    } else {
        let time_committed: jiff::Timestamp = audit.time_committed.parse().map_err(|e| {
            ServiceError::internal(
                format!(
                    "audit {} carries an uninterpretable commit time {:?}",
                    audit.id, audit.time_committed
                ),
                e,
            )
        })?;
        let commit_audit = AuditInput {
            system_id: audit.system_id.clone(),
            change_type: audit.change_type.clone(),
            change_type_text: audit.stated()?,
            description: audit
                .description
                .as_ref()
                .map(crate::versioning::audit::decode_description)
                .transpose()?,
            server_description: false,
            committer: crate::versioning::audit::party_proxy(&audit.committer)?,
            attestation: audit
                .attestation
                .as_ref()
                .map(crate::versioning::attestation::AttestationParts::decode)
                .transpose()?
                .map(Box::new),
        }
        .canonical(&time_committed);
        (
            openehr_its::json::to_canonical_value(&contribution_ref(v.contribution_id)),
            commit_audit,
            v.signature.clone(),
        )
    };
    let at_committal: Vec<Value> = attestations
        .iter()
        .filter(|a| a.at_committal)
        .map(|a| a.data.clone())
        .collect();
    let after_committal: Vec<Value> = attestations
        .iter()
        .filter(|a| !a.at_committal)
        .map(|a| a.data.clone())
        .collect();
    let lifecycle = v.stated()?;
    let mut ov = build_original_version(OriginalVersionParts {
        creating_system_id: &v.creating_system_id,
        vo_id: v.vo_id,
        tree,
        preceding_version_uid: v.preceding_version_uid.as_deref(),
        other_input_version_uids: &other_input_version_uids,
        contribution,
        commit_audit,
        lifecycle_state: (&v.lifecycle_state, lifecycle.as_ref()),
        data: &v.body,
        attestations: &at_committal,
        signature: signature.as_deref(),
    })?;
    crate::versioning::wire::append_after_committal_attestations(&mut ov, &after_committal);
    Ok(ov)
}

/// The `ORIGINAL_VERSION` of a COMPOSITION only the released RM generation defines.
type ReleasedVersion = openehr_rm::v1_1::common::change_control::original_version::OriginalVersion<
    openehr_rm::v1_1::composition::composition::Composition,
>;

/// Serialize an `ORIGINAL_VERSION` envelope as a canonical-XML document under
/// the published `<version>` root, typed as the `ORIGINAL_VERSION` class `T`.
///
/// # Errors
/// [`ServiceError::Internal`] when the envelope does not read back as a typed
/// `T`, or the XML writer fails.
fn version_document_of<T: DeserializeOwned + ToXml>(
    envelope: &Value,
) -> Result<String, ServiceError> {
    let typed: T = openehr_its::json::from_canonical_value(envelope)
        .map_err(|e| ServiceError::internal("typing the ORIGINAL_VERSION", e))?;
    openehr_its::xml::runtime::to_xml_declared(
        &typed,
        VERSION_ROOT_TAG,
        VERSION_ROOT_TYPE,
        Namespace::V1,
    )
    .map_err(|e| ServiceError::internal("serializing the ORIGINAL_VERSION to XML", e))
}

/// [`version_document_of`] dispatched on the stored `version.kind` —
/// every versioned-object root the whole-repository archive carries: the
/// EHR-scoped ones (RM ehr master04 §EHR Class) and the ehr-less demographic
/// containers of the demographic wave (RM demographic master02 §Versioning
/// Semantics: PARTY and its descendants are versioned in their own
/// containers).
///
/// # Errors
/// [`ServiceError::Internal`] on an unknown kind or a codec failure.
fn version_document(kind: &str, envelope: &Value) -> Result<String, ServiceError> {
    match kind {
        "COMPOSITION" => version_document_of::<OriginalVersion<Composition>>(envelope)
            // NOTE: RM integration, SPECRM-18, a stored COMPOSITION may be one of RM 1.1.0 alone.
            .or_else(|refused| {
                version_document_of::<ReleasedVersion>(envelope).map_err(|_released| refused)
            }),
        "EHR_STATUS" => version_document_of::<OriginalVersion<EhrStatus>>(envelope),
        "EHR_ACCESS" => version_document_of::<OriginalVersion<EhrAccess>>(envelope),
        "FOLDER" => version_document_of::<OriginalVersion<Folder>>(envelope),
        "PERSON" => version_document_of::<OriginalVersion<Person>>(envelope),
        "ORGANISATION" => version_document_of::<OriginalVersion<Organisation>>(envelope),
        "GROUP" => version_document_of::<OriginalVersion<Group>>(envelope),
        "AGENT" => version_document_of::<OriginalVersion<Agent>>(envelope),
        "ROLE" => version_document_of::<OriginalVersion<Role>>(envelope),
        "PARTY_RELATIONSHIP" => version_document_of::<OriginalVersion<PartyRelationship>>(envelope),
        other => Err(ServiceError::exception(format!(
            "no canonical-XML payload type for versioned-object kind {other}"
        ))),
    }
}

/// Why a `versions/*.xml` entry could not be read back into a payload.
#[derive(Debug, thiserror::Error)]
enum VersionPayloadError {
    /// The entry is not a readable canonical-XML `ORIGINAL_VERSION`.
    #[error(transparent)]
    Xml(#[from] openehr_its::xml::runtime::XmlError),
    /// The document parsed, but carries no `data` to restore.
    #[error("the ORIGINAL_VERSION document carries no `data`")]
    NoData,
    /// The record names a versioned-object kind with no canonical-XML type.
    #[error("no canonical-XML payload type for versioned-object kind {0}")]
    UnknownKind(String),
}

/// Read one `versions/*.xml` entry back into the version's canonical-JSON
/// payload — the inverse of [`version_document_of`].
///
/// # Errors
/// [`VersionPayloadError`]; the caller renders it into the record's
/// [`DumpLoadFailReport`].
fn version_payload_of<T: FromXml + Serialize>(xml: &str) -> Result<Value, VersionPayloadError> {
    let typed: OriginalVersion<T> = openehr_its::xml::runtime::from_xml(xml)?;
    let data = typed.data.ok_or(VersionPayloadError::NoData)?;
    Ok(openehr_its::json::to_canonical_value(&data))
}

/// [`version_payload_of`] dispatched on the record's stored kind.
///
/// # Errors
/// [`VersionPayloadError`].
fn version_payload(kind: &str, xml: &str) -> Result<Value, VersionPayloadError> {
    match kind {
        "COMPOSITION" => version_payload_of::<Composition>(xml).or_else(|refused| {
            let Ok(released) = openehr_its::xml::runtime::from_xml::<ReleasedVersion>(xml) else {
                return Err(refused);
            };
            let data = released.data.ok_or(VersionPayloadError::NoData)?;
            let data = openehr_its::json::to_canonical_value(&data);
            match openehr_its::json::from_canonical_value::<ReleasedComposition>(&data) {
                Ok(_defined) => Ok(data),
                Err(_undefined) => Err(refused),
            }
        }),
        "EHR_STATUS" => version_payload_of::<EhrStatus>(xml),
        "EHR_ACCESS" => version_payload_of::<EhrAccess>(xml),
        "FOLDER" => version_payload_of::<Folder>(xml),
        "PERSON" => version_payload_of::<Person>(xml),
        "ORGANISATION" => version_payload_of::<Organisation>(xml),
        "GROUP" => version_payload_of::<Group>(xml),
        "AGENT" => version_payload_of::<Agent>(xml),
        "ROLE" => version_payload_of::<Role>(xml),
        "PARTY_RELATIONSHIP" => version_payload_of::<PartyRelationship>(xml),
        other => Err(VersionPayloadError::UnknownKind(other.to_owned())),
    }
}

impl EhrRecord {
    /// Moves the content of its versions into documents of `archive`.
    ///
    /// # Errors
    /// As [`externalize_versions`].
    fn externalize(&mut self, archive: &mut ArchiveWriter) -> Result<(), ServiceError> {
        let audits = &self.audits;
        externalize_versions(archive, audits, &self.attestations, &mut self.versions)
    }
}

impl DemographicRecord {
    /// Moves the content of its versions into documents of `archive`.
    ///
    /// # Errors
    /// As [`externalize_versions`].
    fn externalize(&mut self, archive: &mut ArchiveWriter) -> Result<(), ServiceError> {
        let audits = &self.audits;
        externalize_versions(archive, audits, &self.attestations, &mut self.versions)
    }
}

/// Writes each payload of `versions` as a canonical-XML `ORIGINAL_VERSION` entry.
///
/// The version's inline `body` gives way to the entry reference; `audits` and
/// `attestations` are those of the record that holds the versions. A
/// logically-deleted version stores no content, so it gets no document (its
/// `body` is already `null` and its `body_entry` stays `None`), and a draft that
/// typed RM does not read keeps its `body`, whatever it lacks.
///
/// # Errors
/// [`ServiceError`] `exception` on a codec failure or a version whose commit audit
/// the record does not carry (a self-inconsistent collection); the container's
/// own `file_not_writable` when an entry cannot be written.
fn externalize_versions(
    archive: &mut ArchiveWriter,
    audits: &[AuditRow],
    attestations: &[AttestationRow],
    versions: &mut [VersionRecord],
) -> Result<(), ServiceError> {
    let audits: std::collections::HashMap<Uuid, &AuditRow> =
        audits.iter().map(|a| (a.id, a)).collect();
    for v in versions {
        if v.body.is_null() {
            continue;
        }
        let attestation_rows: Vec<&AttestationRow> = attestations
            .iter()
            .filter(|a| a.vo_id == v.vo_id && a.sys_version == v.sys_version)
            .collect();
        let audit = audits.get(&v.commit_audit_id).ok_or_else(|| {
            tracing::error!(vo_id = %v.vo_id, sys_version = v.sys_version, "dump/load: commit audit missing");
            ServiceError::fault("a version names a commit audit the exported record does not carry")
        })?;
        let envelope = original_version_envelope(v, audit, &attestation_rows)?;
        // NOTE: ITS-REST overview, XML Format: a document conforms to the published XSDs, which a
        // draft typed RM does not read cannot, so it stays inline in its record.
        if crate::versioning::lifecycle::state::may_lack_values(&v.lifecycle_state)
            && !Kind::from_type(&v.kind).is_some_and(|kind| {
                crate::versioning::body::reads(kind, &v.body)
                    || (kind == Kind::Composition
                        && openehr_its::json::from_canonical_value::<ReleasedComposition>(&v.body)
                            .is_ok())
            })
        {
            continue;
        }
        let document = version_document(&v.kind, &envelope)?;
        let name = version_entry_name(&object_version_id(
            v.vo_id,
            &v.creating_system_id,
            TreeId::from_columns(v.trunk_version, v.branch_number, v.branch_version),
        ))?;
        archive.write(&name, document.as_bytes())?;
        v.body_entry = Some(name);
        v.body = Value::Null;
    }
    Ok(())
}

/// The refusals `violations` as a failure report names them, each its path
/// and message.
fn refusals(violations: &[openehr_base::validate::InvariantViolation]) -> String {
    let named: Vec<String> = violations
        .iter()
        .map(|v| format!("{}: {}", v.path, v.message))
        .collect();
    named.join("; ")
}

/// Resolve an `openehr_canonical_xml` record's externalized payloads back into
/// inline canonical JSON, BEFORE anything is written — so a record with an
/// unreadable document is reported and skipped whole rather than half loaded.
///
/// # Errors
/// The failure as a human-readable message; the caller records it in the
/// record's [`DumpLoadFailReport`].
fn resolve_version_documents(
    archive: &mut ArchiveReader,
    record: &mut EhrRecord,
) -> Result<(), String> {
    resolve_versions(archive, &mut record.versions)
}

/// [`resolve_version_documents`] for a demographic record.
///
/// # Errors
/// As [`resolve_version_documents`].
fn resolve_demographic_documents(
    archive: &mut ArchiveReader,
    record: &mut DemographicRecord,
) -> Result<(), String> {
    resolve_versions(archive, &mut record.versions)
}

/// The shared per-version resolution both record shapes use.
///
/// # Errors
/// The failure as a human-readable message.
fn resolve_versions(
    archive: &mut ArchiveReader,
    versions: &mut [VersionRecord],
) -> Result<(), String> {
    for v in versions {
        let Some(entry) = v.body_entry.clone() else {
            // A logically-deleted version legitimately has no document; a live
            // one with neither an entry reference nor its body, which a draft
            // that has no XML form keeps, is a truncated skeleton.
            if v.lifecycle_state == DELETED_LIFECYCLE || !v.body.is_null() {
                continue;
            }
            return Err(format!(
                "version {} of {} carries neither an inline body nor a `body_entry`",
                v.sys_version, v.vo_id
            ));
        };
        let bytes = archive.read(&entry).map_err(|e| format!("{entry}: {e}"))?;
        let xml =
            std::str::from_utf8(&bytes).map_err(|e| format!("{entry} is not valid UTF-8: {e}"))?;
        v.body = version_payload(&v.kind, xml).map_err(|e| format!("{entry}: {e}"))?;
    }
    Ok(())
}

impl FerroEhrService {
    /// Opens the location of a dump, so a refusal costs no read of the
    /// repository.
    ///
    /// # Errors
    /// - `precondition_violation` (`400`) — a non-positive
    ///   `segment_split_size`.
    /// - [`ServiceError::Conflict`] (`409`) — `file_sys_loc` holds an archive
    ///   already.
    /// - `file_not_writable` — the directory or the archive cannot be created.
    pub fn prepare_export(
        file_sys_loc: &str,
        spec: &ExportSpec,
    ) -> Result<PreparedExport, ServiceError> {
        if spec.segment_split_size <= 0 {
            return Err(ServiceError::precondition(
                "segment_split_size must be a positive number of kb",
            ));
        }
        let dir = PathBuf::from(file_sys_loc);
        let held = one_at_a_time::hold_location(&dir)?;
        let archive = ArchiveWriter::create(&dir, spec.compression_format)?;
        Ok(PreparedExport {
            dir,
            held,
            archive,
            // `EXPORT_SPEC.logical_format` is `[0..1]`; an absent one takes the
            // translation-free member.
            format: spec
                .logical_format
                .unwrap_or(ExportFormat::OpenehrCanonicalJson),
            segment_split_size_kb: spec.segment_split_size,
        })
    }

    /// Opens the archive of a load and reads its manifest.
    ///
    /// # Errors
    /// - `file_not_writable` — `file_sys_loc` holds no archive container, or
    ///   the server's filesystem refuses a read of it.
    /// - [`ServiceError::BadRequest`] of [`Malformed::Archive`] (`400`) — the
    ///   container or the manifest is truncated or does not parse, or it
    ///   declares a logical format that names no `EXPORT_FORMAT` member.
    /// - `precondition_violation` (`400`) — the archive is of a version before
    ///   6 (an `archive_version` below the floor this server reads).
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
        let unread = |e| archive_refusal(&dir, MANIFEST_ENTRY, e);
        // The version first: an older manifest lacks members the present one has.
        let Declared { archive_version } =
            serde_json::from_slice(&manifest_bytes).map_err(unread)?;
        if archive_version < ARCHIVE_VERSION_FLOOR {
            return Err(ServiceError::precondition(format!(
                "archive declares archive_version {archive_version}, and this server reads \
                 {ARCHIVE_VERSION_FLOOR} and above: a FerroEHR version before 6 wrote it"
            )));
        }
        let manifest: Manifest = serde_json::from_slice(&manifest_bytes).map_err(unread)?;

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
        })
    }

    /// Runs the load `prepared` opened, telling `on_progress` after each EHR
    /// and each demographic container.
    ///
    /// A duplicate EHR id, a subject already held under another EHR, and a
    /// version payload that does not read are reported and skipped. An EHR whose
    /// settings name a code outside its value set, or one nobody could check, is
    /// loaded and reported with `dump_status` `true`.
    ///
    /// An EHR's access record is written once the EHR is stored, before the
    /// next one is read, so a run that stops has a record of every EHR it stored.
    ///
    /// # Errors
    /// - [`ServiceError::BadRequest`] of [`Malformed::Archive`] (`400`) — a
    ///   segment or a blob entry is absent, truncated or does not parse.
    /// - [`ServiceError::BadRequest`] (`400`) naming the setting and its EHR —
    ///   an `EHR_ACCESS` version carries settings of this server's scheme that
    ///   do not parse; nothing of the archive is written.
    /// - `precondition_violation` (`400`) — the archive carries externalized
    ///   multimedia blobs but this server has no multimedia store configured.
    /// - `unprocessable` — an archive record carries overlapping version
    ///   validity periods (a corrupted/hand-crafted archive; the record's
    ///   transaction is rolled back).
    /// - `exception` — a database/codec fault while re-persisting, or a
    ///   blob-store fault while importing.
    /// - `service_overloaded` — the import record of a loaded EHR could not be written.
    pub async fn run_load(
        &self,
        prepared: PreparedLoad,
        on_progress: OnProgress<'_>,
    ) -> Result<Loaded, ServiceError> {
        let PreparedLoad {
            dir,
            held: _held,
            mut archive,
            manifest,
            format,
        } = prepared;
        let dir = dir.as_path();
        let mut done = ArchiveProgress {
            ehrs_total: u64::try_from(manifest.ehr_count).ok(),
            ..ArchiveProgress::default()
        };
        on_progress(done);

        // Settings that do not parse would hold their EHR closed once stored, and a
        // directive naming no party held would hold for nobody, so the archive is
        // refused for either before anything is written.
        let named = self
            .check_archived_access(&mut archive, dir, &manifest, format)
            .await?;
        self.check_archived_episodes(&mut archive, dir, &manifest, format)
            .await?;

        // Our own extension: re-populate the object store from the archive's
        // `blobs/` entries before loading versions that reference them.
        #[cfg(feature = "multimedia")]
        self.import_blobs(&mut archive, dir, &manifest.blobs)
            .await?;
        // A blob-carrying archive cannot be loaded into a binary built without
        // the feature: refuse loudly rather than drop the content silently.
        #[cfg(not(feature = "multimedia"))]
        if !manifest.blobs.is_empty() {
            return Err(ServiceError::precondition(
                "archive carries externalized multimedia blobs but this binary \
                 was built without the `multimedia` cargo feature",
            ));
        }

        let parties = references::archived_parties(&mut archive, dir, &manifest)?;
        let mut reports = Vec::new();
        let mut loaded = Vec::new();
        for segment in &manifest.segments {
            let bytes = archive.read(segment)?;
            let records: Vec<EhrRecord> =
                serde_json::from_slice(&bytes).map_err(|e| archive_refusal(dir, segment, e))?;
            for record in records {
                let ehr_id = record.ehr.id;
                let report = self
                    .load_ehr_record(
                        (&mut archive, dir, &manifest.blobs),
                        record,
                        format,
                        &parties,
                    )
                    .await?;
                if report.as_ref().is_none_or(|report| report.dump_status) {
                    self.emit_extract_audit(ehr_id, EventActionCode::Create, None)
                        .await?;
                    loaded.push(ehr_id);
                }
                reports.extend(report);
                done.ehrs += 1;
                on_progress(done);
            }
        }

        // The demographic wave (absent in pre-wave archives): the shared
        // contribution commons first, then each ehr-less container. Duplicate
        // container ids are per-entity reports, never fatal — the same shape
        // as duplicate EHR ids.
        if let Some(commons_entry) = &manifest.demographic_commons {
            let bytes = archive.read(commons_entry)?;
            let commons: DemographicCommons = serde_json::from_slice(&bytes)
                .map_err(|e| archive_refusal(dir, commons_entry, e))?;
            self.load_demographic_commons(&commons).await?;
        }
        // The care relationships the wave lands are judged against the policy
        // confirmed here, before any of its connections is taken (#6123).
        self.confirm_policy(false, !manifest.demographic_segments.is_empty())
            .await?;
        for segment in &manifest.demographic_segments {
            let bytes = archive.read(segment)?;
            let records: Vec<DemographicRecord> =
                serde_json::from_slice(&bytes).map_err(|e| archive_refusal(dir, segment, e))?;
            for record in records {
                if let Some(report) = self
                    .load_demographic_record(
                        (&mut archive, dir, &manifest.blobs),
                        record,
                        format,
                        &parties,
                    )
                    .await?
                {
                    reports.push(report);
                }
                done.parties += 1;
                on_progress(done);
            }
        }
        // NOTE: our own design (#7192), an archive written before holds memberships in their
        // member's version, so the load stores them as relationships of their own.
        if !manifest.demographic_segments.is_empty() {
            self.store_loaded_memberships_apart().await?;
        }
        // A load writes whole stores at once, so every table's statistics are
        // taken again; a failed refresh leaves the loaded data as it is and is
        // logged (#4453, #7488).
        for (pool, store) in [
            (&self.pool, Domain::Clinical),
            (&self.demographic_pool, Domain::Party),
        ] {
            parent_statistics::report(&parent_statistics::refresh_loaded_store(pool, store).await);
        }
        reports.extend(self.archived_code_remarks(&named, &loaded).await);
        Ok(Loaded {
            progress: done,
            reports,
        })
    }

    /// Loads one archived EHR record, returning the per-entity failure report
    /// where the record is skipped rather than loaded.
    ///
    /// A loaded one is reported too when it names a party that nobody holds;
    /// `archived` are the parties of the archive.
    ///
    /// A record is skipped — reported, never fatal, so the rest of the archive
    /// still loads — when its EHR id is already taken ("import EHRs with
    /// duplicate EHR ids will fail"), when its canonical-XML payload is
    /// unreadable, or when it conflicts with a subject this repository already
    /// holds under another EHR (one EHR per subject, RM ehr master04 §EHR
    /// Status; reachable only on a PARTIAL load into a non-empty repository,
    /// and its transaction is rolled back).
    ///
    /// # Errors
    /// The storage errors of the existence check and the load itself.
    async fn load_ehr_record(
        &self,
        (archive, dir, blobs): (&mut ArchiveReader, &Path, &[String]),
        mut record: EhrRecord,
        format: ExportFormat,
        archived: &BTreeSet<Uuid>,
    ) -> Result<Option<DumpLoadFailReport>, ServiceError> {
        let ehr_id = record.ehr.id;
        let report = |error: String| {
            Ok(Some(DumpLoadFailReport {
                entity_type: "EHR".to_owned(),
                entity_id: ehr_id.to_string(),
                dump_status: false,
                error: Some(error),
            }))
        };
        if crate::storage::ehr_repo::ehr_exists(&mut *acquire(&self.pool).await?, ehr_id).await? {
            return report("an EHR with this id already exists".to_owned());
        }
        // `openehr_canonical_xml`: pull each version's payload out of its
        // `versions/*.xml` entry BEFORE the record's transaction opens, so an
        // unreadable document costs that one record a report and commits
        // nothing (the same per-entity shape as a duplicate id),
        // instead of aborting the whole load.
        if format == ExportFormat::OpenehrCanonicalXml
            && let Err(message) = resolve_version_documents(archive, &mut record)
        {
            return report(format!(
                "the archive's canonical-XML version payload is unreadable: {message}"
            ));
        }
        #[cfg(not(feature = "multimedia"))]
        let _: (&Path, &[String]) = (dir, blobs);
        #[cfg(feature = "multimedia")]
        self.import_blobs_named(archive, dir, blobs, &record.versions)
            .await?;
        let named = references::named_parties(
            &self.grants.namespace(),
            &record.versions,
            &record.audits,
            &record.attestations,
        );
        match self.load_one_ehr(record).await {
            Ok(()) => {
                self.missing_parties(("EHR", ehr_id.0), &named, archived)
                    .await
            }
            Err(ServiceError::Conflict(e)) => report(e.message),
            // The data-minimisation pass refused a body (#3237): that one
            // record is reported and rolled back, the rest of the archive
            // loads, the same per-entity shape a duplicate id takes.
            Err(ServiceError::ValidationFailed(violations)) => report(refusals(&violations)),
            Err(e) => Err(e),
        }
    }

    /// Read one ehr-less container's versions, per-version audits,
    /// attestations, tags and archive rows, all at one snapshot.
    async fn collect_one_demographic(
        &self,
        vo_id: VoId,
        kind: String,
    ) -> Result<DemographicRecord, ServiceError> {
        let scope = Scope::Container(vo_id);
        let mut held = acquire(&self.demographic_pool).await?;
        let mut tx = dump_repo::read::snapshot(&mut held).await?;
        let versions = dump_repo::read::versions(&mut tx, scope).await?;
        let record = DemographicRecord {
            vo_id,
            kind,
            audits: dump_repo::read::audits(&mut tx, scope).await?,
            versions: with_bodies(&mut tx, versions).await?,
            attestations: dump_repo::read::attestations(&mut tx, scope).await?,
            item_tags: dump_repo::read::item_tags(&mut tx, scope).await?,
            archives: dump_repo::read::archives(&mut tx, scope).await?,
        };
        // NOTE: our own design (#5762), a read-only snapshot that writes nothing.
        tx.commit().await?;
        Ok(record)
    }

    /// Re-persist one EHR record verbatim in a single transaction: `ehr`, its
    /// audits/contributions, each version (`version` + re-decomposed `node`
    /// rows through the storage codec), its item tags, and any archive markers —
    /// preserved ids, provenance and commit times (a lossless migration; RM
    /// common master06 §Copying "the `ORIGINAL_VERSION` is never modified").
    ///
    /// # Errors
    /// [`ServiceError::Conflict`] when the record's subject is already held by
    /// another EHR in this repository — possible only on a PARTIAL load into a
    /// non-empty repository, since a self-consistent dump cannot clash with
    /// itself (one EHR per subject — RM ehr master04 §EHR Status). The caller
    /// reports that per record instead of aborting the load. An archive with two
    /// versions of one lineage two CONTRIBUTIONs committed at one instant is
    /// [`ServiceError::Unprocessable`]; a storage failure is
    /// [`ServiceError::Storage`].
    async fn load_one_ehr(&self, record: EhrRecord) -> Result<(), ServiceError> {
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await?;
        let ehr_id = record.ehr.id;

        // The archived root row, verbatim: preserved id, immutable `system_id`
        // and `time_created`, and the archived promoted-column projection,
        // which `resync_promoted_columns` re-derives below.
        dump_repo::write::insert_ehr(&mut tx, &record.ehr)
            .await
            .map_err(|e| match e {
                // NOTE: ITS-REST EHR API `409_EHR` refuses a second EHR for one subject
                // id and namespace pair; the status token is our own.
                StorageError::SubjectInUse(subject, namespace) => {
                    ServiceError::Conflict(Refusal::new(
                        Clash::EhrForSubject,
                        format!(
                            "EHR {ehr_id} names subject {subject}@{namespace}, which another EHR \
                             in this repository already holds (one EHR per subject)"
                        ),
                    ))
                }
                other => ServiceError::Storage(other),
            })?;
        dump_repo::write::insert_audits(&mut tx, &record.audits, StoredAudit::Refuse).await?;
        dump_repo::write::insert_contributions(&mut tx, Some(ehr_id), &record.contributions)
            .await?;
        load_versions(&mut tx, &self.privacy, Some(ehr_id), record.versions).await?;

        // Once the version and contribution rows they reference exist: an
        // at-committal attestation is inside the version's signed canonical
        // form (RM common master06 §Digital Signature), so a restore without
        // them would break `verify_on_read` on the restored version.
        dump_repo::write::insert_attestations(&mut tx, &record.attestations).await?;
        for row in &record.notices {
            crate::storage::version_notice::record(
                &mut tx,
                row.vo_id,
                row.sys_version,
                &row.notices,
            )
            .await?;
        }

        // The EHR_STATUS content is the truth and the promoted `ehr` columns
        // only its cached projection, so they are re-derived from the loaded
        // current status — which is what makes a loaded EHR visible to the
        // subject lookup and bound by the one-EHR-per-subject rule (RM ehr
        // master04 §EHR Status / §EHR Active Status).
        self.resync_promoted_columns(&mut tx, ehr_id).await?;

        // EHR.folders membership rows, verbatim (rank fidelity — RM ehr §EHR
        // Class Directory_in_folders: folders.item(1) = directory).
        dump_repo::write::insert_folder_ranks(&mut tx, ehr_id, &record.folder_ranks).await?;

        dump_repo::write::insert_item_tags(&mut tx, Some(ehr_id), &record.item_tags).await?;

        // The archive is the ONLY path writing explicit historical commit
        // instants, so it checks what the regular write path holds by
        // construction: one CONTRIBUTION to a lineage per instant.
        if dump_repo::write::ambiguous_commit_instant(&mut tx, ehr_id).await? {
            return Err(ServiceError::content_invalid(crate::error::Violation::new(
                format!(
                    "archive for EHR {ehr_id} carries two versions of one lineage that two \
                     CONTRIBUTIONs committed at the same instant"
                ),
            )));
        }

        // Every loaded row went into the hot tier; the ones the record marks archived go to
        // the cold one, so a loaded EHR carries the tier and marker a locally archived one does.
        dump_repo::write::restore_archives(&mut tx, &record.archives).await?;
        version_repo::tier::mark_ehr(&mut tx, ehr_id).await?;
        crate::service::ehr::access_projection::project_current(&mut tx, ehr_id).await?;
        self.commit_act_recorded(tx, Vec::new()).await?;
        self.invalidate_ehr_access(ehr_id).await;
        Ok(())
    }
}

/// Fill each version's body across both storage tiers; a logically-deleted
/// version keeps a `null` body, since it stores no content.
///
/// # Errors
/// [`ServiceError::Storage`] when a body read fails.
async fn with_bodies(
    conn: &mut PgConnection,
    mut versions: Vec<VersionRecord>,
) -> Result<Vec<VersionRecord>, ServiceError> {
    for version in &mut versions {
        if version.lifecycle_state != DELETED_LIFECYCLE {
            version.body =
                version_repo::read::stored_body_all(conn, version.vo_id, version.sys_version)
                    .await?;
        }
    }
    Ok(versions)
}

/// Load a record's version rows and their re-decomposed node rows (through
/// the storage codec) — batched per relation: ONE `version` `unnest`
/// insert ([`crate::storage::version_repo::import::insert_versions_verbatim`])
/// and ONE `node` `unnest` insert
/// ([`crate::storage::node_write::write_nodes_batch`]), never a round trip per
/// version. Consumes the records so each body is decomposed by move, without
/// a per-version clone. A deleted version (null body) stores no node rows.
///
/// Every clinical body takes the data-minimisation pass first
/// ([`crate::privacy::PrivacyPolicy::enforce`]): a loaded record is
/// re-persisted verbatim, so refusing the load is the only way an identifier
/// in an archive stays out of the clinical side (#3237). The refusal covers the
/// whole record, which the caller reports and rolls back.
async fn load_versions(
    tx: &mut PgConnection,
    privacy: &crate::privacy::PrivacyPolicy,
    ehr_id: Option<EhrId>,
    versions: Vec<VersionRecord>,
) -> Result<(), ServiceError> {
    for v in &versions {
        let kind = Kind::from_type(&v.kind);
        let clinical = kind.is_some_and(|kind| !kind.is_demographic());
        if clinical && !v.body.is_null() {
            privacy.enforce(&v.kind, &v.body)?;
        }
        if kind == Some(Kind::Composition) && !v.body.is_null() {
            crate::versioning::episode::placed(&v.body)?;
        }
    }
    if ehr_id.is_some() {
        named_templates::keep_templates(tx, &versions).await?;
    }
    let rows: Vec<version_repo::import::VerbatimVersionRow<'_>> = versions
        .iter()
        .map(|v| version_repo::import::VerbatimVersionRow {
            vo_id: v.vo_id,
            kind: &v.kind,
            ehr_id,
            sys_version: v.sys_version,
            trunk_version: v.trunk_version,
            branch_number: v.branch_number,
            branch_version: v.branch_version,
            preceding_version_uid: v.preceding_version_uid.as_deref(),
            other_input_version_uids: v.other_input_version_uids.as_ref(),
            lifecycle_state: &v.lifecycle_state,
            lifecycle_state_text: v.lifecycle_state_text.as_deref(),
            lifecycle_state_stated: v.lifecycle_state_stated.as_ref(),
            contribution_id: v.contribution_id,
            commit_audit_id: v.commit_audit_id,
            template_id: named_templates::named_template(v),
            signature: v.signature.as_deref(),
            signature_client_supplied: v.signature_client_supplied,
            creating_system_id: &v.creating_system_id,
            wrapped_original: v.wrapped_original.as_ref(),
            body: (!v.body.is_null()).then_some(&v.body),
        })
        .collect();
    version_repo::import::insert_versions_verbatim(tx, &rows).await?;
    drop(rows);
    let mut objects: Vec<VoId> = versions.iter().map(|v| v.vo_id).collect();
    objects.sort_unstable();
    objects.dedup();
    let mut node_batches = Vec::with_capacity(versions.len());
    for v in versions {
        if v.body.is_null() {
            continue;
        }
        let version_uid = crate::storage::compact::version_uid(
            v.vo_id,
            &v.creating_system_id,
            v.trunk_version,
            v.branch_number,
            v.branch_version,
        );
        let root = crate::storage::compact::RootIdentity {
            version_uid: &version_uid,
            template_id: v.template_id.as_deref(),
        };
        node_batches.push(node_write::VersionNodes {
            vo_id: v.vo_id,
            sys_version: v.sys_version,
            ehr_id,
            version: crate::storage::render::decompose(&v.body, &root)?,
        });
    }
    node_write::write_nodes_batch(tx, &node_batches).await?;
    // The head row is a pure function of the version rows and the root nodes, so a
    // whole-record load recomputes it once per object, after both are written.
    version_repo::import::sync_heads(tx, &objects).await?;
    Ok(())
}

mod archived_access;
mod archived_episodes;
#[cfg(feature = "multimedia")]
mod blobs;
mod demographic_load;
mod export;
mod heads;
mod named_templates;
mod one_at_a_time;
mod references;
#[cfg(test)]
mod tests;
