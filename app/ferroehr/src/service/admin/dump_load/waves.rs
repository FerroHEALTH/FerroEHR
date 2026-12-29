// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The two waves of a load, the EHRs and then the parties, each leaving out what was
//! erased here unless the operator names it (#8695, GDPR Art. 17). No openEHR spec
//! governs the archive or a physical deletion: our own design.

use std::collections::BTreeSet;
use std::path::Path;

use uuid::Uuid;

use super::prepared_load::{BROUGHT_BACK, Loaded, left_out};
use super::{
    ArchiveReader, DemographicCommons, DemographicRecord, EhrRecord, Manifest, OnProgress,
    archive_refusal,
};
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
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
        for segment in &wave.manifest.segments {
            let bytes = archive.read(segment)?;
            let records: Vec<EhrRecord> = serde_json::from_slice(&bytes)
                .map_err(|e| archive_refusal(wave.dir, segment, e))?;
            let ids: Vec<EhrId> = records.iter().map(|record| record.ehr.id).collect();
            let erased_here = erasure::erased_ehrs(&self.pool, &ids).await?;
            for record in records {
                let ehr_id = record.ehr.id;
                let erased_at = erased_here.get(&ehr_id.0);
                if let Some(at) = erased_at.filter(|_| !wave.bring_back.contains(&ehr_id.0)) {
                    done.erased.push(left_out("EHR", ehr_id.0, *at));
                } else {
                    done.brought_back.extend(erased_at.map(|_| ehr_id.0));
                    let report = self
                        .load_ehr_record(archive, record, wave.format, wave.parties)
                        .await?;
                    if report.as_ref().is_none_or(|report| report.dump_status) {
                        self.emit_extract_audit(ehr_id, EventActionCode::Create, None)
                            .await?;
                        if erased_at.is_some() {
                            let action = EventActionCode::Create;
                            self.emit_mark_access(action, ehr_id, None, BROUGHT_BACK)
                                .await?;
                        }
                        loaded.push(ehr_id);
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
                serde_json::from_slice(&bytes).map_err(|e| archive_refusal(dir, entry, e))?;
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
                serde_json::from_slice(&bytes).map_err(|e| archive_refusal(dir, segment, e))?;
            let ids: Vec<VoId> = records.iter().map(|record| record.vo_id).collect();
            let erased_here = erasure::erased_parties(&self.demographic_pool, &ids).await?;
            for record in records {
                let id = record.vo_id.0;
                let erased_at = erased_here.get(&id);
                if let Some(at) = erased_at.filter(|_| !wave.bring_back.contains(&id)) {
                    done.erased.push(left_out(&record.kind, id, *at));
                } else {
                    done.brought_back.extend(erased_at.map(|_| id));
                    let record = (record, erased_at.is_some());
                    let report = self
                        .load_demographic_record(archive, record, wave.format, wave.parties)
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
