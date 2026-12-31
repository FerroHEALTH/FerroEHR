// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operator's acts on a whole repository, each run to its end in one call
//! for the suites that look at what it left.
//!
//! Helper module, not a test module (`.claude/rules/testing.md` §Where tests
//! live).

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::dump_load::prepared_load::Loaded;
use ferroehr::service::admin::integrity::{StorageParityEvent, StorageParityMismatch};
use ferroehr::service::admin::types::{DumpLoadFailReport, ExportSpec};
use ferroehr::storage::integrity::StorageParityScope;

/// What a finished sweep read and found.
#[derive(Debug, Default)]
pub(crate) struct Swept {
    pub(crate) versions_checked: u64,
    pub(crate) versions_with_body: u64,
    pub(crate) versions_without_body: u64,
    pub(crate) mismatch_count: u64,
    pub(crate) mismatches: Vec<StorageParityMismatch>,
}

impl Swept {
    /// Whether the two copies of every version agree.
    pub(crate) fn is_clean(&self) -> bool {
        self.mismatch_count == 0
    }
}

/// The acts, on the service.
pub(crate) trait WholeRepository {
    /// Dumps the repository to the location. A dump leaves no EHR out, so its
    /// list of failures is empty.
    async fn export_ehrs(
        &self,
        location: String,
        spec: ExportSpec,
    ) -> Result<Vec<DumpLoadFailReport>, ServiceError>;

    /// Loads the archive at the location; the entities it reports.
    async fn load_ehrs(&self, location: String) -> Result<Vec<DumpLoadFailReport>, ServiceError>;

    /// Loads the archive at the location with the erased records `bring_back` names.
    async fn load_bringing_back(
        &self,
        location: &str,
        bring_back: &[uuid::Uuid],
    ) -> Result<Loaded, ServiceError>;

    /// Loads the archive at the location though it does not say which marks its EHRs carry.
    async fn load_marks_unknown(&self, location: &str) -> Result<Loaded, ServiceError>;

    /// Compares the two copies of every version in the scope.
    async fn verify_storage_parity(&self, scope: StorageParityScope)
    -> Result<Swept, ServiceError>;
}

impl WholeRepository for FerroEhrService {
    async fn export_ehrs(
        &self,
        location: String,
        spec: ExportSpec,
    ) -> Result<Vec<DumpLoadFailReport>, ServiceError> {
        let prepared = Self::prepare_export(&location, &spec)?;
        self.run_export(prepared, &|_| {}).await?;
        Ok(Vec::new())
    }

    async fn load_ehrs(&self, location: String) -> Result<Vec<DumpLoadFailReport>, ServiceError> {
        Ok(self.load_bringing_back(&location, &[]).await?.reports)
    }

    async fn load_bringing_back(
        &self,
        location: &str,
        bring_back: &[uuid::Uuid],
    ) -> Result<Loaded, ServiceError> {
        let prepared = Self::prepare_load(location)?.bringing_back(bring_back.iter().copied());
        self.run_load(prepared, &|_| {}).await
    }

    async fn load_marks_unknown(&self, location: &str) -> Result<Loaded, ServiceError> {
        let prepared = Self::prepare_load(location)?.with_marks_unknown(true);
        self.run_load(prepared, &|_| {}).await
    }

    async fn verify_storage_parity(
        &self,
        scope: StorageParityScope,
    ) -> Result<Swept, ServiceError> {
        let mut sweep = self.storage_parity_sweep(scope);
        let mut swept = Swept::default();
        while let Some(events) = sweep.next_batch().await? {
            for event in events {
                match event {
                    StorageParityEvent::Mismatch(mismatch) => swept.mismatches.push(mismatch),
                    StorageParityEvent::Progress { .. } => {}
                    StorageParityEvent::Summary { counts } => {
                        swept.versions_checked = counts.versions_checked;
                        swept.versions_with_body = counts.versions_with_body;
                        swept.versions_without_body = counts.versions_without_body;
                        swept.mismatch_count = counts.mismatch_count;
                    }
                }
            }
        }
        Ok(swept)
    }
}
