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

use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::ehr::folder_refs::references_gone;
use crate::storage::access_facts::unread_objects;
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
    /// Whether the caller's access to the EHR is decided per object.
    by_object: bool,
    /// The latest version of each one the store holds and has not deleted.
    former: Vec<CurrentFolder>,
}

/// Whether this server judges what the running request may read at all. It asks
/// nothing of the EHR, so the answer that rests on it tells nothing of one.
fn access_is_judged() -> bool {
    crate::access_eval::condition::current().is_some() || access_delay() != AccessDelay::Off
}

impl FerroEhrService {
    /// Whether the running import of `containers` into `ehr_id` is judged per
    /// object where it brings a `FOLDER`; asked before a connection is held.
    ///
    /// # Errors
    /// As [`Self::judged_by_object`].
    pub(super) async fn folders_judged(
        &self,
        ehr_id: EhrId,
        containers: &[ImportContainer],
    ) -> Result<bool, ServiceError> {
        Ok(containers.iter().any(|c| c.kind == Kind::Folder)
            && self.judged_by_object(ehr_id).await?)
    }

    /// Counts in `notices` the references the versions that landed on `tx` left
    /// out of `folders`, and answers the access-log records of it.
    ///
    /// # Errors
    /// The read of the trees or of the objects they name.
    pub(super) async fn tell_dropped(
        &self,
        tx: &mut PgConnection,
        ehr_id: EhrId,
        folders: Folders,
        notices: &mut ImportNotices,
    ) -> Result<Vec<AuditEvent>, ServiceError> {
        let mut records = Vec::new();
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
            let seen = if folders.by_object {
                let unread = unread_objects(&mut *tx, &gone).await?;
                gone.iter()
                    .filter(|vo_id| {
                        !unread.hidden.contains(vo_id) && !unread.unknown.contains(vo_id)
                    })
                    .count()
            } else {
                gone.len()
            };
            if seen > 0 {
                notices.references_dropped += seen;
                notices.former_folders.push(former.version_uid());
            }
        }
        Ok(records)
    }
}

impl Folders {
    /// Reads on `tx`, before the import lands, the `FOLDER`s of `containers` the
    /// store holds.
    ///
    /// # Errors
    /// The read of a tree.
    pub(super) async fn read(
        tx: &mut PgConnection,
        containers: &[ImportContainer],
        by_object: bool,
    ) -> Result<Self, ServiceError> {
        let mut former = Vec::new();
        for container in containers.iter().filter(|c| c.kind == Kind::Folder) {
            former.extend(current_folder(&mut *tx, container.vo_id).await?);
        }
        Ok(Self { by_object, former })
    }
}
