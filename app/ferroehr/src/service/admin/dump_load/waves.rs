// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The two waves of a load, the EHRs and then the parties, each leaving out what was
//! erased here unless the operator names it (#8695, GDPR Art. 17). No openEHR spec
//! governs the archive or a physical deletion: our own design.

use std::collections::BTreeSet;
use std::path::Path;

use uuid::Uuid;

use super::prepared_load::{Loaded, Standing, document_left_out, left_out};
use super::{
    ArchiveReader, DemographicCommons, DemographicRecord, EhrRecord, Manifest, OnProgress,
    unread_entry,
};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::admin::types::ExportFormat;
use crate::storage::erasure;
use crate::system_log::event::EventActionCode;

/// What both waves read of the load under way.
pub(super) struct Wave<'a> {
    pub(super) dir: &'a Path,
    pub(super) manifest: &'a Manifest,
    pub(super) format: ExportFormat,
    /// The parties of the archive.
    pub(super) parties: &'a BTreeSet<Uuid>,
    /// The erased records the operator names.
    pub(super) bring_back: &'a BTreeSet<Uuid>,
    pub(super) on_progress: OnProgress<'a>,
}

impl FerroEhrService {
    /// Loads the EHRs of the archive and adds to `done` what became of each; the ids
    /// of those that are stored now.
    ///
    /// # Errors
    /// Those of [`FerroEhrService::run_load`].
    pub(super) async fn load_ehrs_of(
        &self,
        archive: &mut ArchiveReader,
        wave: &Wave<'_>,
        done: &mut Loaded,
    ) -> Result<Vec<EhrId>, ServiceError> {
        let mut loaded = Vec::new();
        for segment in &wave.manifest.ehr_segments {
            let bytes = archive.read(segment)?;
            let records: Vec<EhrRecord> =
                serde_json::from_slice(&bytes).map_err(|e| unread_entry(wave.dir, segment, e))?;
            for record in records {
                let ehr_id = record.ehr.id;
                let unmarked = record.marks.is_none();
                let known = erasure::existence(&mut *acquire(&self.pool).await?, &[ehr_id]).await?;
                let standing = known.first().map_or(Standing::Unknown, |(_, held, at, _)| {
                    Standing::from((*held, *at))
                });
                let named = wave.bring_back.contains(&ehr_id.0);
                if let (Standing::Erased(at), false) = (standing, named) {
                    done.erased.push(left_out("EHR", ehr_id.0, at));
                } else {
                    if matches!(standing, Standing::Erased(_)) {
                        done.brought_back.insert(ehr_id.0);
                    }
                    let erased = self.erased_documents_of(&record.versions).await?;
                    let record = (record, standing, &erased);
                    let report = self
                        .load_ehr_record(
                            (&mut *archive, wave.dir, &wave.manifest.blobs),
                            record,
                            wave.format,
                            wave.parties,
                        )
                        .await?;
                    if report.as_ref().is_none_or(|report| report.dump_status) {
                        self.emit_extract_audit(ehr_id, EventActionCode::Create, None)
                            .await?;
                        loaded.push(ehr_id);
                        let left = erased.iter().map(|(id, at)| document_left_out(*id, *at));
                        done.erased.extend(left);
                        done.marks_unknown += u64::from(unmarked);
                    }
                    done.reports.extend(report);
                }
                done.progress.ehrs += 1;
                (wave.on_progress)(done.progress);
            }
        }
        Ok(loaded)
    }

    /// Loads the demographic wave of the archive, absent in one written before there
    /// was one, and adds to `done` what became of each record: the CONTRIBUTIONs and
    /// audits its records share first, then each ehr-less container.
    ///
    /// # Errors
    /// Those of [`FerroEhrService::run_load`].
    pub(super) async fn load_parties_of(
        &self,
        archive: &mut ArchiveReader,
        wave: &Wave<'_>,
        done: &mut Loaded,
    ) -> Result<(), ServiceError> {
        let (dir, segments) = (wave.dir, &wave.manifest.demographic_segments);
        let mut commons = None;
        if let Some(entry) = &wave.manifest.demographic_commons {
            let bytes = archive.read(entry)?;
            let rows: DemographicCommons =
                serde_json::from_slice(&bytes).map_err(|e| unread_entry(dir, entry, e))?;
            self.load_demographic_commons(&rows).await?;
            commons = Some(rows);
        }
        let ehrs_left_out = done.erased.len();
        // The care relationships the wave lands are judged against the policy
        // confirmed here, before any of its connections is taken (#6123).
        self.confirm_policy(false, !segments.is_empty()).await?;
        for segment in segments {
            let bytes = archive.read(segment)?;
            let records: Vec<DemographicRecord> =
                serde_json::from_slice(&bytes).map_err(|e| unread_entry(dir, segment, e))?;
            for record in records {
                let id = record.vo_id.0;
                let known = {
                    let mut conn = acquire(&self.demographic_pool).await?;
                    erasure::party_existence(&mut conn, record.vo_id).await?
                };
                let standing = Standing::from(known);
                let named = wave.bring_back.contains(&id);
                if let (Standing::Erased(at), false) = (standing, named) {
                    done.erased.push(left_out(&record.kind, id, at));
                } else {
                    if matches!(standing, Standing::Erased(_)) {
                        done.brought_back.insert(id);
                    }
                    let record = (record, standing);
                    let report = self
                        .load_demographic_record(
                            (&mut *archive, dir, &wave.manifest.blobs),
                            record,
                            wave.format,
                            wave.parties,
                        )
                        .await?;
                    done.reports.extend(report);
                }
                done.progress.parties += 1;
                (wave.on_progress)(done.progress);
            }
        }
        // NOTE: our own design (#7192), an archive written before holds memberships in their
        // member's version, so the load stores them as relationships of their own.
        if !segments.is_empty() {
            self.store_loaded_memberships_apart().await?;
        }
        // What the archive holds for all its records in common is not kept of one left out.
        if let Some(commons) = commons.filter(|_| done.erased.len() > ehrs_left_out) {
            self.drop_unused_commons(&commons).await?;
        }
        Ok(())
    }
}
