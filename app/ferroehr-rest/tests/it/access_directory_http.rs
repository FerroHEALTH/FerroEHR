// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The directory of an EHR part of whose compositions its subject restricts
//! (Regulation (EU) 2025/327 Art. 8), over the assembled router.
//!
//! `FOLDER.items` names compositions by reference (RM common `folder.adoc`).
//! A caller reads the tree with the references to what it may read, and
//! writes that tree back without taking the others out. No openEHR spec
//! governs restriction of access: our own design/extension.

use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};

use crate::access_opt_out_http::trail;
use crate::access_restriction_http::{app, commit, ehr, mark, send};
use crate::common;
use crate::common::BASE;
use crate::common::EXT;
use crate::ehr_access_gate::committer;

/// A versioned-object id no composition holds.
const UNKNOWN_VO: &str = "11111111-2222-4333-8444-555555555555";

/// A reference to the composition `vo`.
fn item(vo: &str) -> Value {
    json!({ "_type": "OBJECT_REF", "namespace": "local", "type": "VERSIONED_COMPOSITION",
            "id": { "_type": "HIER_OBJECT_ID", "value": vo } })
}

/// A `FOLDER` named `name`.
pub(crate) fn folder(name: &str, items: &[&str], folders: &[Value]) -> Value {
    let mut folder = json!({
        "_type": "FOLDER",
        "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" } },
        "name": { "_type": "DV_TEXT", "value": name }
    });
    if !items.is_empty() {
        folder["items"] = items.iter().map(|vo| item(vo)).collect();
    }
    if !folders.is_empty() {
        folder["folders"] = folders.to_vec().into();
    }
    folder
}

/// The names and references of the tree `folder`, each folder as its name,
/// its references and its sub-folders.
pub(crate) fn shape(folder: &Value) -> Value {
    let list = |member: &str| folder[member].as_array().cloned().unwrap_or_default();
    json!([
        folder["name"]["value"],
        list("items")
            .iter()
            .map(|item| item["id"]["value"].clone())
            .collect::<Vec<_>>(),
        list("folders").iter().map(shape).collect::<Vec<_>>()
    ])
}

/// The clinician's `GET` of `path` below the EHR, answered `200`.
async fn read(app: &Router, ehr: &str, path: &str) -> Value {
    let (status, body) = send(
        app,
        "GET",
        &format!("{BASE}/ehr/{ehr}{path}"),
        "clinician",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET {path}: {body}");
    serde_json::from_str(&body).expect("a JSON body")
}

/// The clinician's write of the directory: a `POST`, or with `preceding` a
/// `PUT` over that version. Answers the status, the new version uid and the
/// body.
pub(crate) async fn write(
    app: &Router,
    ehr: &str,
    preceding: Option<&str>,
    tree: &Value,
) -> (StatusCode, String, String) {
    let method = if preceding.is_some() { "PUT" } else { "POST" };
    let mut request = Request::builder()
        .method(method)
        .uri(format!("{BASE}/ehr/{ehr}/directory"))
        .header(header::AUTHORIZATION, common::basic_credential("clinician"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("Prefer", "return=representation");
    if let Some(preceding) = preceding {
        request = request.header(header::IF_MATCH, format!("\"{preceding}\""));
    }
    let request = request
        .body(Body::from(tree.to_string()))
        .expect("a request");
    let (status, headers, body) = common::send(app, request).await;
    let uid = if status.is_success() {
        common::etag_uid(&headers)
    } else {
        String::new()
    };
    (status, uid, body)
}

/// The rows of the clinician's query `q` over the EHR.
async fn rows(app: &Router, ehr: &str, q: &str) -> Vec<Value> {
    let (status, body) = send(
        app,
        "POST",
        &format!("{BASE}/query/aql?ehr_id={ehr}"),
        "clinician",
        None,
        Some(("application/json", json!({ "q": q }).to_string())),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{q}: {body}");
    let result: Value = serde_json::from_str(&body).expect("a RESULT_SET");
    result["rows"].as_array().cloned().expect("rows")
}

/// A directory half of which is hidden: every read leaves the references
/// out, and what the caller writes back keeps them where they stand.
#[tokio::test]
async fn a_directory_is_read_without_and_written_back_with_what_is_hidden() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let seen = [commit(&app, &ehr).await, commit(&app, &ehr).await];
    let hidden = [commit(&app, &ehr).await, commit(&app, &ehr).await];
    let tree = |root: &str| {
        folder(
            root,
            &[&hidden[0], &seen[0]],
            &[
                folder("mixed", &[&seen[1], &hidden[1]], &[]),
                folder("covered", &[&hidden[0]], &[]),
            ],
        )
    };
    let visible = |root: &str| {
        folder(
            root,
            &[&seen[0]],
            &[
                folder("mixed", &[&seen[1]], &[]),
                folder("covered", &[], &[]),
            ],
        )
    };
    let (status, first, body) = write(&app, &ehr, None, &tree("record")).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    for vo in &hidden {
        mark(&app, &ehr, Some(vo), false).await;
    }

    let current = read(&app, &ehr, "/directory").await;
    assert_eq!(
        shape(&current),
        shape(&visible("record")),
        "the current one"
    );
    let version = read(&app, &ehr, &format!("/directory/{first}")).await;
    assert_eq!(shape(&version), shape(&visible("record")), "by its version");
    let sub = read(&app, &ehr, "/directory?path=mixed").await;
    assert_eq!(shape(&sub), json!(["mixed", [seen[1]], []]), "a sub-folder");
    for q in [
        "SELECT f FROM EHR e CONTAINS FOLDER f",
        "SELECT f/items FROM EHR e CONTAINS FOLDER f",
        "SELECT f/items/id/value FROM EHR e CONTAINS FOLDER f",
    ] {
        let answer = Value::from(rows(&app, &ehr, q).await).to_string();
        assert!(answer.contains(&seen[0]), "{q}: {answer}");
        for vo in &hidden {
            assert!(!answer.contains(vo.as_str()), "{q}: {answer}");
        }
    }
    let naming = |vo: &str| {
        format!("SELECT f/name/value FROM EHR e CONTAINS FOLDER f WHERE f/items/id/value = '{vo}'")
    };
    assert_eq!(rows(&app, &ehr, &naming(&seen[0])).await.len(), 1);
    assert_eq!(rows(&app, &ehr, &naming(&hidden[0])).await.len(), 0);
    assert_no_row_tells_of(&app, &ehr, &seen, &hidden).await;
    assert_no_predicate_tells_of(&app, &ehr, &seen, &hidden).await;

    let mut renamed = current;
    renamed["name"]["value"] = json!("renamed");
    let (status, _, body) = write(&app, &ehr, Some(&first), &renamed).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answered: Value = serde_json::from_str(&body).expect("the folder");
    assert_eq!(shape(&answered), shape(&visible("renamed")), "the answer");

    for vo in &hidden {
        mark(&app, &ehr, Some(vo), true).await;
    }
    let whole = read(&app, &ehr, "/directory").await;
    assert_eq!(shape(&whole), shape(&tree("renamed")), "all after a lift");
    let counted = "SELECT COUNT(f/items/id/value) FROM EHR e CONTAINS FOLDER f";
    assert_eq!(rows(&app, &ehr, counted).await, [json!([5])], "each counts");
}

/// A draft of the directory, which may lack a name (RM common master06 §Incomplete
/// Content), keeps the hidden references as a complete one does.
#[tokio::test]
async fn a_draft_of_a_directory_keeps_what_is_hidden() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let seen = commit(&app, &ehr).await;
    let hidden = [commit(&app, &ehr).await, commit(&app, &ehr).await];
    let tree = folder(
        "record",
        &[&hidden[0], &seen],
        &[folder("mixed", &[&hidden[1]], &[])],
    );
    let (status, first, body) = write(&app, &ehr, None, &tree).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    for vo in &hidden {
        mark(&app, &ehr, Some(vo), false).await;
    }

    let mut draft = read(&app, &ehr, "/directory").await;
    for unnamed in ["", "/folders/0"] {
        let folder = draft.pointer_mut(unnamed).and_then(Value::as_object_mut);
        folder.expect("a folder").remove("name");
    }
    let request = Request::put(format!("{BASE}/ehr/{ehr}/directory"))
        .header(header::AUTHORIZATION, common::basic_credential("clinician"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::IF_MATCH, format!("\"{first}\""))
        .header("openehr-version", "lifecycle_state.code_string=\"553\"")
        .header("Prefer", "return=representation")
        .body(Body::from(draft.to_string()))
        .expect("a request");
    let (status, _, body) = common::send(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&seen), "the answer: {body}");
    for vo in &hidden {
        assert!(!body.contains(vo.as_str()), "the answer: {body}");
        mark(&app, &ehr, Some(vo), true).await;
    }
    let whole = read(&app, &ehr, "/directory").await.to_string();
    for vo in [&seen, &hidden[0], &hidden[1]] {
        assert!(whole.contains(vo.as_str()), "all after a lift: {whole}");
    }
}

/// A row per reference tells of no hidden one (#8439), in the rows, their
/// number, a condition, a sort, a page and an aggregate: a folder with hidden
/// references alone answers as an empty folder does.
async fn assert_no_row_tells_of(app: &Router, ehr: &str, seen: &[String; 2], hidden: &[String; 2]) {
    const ID: &str = "f/items/id/value";
    let none = Vec::<Value>::new();
    let greatest = seen.iter().max().expect("two seen compositions");
    let least = seen.iter().min().expect("two seen compositions");
    let all = vec![
        json!(["covered", null]),
        json!(["mixed", seen[1]]),
        json!(["record", seen[0]]),
    ];
    let names = |names: &[&str]| names.iter().map(|name| json!([name])).collect::<Vec<_>>();
    for (select, tail, expected) in [
        (format!("f/name/value, {ID}"), String::new(), all.clone()),
        (
            format!("DISTINCT f/name/value, {ID}"),
            String::new(),
            all.clone(),
        ),
        (
            format!("f/name/value, {ID}"),
            format!("ORDER BY {ID} LIMIT 10"),
            all.clone(),
        ),
        (format!("f/name/value, {ID}"), "LIMIT 10".to_owned(), all),
        (
            ID.to_owned(),
            format!("WHERE {ID} = '{}'", hidden[1]),
            none.clone(),
        ),
        (
            "f/name/value".to_owned(),
            format!("WHERE {ID} != '{}'", seen[0]),
            names(&["mixed"]),
        ),
        (
            "f/name/value".to_owned(),
            "WHERE EXISTS f/items".to_owned(),
            names(&["mixed", "record"]),
        ),
        (
            "f/name/value".to_owned(),
            "WHERE NOT EXISTS f/items".to_owned(),
            names(&["covered"]),
        ),
        (format!("COUNT({ID})"), String::new(), vec![json!([2])]),
        ("COUNT(f/items)".to_owned(), String::new(), vec![json!([2])]),
        (
            format!("COUNT(DISTINCT {ID})"),
            String::new(),
            vec![json!([2])],
        ),
        (
            "COUNT(f/name/value)".to_owned(),
            format!("WHERE {ID} = '{}'", hidden[0]),
            vec![json!([0])],
        ),
        (
            format!("MIN({ID}), MAX({ID})"),
            String::new(),
            vec![json!([least, greatest])],
        ),
    ] {
        let q = format!("SELECT {select} FROM EHR e CONTAINS FOLDER f {tail}");
        let mut answered = rows(app, ehr, &q).await;
        answered.sort_by_key(Value::to_string);
        assert_eq!(answered, expected, "{q}");
    }
    let sorted = format!(
        "SELECT f/name/value FROM EHR e CONTAINS FOLDER f \
         WHERE f/name/value != 'covered' ORDER BY {ID}"
    );
    let first = if seen[0] < seen[1] {
        ["record", "mixed"]
    } else {
        ["mixed", "record"]
    };
    assert_eq!(rows(app, ehr, &sorted).await, names(&first), "{sorted}");
}

/// A predicate on the references asks of those the caller may read alone, for
/// some, for none and for all of them (#8439).
async fn assert_no_predicate_tells_of(
    app: &Router,
    ehr: &str,
    seen: &[String; 2],
    hidden: &[String; 2],
) {
    let names = |names: &[&str]| names.iter().map(|name| json!([name])).collect::<Vec<_>>();
    for (select, tail, expected) in [
        (
            "f/name/value".to_owned(),
            format!("WHERE NOT EXISTS f/items[id/value = '{}']", hidden[0]),
            names(&["covered", "mixed", "record"]),
        ),
        (
            "f/name/value".to_owned(),
            format!("WHERE EXISTS f/items[id/value = '{}']", hidden[0]),
            Vec::new(),
        ),
        (
            "f/name/value".to_owned(),
            format!("WHERE EXISTS f/items[id/value = '{}']", seen[0]),
            names(&["record"]),
        ),
        (
            "f/name/value".to_owned(),
            format!("WHERE NOT EXISTS f/items[id/value = '{}']", seen[0]),
            names(&["covered", "mixed"]),
        ),
        (
            "f/name/value".to_owned(),
            format!("WHERE NOT EXISTS f/items[id/value != '{}']", seen[0]),
            names(&["covered", "record"]),
        ),
        (
            "f/name/value".to_owned(),
            format!("[items/id/value = '{}']", hidden[0]),
            Vec::new(),
        ),
        (
            "f/name/value".to_owned(),
            format!("[items/id/value = '{}']", seen[0]),
            names(&["record"]),
        ),
        (
            format!("COUNT(f/items[id/value = '{}'])", hidden[1]),
            String::new(),
            vec![json!([0])],
        ),
    ] {
        let q = format!("SELECT {select} FROM EHR e CONTAINS FOLDER f {tail}");
        let mut answered = rows(app, ehr, &q).await;
        answered.sort_by_key(Value::to_string);
        assert_eq!(answered, expected, "{q}");
    }
}

/// What `items` names is not judged, so a hidden composition is named as one no
/// store holds is: both writes are accepted, no answer names either, and both are
/// kept.
#[tokio::test]
async fn a_hidden_composition_is_named_as_an_unknown_one_is() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let seen = commit(&app, &ehr).await;
    let hidden = commit(&app, &ehr).await;
    let (status, first, body) = write(&app, &ehr, None, &folder("record", &[&seen], &[])).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    mark(&app, &ehr, Some(&hidden), false).await;
    let naming = |vo: &str| folder("record", &[&seen, vo], &[]);
    let (status, second, told) = write(&app, &ehr, Some(&first), &naming(&hidden)).await;
    assert_eq!(status, StatusCode::OK, "{told}");
    assert!(!told.contains(&hidden), "{told}");
    let (status, _, told) = write(&app, &ehr, Some(&second), &naming(UNKNOWN_VO)).await;
    assert_eq!(status, StatusCode::OK, "{told}");
    let mut answers = vec![told, read(&app, &ehr, "/directory").await.to_string()];
    for q in [
        "SELECT f FROM EHR e CONTAINS FOLDER f",
        "SELECT f/items FROM EHR e CONTAINS FOLDER f",
        "SELECT f/items/id/value FROM EHR e CONTAINS FOLDER f",
    ] {
        answers.push(Value::from(rows(&app, &ehr, q).await).to_string());
    }
    for answer in &answers {
        assert!(answer.contains(&seen), "{answer}");
        assert!(!answer.contains(&hidden), "{answer}");
        assert!(!answer.contains(UNKNOWN_VO), "{answer}");
    }

    mark(&app, &ehr, Some(&hidden), true).await;
    let whole = read(&app, &ehr, "/directory").await.to_string();
    for vo in [seen.as_str(), &hidden, UNKNOWN_VO] {
        assert!(whole.contains(vo), "all after a lift: {whole}");
    }
}

/// [`contribute_directory`], which lands: the status, the header names, the
/// CONTRIBUTION's uid and the body.
async fn contribute(
    app: &Router,
    ehr: &str,
    preceding: &str,
    tree: &Value,
    signature: Option<&str>,
) -> (StatusCode, Vec<String>, String, String) {
    let (status, headers, body) = contribute_directory(app, ehr, preceding, tree, signature).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let mut names: Vec<String> = headers.keys().map(ToString::to_string).collect();
    names.sort_unstable();
    names.dedup();
    (status, names, common::etag_uid(&headers), body)
}

/// The answer to the clinician's CONTRIBUTION that commits `tree` over the
/// directory version `preceding`, signed `signature`, with its versions resolved.
pub(crate) async fn contribute_directory(
    app: &Router,
    ehr: &str,
    preceding: &str,
    tree: &Value,
    signature: Option<&str>,
) -> (StatusCode, http::HeaderMap, String) {
    let coded = |code: &str, value: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": { "_type": "CODE_PHRASE", "code_string": code,
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } })
    };
    let audit = json!({ "change_type": coded("251", "modification"),
        "committer": committer("clinician") });
    let mut version = json!({
        "preceding_version_uid": { "_type": "OBJECT_VERSION_ID", "value": preceding },
        "lifecycle_state": coded("532", "complete"),
        "commit_audit": audit,
        "data": tree });
    if let Some(signature) = signature {
        version["signature"] = json!(signature);
    }
    let request = Request::post(format!("{BASE}/ehr/{ehr}/contribution"))
        .header(header::AUTHORIZATION, common::basic_credential("clinician"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("Prefer", "return=representation, resolve_refs")
        .body(Body::from(
            json!({ "audit": audit, "versions": [version] }).to_string(),
        ))
        .expect("a request");
    common::send(app, request).await
}

/// A CONTRIBUTION that modifies the directory keeps what is hidden as the
/// directory's own route does; its answer, and its read with its versions,
/// name none of it.
#[tokio::test]
async fn a_contribution_reads_and_writes_the_directory_alike() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let seen = commit(&app, &ehr).await;
    let hidden = commit(&app, &ehr).await;
    let tree = |root: &str| folder(root, &[&hidden, &seen], &[]);
    let (status, first, body) = write(&app, &ehr, None, &tree("record")).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    mark(&app, &ehr, Some(&hidden), false).await;

    let sent = folder("renamed", &[&seen], &[]);
    let (_, _, committed, answer) = contribute(&app, &ehr, &first, &sent, None).await;
    assert!(!answer.contains(&hidden), "the answer: {answer}");

    let request = Request::get(format!("{BASE}/ehr/{ehr}/contribution/{committed}"))
        .header(header::AUTHORIZATION, common::basic_credential("clinician"))
        .header(header::ACCEPT, "application/json")
        .header("Prefer", "resolve_refs")
        .body(Body::empty())
        .expect("a request");
    let (status, _, body) = common::send(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let resolved: Value = serde_json::from_str(&body).expect("a contribution");
    let version = &resolved["versions"][0];
    assert_eq!(shape(&version["data"]), shape(&sent), "{body}");
    assert!(version.get("signature").is_none(), "{body}");

    mark(&app, &ehr, Some(&hidden), true).await;
    let whole = read(&app, &ehr, "/directory").await;
    assert_eq!(shape(&whole), shape(&tree("renamed")), "all after a lift");
}

/// A folder its writer renames or removes loses nothing the writer cannot
/// see: the reference goes to the folder above. Deleting the whole directory
/// deletes it as it does any, and its earlier versions still hold every
/// reference.
#[tokio::test]
async fn a_folder_renamed_or_removed_loses_nothing_hidden() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let seen = commit(&app, &ehr).await;
    let hidden = [commit(&app, &ehr).await, commit(&app, &ehr).await];
    let tree = folder(
        "record",
        &[&seen],
        &[
            folder("renamed later", &[&hidden[0]], &[]),
            folder("removed later", &[&hidden[1]], &[]),
        ],
    );
    let (status, first, body) = write(&app, &ehr, None, &tree).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    for vo in &hidden {
        mark(&app, &ehr, Some(vo), false).await;
    }
    let sent = folder("record", &[&seen], &[folder("another name", &[], &[])]);
    let (status, second, body) = write(&app, &ehr, Some(&first), &sent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answered: Value = serde_json::from_str(&body).expect("the folder");
    assert_eq!(shape(&answered), shape(&sent), "the answer");

    let request = Request::delete(format!("{BASE}/ehr/{ehr}/directory"))
        .header(header::AUTHORIZATION, common::basic_credential("clinician"))
        .header(header::IF_MATCH, format!("\"{second}\""))
        .body(Body::empty())
        .expect("a request");
    let (status, _, body) = common::send(&app, request).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    for vo in &hidden {
        mark(&app, &ehr, Some(vo), true).await;
    }
    let before = read(&app, &ehr, &format!("/directory/{first}")).await;
    assert_eq!(shape(&before), shape(&tree), "the first version");
    let kept = read(&app, &ehr, &format!("/directory/{second}")).await;
    let expected = folder(
        "record",
        &[&hidden[1], &hidden[0], &seen],
        &[folder("another name", &[], &[])],
    );
    let held = |tree: &Value| {
        let mut items: Vec<String> = tree["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item["id"]["value"].as_str().map(str::to_owned))
            .collect();
        items.sort_unstable();
        items
    };
    assert_eq!(held(&kept), held(&expected), "in the folder above: {kept}");
}

/// An extract carries the directory without the references to what its
/// caller may not read, and without a signature over what it left out.
#[tokio::test]
async fn an_extract_carries_the_directory_without_what_is_hidden() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let seen = commit(&app, &ehr).await;
    let hidden = commit(&app, &ehr).await;
    let tree = folder("record", &[&hidden, &seen], &[]);
    let (status, first, body) = write(&app, &ehr, None, &tree).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    contribute(&app, &ehr, &first, &tree, Some("a client signature")).await;
    let export = || async {
        let path = format!("{EXT}/message/export/{ehr}");
        let (status, body) = send(&app, "GET", &path, "clinician", None, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    };
    let whole = export().await;
    assert!(whole.contains(&hidden), "with nothing hidden: {whole}");
    assert!(whole.contains("a client signature"), "{whole}");

    mark(&app, &ehr, Some(&hidden), false).await;
    let part = export().await;
    assert!(
        part.contains("\"FOLDER\""),
        "the directory is there: {part}"
    );
    assert!(part.contains(&seen), "{part}");
    assert!(!part.contains(&hidden), "{part}");
    assert!(!part.contains("a client signature"), "{part}");
}

/// A client's signature over a tree that is not the one committed is not
/// stored. The access log says so, and the client's answer is that of an
/// update of a directory that hides nothing.
#[tokio::test]
async fn a_signature_that_is_not_stored_is_logged_and_answered_as_any() {
    let (_db, pool, app) = Box::pin(app()).await;
    let mut answers = Vec::new();
    let mut directories = Vec::new();
    for hides in [false, true] {
        let ehr = ehr(&app).await;
        let seen = commit(&app, &ehr).await;
        let other = commit(&app, &ehr).await;
        let tree = if hides {
            folder("record", &[&other, &seen], &[])
        } else {
            folder("record", &[&seen], &[])
        };
        let (status, first, body) = write(&app, &ehr, None, &tree).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        mark(&app, &ehr, Some(&other), false).await;
        let sent = folder("renamed", &[&seen], &[]);
        let (status, headers, _, body) =
            contribute(&app, &ehr, &first, &sent, Some("a client signature")).await;
        let answer: Value = serde_json::from_str(&body).expect("a contribution");
        answers.push((status, headers, members(&answer)));
        directories.push(first.split("::").next().expect("an object id").to_owned());
    }
    assert_eq!(answers[0], answers[1], "the ordinary and the other answer");

    let named = |vo: &str| format!("directory-signature-not-stored:{vo}");
    assert_eq!(trail(&pool, &named(&directories[1]), 1).await.len(), 1);
    assert_eq!(trail(&pool, &named(&directories[0]), 0).await.len(), 0);
}

/// The members of `value` at every depth, without their values.
fn members(value: &Value) -> Value {
    match value {
        Value::Object(object) => object
            .iter()
            .map(|(name, value)| (name.clone(), members(value)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        Value::Array(items) => items.iter().map(members).collect(),
        _ => Value::Null,
    }
}

/// [`import_directory`], which lands: the `ferroehr-notices` and the links of the answer.
async fn imported_directory(
    app: &Router,
    ehr: &str,
    exported: &str,
    items: Option<&[&str]>,
) -> (Option<String>, Vec<String>) {
    let (status, headers, body) = import_directory(app, ehr, exported, items).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    crate::composition_notices_http::noticed(&headers)
}

/// The clinician's export of the EHR with its directory alone, as a second
/// version that names `items`, or whose `data` is what was exported for `None`,
/// and the answer to the import of it into the same EHR.
pub(crate) async fn import_directory(
    app: &Router,
    ehr: &str,
    exported: &str,
    items: Option<&[&str]>,
) -> (StatusCode, http::HeaderMap, String) {
    let mut extract: Value = serde_json::from_str(exported).expect("an EXTRACT");
    let chapters = extract["chapters"].as_array_mut().expect("chapters");
    for chapter in chapters {
        let Some(held) = chapter["items"].as_array_mut() else {
            continue;
        };
        held.retain(|it| it["item"]["_type"] == json!("X_VERSIONED_FOLDER"));
        for it in held {
            for version in it["item"]["versions"].as_array_mut().expect("versions") {
                let first = version["uid"]["value"].as_str().expect("a uid").to_owned();
                let second = first.strip_suffix("::1").expect("a first version");
                version["preceding_version_uid"] =
                    json!({ "_type": "OBJECT_VERSION_ID", "value": first });
                version["uid"]["value"] = json!(format!("{second}::2"));
                let Some(items) = items else {
                    continue;
                };
                version["data"]["uid"] =
                    json!({ "_type": "OBJECT_VERSION_ID", "value": format!("{second}::2") });
                version["data"]["items"] = items.iter().map(|vo| item(vo)).collect();
            }
        }
    }
    let request = Request::builder()
        .method("POST")
        .uri(format!("{EXT}/message/import/{ehr}"))
        .header(header::AUTHORIZATION, common::basic_credential("clinician"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(extract.to_string()))
        .expect("a request");
    common::send(app, request).await
}

/// An import that brings a directory without references it had says which of them
/// its caller may read, and never that another went: the answer is that of an EHR
/// that hides nothing, and the access log has the record (#8603).
#[tokio::test]
async fn an_import_tells_of_the_references_a_directory_lost_and_of_no_hidden_one() {
    let (_db, pool, app) = Box::pin(app()).await;
    let mut answers = Vec::new();
    for (as_exported, hides) in [(false, false), (false, true), (true, false), (true, true)] {
        let ehr = ehr(&app).await;
        let seen = commit(&app, &ehr).await;
        let other = commit(&app, &ehr).await;
        let tree = if hides {
            folder("record", &[&other, &seen], &[])
        } else {
            folder("record", &[&seen], &[])
        };
        let (status, first, body) = write(&app, &ehr, None, &tree).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        mark(&app, &ehr, Some(&other), false).await;
        let path = format!("{EXT}/message/export/{ehr}");
        let (_, exported) = send(&app, "GET", &path, "clinician", None, None).await;
        let items = [seen.as_str()];
        let items = (!as_exported).then_some(items.as_slice());
        answers.push(imported_directory(&app, &ehr, &exported, items).await);
        let directory = first.split("::").next().expect("an object id");
        let record = format!("directory-references-dropped:{directory}");
        assert_eq!(
            trail(&pool, &record, usize::from(hides)).await.len(),
            usize::from(hides)
        );
    }
    for answer in answers {
        assert_eq!(
            answer,
            (Some("references-not-judged=1".to_owned()), vec![]),
            "nothing hidden and something hidden, changed and as exported"
        );
    }
}

/// The references an import took that its caller may read are counted, and the
/// link leads to the version that still has them, without the hidden one (#8603).
#[tokio::test]
async fn an_import_links_the_directory_that_still_has_the_references() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let kept = commit(&app, &ehr).await;
    let gone = commit(&app, &ehr).await;
    let hidden = commit(&app, &ehr).await;
    let tree = folder("record", &[&kept, &gone, &hidden], &[]);
    let (status, first, body) = write(&app, &ehr, None, &tree).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    mark(&app, &ehr, Some(&hidden), false).await;
    let path = format!("{EXT}/message/export/{ehr}");
    let (_, exported) = send(&app, "GET", &path, "clinician", None, None).await;
    let told = imported_directory(&app, &ehr, &exported, Some(&[&kept])).await;
    let former = format!("{BASE}/ehr/{ehr}/directory/{first}");
    assert_eq!(
        told,
        (
            Some("references-dropped=1, references-not-judged=1".to_owned()),
            vec![format!(
                "<{former}>; rel=\"https://ferroehr.eu/rel/former-directory\""
            )]
        )
    );
    let (status, body) = send(&app, "GET", &former, "clinician", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let served: Value = serde_json::from_str(&body).expect("a FOLDER");
    assert_eq!(shape(&served), json!(["record", [kept, gone], []]));
}
