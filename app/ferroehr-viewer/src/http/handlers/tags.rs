// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's item tags: the list, the set of a tag and its removal.
//!
//! `GET /patients/{ehr_id}/tags` lists every item tag of the record with the
//! object it is on, `POST /patients/{ehr_id}/tags` sets a tag on a
//! composition or the status, and `DELETE /patients/{ehr_id}/tags` removes
//! one.
//!
//! The path holds the EHR id the CDR minted and nothing else; the target,
//! the key and the value travel in the body. A refusal comes back to the
//! dialog as the `cdr` error. No key or value reaches a log line.

use std::collections::BTreeMap;

use axum::extract::Path;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_its::rest::generated::common::UpdateItemTag;
use uuid::Uuid;

use crate::cdr::composition::VersionUid;
use crate::cdr::tags::On;
use crate::cdr::{Cdr, CdrError};
use crate::http::handlers::record::header;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::part::Part;
use crate::views::tags::{Objects, Row, choices};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/tags", index);
    route.post("/patients/{ehr_id}/tags", store);
    route.delete("/patients/{ehr_id}/tags", destroy);
}

/// A tag as the dialog posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct TagInput {
    /// A composition or the status.
    on: On,
    /// The versioned object the tag is set on.
    #[validate(required.message("on"))]
    uid: String,
    /// `key`.
    // NOTE: no openEHR specification bounds a key: our own design, the canvas's letters,
    // digits, dot and hyphen, which a path segment of the removal carries as it is.
    #[validate(
        required.message("key"),
        max_length(100).message("keyLength"),
        regex(r"\A[A-Za-z0-9.-]+\z").message("keyText")
    )]
    key: String,
    /// `value`; empty sets a tag without one.
    #[validate(max_length(500).message("valueLength"))]
    value: Option<String>,
}

impl std::fmt::Debug for TagInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TagInput")
            .field("on", &self.on)
            .field("uid", &self.uid)
            .finish_non_exhaustive()
    }
}

/// A removal as the row's menu posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct RemovalInput {
    /// A composition or the status.
    on: On,
    /// The tag's `target`, a versioned object's uid or a version id.
    #[validate(required.message("target"))]
    target: String,
    /// The key whose tags go.
    #[validate(required.message("key"))]
    key: String,
}

impl std::fmt::Debug for RemovalInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemovalInput")
            .field("on", &self.on)
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

/// `GET /patients/{ehr_id}/tags`: every item tag of the record with the
/// object it is on, and the objects a new tag may be set on.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn index(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Page> {
    let (head, tags, names, ehr) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.tags(&credential, ehr_id),
        cdr.composition_names(&credential, ehr_id),
        cdr.ehr(&credential, ehr_id),
    );
    let record = header(head)?;
    // NOTE: a tag names its object by uid alone, so a list drawn without the names or the
    // EHR's references would put its tags on the wrong kind of object; it fails with them.
    let known = names.and_then(|names| ehr.map(|ehr| (names, Objects::from(&ehr))));
    let (options, rows) = match known {
        Ok((names, objects)) => {
            let options = Part::Read {
                value: choices(&names, objects),
            };
            let names: BTreeMap<Uuid, _> = names.into_iter().collect();
            let rows = Part::of("item tags", tags, |tags| {
                tags.iter()
                    .map(|tag| Row::of(tag, &names, objects))
                    .collect::<Vec<_>>()
            });
            (options, rows)
        }
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "tag targets", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            (Part::Failed { failure }, Part::Failed { failure })
        }
    };
    Ok(inertia::render(
        "Record/Tags",
        props! {
            ehrId => ehr_id,
            record => record,
            tags => rows,
            choices => options,
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// The text of `value` with its surrounding white space removed, or `None`
/// when nothing is left.
fn given(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// `POST /patients/{ehr_id}/tags`: sets the posted tag on its object,
/// replacing a tag with the same key and no path, and keeping the object's
/// other tags.
///
/// # Errors
/// Fails validation with `on` for a target that is no uid, and with `cdr`
/// for any refusal or failure of the CDR.
pub async fn store(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<TagInput>,
) -> laravel::Result<Redirect> {
    let Ok(object) = input.uid.parse::<Uuid>() else {
        invalid!(on => "on");
    };
    let uid = object.to_string();
    let stored = match cdr.target_tags(&credential, ehr_id, input.on, &uid).await {
        Ok(stored) => stored,
        Err(error) => return refused("set an item tag", &error),
    };
    // NOTE: ITS-REST 1.1.0, item tags: a PUT replaces the target's whole list, and a tag is
    // one by its key and target_path, so the new tag replaces only the one with its key and no path.
    let mut tags: Vec<UpdateItemTag> = stored
        .iter()
        .filter(|tag| !(tag.key() == input.key && tag.target_path().is_none()))
        .map(|tag| UpdateItemTag {
            key: tag.key().to_owned(),
            value: tag.value().map(str::to_owned),
            target_path: tag.target_path().map(str::to_owned),
        })
        .collect();
    tags.push(UpdateItemTag {
        key: input.key.clone(),
        value: given(input.value.clone()),
        target_path: None,
    });
    match cdr
        .put_tags(&credential, ehr_id, input.on, &uid, &tags)
        .await
    {
        Ok(()) => Ok(Redirect::to(format!("/patients/{ehr_id}/tags")).with(NOTICE, "tagSet")),
        Err(error) => refused("set an item tag", &error),
    }
}

/// `DELETE /patients/{ehr_id}/tags`: removes the tags under the posted key
/// from the posted target.
///
/// # Errors
/// Fails validation with `target` for a target that is neither a uid nor a
/// version id, and with `cdr` for any refusal or failure of the CDR.
pub async fn destroy(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<RemovalInput>,
) -> laravel::Result<Redirect> {
    let target = match (
        input.target.parse::<VersionUid>(),
        input.target.parse::<Uuid>(),
    ) {
        (Ok(version), _) => version.to_string(),
        (_, Ok(object)) => object.to_string(),
        _ => invalid!(target => "target"),
    };
    match cdr
        .delete_tag(&credential, ehr_id, input.on, &target, &input.key)
        .await
    {
        Ok(()) => Ok(Redirect::to(format!("/patients/{ehr_id}/tags")).with(NOTICE, "tagRemoved")),
        Err(error) => refused("remove an item tag", &error),
    }
}

/// The form error for a write the CDR refused: the failure's code.
fn refused<T>(write: &'static str, error: &CdrError) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write, kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    invalid!(cdr => failure.to_string());
}
