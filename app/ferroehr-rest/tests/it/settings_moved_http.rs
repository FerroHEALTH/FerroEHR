// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Requests during which the access settings of their EHR change, at the point between
//! the verdict on the EHR and the one on the objects the request names (#8838).
//!
//! Neither the old settings nor the new ones judge the whole request, so the answer asks
//! for it again and says nothing of its content. Sent again it is judged by the new
//! ones. An EHR that was open when the request began is one of these: its first
//! restriction hides an object that no verdict of the request asks about. An import
//! judges its EHR again under its lock, whatever the first verdict was, and goes by that
//! one alone. No openEHR spec governs this: our own design.

use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferroehr::policy_register::listen::{Listened, Listeners};
use ferroehr_ext::multimedia::blob::BlobKey;
use http::StatusCode;
use serde_json::{Value, json};

use crate::access_directory_http::{contribute_directory, folder, import_directory, shape, write};
use crate::access_restriction_http::{self, ehr, mark, send};
use crate::common::{self, BASE, EXT};
use crate::ehr_access_replicas::{unnotified, wait_until, waiting_on};
use crate::multimedia_named_http::named;
use crate::multimedia_readable_http::{app_with, change, commit, document};
use crate::multimedia_spool_http::{THRESHOLD, media, raw};

/// The object whose restriction the next request meets half way.
type Armed = Arc<Mutex<Option<(Router, String, String)>>>;

/// An EHR with three documents and a directory that names all three.
struct Moving {
    _db: testkit::TestDb,
    pool: sqlx::PgPool,
    /// The service's listener for changed settings, not yet connected.
    listened: Arc<Listened>,
    app: Router,
    ehr: String,
    /// A document the caller reads throughout.
    read: String,
    /// A document that is restricted before any request, or read throughout in an EHR
    /// that begins open.
    other: String,
    /// The document that is restricted while a request runs.
    moved: String,
    /// The version of the directory.
    directory: String,
    /// The URI an image has in the object store.
    uri: String,
    armed: Armed,
}

impl Moving {
    /// The EHR with one document restricted, so its objects are judged one by one.
    async fn new() -> Self {
        let moving = Self::open().await;
        mark(&moving.app, &moving.ehr, Some(&moving.other), false).await;
        moving
    }

    /// The EHR without settings, so nothing in it is judged by itself.
    async fn open() -> Self {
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
        let mut listened = None;
        let (db, pool, app, engine) = Box::pin(app_with(|svc| {
            listened = Some(Arc::clone(svc.ehr_access_listened()));
            svc.with_before_objects_judged_seam(step)
        }))
        .await;
        let ehr = ehr(&app).await;
        let (read, moved, other) = (
            access_restriction_http::commit(&app, &ehr).await,
            access_restriction_http::commit(&app, &ehr).await,
            access_restriction_http::commit(&app, &ehr).await,
        );
        let tree = folder("record", &[&read, &moved, &other], &[]);
        let (status, directory, body) = write(&app, &ehr, None, &tree).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let uri = engine.store().uri_for(&BlobKey::of(&raw(THRESHOLD * 2)));
        Self {
            _db: db,
            pool,
            listened: listened.expect("the service was built"),
            app,
            ehr,
            read,
            other,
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

    /// Writes the directory without the document that was restricted meanwhile, as `put`
    /// or in a CONTRIBUTION: the first answer asks for it again, the second lands, and
    /// the directory still names the document once it is no longer restricted.
    async fn assert_reference_kept(&self, put: bool) {
        let sent = folder("renamed", &[&self.read], &[]);
        let ask = async || {
            if put {
                let (status, _, body) =
                    write(&self.app, &self.ehr, Some(&self.directory), &sent).await;
                (status, body)
            } else {
                let (status, _, body) =
                    contribute_directory(&self.app, &self.ehr, &self.directory, &sent, None).await;
                (status, body)
            }
        };
        self.arm();
        let (status, body) = ask().await;
        self.assert_asked_again((status, &body));

        let (status, body) = ask().await;
        assert!(status.is_success(), "still the latest: {status} {body}");
        assert!(!body.contains(&self.moved), "{body}");
        mark(&self.app, &self.ehr, Some(&self.moved), true).await;
        let (status, body) = self.directory_read().await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains(&self.moved), "the reference is kept: {body}");
    }

    /// Imports the directory without its references while a document of it is
    /// restricted; the notices of the answer.
    async fn imported_without_references(&self) -> String {
        let path = format!("{EXT}/message/export/{}", self.ehr);
        let (_, exported) = send(&self.app, "GET", &path, "clinician", None, None).await;
        self.arm();
        let (status, headers, body) =
            import_directory(&self.app, &self.ehr, &exported, Some(&[])).await;
        assert!(self.changed(), "the settings changed during the import");
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        let (notices, _) = crate::composition_notices_http::noticed(&headers);
        notices.expect("notices")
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
    Moving::new().await.assert_reference_kept(true).await;
}

#[tokio::test]
async fn a_directory_write_that_meets_the_first_restriction_is_asked_for_again() {
    Moving::open().await.assert_reference_kept(true).await;
}

#[tokio::test]
async fn a_contribution_with_a_directory_is_asked_for_again_and_stores_nothing() {
    Moving::new().await.assert_reference_kept(false).await;
}

#[tokio::test]
async fn a_contribution_that_meets_the_first_restriction_is_asked_for_again() {
    Moving::open().await.assert_reference_kept(false).await;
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
    let notices = Moving::new().await.imported_without_references().await;
    assert!(notices.contains("references-dropped=1"), "{notices}");
}

/// A CONTRIBUTION waits for the directory behind another writer, and a document is
/// restricted meanwhile: the set is judged by the settings from after the wait.
#[tokio::test]
async fn a_contribution_that_waited_for_the_directory_goes_by_the_settings_after_it() {
    let moving = Moving::open().await;
    let key = moving.directory.split("::").next().expect("an object id");
    let mut held = ferroehr::db::acquire::acquire(&moving.pool)
        .await
        .expect("the other writer");
    let mut writer = sqlx::Connection::begin(&mut *held)
        .await
        .expect("its transaction");
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(key)
        .execute(&mut *writer)
        .await
        .expect("the lock of the directory");
    let sent = folder("renamed", &[&moving.read], &[]);
    let (app, ehr, preceding) = (
        moving.app.clone(),
        moving.ehr.clone(),
        moving.directory.clone(),
    );
    let request =
        tokio::spawn(
            async move { contribute_directory(&app, &ehr, &preceding, &sent, None).await },
        );
    for _ in 0..1000 {
        if waiting_on(&moving.pool, "advisory").await {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
        waiting_on(&moving.pool, "advisory").await,
        "the CONTRIBUTION waits for the directory"
    );
    mark(&moving.app, &moving.ehr, Some(&moving.moved), false).await;
    writer.rollback().await.expect("the other writer ends");
    let (status, _, body) = request.await.expect("the request");
    moving.assert_asked_again((status, &body));
}

/// The settings of an EHR are gone from the store and no notification has arrived, as on
/// a replica that is told later: the first query finds the copy old, the next one reads anew.
#[tokio::test]
async fn a_query_after_settings_were_removed_is_asked_for_again_once() {
    let moving = Moving::new().await;
    Listeners::on(
        (*moving.pool.connect_options()).clone(),
        &[Arc::clone(&moving.listened)],
    )
    .spawn();
    wait_until(|| moving.listened.is_listening(), "the listener connects").await;
    let (status, body) = moving.directory_read().await;
    assert_eq!(status, StatusCode::OK, "the copy is filled: {body}");
    unnotified(&moving.pool).await;
    sqlx::query("DELETE FROM clinical.access_settings WHERE ehr_id = $1::uuid")
        .bind(&moving.ehr)
        .execute(&moving.pool)
        .await
        .expect("the settings are removed");
    let q = json!({ "q": "SELECT f FROM EHR e CONTAINS FOLDER f" }).to_string();
    let path = format!("{BASE}/query/aql");
    let ask = || {
        let body = Some(("application/json", q.clone()));
        send(&moving.app, "POST", &path, "clinician", None, body)
    };
    let (status, body) = ask().await;
    moving.assert_asked_again((status, &body));

    let (status, body) = ask().await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&moving.other), "{body}");
}

/// Of the three references that went it counts the two the caller still reads.
#[tokio::test]
async fn an_import_that_meets_the_first_restriction_is_judged_by_it() {
    let notices = Moving::open().await.imported_without_references().await;
    assert!(notices.contains("references-dropped=2"), "{notices}");
}

/// An EHR without settings whose status names a subject has not changed between a query
/// over every EHR and the judgement of the objects its directory names.
#[tokio::test]
async fn a_query_over_every_ehr_serves_the_directories_of_those_without_settings() {
    let (_db, _pool, app) = Box::pin(crate::access_restriction_http::app()).await;
    let mut documents = Vec::new();
    for subject in ["first-subject", "second-subject"] {
        let status = Some(("application/json", common::subject_status(subject)));
        let (code, body) = send(
            &app,
            "POST",
            &format!("{BASE}/ehr"),
            "clinician",
            None,
            status,
        )
        .await;
        assert_eq!(code, StatusCode::CREATED, "{body}");
        let created: Value = serde_json::from_str(&body).expect("an EHR");
        let ehr = created["ehr_id"]["value"].as_str().expect("ehr_id");
        let document = access_restriction_http::commit(&app, ehr).await;
        let tree = folder("record", &[&document], &[]);
        let (code, _, body) = write(&app, ehr, None, &tree).await;
        assert_eq!(code, StatusCode::CREATED, "{body}");
        documents.push(document);
    }
    let q = json!({ "q": "SELECT f FROM EHR e CONTAINS FOLDER f" }).to_string();
    let path = format!("{BASE}/query/aql");
    let body = Some(("application/json", q));
    let (status, body) = send(&app, "POST", &path, "clinician", None, body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for document in &documents {
        assert!(body.contains(document), "{document}: {body}");
    }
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
