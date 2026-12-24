// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's directory.
//!
//! `GET /patients/{ehr_id}/directory` draws the folder tree with one folder's
//! references and the directory's versions, `GET .../directory/edit` the
//! editor, `PUT .../directory` saves an edit and `POST .../directory/restore`
//! writes an older version back as a new one.
//!
//! The path holds the EHR id the CDR minted, and the query a folder's
//! position and a version id. No folder or composition name reaches an
//! address or a log line.

use axum::Extension;
use axum::extract::{Path, Query};
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_rm::v1_2::common::directory::folder::Folder;
use openehr_term::codes::AuditChangeType;
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::composition::VersionUid;
use crate::cdr::lifecycle::{DIRECTORY_VERSION_STATE, Stored, chosen_or_kept};
use crate::cdr::status::{MODIFICATION, audit_details};
use crate::cdr::{Cdr, CdrError, Credential, Failure};
use crate::http::handlers::composition::version_uid;
use crate::http::handlers::lost_answer::{Attempt, InState, Writer, committer};
use crate::http::handlers::record::header;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::composition::revisions;
use crate::views::directory::{Directory, EditError, EditedFolder, edited};
use crate::views::lifecycle::States;
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/directory", show);
    route.put("/patients/{ehr_id}/directory", update);
    route.get("/patients/{ehr_id}/directory/edit", edit);
    route.post("/patients/{ehr_id}/directory/restore", restore);
}

/// The folder and the version the page draws.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DirectoryQuery {
    /// The folder's position in the tree, the root when absent.
    folder: Option<String>,
    /// An older version, the current one when absent.
    version: Option<String>,
}

/// The view of `folder`, its references named by the record's compositions,
/// and how the read of those failed, when it did.
async fn drawn(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    folder: Result<Option<Folder>, CdrError>,
) -> (Part<Option<Directory>>, Option<Failure>) {
    let mut unnamed = None;
    let compositions = match &folder {
        Ok(Some(_)) => match cdr.referred_compositions(credential, ehr_id).await {
            Ok(compositions) => compositions,
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = "referred compositions", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                unnamed = Some(failure);
                std::collections::BTreeMap::new()
            }
        },
        _ => std::collections::BTreeMap::new(),
    };
    let directory = Part::of("directory", folder, |folder| {
        folder.map(|root| Directory::of(&root, &compositions))
    });
    (directory, unnamed)
}

/// `GET /patients/{ehr_id}/directory`: the folder tree of the version the
/// query names, the folder it selects and the directory's versions, newest
/// first; a `None` directory for a record without one.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id` and for a version id
/// of another form.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Query(query): Query<DirectoryQuery>,
) -> laravel::Result<Page> {
    let older = query.version.as_deref().map(version_uid).transpose()?;
    let (head, folder, history) = futures::join!(
        cdr.record(&credential, ehr_id),
        async {
            match &older {
                Some(uid) => cdr
                    .directory_version(&credential, ehr_id, uid)
                    .await
                    .map(Some),
                None => cdr.directory(&credential, ehr_id).await,
            }
        },
        cdr.directory_history(&credential, ehr_id),
    );
    let record = header(head)?;
    let (directory, unnamed) = drawn(&cdr, &credential, ehr_id, folder).await;
    Ok(inertia::render(
        "Record/Directory",
        props! {
            ehrId => ehr_id,
            record => record,
            directory => directory,
            unnamed => unnamed,
            folder => query.folder.unwrap_or_default(),
            older => older.is_some(),
            revisions => Part::of("directory history", history, |history| {
                history.as_ref().map_or_default(revisions)
            }),
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// `GET /patients/{ehr_id}/directory/edit`: the editor over the current
/// version of the directory.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn edit(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Page> {
    let (head, folder, state) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.directory(&credential, ehr_id),
        cdr.directory_state(&credential, ehr_id),
    );
    let record = header(head)?;
    let directory = Part::of("directory", folder, |folder| {
        folder.map(|root| Directory::of(&root, &std::collections::BTreeMap::new()))
    });
    Ok(inertia::render(
        "Record/DirectoryEdit",
        props! {
            ehrId => ehr_id,
            record => record,
            directory => directory,
            states => Part::of("directory version", state, |found| {
                States::from(found.map(|(_, state)| state))
            }),
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// An edit of the directory as the editor posts it.
#[laravel::input]
#[validate(anyone)]
pub struct DirectoryInput {
    /// The version the editor opened, the one the save replaces.
    #[validate(required.message("version"))]
    version: String,
    /// The folders below the root, in document order. They are always posted,
    /// since an edit without one removes them all.
    folders: Vec<EditedFolder>,
    /// The lifecycle state of the new version, a code of the openEHR
    /// "version lifecycle state" group; empty keeps the one it has.
    lifecycle: Option<String>,
    /// Why the directory changes, the version's audit description.
    // NOTE: ITS-REST 1.1.0 overview, "openehr-audit-details": the reason travels as a quoted
    // header value, which ends at a double quote and carries visible ASCII as text.
    #[validate(
        required.message("reason"),
        max_length(500).message("reasonLength"),
        regex(r"\A[ !#-~]*\z").message("reasonText")
    )]
    reason: String,
}

impl std::fmt::Debug for DirectoryInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectoryInput")
            .field("version", &self.version)
            .field("folders", &self.folders.len())
            .finish_non_exhaustive()
    }
}

/// `PUT /patients/{ehr_id}/directory`: saves the edit as the version after
/// the one the editor opened.
///
/// # Errors
/// Fails validation with `folders` for a folder without a name or an edit
/// that does not fit its version, with `version` when a newer version was
/// saved meanwhile, with `lifecycle` for a state the new version cannot
/// have, and with `cdr` for any other refusal or failure of the CDR.
pub async fn update(
    cdr: Inject<Cdr>,
    (Signed(credential), Extension(held), provider): Writer,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<DirectoryInput>,
) -> laravel::Result<Redirect> {
    let reason = input.reason.trim();
    let Ok(audit) = audit_details(MODIFICATION, reason) else {
        invalid!(reason => "reasonText");
    };
    let opened = version_uid(&input.version)?;
    let root = match cdr.directory_version(&credential, ehr_id, &opened).await {
        Ok(root) => root,
        Err(error) => return refused(&error),
    };
    let directory = match edited(root, &input.folders) {
        Ok(directory) => directory,
        Err(EditError::Unnamed) => invalid!(folders => "unnamed"),
        Err(EditError::Unfit) => invalid!(folders => "unfit"),
    };
    let attempt = Attempt {
        by: committer(&held, &provider),
        replaces: &input.version,
        change: AuditChangeType::Modification,
        reason: Some(reason),
    };
    let how = Commit {
        chosen: input.lifecycle.as_deref(),
        audit: &audit,
        notice: "directorySaved",
    };
    commit((&cdr, &credential, ehr_id), &attempt, &directory, how).await
}

/// The version to restore and the current one it replaces.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct RestoreInput {
    /// The current version, the one the restore replaces.
    #[validate(required.message("version"))]
    version: String,
    /// The older version to write back.
    #[validate(required.message("restore"))]
    restore: String,
}

/// `POST /patients/{ehr_id}/directory/restore`: writes an older version of
/// the directory back as a new one.
///
/// # Errors
/// Fails validation with `version` when a newer version was saved meanwhile,
/// with `lifecycle` for a directory whose state no new version keeps, and with
/// `cdr` for any other refusal or failure of the CDR.
pub async fn restore(
    cdr: Inject<Cdr>,
    (Signed(credential), Extension(held), provider): Writer,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<RestoreInput>,
) -> laravel::Result<Redirect> {
    let older = version_uid(&input.restore)?;
    let mut directory = match cdr.directory_version(&credential, ehr_id, &older).await {
        Ok(directory) => directory,
        Err(error) => return refused(&error),
    };
    // NOTE: RM 1.2.0 common, FOLDER.uid: the root's uid is that of the version that holds it, so
    // the new version takes none from the one it copies.
    directory.uid = None;
    let reason = older.number().map_or_else(
        || String::from("An older version restored"),
        |number| format!("Version {number} restored"),
    );
    let Ok(audit) = audit_details(MODIFICATION, &reason) else {
        invalid!(restore => "restore");
    };
    let attempt = Attempt {
        by: committer(&held, &provider),
        replaces: &input.version,
        change: AuditChangeType::Modification,
        reason: Some(&reason),
    };
    let how = Commit {
        chosen: None,
        audit: &audit,
        notice: "directoryRestored",
    };
    commit((&cdr, &credential, ehr_id), &attempt, &directory, how).await
}

/// How a version of the directory is committed.
#[derive(Clone, Copy)]
struct Commit<'a> {
    /// The code of the lifecycle state chosen, `None` for the one it has.
    chosen: Option<&'a str>,
    /// Its `openehr-audit-details`.
    audit: &'a str,
    /// What the shell says once after it.
    notice: &'static str,
}

/// Commits `directory` over the version `attempt` replaces as `how` says and
/// goes back to the page.
async fn commit(
    (cdr, credential, ehr_id): (&Cdr, &Credential, Uuid),
    attempt: &Attempt<'_>,
    directory: &Folder,
    how: Commit<'_>,
) -> laravel::Result<Redirect> {
    let replaces = version_uid(attempt.replaces)?;
    let state = match cdr
        .queried_state(credential, ehr_id, DIRECTORY_VERSION_STATE, &replaces)
        .await
    {
        Ok(Some(state)) => state,
        Ok(None) => invalid!(version => "stale"),
        Err(error) => return refused(&error),
    };
    let Some(state) = chosen_or_kept(Some(state), how.chosen) else {
        invalid!(lifecycle => "lifecycle");
    };
    if let Err(error) = cdr
        .update_directory(credential, ehr_id, &replaces, directory, state, how.audit)
        .await
        && attempt
            .landed(
                &error,
                &InState::sent(directory, state),
                async {
                    let history = cdr.directory_history(credential, ehr_id).await?;
                    history.ok_or(CdrError::Shape)
                },
                |version| async move {
                    let uid: VersionUid =
                        version.parse().map_err(|_no_version_id| CdrError::Shape)?;
                    let (held, state) = futures::try_join!(
                        cdr.directory_version(credential, ehr_id, &uid),
                        cdr.queried_state(credential, ehr_id, DIRECTORY_VERSION_STATE, &uid),
                    )?;
                    InState::held(Stored {
                        content: Some(held),
                        state,
                    })
                },
            )
            .await
            .is_none()
    {
        return refused(&error);
    }
    Ok(Redirect::to(format!("/patients/{ehr_id}/directory")).with(NOTICE, how.notice))
}

/// The form error for a write the CDR refused: a `412` is a newer version
/// saved since the page was drawn, anything else the failure's code.
fn refused<T>(error: &CdrError) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write = "save a directory", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    if error.refused() == Some(StatusCode::PRECONDITION_FAILED) {
        invalid!(version => "stale");
    }
    invalid!(cdr => failure.to_string());
}
