// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Requests during which the access settings of their EHR change, at the point between
//! the verdict on the EHR and the one on the objects the request names (#8838).
//!
//! Neither the old settings nor the new ones judge the whole request, so the answer asks
//! for it again and says nothing of its content. Sent again it is judged by the new
//! ones. An import judges its EHR a second time and needs no asking. No openEHR spec governs this: our own design.

use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferroehr_ext::multimedia::blob::BlobKey;
use http::StatusCode;
use serde_json::{Value, json};

use crate::access_directory_http::{folder, import_directory, shape, write};
use crate::access_restriction_http::{commit as stored, ehr, mark, send};
use crate::common::{self, BASE, EXT};
use crate::multimedia_named_http::named;
use crate::multimedia_readable_http::{app_with, change, commit, document};
use crate::multimedia_spool_http::{THRESHOLD, media, raw};

/// The object whose restriction the next request meets half way.
type Armed = Arc<Mutex<Option<(Router, String, String)>>>;

/// An EHR with three documents, one of them restricted, so its objects are judged one
/// by one, and a directory that names all three.
struct Moving {
    _db: testkit::TestDb,
    app: Router,
    ehr: String,
    /// A document the caller reads throughout.
    read: String,
    /// The document that is restricted while a request runs.
    moved: String,
    /// The version of the directory.
    directory: String,
    /// The URI an image has in the object store.
    uri: String,
    armed: Armed,
}

impl Moving {
    async fn new() -> Self {
        let armed = Armed::default();
        let next = Arc::clone(&armed);
        let step = move || {
            let next = next.lock().unwrap_or_else(PoisonError::into_inner).take();
            async move {
                if let Some((app, ehr, vo)) = next {
                    // A task of its own, outside the request's task-local state, as
                    // another client's request is.
                    tokio::spawn(async move { mark(&app, &ehr, Some(&vo), false).await })
                        .await
                        .expect("the change of the settings");
                }
            }
        };
        let (db, _pool, app, engine) =
            Box::pin(app_with(|svc| svc.with_before_objects_judged_seam(step))).await;
        let ehr = ehr(&app).await;
        let (read, moved, hidden) = (
            stored(&app, &ehr).await,
            stored(&app, &ehr).await,
            stored(&app, &ehr).await,
        );
        let tree = folder("record", &[&read, &moved, &hidden], &[]);
        let (status, directory, body) = write(&app, &ehr, None, &tree).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        mark(&app, &ehr, Some(&hidden), false).await;
        let uri = engine.store().uri_for(&BlobKey::of(&raw(THRESHOLD * 2)));
        Self {
            _db: db,
            app,
            ehr,
            read,
            moved,
            directory,
            uri,
            armed,
        }
    }

    /// Lets the next request that judges objects meet the restriction of `moved`.
    fn arm(&self) {
        let next = (self.app.clone(), self.ehr.clone(), self.moved.clone());
        *self.armed.lock().unwrap_or_else(PoisonError::into_inner) = Some(next);
    }

    /// Whether a request met the restriction since [`Self::arm`].
    fn changed(&self) -> bool {
        let left = self.armed.lock().unwrap_or_else(PoisonError::into_inner);
        left.is_none()
    }

    /// Asserts that the settings changed during the last request and that `answer`, its
    /// status and body, asks for it again.
    fn assert_asked_again(&self, (status, body): (StatusCode, &str)) {
        assert!(self.changed(), "the settings changed during the request");
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert!(body.contains("ask again shortly"), "{body}");
    }

    /// The clinician's read of the directory.
    async fn directory_read(&self) -> (StatusCode, String) {
        let path = format!("{BASE}/ehr/{}/directory", self.ehr);
        send(&self.app, "GET", &path, "clinician", None, None).await
    }

    /// The document that holds the image; its version.
    async fn holder(&self) -> String {
        let image = media(&STANDARD.encode(raw(THRESHOLD * 2)));
        let (status, headers, said) = commit(&self.app, &self.ehr, &image).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
        common::etag_uid(&headers)
    }
}

/// The tree of the JSON text `body`.
fn tree(body: &str) -> Value {
    shape(&serde_json::from_str(body).expect("a FOLDER"))
}

#[tokio::test]
async fn a_directory_read_is_asked_for_again() {
    let moving = Moving::new().await;
    moving.arm();
    let (status, body) = moving.directory_read().await;
    moving.assert_asked_again((status, &body));

    let (status, body) = moving.directory_read().await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(tree(&body), json!(["record", [moving.read], []]));
}

#[tokio::test]
async fn a_directory_write_is_asked_for_again_and_stores_nothing() {
    let moving = Moving::new().await;
    let next = folder("renamed", &[&moving.read], &[]);
    let preceding = Some(moving.directory.as_str());
    moving.arm();
    let (status, _, body) = write(&moving.app, &moving.ehr, preceding, &next).await;
    moving.assert_asked_again((status, &body));

    let (status, _, body) = write(&moving.app, &moving.ehr, preceding, &next).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the version is still the latest: {body}"
    );
}

#[tokio::test]
async fn a_query_for_a_directory_is_asked_for_again() {
    let moving = Moving::new().await;
    let path = format!("{BASE}/query/aql?ehr_id={}", moving.ehr);
    let q = json!({ "q": "SELECT f FROM EHR e CONTAINS FOLDER f" }).to_string();
    let ask = || {
        let body = Some(("application/json", q.clone()));
        send(&moving.app, "POST", &path, "clinician", None, body)
    };
    moving.arm();
    let (status, body) = ask().await;
    moving.assert_asked_again((status, &body));

    let (status, body) = ask().await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&moving.read), "{body}");
    assert!(!body.contains(&moving.moved), "{body}");
}

/// An import judges its EHR again under the lock it writes under, so the new settings
/// judge all of it: of the references that went it counts the one the caller reads.
#[tokio::test]
async fn an_import_of_a_directory_is_judged_by_the_new_settings() {
    let moving = Moving::new().await;
    let path = format!("{EXT}/message/export/{}", moving.ehr);
    let (_, exported) = send(&moving.app, "GET", &path, "clinician", None, None).await;
    moving.arm();
    let (status, headers, body) =
        import_directory(&moving.app, &moving.ehr, &exported, Some(&[])).await;
    assert!(moving.changed(), "the settings changed during the import");
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (notices, _) = crate::composition_notices_http::noticed(&headers);
    let notices = notices.expect("notices");
    assert!(notices.contains("references-dropped=1"), "{notices}");
}

#[tokio::test]
async fn a_document_that_names_an_image_is_asked_for_again() {
    let moving = Moving::new().await;
    moving.holder().await;
    let image = named(&moving.uri);
    moving.arm();
    let (status, _, body) = commit(&moving.app, &moving.ehr, &image).await;
    moving.assert_asked_again((status, &body));

    let (status, _, body) = commit(&moving.app, &moving.ehr, &image).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

#[tokio::test]
async fn a_version_that_carries_an_image_on_is_asked_for_again() {
    let moving = Moving::new().await;
    let holder = moving.holder().await;
    let next = document(&moving.app, &named(&moving.uri)).await;
    moving.arm();
    let (status, _, body) = change(&moving.app, &moving.ehr, &holder, &next).await;
    moving.assert_asked_again((status, &body));

    let (status, _, body) = change(&moving.app, &moving.ehr, &holder, &next).await;
    assert!(status.is_success(), "{status}: {body}");
}
