// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What of one record a person and a representative on a Basic login are shown
//! and may change (#8555).
//!
//! The person's directives bind the representative in every read of the record,
//! its access log among them (EHDS Art. 4(2), 8 and 9), a delay of the person's
//! own access binds both (Art. 3(3)), and neither changes what a professional
//! inserted (Art. 5, `docs/law/eu/ehds/text.html`). Driven through the assembled
//! router over a real `PostgreSQL` 18. No openEHR spec governs who reads an
//! access log or tags what: our own design.

use ferroehr::ids::VoId;
use ferroehr::policy_register::Register;
use ferroehr::service::demographic::types::PartyKind;
use http::StatusCode;
use serde_json::{Value, json};

use crate::access_evaluator_http::{directive, naming};
use crate::access_log_reads_http::{
    BASIC_CHILD, BASIC_PARENT, BASIC_STAFF, Fixture, STAFF, entries, fixture, get, log_of, root,
    stored, token_with_role,
};
use crate::basic_person_scopes_http::{
    NOT_SUBJECT, PATIENT, READ, UNRECORDED, asked, assert_refused, hold, sent, set_access,
};
use crate::common::{self, BASE, EXT, FHIR};
use crate::hospital::world::coded_in;
use crate::party_binding_http::{person, uid, vo, write};
use crate::portal_representatives_http::{
    PARENT, PORTAL, child, ehr_naming, interval, record, representation,
};

/// The object id of the version `uid`.
pub(crate) fn object(uid: &str) -> &str {
    uid.split("::").next().expect("an object id")
}

/// The fixture with the IPS template stored and [`PATIENT`] held by both
/// logins.
pub(crate) async fn prepared() -> Fixture {
    let fx = fixture().await;
    let opt = ("application/xml", common::ips_opt_xml());
    let uri = format!("{BASE}/definition/template/adl1.4");
    let (status, body) = sent(&fx, ("POST", &uri), "root", None, opt).await;
    assert_eq!(status, StatusCode::CREATED, "the template: {body}");
    for person in [fx.parent, fx.child] {
        hold(&fx, person, PATIENT, None).await;
    }
    fx
}

/// The IPS composition without its uid, composed by `composer` when given.
pub(crate) fn summary(composer: Option<Value>) -> Value {
    let mut body = common::ips_canonical_composition();
    let members = body.as_object_mut().expect("a composition");
    members.remove("uid");
    if let Some(composer) = composer {
        members.insert("composer".to_owned(), composer);
    }
    body
}

/// The composer `user` names themself as.
fn themself(user: &str) -> Value {
    if user == BASIC_CHILD {
        return json!({ "_type": "PARTY_SELF" });
    }
    json!({ "_type": "PARTY_RELATED", "name": "Bea",
        "relationship": { "_type": "DV_CODED_TEXT", "value": "mother",
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "10" } } })
}

/// The answer to the commit of `body` to `ehr` as `user`, and the uid of the
/// version when it committed.
async fn committed(fx: &Fixture, user: &str, ehr: &str, body: &Value) -> (StatusCode, String) {
    let request = common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
        .auth(&common::basic_credential(user))
        .accept("application/json")
        .json(body.to_string())
        .build();
    let (status, headers, text) = common::send(&fx.app, request).await;
    if status == StatusCode::CREATED {
        return (status, common::etag_uid(&headers));
    }
    (status, text)
}

/// The uid of the IPS composition the administrator commits to `ehr`.
pub(crate) async fn inserted(fx: &Fixture, ehr: &str) -> String {
    let (status, uid) = committed(fx, "root", ehr, &summary(None)).await;
    assert_eq!(status, StatusCode::CREATED, "{uid}");
    uid
}

/// A data scope of the composition `vo` alone.
pub(crate) fn only(vo: &str) -> Value {
    json!([{ "objects": [{ "_type": "OBJECT_REF", "namespace": "local",
        "type": "VERSIONED_COMPOSITION",
        "id": { "_type": "HIER_OBJECT_ID", "value": vo } }] }])
}

/// The compositions a query of `user` over the child's EHR lists.
async fn listed(fx: &Fixture, user: &str) -> Vec<String> {
    let aql = urlencoding::encode("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c");
    let uri = format!("{BASE}/query/aql?ehr_id={}&q={aql}", fx.ehr);
    let (status, page) = get(&fx.app, &uri, &common::basic_credential(user)).await;
    assert_eq!(status, StatusCode::OK, "{user}: {page}");
    let mut found: Vec<String> = page["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row[0].as_str().map(str::to_owned))
        .collect();
    found.sort_unstable();
    found
}

/// The id of the CONTRIBUTION that committed the version `uid`, read as the
/// administrator, who then reads the CONTRIBUTION itself.
async fn contribution_read(fx: &Fixture, uid: &str) -> String {
    let versions = format!("{BASE}/ehr/{}/versioned_composition", fx.ehr);
    let uri = format!("{versions}/{}/version/{uid}", object(uid));
    let (status, version) = get(&fx.app, &uri, &root()).await;
    assert_eq!(status, StatusCode::OK, "{version}");
    let id = version["contribution"]["id"]["value"].as_str();
    let id = id.expect("a contribution id").to_owned();
    let uri = format!("{BASE}/ehr/{}/contribution/{id}", fx.ehr);
    let (status, body) = get(&fx.app, &uri, &root()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    id
}

/// The log of the child's EHR as `credential` reads it.
pub(crate) async fn log(fx: &Fixture, credential: &str, condition: Option<&str>) -> Value {
    let (status, page) = get(&fx.app, &log_of(&fx.ehr, condition), credential).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page
}

/// Whether `entry` records an access that was not granted.
fn ungranted(entry: &Value) -> bool {
    entry["outcome"]["result"]["value"] != json!("granted")
}

/// Whether `entry` records an update, which here the child's change of their
/// access settings alone is.
fn updates(entry: &Value) -> bool {
    entry["action"]["value"] == json!("update")
}

/// A record of which the child keeps one composition from the parent.
pub(crate) struct Kept {
    pub(crate) fx: Fixture,
    /// The composition both read.
    pub(crate) open: String,
    /// The one the child keeps from the parent.
    pub(crate) own: String,
    /// The CONTRIBUTION of each.
    contributions: [String; 2],
    /// The CONTRIBUTION by which the child keeps it.
    settings: String,
}

/// The child restricts one of two compositions a professional wrote and read,
/// and the parent then asks for both and for one that never was.
pub(crate) async fn kept() -> Kept {
    let fx = prepared().await;
    let open = inserted(&fx, &fx.ehr).await;
    let own = inserted(&fx, &fx.ehr).await;
    let contributions = [
        contribution_read(&fx, &open).await,
        contribution_read(&fx, &own).await,
    ];
    let restriction = json!({ "applies_to": naming(fx.parent.0), "data": only(object(&own)) });
    let restriction = directive("restriction", "deny", &restriction);
    let settings = common::directive_settings(&[restriction]);
    let (status, body) = set_access(&fx, BASIC_CHILD, &fx.ehr, &settings).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let change: Value = serde_json::from_str(&body).expect("the CONTRIBUTION");
    let settings = change["uid"]["value"].as_str();
    let settings = settings.expect("a contribution id").to_owned();

    let read = |uid: &str| format!("{BASE}/ehr/{}/composition/{}", fx.ehr, object(uid));
    let never = uuid::Uuid::now_v7().to_string();
    for (uid, expected) in [
        (open.as_str(), StatusCode::OK),
        (own.as_str(), StatusCode::NOT_FOUND),
        (never.as_str(), StatusCode::NOT_FOUND),
    ] {
        let (status, body) = asked(&fx, &read(uid), BASIC_PARENT).await;
        assert_eq!(status, expected, "the parent asks for {uid}: {body}");
    }
    let (status, body) = asked(&fx, &read(&own), BASIC_CHILD).await;
    assert_eq!(status, StatusCode::OK, "the child reads it: {body}");
    let both = listed(&fx, "root").await;
    assert_eq!(both.len(), 2, "the administrator queries both: {both:?}");
    stored(&fx.pool, 1, |entry| entry["query"]["rows"] == json!(2)).await;
    stored(&fx.pool, 1, |entry| {
        ungranted(entry) && entry["accessor"]["kind"]["value"] == json!("representative")
    })
    .await;
    Kept {
        fx,
        open,
        own,
        contributions,
        settings,
    }
}

/// A representative reads the log under the directives of the record, with a
/// Basic login and with a token, while the person and a reviewer read all of it.
#[tokio::test]
async fn the_directives_of_a_record_hold_in_its_log() {
    let kept = Box::pin(kept()).await;
    let fx = &kept.fx;
    let [of_open, of_own] = &kept.contributions;
    for credential in [
        common::basic_credential(BASIC_PARENT),
        token_with_role(Some(PARENT), &fx.ehr),
    ] {
        let page = log(fx, &credential, None).await;
        let text = page.to_string();
        for shown in [object(&kept.open), of_open] {
            assert!(text.contains(shown), "{shown} is shown: {page}");
        }
        for left_out in [object(&kept.own), of_own, &kept.settings] {
            assert!(!text.contains(left_out), "{left_out} is left out: {page}");
        }
        for entry in entries(&page) {
            assert!(!updates(entry), "the change of the settings: {entry}");
            assert!(entry.get("authorisations").is_none(), "{entry}");
            assert!(entry["query"].get("rows").is_none(), "{entry}");
            assert!(
                !ungranted(entry) || entry.get("items").is_some(),
                "an access that was not granted names what it asked for: {entry}"
            );
        }
    }
    for credential in [common::basic_credential(BASIC_CHILD), root()] {
        let page = log(fx, &credential, None).await;
        let text = page.to_string();
        for shown in [
            object(&kept.open),
            of_open,
            object(&kept.own),
            of_own,
            &kept.settings,
        ] {
            assert!(text.contains(shown), "{shown} is shown: {page}");
        }
        assert!(entries(&page).into_iter().any(ungranted), "{page}");
        assert!(entries(&page).into_iter().any(updates), "{page}");
        let counted = |entry: &Value| entry["query"]["rows"] == json!(2);
        assert!(entries(&page).into_iter().any(counted), "{page}");
    }
}

/// No condition, no selection and no page of a query tells a representative of
/// an entry that is left out.
#[tokio::test]
async fn no_query_of_the_log_tells_of_what_is_left_out() {
    let kept = Box::pin(kept()).await;
    let fx = &kept.fx;
    let parent = common::basic_credential(BASIC_PARENT);
    let child = common::basic_credential(BASIC_CHILD);
    for condition in [
        format!("l/items/version_id/value = '{}'", kept.own),
        "l/action/value = 'read' AND EXISTS l/authorisations/kind".to_owned(),
        "l/outcome/result/value = 'refused'".to_owned(),
        "l/query/rows = 2".to_owned(),
    ] {
        let page = log(fx, &parent, Some(&condition)).await;
        assert!(entries(&page).is_empty(), "{condition}: {page}");
        let page = log(fx, &child, Some(&condition)).await;
        assert!(!entries(&page).is_empty(), "{condition}: {page}");
    }

    let until = format!("{:.3}", jiff::Timestamp::now());
    let until = format!("l/time_recorded/value <= '{until}'");
    let uids = |page: &Value| -> Vec<Value> {
        entries(page)
            .iter()
            .map(|entry| entry["uid"]["value"].clone())
            .collect()
    };
    let whole = uids(&log(fx, &parent, Some(&until)).await);
    assert!(whole.len() > 2, "{whole:?}");
    let mut paged = Vec::new();
    for offset in (0..=whole.len()).step_by(2) {
        let uri = format!("{}&offset={offset}&fetch=2", log_of(&fx.ehr, Some(&until)));
        let (status, page) = get(&fx.app, &uri, &parent).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let shown = uids(&page);
        assert_eq!(
            shown.len(),
            Ord::min(2, whole.len() - offset),
            "a page is full until the last: {page}"
        );
        paged.extend(shown);
    }
    assert_eq!(paged, whole, "the pages are the whole");
}

/// Neither changes the item tags of what a professional inserted, on the object
/// or on its version, nor those of the `EHR_STATUS`; each changes those of what
/// they inserted themself (EHDS Art. 5).
#[tokio::test]
async fn neither_changes_the_tags_of_what_a_professional_inserted() {
    let fx = prepared().await;
    let theirs = inserted(&fx, &fx.ehr).await;
    let record = format!("{BASE}/ehr/{}", fx.ehr);
    let (status, current) = asked(&fx, &format!("{record}/ehr_status"), "root").await;
    assert_eq!(status, StatusCode::OK, "{current}");
    let current: Value = serde_json::from_str(&current).expect("an EHR_STATUS");
    let status_uid = current["uid"]["value"].as_str().expect("a version uid");
    let targets = [
        format!("{record}/composition/{}", object(&theirs)),
        format!("{record}/composition/{theirs}"),
        format!("{record}/ehr_status/{}", object(status_uid)),
        format!("{record}/ehr_status/{status_uid}"),
    ];
    let tags = |value: &str| {
        let tags = json!([{ "key": "follow-up", "value": value }]);
        ("application/json", tags.to_string())
    };
    for target in &targets {
        let uri = format!("{target}/tags");
        let (status, body) = sent(&fx, ("PUT", &uri), "root", None, tags("ward 3")).await;
        assert!(status.is_success(), "{uri}: {status} {body}");
    }
    for user in [BASIC_PARENT, BASIC_CHILD] {
        for target in &targets {
            let uri = format!("{target}/tags");
            for (method, uri, body) in [
                ("PUT", uri.clone(), tags("none")),
                ("PUT", uri.clone(), ("application/json", "[]".to_owned())),
                ("DELETE", format!("{uri}/follow-up"), tags("none")),
            ] {
                let answer = sent(&fx, (method, &uri), user, None, body).await;
                assert_refused(&answer, "EHDS Art. 5", &format!("{user}: {method} {uri}"));
            }
            let (status, body) = asked(&fx, &uri, user).await;
            assert_eq!(status, StatusCode::OK, "{user}: {uri}: {body}");
            assert!(body.contains("ward 3"), "{uri} stands: {body}");
        }
        let (status, own) = committed(&fx, user, &fx.ehr, &summary(Some(themself(user)))).await;
        assert_eq!(status, StatusCode::CREATED, "{user}: {own}");
        for target in [object(&own), own.as_str()] {
            let uri = format!("{record}/composition/{target}/tags");
            let (status, body) = sent(&fx, ("PUT", &uri), user, None, tags("mine")).await;
            assert!(status.is_success(), "{user}: {uri}: {status} {body}");
            let uri = format!("{uri}/follow-up");
            let (status, body) = sent(&fx, ("DELETE", &uri), user, None, tags("mine")).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{user}: {uri}: {body}");
        }
    }
}

/// What each inserts names them as its committer, whatever they send; a
/// professional is no composer of it, and they change and delete it themself.
#[tokio::test]
async fn what_each_inserts_is_recognisable_and_theirs_to_change() {
    let fx = prepared().await;
    let professional = json!({ "_type": "PARTY_IDENTIFIED", "name": "Dr Bob" });
    for (user, committer) in [(BASIC_CHILD, "PARTY_SELF"), (BASIC_PARENT, "PARTY_RELATED")] {
        let body = summary(Some(professional.clone()));
        let answer = committed(&fx, user, &fx.ehr, &body).await;
        assert_refused(&answer, "EHDS Art. 5", user);

        let body = summary(Some(themself(user)));
        let (status, uid) = committed(&fx, user, &fx.ehr, &body).await;
        assert_eq!(status, StatusCode::CREATED, "{user}: {uid}");
        let versions = format!("{BASE}/ehr/{}/versioned_composition", fx.ehr);
        let uri = format!("{versions}/{}/version/{uid}", object(&uid));
        let (status, version) = get(&fx.app, &uri, &root()).await;
        assert_eq!(status, StatusCode::OK, "{version}");
        assert_eq!(
            version["commit_audit"]["committer"]["_type"], committer,
            "{user}: {version}"
        );

        let uri = format!("{BASE}/ehr/{}/composition/{}", fx.ehr, object(&uid));
        let amend = common::req("PUT", &uri)
            .auth(&common::basic_credential(user))
            .accept("application/json")
            .if_match(format!("\"{uid}\""))
            .json(body.to_string())
            .build();
        let (status, headers, text) = common::send(&fx.app, amend).await;
        assert!(status.is_success(), "{user} amends: {status} {text}");
        let amended = common::etag_uid(&headers);
        let uri = format!("{BASE}/ehr/{}/composition/{amended}", fx.ehr);
        let none = ("application/json", String::new());
        let (status, body) = sent(&fx, ("DELETE", &uri), user, None, none).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{user} deletes: {body}");
    }
}

/// A folder, a CONTRIBUTION and a version of another record are refused under
/// that record and unknown under their own.
#[tokio::test]
async fn nothing_of_another_record_is_reached_by_its_id() {
    let fx = prepared().await;
    let theirs = inserted(&fx, &fx.elsewhere).await;
    let version = format!(
        "{BASE}/ehr/{}/versioned_composition/{}/version/{theirs}",
        fx.elsewhere,
        object(&theirs)
    );
    let (status, stored) = get(&fx.app, &version, &root()).await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    let contribution = stored["contribution"]["id"]["value"]
        .as_str()
        .expect("an id");
    let paths = [
        format!("contribution/{contribution}"),
        format!("composition/{theirs}"),
        format!("composition/{}", object(&theirs)),
        format!("composition/{}/tags", object(&theirs)),
        format!("versioned_composition/{}", object(&theirs)),
        format!("versioned_composition/{}/revision_history", object(&theirs)),
    ];
    for (user, code) in [(BASIC_PARENT, UNRECORDED), (BASIC_CHILD, NOT_SUBJECT)] {
        let folder = format!("{BASE}/ehr/{}/directory", fx.elsewhere);
        assert_refused(&asked(&fx, &folder, user).await, code, &folder);
        for path in &paths {
            let uri = format!("{BASE}/ehr/{}/{path}", fx.elsewhere);
            assert_refused(
                &asked(&fx, &uri, user).await,
                code,
                &format!("{user}: {uri}"),
            );
            let uri = format!("{BASE}/ehr/{}/{path}", fx.ehr);
            let (status, body) = asked(&fx, &uri, user).await;
            assert!(status.is_client_error(), "{user}: {uri}: {status} {body}");
            assert!(!body.contains("Dr "), "{user}: {uri}: {body}");
        }
    }
}

/// An import writes what others committed, so neither imports into the record
/// they reach, nor tries it.
#[tokio::test]
async fn neither_imports_an_extract() {
    let fx = prepared().await;
    let import = format!("{EXT}/message/import");
    for user in [BASIC_PARENT, BASIC_CHILD] {
        for uri in [
            format!("{import}/{}", fx.ehr),
            format!("{import}?ehr_id={}", fx.ehr),
            format!("{import}-check?ehr_id={}", fx.ehr),
        ] {
            let extract = crate::smart_extract_http::extract(&[]).to_string();
            let body = ("application/json", extract);
            let (status, body) = sent(&fx, ("POST", &uri), user, None, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{user}: {uri}: {body}");
        }
    }
}

/// A representation that starts later opens nothing yet.
#[tokio::test]
async fn a_representation_that_starts_later_opens_nothing_yet() {
    let fx = prepared().await;
    let (later, ehr) = child(&fx.svc).await;
    let validity = interval("2100-01-01", "2100-12-31");
    let relationship = representation(fx.parent, later, "254", Some(validity));
    record(&fx.svc, &relationship).await;
    for uri in [format!("{BASE}/ehr/{ehr}"), log_of(&ehr, None)] {
        assert_refused(&asked(&fx, &uri, BASIC_PARENT).await, UNRECORDED, &uri);
    }
}

/// A representative the child lets see one composition reads, queries and
/// exports that one, and reads of no other in the log.
#[tokio::test]
async fn a_delegation_of_a_part_holds_in_every_read() {
    let fx = prepared().await;
    let part = inserted(&fx, &fx.ehr).await;
    let rest = inserted(&fx, &fx.ehr).await;
    let delegation = json!({ "applies_to": naming(fx.parent.0), "data": only(object(&part)) });
    let delegation = directive("delegation", "permit", &delegation);
    let settings = common::directive_settings(&[delegation]);
    let ehr = ferroehr::ids::EhrId(fx.ehr.parse().expect("an EHR id"));
    common::commit_access_settings(&fx.svc, ehr, settings).await;

    let read = |uid: &str| format!("{BASE}/ehr/{}/composition/{uid}", fx.ehr);
    let (status, body) = asked(&fx, &read(&part), BASIC_PARENT).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer = asked(&fx, &read(&rest), BASIC_PARENT).await;
    assert_refused(&answer, "refused-consent-denied", "the rest");
    assert_eq!(listed(&fx, BASIC_PARENT).await, std::slice::from_ref(&part));
    let mut both = vec![part.clone(), rest.clone()];
    both.sort_unstable();
    assert_eq!(listed(&fx, BASIC_CHILD).await, both);

    let export = format!("{EXT}/message/export/{}", fx.ehr);
    let (status, body) = asked(&fx, &export, BASIC_PARENT).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(object(&part)), "the export holds the part");
    assert!(!body.contains(object(&rest)), "and nothing of the rest");
    let parent = common::basic_credential(BASIC_PARENT);
    let page = log(&fx, &parent, None).await.to_string();
    assert!(page.contains(object(&part)), "{page}");
    assert!(!page.contains(object(&rest)), "{page}");
}

/// A parent of two children reaches on each request the child it names, by the
/// parameter or the header, and neither when the two name different ones.
#[tokio::test]
async fn a_parent_of_two_children_reaches_the_one_a_request_names() {
    let fx = prepared().await;
    let (second, other) = child(&fx.svc).await;
    record(&fx.svc, &representation(fx.parent, second, "254", None)).await;
    let aql = urlencoding::encode("SELECT e/ehr_id/value FROM EHR e").into_owned();
    let plain = format!("{BASE}/query/aql?q={aql}");
    for (named, header) in [(&fx.ehr, &other), (&other, &fx.ehr)] {
        for (uri, header) in [
            (format!("{plain}&ehr_id={named}"), None),
            (plain.clone(), Some(named.as_str())),
        ] {
            let none = ("application/json", String::new());
            let (status, body) = sent(&fx, ("GET", &uri), BASIC_PARENT, header, none).await;
            assert_eq!(status, StatusCode::OK, "{uri} {header:?}: {body}");
            let page: Value = serde_json::from_str(&body).expect("a result set");
            assert_eq!(page["rows"], json!([[named]]), "{uri} {header:?}");
        }
        let uri = format!("{plain}&ehr_id={named}");
        let none = ("application/json", String::new());
        let (status, body) = sent(&fx, ("GET", &uri), BASIC_PARENT, Some(header), none).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri} {header}: {body}");
    }
}

/// A person with two records, as after a merge at the patient index, and who
/// represents them reach both, each request the one it names, and a directive
/// of the one holds in that one.
#[tokio::test]
async fn a_person_with_two_records_reaches_the_one_a_request_names() {
    let fx = prepared().await;
    let (two, first, second) = two_records(&fx).await;
    hold(&fx, two, PATIENT, None).await;
    record(&fx.svc, &representation(fx.parent, two, "254", None)).await;
    let held = [inserted(&fx, &first).await, inserted(&fx, &second).await];
    let aql = urlencoding::encode("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c");
    for user in [BASIC_STAFF, BASIC_PARENT] {
        let credential = common::basic_credential(user);
        for (ehr, its, other) in [(&first, &held[0], &held[1]), (&second, &held[1], &held[0])] {
            let uri = format!("{BASE}/query/aql?ehr_id={ehr}&q={aql}");
            let (status, page) = get(&fx.app, &uri, &credential).await;
            assert_eq!(status, StatusCode::OK, "{user}: {page}");
            assert_eq!(page["rows"], json!([[its]]), "{user}: {ehr}");
            let uri = format!("{BASE}/ehr/{ehr}/composition/{other}");
            let (status, body) = asked(&fx, &uri, user).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{user}: {body}");
            let (status, page) = get(&fx.app, &log_of(ehr, None), &credential).await;
            assert_eq!(status, StatusCode::OK, "{user}: {page}");
            let page = page.to_string();
            assert!(page.contains(object(its)), "{user}: {page}");
            assert!(!page.contains(object(other)), "{user}: {page}");
        }
        let elsewhere = format!("{BASE}/ehr/{}", fx.elsewhere);
        let (status, body) = asked(&fx, &elsewhere, user).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{user}: {body}");
    }

    let restriction = json!({ "applies_to": naming(fx.parent.0), "data": only(object(&held[1])) });
    let settings = common::directive_settings(&[directive("restriction", "deny", &restriction)]);
    let (status, body) = set_access(&fx, BASIC_STAFF, &second, &settings).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let parent = common::basic_credential(BASIC_PARENT);
    for (ehr, uid, expected) in [
        (&first, &held[0], StatusCode::OK),
        (&second, &held[1], StatusCode::NOT_FOUND),
    ] {
        let uri = format!("{BASE}/ehr/{ehr}/composition/{uid}");
        let (status, body) = asked(&fx, &uri, BASIC_PARENT).await;
        assert_eq!(status, expected, "{ehr}: {body}");
        let (status, page) = get(&fx.app, &log_of(ehr, None), &parent).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let shown = page.to_string().contains(object(uid));
        assert_eq!(shown, expected == StatusCode::OK, "{ehr}: {page}");
    }
}

/// The `PERSON` of [`BASIC_STAFF`], who declares a second record subject, and the
/// EHR of each.
async fn two_records(fx: &Fixture) -> (VoId, String, String) {
    let mut body = person(PORTAL, STAFF);
    let declared = json!({ "_type": "ELEMENT", "archetype_node_id": "at0036",
        "name": coded_in("openehr_access", "record_subject"),
        "value": { "_type": "DV_IDENTIFIER", "issuer": common::TEST_SUBJECTS,
            "id": "second-record", "type": "PI" } });
    let details = body["details"]["items"].as_array_mut();
    details.expect("the details").push(declared);
    let request = write(&body, "532", None);
    let created = Box::pin(fx.svc.party_create(PartyKind::Person, request)).await;
    let two = vo(&uid(&created.expect("the PERSON commits")));
    let first = ehr_naming(&fx.svc, two).await;
    let request = common::req("POST", format!("{BASE}/ehr"))
        .auth(&root())
        .accept("application/json")
        .json(common::subject_status("second-record"))
        .build();
    let (status, headers, text) = common::send(&fx.app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    (two, first, common::etag_uid(&headers))
}

/// A composition held from the person (EHDS Art. 3(3)) is held from both, in
/// a read, a query, an export and the log.
#[tokio::test]
async fn a_delayed_composition_is_shown_to_neither() {
    let fx = prepared().await;
    turn_the_delay_on(&fx).await;
    let held = inserted(&fx, &fx.ehr).await;
    let page = log(&fx, &root(), None).await.to_string();
    assert!(page.contains(object(&held)), "the commit is recorded");
    for user in [BASIC_PARENT, BASIC_CHILD] {
        let read = format!("{BASE}/ehr/{}/composition/{held}", fx.ehr);
        let (status, body) = asked(&fx, &read, user).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{user}: {body}");
        assert!(listed(&fx, user).await.is_empty(), "{user}: a query");
        let export = format!("{EXT}/message/export/{}", fx.ehr);
        let (status, body) = asked(&fx, &export, user).await;
        assert_eq!(status, StatusCode::OK, "{user}: {body}");
        assert!(!body.contains(object(&held)), "{user}: an export");
        let page = log(&fx, &common::basic_credential(user), None).await;
        assert!(
            !page.to_string().contains(object(&held)),
            "{user}: the log: {page}"
        );
    }
}

/// Turns the delay of the person's access on for patient summaries.
async fn turn_the_delay_on(fx: &Fixture) {
    let policy = r#"{"enabled": true, "categories": ["Patient-Summaries"], "max_delay": "72h"}"#;
    delay_register(fx, 0, policy).await;
}

/// Writes `policy` as the version after `version` of the access-delay register.
pub(crate) async fn delay_register(fx: &Fixture, version: i64, policy: &str) {
    fx.svc
        .put_policy_register(Register::AccessDelay, version, policy)
        .await
        .expect("write the access-delay register");
    fx.svc
        .mirror_category_map()
        .await
        .expect("mirror the category map");
}

/// The entries of `page` that record a query over the record.
fn queries(page: &Value) -> Vec<Value> {
    let query = |entry: &&Value| entry["action"]["value"] == json!("query");
    entries(page).into_iter().filter(query).cloned().collect()
}

/// Whether `entry` shows how much its access answered.
fn counts(entry: &Value) -> bool {
    entry["query"].get("rows").is_some() || entry["outcome"].get("delivered").is_some()
}

/// The entry of a CONTRIBUTION is in the log of both once a document in it is
/// theirs to read. Where the delay may hold, an entry that names its objects shows
/// their categories, and one that does not shows no count and no category, whether
/// or not a document is held (EHDS Art. 3(3) and 9(2)).
#[tokio::test]
async fn an_entry_of_several_documents_is_shown_the_same_whatever_is_held() {
    let fx = prepared().await;
    let open = inserted(&fx, &fx.ehr).await;
    let first = contribution_read(&fx, &open).await;
    let aql = urlencoding::encode("SELECT c FROM EHR e CONTAINS COMPOSITION c");
    let all = format!("{BASE}/query/aql?ehr_id={}&q={aql}", fx.ehr);
    let (status, answer) = get(&fx.app, &all, &root()).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let child = common::basic_credential(BASIC_CHILD);
    let before = log(&fx, &child, None).await;
    let [query] = queries(&before).try_into().expect("the one query");
    assert!(counts(&query), "with the delay off: {query}");
    assert!(query["items"][0].get("categories").is_some(), "{query}");

    turn_the_delay_on(&fx).await;
    let held = inserted(&fx, &fx.ehr).await;
    let second = contribution_read(&fx, &held).await;
    let whole = log(&fx, &root(), None).await.to_string();
    assert!(whole.contains(&second), "the reviewer reads it: {whole}");

    let users = [BASIC_CHILD, BASIC_PARENT];
    let mut shown = Vec::new();
    for user in users {
        let page = log(&fx, &common::basic_credential(user), None).await;
        let text = page.to_string();
        assert!(!text.contains(&second), "{user}: {text}");
        assert!(!text.contains(object(&held)), "{user}: {text}");
        assert!(text.contains(&first), "{user}: {text}");
        assert!(!entries(&page).into_iter().any(counts), "{user}: {text}");
        let [query] = queries(&page).try_into().expect("the one query");
        assert!(query["items"][0].get("categories").is_none(), "{query}");
        shown.push(query);
    }

    let select = "SELECT l/action/value, l/items/categories/value FROM ACCESS_LOG_ENTRY l";
    let uri = format!(
        "{BASE}/query/aql?ehr_id={}&q={}",
        fx.ehr,
        urlencoding::encode(select)
    );
    let (status, page) = get(&fx.app, &uri, &child).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let of = |action: &str| -> Vec<Value> {
        let rows = page["rows"].as_array().into_iter().flatten();
        rows.filter(|row| row[0] == json!(action))
            .map(|row| row[1].clone())
            .collect()
    };
    assert_eq!(of("query"), [Value::Null], "one row, with no category");
    assert!(of("create").iter().any(Value::is_string), "{page}");

    let release = format!("{EXT}/admin/access-delay/release");
    let body = json!({ "ehr_id": fx.ehr, "vo_id": object(&held) }).to_string();
    let body = ("application/json", body);
    let (status, answer) = sent(&fx, ("POST", &release), "root", None, body).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "release: {answer}");
    for (user, query) in users.into_iter().zip(shown) {
        let page = log(&fx, &common::basic_credential(user), None).await;
        assert!(page.to_string().contains(&second), "{user}: {page}");
        assert!(queries(&page).contains(&query), "{user}: {page}");
        assert!(!entries(&page).into_iter().any(counts), "{user}: {page}");
    }
}

/// The trail of every record is the controller's, so neither searches it nor
/// reads one record of it.
#[tokio::test]
async fn neither_reads_the_trail_of_every_record() {
    let fx = prepared().await;
    for user in [BASIC_PARENT, BASIC_CHILD] {
        for uri in [
            format!("{FHIR}/AuditEvent?date=ge2020-01-01"),
            format!("{FHIR}/AuditEvent?date=ge2020-01-01&patient={}", fx.child),
            format!("{FHIR}/AuditEvent/1"),
        ] {
            let (status, body) = asked(&fx, &uri, user).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{user}: {uri}: {body}");
        }
    }
}

/// A representative who names no record is told what any caller is told of
/// themself, and reaches no record by it.
#[tokio::test]
async fn a_representative_learns_of_their_own_reach_without_naming_a_record() {
    let fx = fixture().await;
    hold(&fx, fx.parent, READ, None).await;
    let credential = common::basic_credential(BASIC_PARENT);
    let (status, purposes) = get(&fx.app, &format!("{EXT}/access/purposes"), &credential).await;
    assert_eq!(status, StatusCode::OK, "{purposes}");
    let (status, caller) = get(&fx.app, &format!("{EXT}/access/caller"), &credential).await;
    assert_eq!(status, StatusCode::OK, "{caller}");
    assert!(
        !caller.to_string().contains(&fx.child.to_string()),
        "{caller}"
    );
    let (status, reach) = get(&fx.app, &format!("{EXT}/access/reach"), &credential).await;
    assert_eq!(status, StatusCode::OK, "{reach}");
    assert_eq!(
        reach,
        json!({ "records": true, "administrator": false, "access_log": true,
            "parties": false, "definitions": false, "barred_templates": [] })
    );
    let answer = asked(&fx, &format!("{FHIR}/AuditEvent"), BASIC_PARENT).await;
    assert_refused(&answer, UNRECORDED, "a route that serves records");
}
