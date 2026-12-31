// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A code whose terminology has another name than the template constrains it
//! to is accepted, since "two different identifiers may also indicate the same
//! terminology" (BASE `master05-identification_package.adoc` §Equivalence),
//! and the answer of the commit says that nobody checked it. The count, the
//! link and the list are our own design (#8184, #8189).

use axum::Router;
use http::{HeaderMap, StatusCode, header};
use serde_json::{Value, json};

use crate::common::{self, BASE, etag_uid, send};
use crate::composition_validation_http::{item_narrowing_composition, item_narrowing_opt};

/// The template every case commits under.
const TEMPLATE: &str = "notices.v1";

/// The bounds of what is there exactly once.
const ONCE: &str = "<lower_included>true</lower_included><upper_included>true</upper_included>\
                    <lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded>\
                    <lower>1</lower><upper>1</upper>";

/// The template with an element whose code is one SNOMED CT concept.
fn template() -> String {
    let value = format!(
        r#"<node_id>at0004</node_id>
        <attributes xsi:type="C_SINGLE_ATTRIBUTE"><rm_attribute_name>value</rm_attribute_name><existence>{ONCE}</existence>
          <children xsi:type="C_COMPLEX_OBJECT"><rm_type_name>DV_CODED_TEXT</rm_type_name><occurrences>{ONCE}</occurrences><node_id />
            <attributes xsi:type="C_SINGLE_ATTRIBUTE"><rm_attribute_name>defining_code</rm_attribute_name><existence>{ONCE}</existence>
              <children xsi:type="C_CODE_PHRASE"><rm_type_name>CODE_PHRASE</rm_type_name><occurrences>{ONCE}</occurrences><node_id />
                <terminology_id><value>SNOMED-CT</value></terminology_id><code_list>44054006</code_list></children>
            </attributes>
          </children>
        </attributes></children>"#
    );
    let opt = item_narrowing_opt(TEMPLATE, "2f0f3f0e-9a0c-4c7b-8c39-6f9f6f2a8184", "ELEMENT");
    let element = "<node_id>at0004</node_id></children>";
    assert_eq!(opt.matches(element).count(), 1, "one element to constrain");
    opt.replace(element, &value)
}

/// A COMPOSITION whose element holds the code `code` of `terminology`.
fn composition(terminology: &str, code: &str) -> Value {
    item_narrowing_composition(
        TEMPLATE,
        &json!({
            "_type": "ELEMENT",
            "name": { "_type": "DV_TEXT", "value": "item" },
            "archetype_node_id": "at0004",
            "value": {
                "_type": "DV_CODED_TEXT", "value": "a concept",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
                    "code_string": code,
                },
            },
        }),
    )
}

/// A fresh EHR beside the uploaded template.
async fn app() -> (testkit::TestDb, Router, String) {
    let (pg, app) = common::test_router().await;
    let ehr = ehr(&app).await;
    let upload = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(header::CONTENT_TYPE, "application/xml")
        .body(template())
        .build();
    let (status, _h, body) = send(&app, upload).await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");
    (pg, app, ehr)
}

async fn ehr(app: &Router) -> String {
    let (status, h, body) = send(app, common::req("POST", format!("{BASE}/ehr")).build()).await;
    assert_eq!(status, StatusCode::CREATED, "ehr create: {body}");
    etag_uid(&h)
}

/// The count of the answer and the lists it links, `None` for a header that is
/// absent.
pub(crate) fn noticed(h: &HeaderMap) -> (Option<String>, Vec<String>) {
    let text = |v: &http::HeaderValue| v.to_str().expect("text").to_owned();
    (
        h.get("ferroehr-notices").map(text),
        h.get_all(header::LINK).iter().map(text).collect(),
    )
}

fn list(ehr: &str, uid: &str) -> String {
    format!("/ferroehr/rest/extensions/v1/ehr/{ehr}/composition/{uid}/notices")
}

pub(crate) fn link(ehr: &str, uid: &str) -> String {
    format!(
        "<{}>; rel=\"https://ferroehr.eu/rel/notices\"",
        list(ehr, uid)
    )
}

/// The notices the store lists for `uid`.
pub(crate) async fn listed(app: &Router, ehr: &str, uid: &str) -> Value {
    let (status, _h, body) = send(app, common::req("GET", list(ehr, uid)).build()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let served: Value = serde_json::from_str(&body).expect("the notices are JSON");
    assert_eq!(served["version_uid"], uid);
    served["notices"].clone()
}

/// The name decides: the constrained terminology in any case and version is
/// checked against the list, `local` is refused, and another external name is
/// accepted and told, on a create and on an update.
#[tokio::test]
async fn a_code_nobody_could_check_is_told_with_the_commit() {
    let (_pg, app, ehr) = app().await;
    let commit = |body: Value| {
        common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
            .json(body.to_string())
            .build()
    };
    for (terminology, code) in [("local", "44054006"), ("snomed-ct(2026-07-31)", "1")] {
        let (status, h, body) = send(&app, commit(composition(terminology, code))).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{terminology}: {body}"
        );
        assert_eq!(noticed(&h), (None, vec![]), "{terminology}");
    }

    let checked = composition("snomed-ct(2026-07-31)", "44054006");
    let (status, h, body) = send(&app, commit(checked)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(noticed(&h), (None, vec![]), "a checked code is no notice");
    let first = etag_uid(&h);
    assert_eq!(listed(&app, &ehr, &first).await, json!([]));

    let object = first.split("::").next().expect("the object id");
    let update = common::req("PUT", format!("{BASE}/ehr/{ehr}/composition/{object}"))
        .header(header::IF_MATCH, format!("\"{first}\""))
        .json(composition("SNOMED_CT", "9").to_string())
        .build();
    let (status, h, body) = send(&app, update).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let second = etag_uid(&h);
    assert_eq!(
        noticed(&h),
        (Some("not-checked=1".to_owned()), vec![link(&ehr, &second)])
    );
    assert_eq!(
        listed(&app, &ehr, &second).await,
        json!([{
            "kind": "not-checked",
            "counted": true,
            "path": "/content[openEHR-EHR-EVALUATION.minimal.v1]/data[at0003]/items[at0004]/value",
            "terminology": "SNOMED_CT",
            "code": "9",
            "constrained_to": ["SNOMED-CT"],
            "reason": "other-terminology-name",
        }])
    );
    assert_eq!(
        listed(&app, &ehr, &first).await,
        json!([]),
        "the notices are the version's own"
    );
}

/// A CONTRIBUTION counts the codes of all its versions and links the list of
/// each that has any.
#[tokio::test]
async fn a_contribution_counts_the_codes_of_its_versions() {
    let (_pg, app, ehr) = app().await;
    let coded = |code: &str, value: &str| {
        json!({
            "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": code,
            },
        })
    };
    let audit = json!({
        "change_type": coded("249", "creation"),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "test" },
    });
    let versions: Vec<Value> = ["SNOMED_CT", "SNOMED-CT", "http://snomed.info/sct"]
        .into_iter()
        .map(|terminology| {
            json!({
                "data": composition(terminology, "44054006"),
                "lifecycle_state": coded("532", "complete"),
                "commit_audit": audit,
            })
        })
        .collect();
    let commit = common::req("POST", format!("{BASE}/ehr/{ehr}/contribution"))
        .header("prefer", "return=representation")
        .json(json!({ "versions": versions, "audit": audit }).to_string())
        .build();
    let (status, h, body) = send(&app, commit).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let committed: Value = serde_json::from_str(&body).expect("the CONTRIBUTION is JSON");
    let (count, mut links) = noticed(&h);
    assert_eq!(count.as_deref(), Some("not-checked=2"));
    let mut expected = Vec::new();
    for version in committed["versions"].as_array().expect("its versions") {
        let uid = version["id"]["value"].as_str().expect("a version uid");
        if listed(&app, &ehr, uid).await != json!([]) {
            expected.push(link(&ehr, uid));
        }
    }
    links.sort_unstable();
    expected.sort_unstable();
    assert_eq!(links, expected);
    assert_eq!(links.len(), 2);
}

/// The list answers as the read of its version does.
#[tokio::test]
async fn the_notices_of_no_version_are_not_found() {
    let (_pg, app, ehr_id) = app().await;
    let commit = common::req("POST", format!("{BASE}/ehr/{ehr_id}/composition"))
        .json(composition("SNOMED_CT", "9").to_string())
        .build();
    let (status, h, body) = send(&app, commit).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let uid = etag_uid(&h);
    let object = uid.split("::").next().expect("the object id");
    let later = uid.replace("::1", "::2");
    let other = ehr(&app).await;
    for (at, expected) in [
        (list(&other, &uid), StatusCode::NOT_FOUND),
        (list(&ehr_id, &later), StatusCode::NOT_FOUND),
        (list(&ehr_id, object), StatusCode::BAD_REQUEST),
    ] {
        let (status, _h, body) = send(&app, common::req("GET", at.as_str()).build()).await;
        assert_eq!(status, expected, "{at}: {body}");
    }
}

/// An import stores what the source committed and counts what no template
/// checked (#8335): beside the template the code nobody could check, and
/// without the template the composition as a whole. The imported version lists
/// it.
#[tokio::test]
async fn an_import_counts_what_no_template_checked() {
    let (_source_pg, source, ehr) = app().await;
    let commit = common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
        .json(composition("SNOMED_CT", "9").to_string())
        .build();
    let (status, h, body) = send(&source, commit).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let uid = etag_uid(&h);
    let messages = "/ferroehr/rest/extensions/v1/message";
    let export = common::req("GET", format!("{messages}/export/{ehr}")).build();
    let (status, _h, extract) = send(&source, export).await;
    assert_eq!(status, StatusCode::OK, "{extract}");
    let import = || {
        common::req("POST", format!("{messages}/import"))
            .json(extract.clone())
            .build()
    };

    let (_held_pg, held, _) = app().await;
    let (status, h, body) = send(&held, import()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(noticed(&h), (Some("not-checked=1".to_owned()), vec![]));
    assert_eq!(listed(&held, &ehr, &uid).await[0]["kind"], "not-checked");

    let (_bare_pg, bare) = common::test_router().await;
    let (status, h, body) = send(&bare, import()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(noticed(&h), (Some("template-missing=1".to_owned()), vec![]));
    assert_eq!(
        listed(&bare, &ehr, &uid).await,
        json!([{ "kind": "template-missing", "counted": true, "template_id": TEMPLATE }])
    );
}

/// Two systems may each hold a branch version of one number (RM common master06
/// §Distributed Versioning), and the list of one tells nothing of the other.
#[tokio::test]
async fn the_notices_of_a_branch_version_are_its_own() {
    use crate::smart_extract_http::{extract, item, received, unheld};

    let (_pg, app, ehr) = app().await;
    let checked = composition("SNOMED-CT", "44054006");
    let import = async |uid: &str, data: &Value| {
        let items = [item(
            "X_VERSIONED_COMPOSITION",
            &[received(uid, 9, Some(data))],
        )];
        let uri = format!("/ferroehr/rest/extensions/v1/message/import/{ehr}");
        let request = common::req("POST", uri).json(extract(&items).to_string());
        let (status, h, body) = send(&app, request.build()).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{uid}: {body}");
        noticed(&h).0
    };
    let copy = unheld();
    assert_eq!(import(&copy, &checked).await, None, "a checked code");
    let object = copy.split("::").next().expect("the object id");
    let update = common::req("PUT", format!("{BASE}/ehr/{ehr}/composition/{object}"))
        .header(header::IF_MATCH, format!("\"{copy}\""))
        .json(checked.to_string())
        .build();
    let (status, h, body) = send(&app, update).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let here = etag_uid(&h);
    assert!(here.ends_with("::1.1.1"), "a branch of our own: {here}");
    let there = format!("{object}::z.example::1.1.1");
    assert_eq!(
        import(&there, &composition("SNOMED_CT", "9")).await,
        Some("not-checked=1".to_owned()),
        "the other system's code"
    );
    assert_eq!(listed(&app, &ehr, &here).await, json!([]));
}

/// The template with an element whose code stands in a value set only a
/// terminology server knows (ADL 1.4 `master05-cadl.adoc` §Placeholder
/// Constraints).
fn bound_template(value_set: &str) -> String {
    let (opt, code) = (template(), "<code_list>44054006</code_list>");
    let named = format!("<terminology_id><value>SNOMED-CT</value></terminology_id>{code}");
    let (before, after) = opt.split_once(&named).expect("the code list");
    let (before, object) = before
        .rsplit_once(r#""C_CODE_PHRASE""#)
        .expect("its constraint object");
    let ontology = format!(
        r#"<component_ontologies archetype_id="openEHR-EHR-EVALUATION.minimal.v1">
             <term_definitions language="en">
               <items code="at0000"><items id="text">Minimal</items><items id="description">unknown</items></items>
               <items code="at0003"><items id="text">structure</items><items id="description">structure</items></items>
               <items code="at0004"><items id="text">item</items><items id="description">item</items></items>
             </term_definitions>
             <constraint_definitions language="en">
               <items code="ac0001"><items id="text">Bound</items><items id="description">A value set</items></items>
             </constraint_definitions>
             <constraint_bindings terminology="SNOMED-CT">
               <items code="ac0001"><value>{value_set}</value></items>
             </constraint_bindings>
           </component_ontologies></template>"#
    );
    [
        before,
        r#""CONSTRAINT_REF""#,
        object,
        "<reference>ac0001</reference>",
        &after.replace("</template>", &ontology),
    ]
    .concat()
}

/// Without a terminology server nobody can say whether a code is in a bound
/// value set. The commit is stored, and its answer says so.
#[tokio::test]
async fn a_code_of_a_bound_value_set_without_a_server_is_told_with_the_commit() {
    let (_pg, app) = common::test_router().await;
    let ehr = ehr(&app).await;
    let value_set = "http://example.org/ValueSet/diagnoses";
    let upload = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(header::CONTENT_TYPE, "application/xml")
        .body(bound_template(value_set))
        .build();
    let (status, _h, body) = send(&app, upload).await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");
    let commit = common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
        .json(composition("SNOMED-CT", "44054006").to_string())
        .build();
    let (status, h, body) = send(&app, commit).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let uid = etag_uid(&h);
    assert_eq!(
        noticed(&h),
        (Some("not-checked=1".to_owned()), vec![link(&ehr, &uid)])
    );
    assert_eq!(
        listed(&app, &ehr, &uid).await,
        json!([{
            "kind": "not-checked",
            "counted": true,
            "path": "/content[openEHR-EHR-EVALUATION.minimal.v1]/data[at0003]/items[at0004]/value",
            "terminology": "SNOMED-CT",
            "code": "44054006",
            "constrained_to": [value_set],
            "reason": "no-terminology-server",
        }])
    );
}

/// `opt` with its entry named "First", at most one, beside an open slot that
/// takes the same archetype.
fn named_beside_a_slot(opt: &str) -> String {
    let entry = "<lower>0</lower></occurrences><node_id>at0000</node_id>";
    let last = "</term_definitions></children><cardinality>";
    for part in [entry, last] {
        assert_eq!(opt.matches(part).count(), 1, "one entry: {part}");
    }
    let named = format!(
        r#"<node_id>at0000</node_id>
        <attributes xsi:type="C_SINGLE_ATTRIBUTE"><rm_attribute_name>name</rm_attribute_name><existence>{ONCE}</existence>
          <children xsi:type="C_COMPLEX_OBJECT"><rm_type_name>DV_TEXT</rm_type_name><occurrences>{ONCE}</occurrences><node_id />
            <attributes xsi:type="C_SINGLE_ATTRIBUTE"><rm_attribute_name>value</rm_attribute_name><existence>{ONCE}</existence>
              <children xsi:type="C_PRIMITIVE_OBJECT"><rm_type_name>STRING</rm_type_name><occurrences>{ONCE}</occurrences><node_id />
                <item xsi:type="C_STRING"><list>First</list></item></children>
            </attributes>
          </children>
        </attributes>"#
    );
    let unbounded = "<lower_included>true</lower_included><lower_unbounded>false</lower_unbounded>\
                     <upper_unbounded>true</upper_unbounded><lower>0</lower>";
    let at_most_once = ONCE.replace("<lower>1</lower>", "<lower>0</lower>");
    let slot = format!(
        r#"</term_definitions></children>
        <children xsi:type="ARCHETYPE_SLOT"><rm_type_name>EVALUATION</rm_type_name><occurrences>{unbounded}</occurrences><node_id>at0009</node_id></children><cardinality>"#
    );
    let (before, after) = opt.split_once(entry).expect("the entry");
    let (before, _) = before
        .rsplit_once("<occurrences>")
        .expect("its occurrences");
    let term = r#"<term_definitions code="at0009"><items id="description">Any other</items><items id="text">Other</items></term_definitions></definition>"#;
    let after = after.replace(last, &slot).replace("</definition>", term);
    format!("{before}<occurrences>{at_most_once}</occurrences>{named}{after}")
}

/// An open slot stays in the template beside what fills it (AOM 1.4
/// `c_attribute.adoc`), so nothing says which of two renamed entries the value
/// set is for. Both are stored, and the answer says that nobody asked.
#[tokio::test]
async fn a_code_that_may_fill_a_slot_is_told_with_the_commit() {
    let (_pg, app) = common::test_router().await;
    let ehr = ehr(&app).await;
    let value_set = "http://example.org/ValueSet/diagnoses";
    let upload = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(header::CONTENT_TYPE, "application/xml")
        .body(named_beside_a_slot(&bound_template(value_set)))
        .build();
    let (status, _h, body) = send(&app, upload).await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");

    let mut record = composition("SNOMED-CT", "44054006");
    let mut second = composition("SNOMED-CT", "73211009")["content"][0].take();
    second["name"]["value"] = json!("Third");
    record["content"][0]["name"]["value"] = json!("Second");
    let content = record["content"].as_array_mut().expect("the entries");
    content.push(second);
    let commit = common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
        .json(record.to_string())
        .build();
    let (status, h, body) = send(&app, commit).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let uid = etag_uid(&h);
    assert_eq!(
        noticed(&h),
        (Some("not-checked=2".to_owned()), vec![link(&ehr, &uid)])
    );
    let told = |code: &str| {
        json!({
            "kind": "not-checked",
            "counted": true,
            "path": "/content[openEHR-EHR-EVALUATION.minimal.v1,'First']/data[at0003]/items[at0004]/value",
            "terminology": "SNOMED-CT",
            "code": code,
            "constrained_to": [value_set],
            "reason": "may-fill-slot",
        })
    };
    assert_eq!(
        listed(&app, &ehr, &uid).await,
        json!([told("44054006"), told("73211009")])
    );
}
