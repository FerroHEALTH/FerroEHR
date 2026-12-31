// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The run of a dump: one EHR and one demographic container in memory at a
//! time, each written to its segment before the next is read (#8162).
//!
//! The memory a dump takes is that of its largest record and one segment.
//!
//! What still grows with the repository is the manifest: the names of its
//! segments and of its blobs. No openEHR spec governs the archive: our own
//! design.

use std::collections::BTreeSet;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::marks::{Dumped, Marked, NEWEST, WITH_MARKS};
use super::{
    ArchiveProgress, ArchiveWriter, DEMOGRAPHIC_COMMONS_ENTRY, EhrRecord, Manifest, OnProgress,
    PreparedExport, file_not_writable, one_at_a_time, with_bodies,
};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::admin::types::ExportFormat;
use crate::storage::dump_repo::{self, Scope};
use crate::system_log::event::EventActionCode;

/// How many ids or shared rows one read of the export takes.
const PAGE: i64 = 500;

/// Records gathered into segment entries of at most `limit` bytes of records
/// each; a record that alone exceeds it has a segment of its own.
pub(super) struct Segments {
    stem: &'static str,
    limit: usize,
    /// The open segment, a JSON array without its closing bracket.
    open: Vec<u8>,
    /// The bytes of the records in it.
    held: usize,
    names: Vec<String>,
}

impl Segments {
    /// No segment yet; the entries are named `<stem>-NNNN.json`.
    pub(super) const fn new(stem: &'static str, limit: usize) -> Self {
        Self {
            stem,
            limit,
            open: Vec::new(),
            held: 0,
            names: Vec::new(),
        }
    }

    /// Adds the serialized `record`, handing a segment it no longer fits in to
    /// `write` first.
    ///
    /// # Errors
    /// What `write` answers.
    pub(super) fn push<E>(
        &mut self,
        record: &[u8],
        write: &mut impl FnMut(&str, &[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        if self.held > 0 && self.held + record.len() > self.limit {
            self.close(write)?;
        }
        self.open.push(if self.held == 0 { b'[' } else { b',' });
        self.open.extend_from_slice(record);
        self.held += record.len();
        Ok(())
    }

    /// Hands the open segment to `write`, when it holds a record.
    fn close<E>(&mut self, write: &mut impl FnMut(&str, &[u8]) -> Result<(), E>) -> Result<(), E> {
        if self.held == 0 {
            return Ok(());
        }
        self.open.push(b']');
        let name = format!("{}-{:04}.json", self.stem, self.names.len());
        write(&name, &self.open)?;
        self.names.push(name);
        self.open.clear();
        self.held = 0;
        Ok(())
    }

    /// Closes the last segment and returns the names of all, in order.
    ///
    /// # Errors
    /// What `write` answers.
    pub(super) fn finish<E>(
        mut self,
        write: &mut impl FnMut(&str, &[u8]) -> Result<(), E>,
    ) -> Result<Vec<String>, E> {
        self.close(write)?;
        Ok(self.names)
    }
}

/// The entry of rows that are read a page at a time, filled in a file beside
/// the archive and moved into it when complete, since the 7z container takes
/// an entry whole.
struct Spool {
    path: PathBuf,
    file: BufWriter<std::fs::File>,
}

impl Spool {
    /// An empty spool for the entry `name` under `dir`.
    fn create(dir: &Path, name: &str) -> Result<Self, ServiceError> {
        let path = dir.join(format!("{name}.partial"));
        let file = std::fs::File::create(&path).map_err(|e| file_not_writable(&path, &e))?;
        Ok(Self {
            path,
            file: BufWriter::new(file),
        })
    }

    /// Appends `text` as it is.
    fn text(&mut self, text: &str) -> Result<(), ServiceError> {
        self.file
            .write_all(text.as_bytes())
            .map_err(|e| file_not_writable(&self.path, &e))
    }

    /// Appends the elements `rows` to the JSON array that is open, of which
    /// `first` says that it holds none yet.
    fn elements<T: Serialize>(&mut self, rows: &[T], first: &mut bool) -> Result<(), ServiceError> {
        for row in rows {
            if !std::mem::take(first) {
                self.text(",")?;
            }
            let bytes = serde_json::to_vec(row).map_err(ServiceError::from)?;
            self.file
                .write_all(&bytes)
                .map_err(|e| file_not_writable(&self.path, &e))?;
        }
        Ok(())
    }

    /// Moves the complete entry into `archive` as `name`.
    fn finish(mut self, archive: &mut ArchiveWriter, name: &str) -> Result<(), ServiceError> {
        self.file
            .flush()
            .map_err(|e| file_not_writable(&self.path, &e))?;
        drop(self.file);
        archive.take_file(name, &self.path)
    }
}

impl FerroEhrService {
    /// Runs the export `prepared` opened, telling `on_progress` after each EHR
    /// and each demographic container, and gives the archive its name last.
    ///
    /// An EHR's access record is written once the EHR is read, before the next
    /// one is, so a run that stops has a record of every EHR it took.
    ///
    /// # Errors
    /// - `file_not_writable` — a segment entry, a version-payload entry, a blob
    ///   entry, or the manifest cannot be written.
    /// - `exception` — a database/codec fault while collecting records or
    ///   serializing a version payload, or a blob-store fault while exporting
    ///   referenced multimedia.
    /// - `service_overloaded` — the export record of an EHR could not be written.
    pub async fn run_export(
        &self,
        prepared: PreparedExport,
        on_progress: OnProgress<'_>,
    ) -> Result<Dumped, ServiceError> {
        let PreparedExport {
            dir,
            held,
            mut archive,
            format,
            segment_split_size_kb,
        } = prepared;
        let limit = usize::try_from(segment_split_size_kb)
            .unwrap_or(0)
            .saturating_mul(1024);
        let read_from = Some(dump_repo::read::clock(&self.pool).await?);
        let mut done = ArchiveProgress {
            ehrs_total: Some(dump_repo::read::ehr_count(&self.pool).await?),
            ..ArchiveProgress::default()
        };
        on_progress(done);
        let mut blobs = BTreeSet::new();
        let mut marked = Marked::default();

        let mut segments = Segments::new("segment", limit);
        let mut after = None;
        loop {
            let page = dump_repo::read::ehr_ids_after(&self.pool, after, PAGE).await?;
            let Some(last) = page.last() else {
                break;
            };
            after = Some(*last);
            for ehr_id in page {
                let Some(mut record) = self.collect_one_ehr(ehr_id).await? else {
                    continue;
                };
                self.export_blobs_of(&mut archive, &self.pool, &record.versions, &mut blobs)
                    .await?;
                if format == ExportFormat::OpenehrCanonicalXml {
                    record.externalize(&mut archive)?;
                }
                if let Some(rows) = &record.marks {
                    marked.count(rows, jiff::Timestamp::now());
                }
                let bytes = serde_json::to_vec(&record).map_err(ServiceError::from)?;
                segments.push(&bytes, &mut |name, segment| archive.write(name, segment))?;
                self.emit_extract_audit(ehr_id, EventActionCode::Read, None)
                    .await?;
                done.ehrs += 1;
                on_progress(done);
            }
        }
        let segments = segments.finish(&mut |name, segment| archive.write(name, segment))?;

        // The demographic wave: ehr-less party and relationship containers, so a
        // whole-repository archive really is the whole repository.
        let mut demographic = Segments::new("demographic", limit);
        let mut after = None;
        loop {
            let pool = &self.demographic_pool;
            let page = dump_repo::read::demographic_containers_after(pool, after, PAGE).await?;
            let Some((last, _)) = page.last() else {
                break;
            };
            after = Some(*last);
            for (vo_id, kind) in page {
                let mut record = self.collect_one_demographic(vo_id, kind).await?;
                self.export_blobs_of(&mut archive, pool, &record.versions, &mut blobs)
                    .await?;
                if format == ExportFormat::OpenehrCanonicalXml {
                    record.externalize(&mut archive)?;
                }
                let bytes = serde_json::to_vec(&record).map_err(ServiceError::from)?;
                demographic.push(&bytes, &mut |name, segment| archive.write(name, segment))?;
                done.parties += 1;
                on_progress(done);
            }
        }
        let demographic = demographic.finish(&mut |name, segment| archive.write(name, segment))?;
        // The wave's entries exist only when the repository holds ehr-less
        // content, which keeps an archive without any as a pre-wave loader reads it.
        // The shared entry is read last, so it holds the contribution of every
        // version the containers before it hold.
        let commons = if demographic.is_empty() {
            None
        } else {
            self.export_demographic_commons(&mut archive, &dir).await?;
            Some(DEMOGRAPHIC_COMMONS_ENTRY.to_owned())
        };

        let manifest = Manifest {
            format: format.as_str().to_owned(),
            archive_version: if blobs.is_empty() { WITH_MARKS } else { NEWEST },
            read_from,
            read_until: Some(dump_repo::read::clock(&self.pool).await?),
            segment_split_size_kb,
            ehr_count: usize::try_from(done.ehrs).unwrap_or(usize::MAX),
            ehr_segments: segments,
            blobs: blobs.into_iter().collect(),
            demographic_commons: commons,
            demographic_segments: demographic,
        };
        let manifest = serde_json::to_vec_pretty(&manifest).map_err(ServiceError::from)?;
        archive.finish(&manifest)?;
        one_at_a_time::leave_location(&dir, held);
        Ok(Dumped {
            progress: done,
            marked,
            erased_before: crate::storage::dump_repo::marks::erased_and_here(&self.pool).await?,
        })
    }

    /// Writes the wave's shared entry, the ehr-less contributions and their
    /// commit audits ([`super::DemographicCommons`]), reading a page at a time.
    ///
    /// # Errors
    /// The reads' and the archive's.
    async fn export_demographic_commons(
        &self,
        archive: &mut ArchiveWriter,
        dir: &Path,
    ) -> Result<(), ServiceError> {
        let pool = &self.demographic_pool;
        let mut spool = Spool::create(dir, DEMOGRAPHIC_COMMONS_ENTRY)?;
        spool.text("{\"audits\":[")?;
        let (mut after, mut first) = (None, true);
        loop {
            let page =
                dump_repo::read::demographic_contribution_audits_after(pool, after, PAGE).await?;
            let Some(last) = page.last() else {
                break;
            };
            after = Some(last.id);
            spool.elements(&page, &mut first)?;
        }
        spool.text("],\"contributions\":[")?;
        let (mut after, mut first) = (None, true);
        loop {
            let page = dump_repo::read::demographic_contributions_after(pool, after, PAGE).await?;
            let Some(last) = page.last() else {
                break;
            };
            after = Some(last.id);
            spool.elements(&page, &mut first)?;
        }
        spool.text("]}")?;
        spool.finish(archive, DEMOGRAPHIC_COMMONS_ENTRY)
    }

    /// Reads one EHR's `ehr`, audit, contribution, version, tag and archive
    /// content, or `None` for an EHR deleted since its id was read.
    ///
    /// The per-version canonical body is reassembled through the storage codec
    /// (`version_repo::read::stored_body_all`, the codec's lossless inverse).
    ///
    /// Every part is read at one snapshot, so each version comes with its
    /// contribution and its audit whatever is committed meanwhile.
    ///
    /// # Errors
    /// The storage errors of the reads.
    async fn collect_one_ehr(&self, ehr_id: EhrId) -> Result<Option<EhrRecord>, ServiceError> {
        let scope = Scope::Ehr(ehr_id);
        let mut held = acquire(&self.pool).await?;
        let mut tx = dump_repo::read::snapshot(&mut held).await?;
        let Some(ehr) = dump_repo::read::ehr_row(&mut tx, ehr_id).await? else {
            return Ok(None);
        };
        let versions = dump_repo::read::versions(&mut tx, scope).await?;
        let record = EhrRecord {
            ehr,
            audits: dump_repo::read::audits(&mut tx, scope).await?,
            contributions: dump_repo::read::contributions(&mut tx, ehr_id).await?,
            versions: with_bodies(&mut tx, versions).await?,
            folder_ranks: dump_repo::read::folder_ranks(&mut tx, ehr_id).await?,
            item_tags: dump_repo::read::item_tags(&mut tx, scope).await?,
            archives: dump_repo::read::archives(&mut tx, scope).await?,
            attestations: dump_repo::read::attestations(&mut tx, scope).await?,
            notices: dump_repo::read::notices(&mut tx, ehr_id).await?,
            marks: Some(dump_repo::marks::read(&mut tx, ehr_id).await?),
        };
        // NOTE: our own design (#5762), a read-only snapshot that writes nothing.
        tx.commit().await?;
        Ok(Some(record))
    }
}

#[cfg(not(feature = "multimedia"))]
impl FerroEhrService {
    /// Externalization is compiled out of this build, so no version references
    /// a blob and the archive carries none.
    #[expect(
        clippy::unused_self,
        reason = "the twin of the method the build with a multimedia store has"
    )]
    fn export_blobs_of(
        &self,
        _archive: &mut ArchiveWriter,
        _pool: &sqlx::PgPool,
        _versions: &[dump_repo::VersionRecord],
        _written: &mut BTreeSet<String>,
    ) -> std::future::Ready<Result<(), ServiceError>> {
        std::future::ready(Ok(()))
    }
}
