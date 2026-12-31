// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a system client commits for a patient or a representative, over HTTP
//! (#8822): it is told apart as theirs, and it alters nothing a health
//! professional inserted (EHDS Art. 5). The RM names the patient as a
//! `PARTY_SELF` and a representative as a `PARTY_RELATED` (RM common master04
//! §Referring to Demographic Entities). No openEHR spec governs the grants: our
//! own design.

use axum::Router;
use ferroehr::service::FerroEhrService;
use http::StatusCode;
use serde_json::{Value, json};

use crate::binding_commits_http::{
    CLINICIAN, IPS, MACHINES, answered, app, client, coded, contribution, ehr, placeholder,
    relayed, request, system, with_body,
};
use crate::common::{self, EXT};
use crate::party_binding_http::{professional, token};
use crate::system_grants::{capability, named, text};

/// The backend client `portal`, which commits what persons insert, and its token.
async fn portal(svc: &FerroEhrService) -> String {
    crate::system_grants::system_client(
        svc,
        &[(MACHINES, "portal")],
        Some(("urn:oid:2.16.528.1.1007.3.3", "90000002")),
        &[capability(
            "commit_composition",
            &[
                named("template", &text(IPS)),
                named("origin", &crate::system_grants::coded("person")),
            ],
        )],
    )
    .await;
    client("portal")
}

/// The template and an EHR the client `lab` made, with the token of a
/// professional who reads it.
async fn relayed_record(svc: &FerroEhrService, app: &Router) -> (String, String) {
    professional(svc, CLINICIAN, "532").await;
    let reader = token(CLINICIAN, &json!({}));
    answered(
        app,
        request("POST", "/definition/template/adl1.4", &reader)
            .header(http::header::CONTENT_TYPE, "application/xml")
            .body(common::ips_opt_xml()),
        StatusCode::CREATED,
        "the template",
    )
    .await;
    (ehr(app, &system()).await, reader)
}

/// What a natural person or their representative inserts is distinguishable as
/// theirs (EHDS Art. 5): the RM names them as the composer.
#[tokio::test]
async fn a_client_commits_what_a_person_inserted_under_the_origin_person() {
    let (_db, svc, app) = app().await;
    let (ehr, reader) = relayed_record(&svc, &app).await;
    let portal = portal(&svc).await;
    let path = format!("/ehr/{ehr}/composition");
    let mother = json!({ "_type": "PARTY_RELATED", "name": "R. Invented",
                         "relationship": coded("10", "mother") });
    for composer in [json!({ "_type": "PARTY_SELF" }), mother] {
        let mut act = relayed();
        act["composer"] = composer.clone();
        act["context"]
            .as_object_mut()
            .expect("a context")
            .remove("health_care_facility");

        let (headers, _) = answered(
            &app,
            with_body("POST", &path, &portal, &act),
            StatusCode::CREATED,
            "the act of a person",
        )
        .await;
        assert!(!headers.contains_key("ferroehr-notices"), "{headers:?}");
        let uid = common::etag_uid(&headers);
        let (_, stored) = answered(
            &app,
            request("GET", &format!("{path}/{uid}"), &reader),
            StatusCode::OK,
            "the stored act",
        )
        .await;
        let stored: Value = serde_json::from_str(&stored).expect("a COMPOSITION");
        assert_eq!(stored["composer"]["_type"], composer["_type"]);
        assert_eq!(stored["composer"]["name"], composer["name"]);

        let (_, refused) = answered(
            &app,
            with_body("POST", &path, &system(), &act),
            StatusCode::FORBIDDEN,
            "the act under the origin relay",
        )
        .await;
        assert!(refused.contains("whose origin is person"), "{refused}");

        for (id, expected) in [
            ("portal", StatusCode::CREATED),
            ("lab", StatusCode::FORBIDDEN),
        ] {
            let body = contribution(&act, &placeholder(MACHINES, id), false);
            let path = format!("/ehr/{ehr}/contribution");
            answered(
                &app,
                with_body("POST", &path, &client(id), &body),
                expected,
                id,
            )
            .await;
        }
    }
}

/// The type of an identifier says whose it is: the answer and the notices of the
/// version say that it names no professional.
#[tokio::test]
async fn the_answer_tells_a_relayed_identifier_of_a_patient() {
    let (_db, svc, app) = app().await;
    let (ehr, reader) = relayed_record(&svc, &app).await;
    let path = format!("/ehr/{ehr}/composition");
    for (kind, count) in [
        ("Patient", Some("person-named-as-professional=1")),
        ("RelatedPerson", Some("person-named-as-professional=1")),
        ("Practitioner", None),
    ] {
        let mut act = relayed();
        act["composer"]["identifiers"][0]["type"] = json!(kind);
        let (headers, _) = answered(
            &app,
            with_body("POST", &path, &system(), &act),
            StatusCode::CREATED,
            kind,
        )
        .await;
        let told = headers
            .get("ferroehr-notices")
            .map(|value| value.to_str().expect("a text"));
        assert_eq!(told, count, "{kind}");
        let uid = common::etag_uid(&headers);
        let list = common::req("GET", format!("{EXT}/ehr/{ehr}/composition/{uid}/notices"))
            .auth(&reader)
            .accept("application/json");
        let (_, listed) = answered(&app, list, StatusCode::OK, kind).await;
        assert_eq!(
            listed.contains("person-named-as-professional"),
            count.is_some(),
            "{kind}: {listed}"
        );
    }
}

/// The answer to `method` at `path` as `credential`, over the version `uid`.
async fn over(
    app: &Router,
    (method, path): (&str, &str),
    credential: &str,
    (uid, body): (&str, Option<&Value>),
) -> (StatusCode, http::HeaderMap, String) {
    let request = request(method, path, credential).header("if-match", format!("\"{uid}\""));
    let request = match body {
        Some(body) => request.json(body.to_string()),
        None => request,
    };
    common::send(app, request.build()).await
}

/// What `composer` composed at no facility.
fn composed_by(composer: &Value) -> Value {
    let mut act = relayed();
    act["composer"] = composer.clone();
    act["context"]
        .as_object_mut()
        .expect("a context")
        .remove("health_care_facility");
    act
}

/// The contribution of the client `portal` that replaces the version `uid` by
/// `act`.
fn replacement(act: &Value, uid: &str) -> Value {
    let mut body = contribution(act, &placeholder(MACHINES, "portal"), false);
    body["versions"][0]["commit_audit"]["change_type"] = coded("251", "modification");
    body["versions"][0]["preceding_version_uid"] =
        json!({ "_type": "OBJECT_VERSION_ID", "value": uid });
    body
}

/// Persons and representatives "shall not be able to directly alter" what health
/// professionals inserted (EHDS Art. 5), whoever carries their change.
#[tokio::test]
async fn a_person_act_leaves_what_a_professional_inserted() {
    let (_db, svc, app) = app().await;
    let (ehr, reader) = relayed_record(&svc, &app).await;
    let portal = portal(&svc).await;
    let path = format!("/ehr/{ehr}/composition");
    let (headers, _) = answered(
        &app,
        with_body("POST", &path, &system(), &relayed()),
        StatusCode::CREATED,
        "the professional's document",
    )
    .await;
    let uid = common::etag_uid(&headers);
    let object = uid.split("::").next().expect("an object id");
    let act = composed_by(&json!({ "_type": "PARTY_SELF" }));

    let of_object = format!("{path}/{object}");
    let (status, _, body) = over(&app, ("PUT", &of_object), &portal, (&uid, Some(&act))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(
        body.contains("may not alter data a health professional"),
        "{body}"
    );

    let (_, body) = answered(
        &app,
        with_body(
            "POST",
            &format!("/ehr/{ehr}/contribution"),
            &portal,
            &replacement(&act, &uid),
        ),
        StatusCode::FORBIDDEN,
        "the CONTRIBUTION",
    )
    .await;
    assert!(
        body.contains("may not alter data a health professional"),
        "{body}"
    );

    let of_version = format!("{path}/{uid}");
    let (status, _, body) = over(&app, ("DELETE", &of_version), &portal, (&uid, None)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(
        body.contains("may not alter data a health professional"),
        "{body}"
    );

    let (headers, _) = answered(
        &app,
        request("GET", &of_object, &reader),
        StatusCode::OK,
        "the document",
    )
    .await;
    assert_eq!(common::etag_uid(&headers), uid, "the version is unchanged");

    // A deletion does not say who asked for it: a client that relays may.
    let (status, _, body) = over(&app, ("DELETE", &of_version), &system(), (&uid, None)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

/// A professional who changes what the patient inserted can keep the composer. The
/// new version is the professional's, who committed it.
#[tokio::test]
async fn a_person_act_leaves_what_a_professional_changed() {
    let (_db, svc, app) = app().await;
    let (ehr, professional) = relayed_record(&svc, &app).await;
    let portal = portal(&svc).await;
    let path = format!("/ehr/{ehr}/composition");
    let act = composed_by(&json!({ "_type": "PARTY_SELF" }));
    let (headers, _) = answered(
        &app,
        with_body("POST", &path, &portal, &act),
        StatusCode::CREATED,
        "the patient's document",
    )
    .await;
    let uid = common::etag_uid(&headers);
    let of_object = format!("{path}/{}", uid.split("::").next().expect("an object id"));
    let (status, headers, body) =
        over(&app, ("PUT", &of_object), &professional, (&uid, Some(&act))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let uid = common::etag_uid(&headers);

    for (method, path, body) in [
        ("PUT", of_object, Some(&act)),
        ("DELETE", format!("{path}/{uid}"), None),
    ] {
        let (status, _, answer) = over(&app, (method, &path), &portal, (&uid, body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method}: {answer}");
        assert!(
            answer.contains("may not alter data a health professional"),
            "{method}: {answer}"
        );
    }
}

/// The patient and a representative change and delete what either of them
/// inserted, as they do under a token of their own; a document whose professional
/// was named by a patient's identifier counts as theirs.
#[tokio::test]
async fn a_person_act_replaces_and_deletes_what_a_person_inserted() {
    let (_db, svc, app) = app().await;
    let (ehr, _) = relayed_record(&svc, &app).await;
    let portal = portal(&svc).await;
    let path = format!("/ehr/{ehr}/composition");
    let own = composed_by(&json!({ "_type": "PARTY_SELF" }));
    let mothers = composed_by(&json!({ "_type": "PARTY_RELATED", "name": "R. Invented",
                                        "relationship": coded("10", "mother") }));
    let mut identified = relayed();
    identified["composer"]["identifiers"][0]["type"] = json!("Patient");
    for (first, credential, next) in [
        (&own, &portal, &mothers),
        (&mothers, &portal, &own),
        (&identified, &system(), &own),
    ] {
        let (headers, _) = answered(
            &app,
            with_body("POST", &path, credential, first),
            StatusCode::CREATED,
            "the first version",
        )
        .await;
        let uid = common::etag_uid(&headers);
        let object = uid.split("::").next().expect("an object id");
        let (status, headers, body) = over(
            &app,
            ("PUT", &format!("{path}/{object}")),
            &portal,
            (&uid, Some(next)),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let uid = common::etag_uid(&headers);

        answered(
            &app,
            with_body(
                "POST",
                &format!("/ehr/{ehr}/contribution"),
                &portal,
                &replacement(&own, &uid),
            ),
            StatusCode::CREATED,
            "the CONTRIBUTION",
        )
        .await;
        let uid = format!("{}::3", uid.strip_suffix("::2").expect("a second version"));
        let of_version = format!("{path}/{uid}");
        let (status, _, body) = over(&app, ("DELETE", &of_version), &portal, (&uid, None)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }
}

/// The origin `person` admits documents alone, whoever wrote the rest of the record.
#[tokio::test]
async fn a_client_of_persons_alone_writes_no_directory_status_or_tags() {
    let (_db, svc, app) = app().await;
    let (ehr, _) = relayed_record(&svc, &app).await;
    let portal = portal(&svc).await;
    let root = format!("/ehr/{ehr}");
    let folder = json!({ "_type": "FOLDER", "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-FOLDER.generic.v1" } },
        "name": { "_type": "DV_TEXT", "value": "directory" } });
    let directory = format!("{root}/directory");
    let refused = |(status, _, body): (StatusCode, http::HeaderMap, String), what: &str| {
        assert_eq!(status, StatusCode::FORBIDDEN, "{what}: {body}");
        assert!(body.contains("admits COMPOSITIONs alone"), "{what}: {body}");
    };
    let sent = |method, path: &str, body: &Value| with_body(method, path, &portal, body).build();
    refused(
        common::send(&app, sent("POST", &directory, &folder)).await,
        "a first FOLDER",
    );
    let (headers, _) = answered(
        &app,
        with_body("POST", &directory, &system(), &folder),
        StatusCode::CREATED,
        "the FOLDER of a client that relays",
    )
    .await;
    let uid = common::etag_uid(&headers);
    refused(
        over(&app, ("PUT", &directory), &portal, (&uid, Some(&folder))).await,
        "a changed FOLDER",
    );
    refused(
        over(&app, ("DELETE", &directory), &portal, (&uid, None)).await,
        "a deleted FOLDER",
    );

    let status_path = format!("{root}/ehr_status");
    let (headers, status) = answered(
        &app,
        request("GET", &status_path, &system()),
        StatusCode::OK,
        "the EHR_STATUS",
    )
    .await;
    let uid = common::etag_uid(&headers);
    let status: Value = serde_json::from_str(&status).expect("an EHR_STATUS");
    refused(
        over(&app, ("PUT", &status_path), &portal, (&uid, Some(&status))).await,
        "the EHR_STATUS",
    );

    let documents = format!("{root}/composition");
    let act = composed_by(&json!({ "_type": "PARTY_SELF" }));
    let (headers, _) = answered(
        &app,
        with_body("POST", &documents, &portal, &act),
        StatusCode::CREATED,
        "the patient's document",
    )
    .await;
    let uid = common::etag_uid(&headers);
    let object = uid.split("::").next().expect("an object id");
    let tags = json!([{ "key": "reviewed", "value": "yes" }]);
    refused(
        common::send(
            &app,
            sent("PUT", &format!("{documents}/{object}/tags"), &tags),
        )
        .await,
        "the item tags",
    );
    let tagged = with_body("POST", &documents, &portal, &act)
        .header("openehr-item-tag", "key=\"reviewed\",value=\"yes\"");
    refused(
        common::send(&app, tagged.build()).await,
        "the item tags of a header",
    );
    // The EHR such a client opens has its first EHR_STATUS.
    crate::binding_commits_http::ehr(&app, &portal).await;
}

/// A `PARTY_SELF` is the subject of the record, so its reference names nobody else.
#[tokio::test]
async fn a_self_that_refers_to_another_is_refused() {
    let (_db, svc, app) = app().await;
    let (nameless, _) = relayed_record(&svc, &app).await;
    let portal = portal(&svc).await;
    let subject = uuid::Uuid::from_u128(0x8822);
    let theirs = common::person_ehr(&svc, subject).await;
    let referring = |person: uuid::Uuid| {
        composed_by(&json!({ "_type": "PARTY_SELF", "external_ref": {
            "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
            "id": { "_type": "HIER_OBJECT_ID", "value": person.to_string() } } }))
    };
    let stranger = uuid::Uuid::from_u128(0x8823);
    for (ehr, person, expected) in [
        (&theirs, subject, StatusCode::CREATED),
        (&theirs, stranger, StatusCode::UNPROCESSABLE_ENTITY),
        (&nameless, subject, StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let path = format!("/ehr/{ehr}/composition");
        let (_, body) = answered(
            &app,
            with_body("POST", &path, &portal, &referring(person)),
            expected,
            "a PARTY_SELF with a reference",
        )
        .await;
        assert_eq!(
            body.contains("COMPOSITION.composer.external_ref"),
            expected != StatusCode::CREATED,
            "{body}"
        );
    }
}
