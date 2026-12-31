// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An image named by its URI by a client whose `composition-` scopes cover some
//! templates or some acts (master08 §Resource Scopes), in a document and in the
//! view of an attestation (RM common master04 §Attestation).
//!
//! No openEHR spec governs where this server keeps an image: our own design.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferroehr_ext::multimedia::MultimediaEngine;
use ferroehr_ext::multimedia::blob::{BlobKey, BlobStore};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use crate::commit_set_rules_http::{
    FIRST, SECOND, attested, audit, creation, event, modification, next,
};
use crate::common::{self, BASE, etag_uid, req};
use crate::multimedia_named_http::{named, refusal};
use crate::multimedia_spool_http::{THRESHOLD, media, raw};
use crate::smart_contribution_http::{CREATE, World};

/// Every act on every template.
const ALL: &str = "user/composition-*.cruds";

/// The event COMPOSITION of `template` whose feeder holds `image` as the original
/// of its content (RM common, `FEEDER_AUDIT.original_content`).
fn with_image(template: &str, image: &Value) -> Value {
    let mut document = event(template);
    document["feeder_audit"] = json!({ "_type": "FEEDER_AUDIT",
        "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": "feeder" },
        "original_content": image });
    document
}

/// `member` with an attestation whose view is `image`.
fn viewing(mut member: Value, image: &Value) -> Value {
    let mut attestation = audit("666", "attestation");
    attestation["_type"] = json!("UPDATE_ATTESTATION");
    attestation["reason"] = json!({ "_type": "DV_TEXT", "value": "reviewed" });
    attestation["is_pending"] = json!(false);
    attestation["attested_view"] = image.clone();
    member["attestations"] = json!([attestation]);
    member
}

/// A world over an object store in memory.
struct Images {
    world: World,
    /// The version of [`SECOND`] that holds the image.
    holder: String,
    /// The URI of the image.
    uri: String,
    /// The URI of an image nobody holds.
    nobody: String,
}

impl Images {
    async fn new() -> Self {
        let engine = Arc::new(MultimediaEngine::from_parts(
            BlobStore::in_memory("media"),
            THRESHOLD,
        ));
        let offloads = Arc::clone(&engine);
        let world = Box::pin(World::attesting_changed(|svc| {
            svc.with_multimedia(offloads)
        }))
        .await;
        let bytes = raw(THRESHOLD * 2);
        let path = format!("ehr/{}/composition", world.ehr);
        let document = with_image(SECOND, &media(&STANDARD.encode(&bytes)));
        let holder = world.made(&path, Some(document)).await;
        Self {
            world,
            holder,
            uri: engine.store().uri_for(&BlobKey::of(&bytes)),
            nobody: engine.store().uri_for(&BlobKey::of(b"nobody holds this")),
        }
    }

    /// The answer to the set of the one `member` under `scope`.
    async fn commit(&self, scope: &str, member: &Value) -> (StatusCode, HeaderMap, String) {
        let set = self
            .world
            .stated(json!({ "_type": "CONTRIBUTION", "versions": [member],
                "audit": audit("249", "creation") }));
        let request = req(
            "POST",
            format!("{BASE}/ehr/{}/contribution", self.world.ehr),
        )
        .auth(self.world.bearer(scope))
        .json(set.to_string());
        common::send(&self.world.app, request.build()).await
    }

    /// Asserts that `scope` is refused the member `of` makes for the image as it is
    /// for one nobody holds, that nothing is stored, and that a caller of every scope
    /// commits it.
    async fn assert_named_by_its_readers(
        &self,
        scope: &str,
        of: impl Fn(&Value) -> Value,
        what: &str,
    ) {
        let before = self.world.held().await;
        let mut answers = Vec::new();
        for uri in [&self.uri, &self.nobody] {
            let (status, headers, said) = self.commit(scope, &of(&named(uri))).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{what}: {said}");
            assert!(said.contains("DV_MULTIMEDIA.uri"), "{what}: {said}");
            answers.push(refusal(&headers, &said, uri));
        }
        assert_eq!(answers[0], answers[1], "{what}: one answer for both");
        assert_eq!(self.world.held().await, before, "{what}: nothing is stored");
        let (status, _, said) = self.commit(ALL, &of(&named(&self.uri))).await;
        assert_eq!(status, StatusCode::CREATED, "{what}: {said}");
    }
}

#[tokio::test]
async fn an_image_is_named_by_a_client_that_reads_the_template_of_its_document() {
    let images = Images::new().await;
    let first = format!("{CREATE} user/composition-{FIRST}.cruds");
    images
        .assert_named_by_its_readers(
            &first,
            |image| creation(&with_image(FIRST, image)),
            "another template",
        )
        .await;

    // The document just stored is of the template the client reads.
    let own = creation(&with_image(FIRST, &named(&images.uri)));
    let (status, _, said) = images.commit(&first, &own).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
}

#[tokio::test]
async fn a_client_that_reads_nothing_names_no_image() {
    let images = Images::new().await;
    images
        .assert_named_by_its_readers(
            CREATE,
            |image| creation(&with_image(SECOND, image)),
            "a new document",
        )
        .await;
    images
        .assert_named_by_its_readers(
            "user/composition-*.cu",
            |image| modification(&images.holder, &with_image(SECOND, image)),
            "a new version",
        )
        .await;
}

#[tokio::test]
async fn an_image_in_the_view_of_an_attestation_is_judged_as_one_in_a_document() {
    let images = Images::new().await;
    let first = format!("{CREATE} user/composition-{FIRST}.cruds");
    images
        .assert_named_by_its_readers(
            &first,
            |image| viewing(creation(&event(FIRST)), image),
            "with a new document",
        )
        .await;
    let of = images.world.first.clone();
    images
        .assert_named_by_its_readers(
            &first,
            |image| viewing(modification(&of, &event(FIRST)), image),
            "with a new version",
        )
        .await;
    let latest = next(&of);
    images
        .assert_named_by_its_readers(
            &first,
            |image| viewing(attested(&latest), image),
            "of a stored version",
        )
        .await;
}

/// The audit of a commit is no attestation (ITS-REST `schemas/common/UpdateAudit.yaml`),
/// so it brings no view.
#[tokio::test]
async fn the_audit_of_a_commit_brings_no_view() {
    let images = Images::new().await;
    let before = images.world.held().await;
    for of_type in ["UPDATE_ATTESTATION", "ATTESTATION"] {
        let mut member = creation(&event(FIRST));
        member["commit_audit"]["_type"] = json!(of_type);
        member["commit_audit"]["reason"] = json!({ "_type": "DV_TEXT", "value": "reviewed" });
        member["commit_audit"]["is_pending"] = json!(false);
        member["commit_audit"]["attested_view"] = named(&images.uri);
        let (status, _, said) = images.commit(ALL, &member).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{of_type}: {said}");
    }
    assert_eq!(images.world.held().await, before, "nothing is stored");
}

#[tokio::test]
async fn an_expanded_version_holds_the_bytes_of_its_content_alone() {
    let images = Images::new().await;
    let image = named(&images.uri);
    let member = viewing(
        modification(&images.holder, &with_image(SECOND, &image)),
        &image,
    );
    let (status, _, said) = images.commit(ALL, &member).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let uid = next(&images.holder);
    let object = uid.split("::").next().expect("an object id");
    let versions = format!(
        "{BASE}/ehr/{}/versioned_composition/{object}/version",
        images.world.ehr
    );
    for path in [
        format!("{versions}/{uid}?expand_multimedia=true"),
        format!("{versions}?expand_multimedia=true"),
    ] {
        let request = req("GET", path)
            .auth(images.world.bearer(ALL))
            .accept("application/json");
        let (status, headers, said) = common::send(&images.world.app, request.build()).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        assert_eq!(etag_uid(&headers), uid);
        let version: Value = serde_json::from_str(&said).expect("a VERSION");
        let content = &version["data"]["feeder_audit"]["original_content"];
        assert!(content["data"].is_string(), "the content has its bytes");
        let view = &version["attestations"][0]["attested_view"];
        assert_eq!(view["uri"]["value"], json!(images.uri));
        assert_eq!(view.get("data"), None, "the view is served as it is stored");
    }
}

/// `versioned_ehr_status` is expanded as `versioned_composition` is (#8838).
#[tokio::test]
async fn an_expanded_version_of_an_ehr_status_holds_the_bytes_of_its_content_alone() {
    let images = Images::new().await;
    let of_ehr = format!("{BASE}/ehr/{}", images.world.ehr);
    let read = async |path: String| {
        let request = req("GET", path)
            .auth(images.world.bearer(ALL))
            .accept("application/json");
        let (status, headers, said) = common::send(&images.world.app, request.build()).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        let body: Value = serde_json::from_str(&said).expect("a JSON body");
        (etag_uid(&headers), body)
    };
    let (first, mut status) = read(format!("{of_ehr}/ehr_status")).await;
    let image = named(&images.uri);
    status["feeder_audit"] = with_image(SECOND, &image)["feeder_audit"].clone();
    let member = viewing(modification(&first, &status), &image);
    let (answer, _, said) = images.commit(ALL, &member).await;
    assert_eq!(answer, StatusCode::CREATED, "{said}");

    let uid = next(&first);
    let versions = format!("{of_ehr}/versioned_ehr_status/version");
    for path in [
        format!("{versions}/{uid}?expand_multimedia=true"),
        format!("{versions}?expand_multimedia=true"),
    ] {
        let (served, version) = read(path).await;
        assert_eq!(served, uid);
        let content = &version["data"]["feeder_audit"]["original_content"];
        assert!(content["data"].is_string(), "the content has its bytes");
        let view = &version["attestations"][0]["attested_view"];
        assert_eq!(view["uri"]["value"], json!(images.uri));
        assert_eq!(view.get("data"), None, "the view is served as it is stored");
    }
}
