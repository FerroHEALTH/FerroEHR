// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The item tags of a write's `openehr-item-tag` and `openehr-version-item-tag`
//! headers are stored in the transaction of the version they came with (#8244):
//! a tag the store refuses leaves no version behind, and a version is never
//! answered as an error. ITS-REST 1.1.0 overview, "openehr-item-tag and
//! openehr-version-item-tag", calls the headers wrappers around the tag
//! operations and does not say what a failed one leaves: our own design.

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::version_update::{HeaderTags, WriteRequest};
use openehr_its::rest::generated::common::UpdateItemTag;
use sqlx::PgPool;

use crate::care_writer_scope::person;
use crate::fixtures::{composition, create_ehr, folder, if_match, uv, vo_of};

/// The tag `key`.
fn tag(key: &str) -> UpdateItemTag {
    UpdateItemTag {
        key: key.to_owned(),
        value: Some("x".to_owned()),
        target_path: None,
    }
}

/// `object` on the `VERSIONED_OBJECT` and `version` on the VERSION.
fn tags(object: &str, version: &str) -> HeaderTags {
    HeaderTags {
        object: Some(vec![tag(object)]),
        version: Some(vec![tag(version)]),
    }
}

/// A key that breaks `ITEM_TAG.Inv_key_valid`, which only the store judges here:
/// the wire refuses it before the write.
const REFUSED: &str = " padded ";

/// The versions and the item tags the store holds, of records and of parties.
async fn held(pool: &PgPool) -> (i64, i64) {
    let counts = "SELECT (SELECT count(*) FROM clinical.version) \
             + (SELECT count(*) FROM party.version), \
         (SELECT count(*) FROM clinical.item_tag) + (SELECT count(*) FROM party.item_tag)";
    sqlx::query_as(counts)
        .fetch_one(pool)
        .await
        .expect("the counts")
}

/// Asserts that `written` was refused for its tag and left `before` as it was.
async fn assert_nothing_written<T: std::fmt::Debug>(
    pool: &PgPool,
    before: (i64, i64),
    written: Result<T, ServiceError>,
    what: &str,
) {
    match written.map_err(ServiceError::flattened) {
        Err(ServiceError::Unprocessable { violation, .. }) => {
            assert_eq!(violation.path(), Some("ITEM_TAG"), "{what}: {violation}");
        }
        other => panic!("{what}: the tag is refused, got {other:?}"),
    }
    assert_eq!(held(pool).await, before, "{what}: no version, no tag");
}

/// `write` with the tags of [`tags`].
fn tagged<T>(mut write: WriteRequest<T>, object: &str, version: &str) -> WriteRequest<T> {
    write.tags = tags(object, version);
    write
}

#[tokio::test]
async fn an_ehr_write_and_its_tags_are_stored_together_or_not_at_all() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let ehr = create_ehr(&svc).await;
    for (object, version) in [(REFUSED, "ok"), ("ok", REFUSED)] {
        let before = held(&pool).await;
        let write = tagged(uv(&composition("c"), "249", None), object, version);
        let refused = svc.create_composition(ehr, write).await;
        assert_nothing_written(&pool, before, refused, "composition create").await;
        let write = tagged(uv(&folder("d"), "249", None), object, version);
        let refused = Box::pin(svc.create_directory(ehr, write)).await;
        assert_nothing_written(&pool, before, refused, "directory create").await;
    }

    let write = tagged(uv(&composition("c"), "249", None), "case", "seen");
    let v1 = svc
        .create_composition(ehr, write)
        .await
        .expect("the composition and its tags")
        .version_uid();
    let object = v1.split("::").next().expect("an object id").to_owned();
    let stored: Vec<(Option<String>, String)> = sqlx::query_as(
        "SELECT target_version, key FROM item_tag WHERE target_vo_id = $1::uuid ORDER BY key",
    )
    .bind(&object)
    .fetch_all(&pool)
    .await
    .expect("the stored tags");
    let tail = v1.split_once("::").expect("a version uid").1.to_owned();
    assert_eq!(
        stored,
        [(None, "case".to_owned()), (Some(tail), "seen".to_owned())],
        "one on the object and one on the version"
    );

    let before = held(&pool).await;
    let write = tagged(uv(&composition("c2"), "251", Some(&v1)), "case", REFUSED);
    let refused = svc
        .update_composition(ehr, object.parse().expect("a uuid"), write)
        .await;
    assert_nothing_written(&pool, before, refused, "composition update").await;
    let mut status = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .expect("the current status")
        .body;
    let current = crate::fixtures::uid(&status).to_owned();
    status
        .as_object_mut()
        .expect("an EHR_STATUS object")
        .remove("uid");
    let write = tagged(uv(&status, "251", Some(&current)), REFUSED, "ok");
    let refused = Box::pin(svc.replace_ehr_status(ehr, write)).await;
    assert_nothing_written(&pool, before, refused, "status update").await;
}

#[tokio::test]
async fn a_party_and_its_tags_are_stored_together_or_not_at_all() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let before = held(&pool).await;
    let write = tagged(uv(&person("A"), "249", None), "case", REFUSED);
    let refused = Box::pin(svc.party_create(PartyKind::Person, write)).await;
    assert_nothing_written(&pool, before, refused, "party create").await;

    let write = tagged(uv(&person("A"), "249", None), "case", "seen");
    let created = Box::pin(svc.party_create(PartyKind::Person, write))
        .await
        .expect("the person and its tags");
    let uid = created.meta.expect("its metadata").uid;
    let before = held(&pool).await;
    assert_eq!(before.1, 2, "one on the object and one on the version");
    let write = tagged(uv(&person("B"), "251", None), REFUSED, "ok");
    let refused = Box::pin(svc.party_update(
        PartyKind::Person,
        vo_of(&uid).parse().expect("a uuid"),
        if_match(&uid),
        write,
    ))
    .await;
    assert_nothing_written(&pool, before, refused, "party update").await;
}
