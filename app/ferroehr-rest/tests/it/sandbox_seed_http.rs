// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The sandbox seed's archetype-library walk against the upload it drives.
//!
//! The seed walk counts an upload answer as refused by the `refused_status` of
//! `scripts/sandbox/seed/manifest.json`, so this test holds that pin to the
//! status the upload answers, and posts the seed bodies through the router the
//! way `reseed.sh` renders them.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use axum::Router;
use http::{StatusCode, header};
use serde_json::{Value, json};

use crate::common;

const BASE: &str = "/ferroehr/rest/openehr/v1";

/// A library file the AOM2 validator refuses on VCARM: it constrains
/// `property` on `DV_QUANTITY`, which RM 1.2.0 does not define.
const REFUSED: &str = "openEHR-EHR-CLUSTER.ambient_oxygen.v1.0.0.adls";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The sandbox seed manifest.
fn manifest() -> Value {
    serde_json::from_str(&seed_file("manifest.json")).expect("the sandbox seed manifest is JSON")
}

/// The manifest's archetype-library pin.
fn library_pin() -> Value {
    manifest()["adl2"]["archetype_library"].clone()
}

/// A file under `scripts/sandbox/seed/`, named as the manifest names it.
fn seed_file(relative: &str) -> String {
    std::fs::read_to_string(repo_root().join("scripts/sandbox/seed").join(relative))
        .unwrap_or_else(|e| panic!("read the seed file {relative}: {e}"))
}

/// The seed body `relative` with each placeholder replaced, as `reseed.sh`
/// renders it.
fn render(relative: &str, substitutions: &[(&str, &str)]) -> String {
    substitutions
        .iter()
        .fold(seed_file(relative), |body, (from, to)| {
            body.replace(from, to)
        })
}

/// The manifest string at `pointer`.
fn manifest_str<'a>(manifest: &'a Value, pointer: &str) -> &'a str {
    manifest
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("the manifest names {pointer}"))
}

/// Sends a JSON `body` to `uri` and returns the status, the object id the
/// `ETag` names, and the response body.
async fn send_seed(
    app: &Router,
    method: &str,
    uri: String,
    body: String,
    if_match: Option<&str>,
) -> (StatusCode, Option<String>, String) {
    let mut request = common::req(method, uri).json(body);
    if let Some(version) = if_match {
        request = request.if_match(format!("\"{version}\""));
    }
    let (status, headers, body) = common::send(app, request.build()).await;
    let object_id = common::header(&headers, header::ETAG).map(|_| {
        let uid = common::etag_uid(&headers);
        uid.split("::").next().expect("an ETag uid").to_owned()
    });
    (status, object_id, body)
}

/// Creates the EHR of `subject` from the seed status body `status`, as step 5
/// of `reseed.sh` does, and returns its id.
async fn seeded_ehr(app: &Router, manifest: &Value, subject: &str, status: &str) -> String {
    let namespace = manifest_str(manifest, "/subject_namespace");
    let body = render(
        status,
        &[("__SUBJECT_ID__", subject), ("__SUBJECT_NS__", namespace)],
    );
    let (code, ehr, body) = send_seed(app, "POST", format!("{BASE}/ehr"), body, None).await;
    assert_eq!(code, StatusCode::CREATED, "ehr create {subject}: {body}");
    ehr.expect("the EHR create answers an ETag")
}

/// Creates the EHR of the manifest's `entry` at its fixed `ehr_id` from its
/// first status body, as step 5 of `reseed.sh` does, and returns the id the
/// create answers.
async fn seeded_ehr_at(app: &Router, manifest: &Value, entry: &Value) -> String {
    let subject = manifest_str(entry, "/subject");
    let body = render(
        manifest_str(entry, "/status"),
        &[
            ("__SUBJECT_ID__", subject),
            (
                "__SUBJECT_NS__",
                manifest_str(manifest, "/subject_namespace"),
            ),
        ],
    );
    let ehr_id = manifest_str(entry, "/ehr_id");
    let (code, ehr, body) = send_seed(app, "PUT", format!("{BASE}/ehr/{ehr_id}"), body, None).await;
    assert_eq!(code, StatusCode::CREATED, "ehr create {subject}: {body}");
    ehr.expect("the EHR create answers an ETag")
}

/// Step 8 of the walk: the EHR of `entry` takes its `final_status`, when the
/// manifest gives it one, as the second `EHR_STATUS` version.
async fn apply_final_status(app: &Router, manifest: &Value, entry: &Value) {
    let Some(final_status) = entry.get("final_status").and_then(Value::as_str) else {
        return;
    };
    let subject = manifest_str(entry, "/subject");
    let ehr = manifest_str(entry, "/ehr_id");
    let read = common::req("GET", format!("{BASE}/ehr/{ehr}/ehr_status")).build();
    let (status, headers, body) = common::send(app, read).await;
    assert_eq!(status, StatusCode::OK, "ehr_status read {subject}: {body}");
    let current = common::etag_uid(&headers);
    let body = render(
        final_status,
        &[
            ("__SUBJECT_ID__", subject),
            (
                "__SUBJECT_NS__",
                manifest_str(manifest, "/subject_namespace"),
            ),
        ],
    );
    let (status, _id, body) = send_seed(
        app,
        "PUT",
        format!("{BASE}/ehr/{ehr}/ehr_status"),
        body,
        Some(&current),
    )
    .await;
    assert!(
        matches!(status, StatusCode::OK | StatusCode::NO_CONTENT),
        "ehr_status update {subject}: {status} {body}"
    );
}

/// The EHR entries of the manifest.
fn manifest_ehrs(manifest: &Value) -> &[Value] {
    manifest["ehrs"]
        .as_array()
        .expect("the manifest lists EHRs")
}

/// The manifest's ADL 1.4 template entry whose slug is `slug`.
fn template_entry<'a>(manifest: &'a Value, slug: &str) -> &'a Value {
    manifest["adl14_templates"]
        .as_array()
        .expect("the manifest lists ADL 1.4 templates")
        .iter()
        .find(|entry| entry["slug"].as_str() == Some(slug))
        .unwrap_or_else(|| panic!("the manifest names the template entry {slug}"))
}

/// The EHR slots an entry of the manifest commits into.
fn slots(entry: &Value) -> Vec<usize> {
    entry["ehrs"]
        .as_array()
        .expect("the entry names its EHRs")
        .iter()
        .map(|slot| usize::try_from(slot.as_u64().expect("an EHR slot")).expect("a slot in range"))
        .collect()
}

/// The launch set (#7452, #7502): every demo EHR names its own lower-case
/// UUID, and `PUT /ehr/{ehr_id}` creates it at exactly that id, so the
/// launcher lists the same EHRs after every wipe.
#[tokio::test]
async fn the_seed_creates_every_demo_ehr_at_its_fixed_id() {
    let manifest = manifest();
    let (_pg, app) = common::app(common::api_config(false)).await;
    let mut seen = BTreeSet::new();
    for entry in manifest_ehrs(&manifest) {
        let ehr_id = manifest_str(entry, "/ehr_id");
        let parsed = uuid::Uuid::parse_str(ehr_id).expect("the ehr_id is a UUID");
        assert_eq!(
            parsed.hyphenated().to_string(),
            ehr_id,
            "the ehr_id is a lower-case hyphenated UUID"
        );
        assert!(seen.insert(ehr_id), "the ehr_id {ehr_id} is named once");

        let created = seeded_ehr_at(&app, &manifest, entry).await;
        assert_eq!(created, ehr_id, "the EHR is created at its fixed id");
        let read = common::req("GET", format!("{BASE}/ehr/{ehr_id}")).build();
        let (status, body) = common::send_json(&app, read).await;
        assert_eq!(status, StatusCode::OK, "ehr read {ehr_id}: {body}");
        assert_eq!(body["ehr_id"]["value"].as_str(), Some(ehr_id), "{body}");
    }
    assert!(
        (24..=30).contains(&seen.len()),
        "the launch set holds 24 to 30 demo EHRs, not {}",
        seen.len()
    );
}

/// The end of the walk: every EHR's `EHR_STATUS` carries the flags of its
/// last status body, the one `deploy/hosted/README.md` lists for it.
#[tokio::test]
async fn the_seed_ends_every_ehr_status_on_its_last_status_body() {
    let manifest = manifest();
    let (_pg, app) = common::app(common::api_config(false)).await;
    for entry in manifest_ehrs(&manifest) {
        seeded_ehr_at(&app, &manifest, entry).await;
        apply_final_status(&app, &manifest, entry).await;

        let last = entry
            .get("final_status")
            .unwrap_or(&entry["status"])
            .as_str()
            .expect("a status body");
        let want: Value = serde_json::from_str(&seed_file(last)).expect("a JSON status body");
        let ehr = manifest_str(entry, "/ehr_id");
        let read = common::req("GET", format!("{BASE}/ehr/{ehr}/ehr_status")).build();
        let (status, body) = common::send_json(&app, read).await;
        assert_eq!(status, StatusCode::OK, "ehr_status read {ehr}: {body}");
        for flag in ["is_queryable", "is_modifiable"] {
            assert_eq!(
                body[flag], want[flag],
                "{ehr} ends with {flag} of {last}: {body}"
            );
        }
    }
}

/// The deceased patients (#7502, #7511): each death is a composition of
/// FerroEHR's demo death template, with the death summary and the cause of
/// death in free text, committed into the EHR before its last status. The one
/// who died long ago ends not modifiable, which RM EHR IM 1.1.0 section 4.5
/// names for a patient's death, and refuses a write; the one who died
/// recently still takes one.
#[tokio::test]
async fn the_seed_records_each_death_and_closes_the_record_of_the_long_ago_one() {
    let manifest = manifest();
    let (_pg, app) = common::app(common::api_config(false)).await;
    let mut closed = 0;
    let mut uploaded = Vec::new();
    for slug in ["death-recent", "death-long-ago", "death-infant"] {
        let template = template_entry(&manifest, slug);
        let file = manifest_str(template, "/file");
        assert_eq!(
            file, "scripts/sandbox/seed/templates/demo-death.opt",
            "{slug} is recorded in the demo death template"
        );
        if !uploaded.contains(&file) {
            let opt = std::fs::read_to_string(repo_root().join(file))
                .unwrap_or_else(|e| panic!("read the template of {slug}: {e}"));
            let upload = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
                .header(header::CONTENT_TYPE, "application/xml")
                .body(opt)
                .build();
            let (status, body) = common::send_body(&app, upload).await;
            assert_eq!(status, StatusCode::CREATED, "template of {slug}: {body}");
            uploaded.push(file);
        }
        let death = std::fs::read_to_string(repo_root().join(manifest_str(template, "/example")))
            .unwrap_or_else(|e| panic!("read the death of {slug}: {e}"));
        let record: Value = serde_json::from_str(&death).expect("the death is JSON");
        assert_eq!(
            record.pointer("/archetype_details/template_id/value"),
            Some(&Value::from("FerroEHR demo death record")),
            "{slug} names the demo death template"
        );
        for coded in ["SNOMED", "LOINC", "ICD"] {
            assert!(
                !death.contains(coded),
                "{slug} records its causes in free text, with no {coded} code"
            );
        }
        for archetype in [
            "openEHR-EHR-EVALUATION.death_summary.v1",
            "openEHR-EHR-EVALUATION.cause_of_death.v1",
        ] {
            assert!(
                death.contains(&format!("\"{archetype}\"")),
                "{slug} records {archetype}: {record}"
            );
        }

        for slot in slots(template) {
            let entry = &manifest_ehrs(&manifest)[slot];
            let ehr = seeded_ehr_at(&app, &manifest, entry).await;
            let commit = |body: String| {
                send_seed(
                    &app,
                    "POST",
                    format!("{BASE}/ehr/{ehr}/composition"),
                    body,
                    None,
                )
            };
            let (status, _id, body) = commit(death.clone()).await;
            assert_eq!(status, StatusCode::CREATED, "the death of {slug}: {body}");

            apply_final_status(&app, &manifest, entry).await;
            let (status, _id, body) = commit(death.clone()).await;
            if slug == "death-long-ago" {
                assert_eq!(
                    status,
                    StatusCode::CONFLICT,
                    "the record of {slug} is closed after the death: {body}"
                );
                closed += 1;
            } else {
                assert_eq!(
                    status,
                    StatusCode::CREATED,
                    "the record of {slug} takes writes: {body}"
                );
            }
        }
    }
    assert_eq!(closed, 1, "exactly one deceased patient's record is closed");
}

/// Step 5 of the walk: the `PERSON` of every demo EHR, rendered with its record
/// subject and with the birth dates that count back from the run, is created
/// before that EHR, and each record then names its patient.
#[tokio::test]
async fn the_seed_names_every_patient_before_the_record() {
    let manifest = manifest();
    let namespace = manifest_str(&manifest, "/subject_namespace");
    // `reseed.sh` counts `__DATE:<days>__` from midnight UTC of the run.
    let today = jiff::civil::date(1970, 1, 1)
        .checked_add(jiff::Span::new().days(jiff::Timestamp::now().as_second().div_euclid(86_400)))
        .expect("today is a date in range");
    let (_pg, app) = common::app(common::api_config(true)).await;
    for entry in manifest_ehrs(&manifest) {
        let file = manifest_str(entry, "/person");
        let mut body: Value = serde_json::from_str(&seed_file(file)).expect("a JSON party");
        world_tokens(&mut body, &manifest, namespace, today);
        let (status, _id, response) = send_seed(
            &app,
            "POST",
            format!("{BASE}/demographic/person"),
            body.to_string(),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "patient {file}: {response}");

        let ehr_id = seeded_ehr_at(&app, &manifest, entry).await;
        let status = common::get(&format!("{BASE}/ehr/{ehr_id}/ehr_status"));
        let (status, read) = common::send_json(&app, status).await;
        assert_eq!(status, StatusCode::OK, "the status of {file}: {read}");
        let named = json!({
            "q": "SELECT p/name/value FROM PERSON p WHERE p/details/items/value/id = $id",
            "query_parameters": { "id": read["subject"]["external_ref"]["id"]["value"] }
        });
        let query = common::req("POST", format!("{BASE}/query/aql"))
            .json(named.to_string())
            .build();
        let (status, about) = common::send_json(&app, query).await;
        assert_eq!(status, StatusCode::OK, "the subject of {file}: {about}");
        assert_eq!(
            about["rows"],
            json!([[body["name"]["value"]]]),
            "the record names the patient of {file}: {about}"
        );
    }
}

/// Replaces the world tokens a patient body carries, as `reseed.sh`
/// `world_body` does: `__SUBJECT_NS__`, `__SUBJECT_ID:<n>__` (the n-th EHR's
/// subject) and `__DATE:<days>__` (the UTC date that many days from `today`).
fn world_tokens(value: &mut Value, manifest: &Value, namespace: &str, today: jiff::civil::Date) {
    match value {
        Value::String(text) => {
            if text == "__SUBJECT_NS__" {
                namespace.clone_into(text);
            } else if let Some(slot) = token(text, "__SUBJECT_ID:") {
                let slot: usize = slot.parse().expect("an EHR slot");
                manifest_str(&manifest_ehrs(manifest)[slot], "/subject").clone_into(text);
            } else if let Some(days) = token(text, "__DATE:") {
                let days: i64 = days.parse().expect("a day count");
                *text = today
                    .checked_add(jiff::Span::new().days(days))
                    .expect("a date in range")
                    .to_string();
            }
        }
        Value::Array(items) => {
            for item in items {
                world_tokens(item, manifest, namespace, today);
            }
        }
        Value::Object(members) => {
            for member in members.values_mut() {
                world_tokens(member, manifest, namespace, today);
            }
        }
        _ => {}
    }
}

/// The argument of the whole-string token `<prefix><argument>__`.
fn token<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.strip_prefix(prefix)?.strip_suffix("__")
}

/// The upload declares only 201, 400 and 409
/// (`operations/definition_template_adl2_upload.yaml`), so a library archetype
/// AOM2 refuses is a `400`, and the seed counts exactly that status as a
/// refusal (#5044: it counted `422`, and the v5.6.3 reseed stopped at the
/// first refused file).
#[tokio::test]
async fn the_seed_counts_a_refused_library_archetype_on_the_status_the_upload_answers() {
    let pin = library_pin();
    let root = pin["root"]
        .as_str()
        .expect("the manifest names the library root");
    let source = std::fs::read_to_string(repo_root().join(root).join("cluster").join(REFUSED))
        .expect("read the refused library archetype");

    let (_pg, app) = common::app(common::api_config(false)).await;
    let req = common::req("POST", format!("{BASE}/definition/template/adl2"))
        .header(header::CONTENT_TYPE, "text/plain")
        .prefer_representation()
        .body(source)
        .build();
    let (status, problem) = common::send_json(&app, req).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{problem}");
    let errors = problem
        .get("errors")
        .and_then(Value::as_array)
        .expect("the problem carries its violations in errors");
    assert!(
        errors.iter().any(|e| e["path"].as_str() == Some("VCARM")),
        "{REFUSED} is refused on VCARM: {errors:?}"
    );
    assert_eq!(
        pin["refused_status"].as_u64(),
        Some(u64::from(status.as_u16())),
        "the manifest's refused_status, which reseed.sh counts as a library refusal, \
         is the status the upload answers for a refused archetype: {problem}"
    );
}

/// Step 7 of the walk: the directory every seeded EHR receives, over the first
/// three compositions committed into it, is created (#5053: the v5.6.3 reseed
/// stopped here with a `422`, every FOLDER naming an archetype in
/// `archetype_node_id` and none carrying `archetype_details`, which
/// `locatable.adoc` `Archetyped_valid` makes non-Void at an archetype root).
#[tokio::test]
async fn the_seed_directory_is_created_in_a_seeded_ehr() {
    let manifest = manifest();
    let (_pg, app) = common::app(common::api_config(false)).await;
    let upload = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(header::CONTENT_TYPE, "application/xml")
        .body(common::ips_opt_xml())
        .build();
    let (status, body) = common::send_body(&app, upload).await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");

    let ehr = seeded_ehr(
        &app,
        &manifest,
        manifest_str(&manifest, "/ehrs/0/subject"),
        manifest_str(&manifest, "/ehrs/0/status"),
    )
    .await;
    let mut compositions = Vec::new();
    for _ in 0..3 {
        let (status, id, body) = send_seed(
            &app,
            "POST",
            format!("{BASE}/ehr/{ehr}/composition"),
            common::ips_canonical_composition().to_string(),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "composition commit: {body}");
        compositions.push(id.expect("the commit answers an ETag"));
    }

    let folder = render(
        manifest_str(&manifest, "/directory/folder"),
        &[
            ("__COMPOSITION_1__", &compositions[0]),
            ("__COMPOSITION_2__", &compositions[1]),
            ("__COMPOSITION_3__", &compositions[2]),
        ],
    );
    let (status, _id, body) = send_seed(
        &app,
        "POST",
        format!("{BASE}/ehr/{ehr}/directory"),
        folder,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "directory create: {body}");
}

/// Step 8 of the walk: each EHR the manifest gives a `final_status` takes it
/// as the second `EHR_STATUS` version.
#[tokio::test]
async fn the_seed_final_ehr_statuses_are_accepted() {
    let manifest = manifest();
    let namespace = manifest_str(&manifest, "/subject_namespace");
    let (_pg, app) = common::app(common::api_config(false)).await;
    let ehrs = manifest["ehrs"]
        .as_array()
        .expect("the manifest lists EHRs");
    let finals: Vec<&Value> = ehrs
        .iter()
        .filter(|e| e.get("final_status").is_some())
        .collect();
    assert!(
        !finals.is_empty(),
        "the manifest gives some EHR a final status"
    );
    for entry in finals {
        let subject = manifest_str(entry, "/subject");
        let ehr = seeded_ehr(&app, &manifest, subject, manifest_str(entry, "/status")).await;
        let read = common::req("GET", format!("{BASE}/ehr/{ehr}/ehr_status")).build();
        let (status, headers, body) = common::send(&app, read).await;
        assert_eq!(status, StatusCode::OK, "ehr_status read {subject}: {body}");
        let current = common::etag_uid(&headers);
        let final_status = render(
            manifest_str(entry, "/final_status"),
            &[("__SUBJECT_ID__", subject), ("__SUBJECT_NS__", namespace)],
        );
        let (status, _id, body) = send_seed(
            &app,
            "PUT",
            format!("{BASE}/ehr/{ehr}/ehr_status"),
            final_status,
            Some(&current),
        )
        .await;
        assert!(
            matches!(status, StatusCode::OK | StatusCode::NO_CONTENT),
            "ehr_status update {subject}: {status} {body}"
        );
    }
}

/// Step 9 of the walk: every seeded person, role and party relationship is
/// created, the roles and relationships naming the persons created before
/// them.
#[tokio::test]
async fn the_seed_demographic_parties_are_created() {
    let manifest = manifest();
    let demographics = &manifest["demographics"];
    let (_pg, app) = common::app(common::api_config(false)).await;

    let mut persons = Vec::new();
    for file in demographics["persons"].as_array().expect("persons") {
        let file = file.as_str().expect("a person file");
        let (status, id, body) = send_seed(
            &app,
            "POST",
            format!("{BASE}/demographic/person"),
            seed_file(file),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "person {file}: {body}");
        persons.push(id.expect("the person create answers an ETag"));
    }
    let person = |entry: &Value, key: &str| -> String {
        let index = entry[key].as_u64().expect("a person index");
        persons[usize::try_from(index).expect("an index")].clone()
    };

    for entry in demographics["roles"].as_array().expect("roles") {
        let file = manifest_str(entry, "/file");
        let body = render(file, &[("__PERFORMER__", &person(entry, "performer"))]);
        let (status, _id, body) =
            send_seed(&app, "POST", format!("{BASE}/demographic/role"), body, None).await;
        assert_eq!(status, StatusCode::CREATED, "role {file}: {body}");
    }

    for entry in demographics["relationships"]
        .as_array()
        .expect("relationships")
    {
        let file = manifest_str(entry, "/file");
        let body = render(
            file,
            &[
                ("__SOURCE__", &person(entry, "source")),
                ("__TARGET__", &person(entry, "target")),
            ],
        );
        let (status, _id, body) = send_seed(
            &app,
            "POST",
            format!("{}/demographic/party_relationship", common::EXT),
            body,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "relationship {file}: {body}");
    }
}

/// Step 10 of the walk: every seeded AQL query is stored under its name and
/// version.
#[tokio::test]
async fn the_seed_stored_queries_are_stored() {
    let manifest = manifest();
    let (_pg, app) = common::app(common::api_config(false)).await;
    for entry in manifest["stored_queries"]
        .as_array()
        .expect("stored queries")
    {
        let name = manifest_str(entry, "/name");
        let version = manifest_str(entry, "/version");
        let store = common::req("PUT", format!("{BASE}/definition/query/{name}/{version}"))
            .header(header::CONTENT_TYPE, "text/plain")
            .body(seed_file(manifest_str(entry, "/file")))
            .build();
        let (status, body) = common::send_body(&app, store).await;
        assert!(
            matches!(status, StatusCode::OK | StatusCode::CREATED),
            "query {name}: {status} {body}"
        );
    }
}
