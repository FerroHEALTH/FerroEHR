// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an import says of the references a `FOLDER` lost to it (#8603).
//!
//! An `IMPORTED_VERSION` holds the original unchanged (RM common
//! `master06-change_control_package.adoc` §Copying), so a reference of the
//! version before it that the source does not have is not in the latest version.
//! The version lands, since a refusal would tell that something hidden is there.
//! The answer counts the references the caller may read, and says of every
//! `FOLDER` that it does not tell of others, whether or not one went and whatever
//! the EHR's settings hold: either would tell of what is hidden. The access log
//! tells whenever one went. RM EHR Extract does not
//! speak of it: our own design.

use std::collections::BTreeSet;

use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::ehr::folder_refs::{named_in, references_gone};
use crate::storage::version_repo::folder::{CurrentFolder, current_folder};
use crate::system_log::access_context::{AccessDelay, access_delay};
use crate::system_log::event::{AuditEvent, EventActionCode};
use crate::versioning::Kind;
use crate::versioning::import::ImportContainer;
use crate::versioning::notice::ImportNotices;

/// The name the access log gives an import that left a `FOLDER` without a
/// reference it had.
const DROPPED: &str = "directory-references-dropped";

/// The `FOLDER`s an import brings a version of, as the store holds them before.
#[derive(Debug)]
pub(super) struct Folders {
    /// The objects they name that the caller does not read, by the settings from before
    /// the import, which can bring others.
    unread: BTreeSet<VoId>,
    /// The latest version of each one the store holds and has not deleted.
    former: Vec<CurrentFolder>,
}

/// Whether this server judges what the running request may read at all. It asks
/// nothing of the EHR, so the answer that rests on it tells nothing of one.
fn access_is_judged() -> bool {
    crate::access_eval::condition::current().is_some() || access_delay() != AccessDelay::Off
}

impl FerroEhrService {
    /// Judges `ehr_id` for the running import of `containers`, where it brings a
    /// `FOLDER`, before a connection is held.
    ///
    /// # Errors
    /// As [`Self::judged_by_object`].
    pub(super) async fn folders_judged(
        &self,
        ehr_id: EhrId,
        containers: &[ImportContainer],
    ) -> Result<(), ServiceError> {
        if containers.iter().any(|c| c.kind == Kind::Folder) {
            self.judged_by_object(ehr_id).await?;
        }
        Ok(())
    }

    /// Counts in `notices` the references the versions that landed on `tx` left
    /// out of `folders`, and adds the access-log records of it to `records`.
    ///
    /// # Errors
    /// The read of the trees or of the objects they name.
    pub(super) async fn tell_dropped(
        &self,
        tx: &mut PgConnection,
        ehr_id: EhrId,
        folders: Folders,
        notices: &mut ImportNotices,
        records: &mut Vec<AuditEvent>,
    ) -> Result<(), ServiceError> {
        for former in folders.former {
            // NOTE: RM common master06 §Logical Deletion: a deletion the source committed
            // takes the whole tree, and the version says so itself.
            let Some(now) = current_folder(&mut *tx, former.vo_id).await? else {
                continue;
            };
            // Equal bodies would tell that nothing was hidden, so the version is compared.
            if now.version_uid() == former.version_uid() {
                continue;
            }
            notices.references_not_judged += usize::from(access_is_judged());
            let gone = references_gone(&former.body, &now.body)?;
            if gone.is_empty() {
                continue;
            }
            if self.audit_enabled() {
                records.push(self.mark_record(
                    EventActionCode::Update,
                    ehr_id,
                    Some(former.vo_id),
                    DROPPED,
                ));
            }
            let seen = gone
                .iter()
                .filter(|vo_id| !folders.unread.contains(vo_id))
                .count();
            if seen > 0 {
                notices.references_dropped += seen;
                notices.former_folders.push(former.version_uid());
            }
        }
        Ok(())
    }

    /// Reads on `tx`, before the import lands, the `FOLDER`s of `containers` the
    /// store holds and which of the objects they name the caller reads, by the verdict
    /// on `ehr_id` that `judge_into` left on `tx`.
    /// An object the import brings itself is no secret to its caller.
    ///
    /// # Errors
    /// The read of a tree, and as [`Self::unread_of`].
    pub(super) async fn folders_before(
        &self,
        tx: &mut PgConnection,
        ehr_id: EhrId,
        containers: &[ImportContainer],
    ) -> Result<Folders, ServiceError> {
        let mut former = Vec::new();
        for container in containers.iter().filter(|c| c.kind == Kind::Folder) {
            former.extend(current_folder(&mut *tx, container.vo_id).await?);
        }
        let mut named = BTreeSet::new();
        if !former.is_empty() && self.judged_by_object(ehr_id).await? {
            for folder in &former {
                named.extend(named_in(&folder.body)?);
            }
        }
        if named.is_empty() {
            return Ok(Folders {
                unread: named,
                former,
            });
        }
        let asked: Vec<VoId> = named.into_iter().collect();
        let found = self.unread_of(tx, &asked).await?;
        let brought: BTreeSet<VoId> = containers.iter().map(|c| c.vo_id).collect();
        let unread = &found.hidden | &(&found.unknown - &brought);
        Ok(Folders { unread, former })
    }
}
