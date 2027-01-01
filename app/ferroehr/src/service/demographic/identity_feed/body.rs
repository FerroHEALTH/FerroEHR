// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The edits an applied PMIR message makes to a patient `PERSON` body: the
//! record subject elements it moves and the patient identifier elements it
//! removes.
//!
//! A record subject element is moved verbatim, so the survivor carries the
//! element the registering system wrote. An identifier is removed by its
//! issuer and the id the stored body carries. Identifiers are added through
//! the template-aware mapped write, never here, and so is the element of a
//! pseudonym, which only takes its coded name here. No openEHR spec governs these
//! edits: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the stored canonical party body an \
              applied identity change edits"
)]

use serde_json::Value;

use crate::party_binding::policy_mark::{coded, coded_term};
use crate::service::demographic::identity_feed::plan::Row;
use crate::service::demographic::mapped_write::{held, step_parts};
use crate::storage::error::StorageError;
use openehr_rm::draft::access_control::terminology::{RecordSubject, TERMINOLOGY_ID_ACCESS, Term};

/// A record subject reference: its namespace and its id.
pub(crate) type SubjectRef = (String, String);

/// Whether `subjects` holds `subject`: its namespace as written and its id in
/// any ASCII case.
pub(super) fn named(subjects: &[SubjectRef], subject: &SubjectRef) -> bool {
    subjects
        .iter()
        .any(|(namespace, id)| *namespace == subject.0 && id.eq_ignore_ascii_case(&subject.1))
}

/// Whether `node` is an `ELEMENT` named by the record subject code.
fn is_record_subject(node: &Value) -> bool {
    node.get("name")
        .and_then(coded)
        .is_some_and(|code| RecordSubject::read(TERMINOLOGY_ID_ACCESS, &code).is_ok())
}

/// The reference the record subject element `node` names.
fn reference(node: &Value) -> Option<SubjectRef> {
    let value = node.get("value")?;
    Some((
        value.get("issuer")?.as_str()?.to_owned(),
        value.get("id")?.as_str()?.to_owned(),
    ))
}

/// The record subjects `body` declares in `details.items`, in order.
pub(super) fn record_subjects(body: &Value) -> Vec<SubjectRef> {
    body.pointer("/details/items")
        .and_then(Value::as_array)
        .map_or_default(|items| {
            items
                .iter()
                .filter(|item| is_record_subject(item))
                .filter_map(reference)
                .collect()
        })
}

/// Removes from `body` the record subject elements naming one of `subjects`
/// (the id compared without case, as the projection does) and returns them.
pub(super) fn take_record_subjects(body: &mut Value, subjects: &[SubjectRef]) -> Vec<Value> {
    let Some(Value::Array(items)) = body.pointer_mut("/details/items") else {
        return Vec::new();
    };
    let wanted = |item: &Value| {
        is_record_subject(item) && reference(item).is_some_and(|subject| named(subjects, &subject))
    };
    let (taken, kept): (Vec<Value>, Vec<Value>) = items.drain(..).partition(|item| wanted(item));
    *items = kept;
    taken
}

/// Whether `body` declares every one of `subjects`, the id compared without
/// case as [`take_record_subjects`] does.
pub(super) fn declares(body: &Value, subjects: &[SubjectRef]) -> bool {
    let held = record_subjects(body);
    subjects.iter().all(|subject| named(&held, subject))
}

/// Appends the record subject `elements` to the `details.items` of `body`,
/// skipping one whose reference it already declares.
pub(super) fn put_record_subjects(body: &mut Value, elements: Vec<Value>) {
    let held = record_subjects(body);
    // NOTE: the stored typed rendering leaves an empty `items` out, so the
    // list is opened again when the first element returns (#6003).
    let Some(Value::Array(items)) = body
        .pointer_mut("/details")
        .and_then(Value::as_object_mut)
        .map(|details| {
            details
                .entry("items")
                .or_insert_with(|| Value::Array(Vec::new()))
        })
    else {
        return;
    };
    for element in elements {
        let duplicate = reference(&element).is_some_and(|subject| named(&held, &subject));
        if !duplicate {
            items.push(element);
        }
    }
}

/// Declares in `body` the record subject `drawn` holds as the first item of its
/// `details`: a party of the same template with nothing else in it.
pub(super) fn declare(body: &mut Value, mut drawn: Value) {
    let Some(mut element) = drawn
        .pointer_mut("/details/items")
        .and_then(Value::as_array_mut)
        .and_then(Vec::pop)
    else {
        return;
    };
    if let Some(element) = element.as_object_mut() {
        element.insert(
            "name".to_owned(),
            coded_term(RecordSubject::RecordSubject, "record_subject"),
        );
    }
    if let (Some(body), Some(details)) = (body.as_object_mut(), drawn.get_mut("details")) {
        body.entry("details").or_insert_with(|| details.take());
    }
    put_record_subjects(body, vec![element]);
}

/// `drawn` with nothing in its `details`, which stay to take an element.
pub(super) fn emptied(mut drawn: Value) -> Value {
    if let Some(Value::Array(items)) = drawn.pointer_mut("/details/items") {
        items.clear();
    }
    drawn
}

/// Removes from `body` each `ELEMENT` at the patient identifier `path` whose
/// value is the `DV_IDENTIFIER` `row` names by its issuer, its type and the id as
/// stored; whether one was removed. A sign-in's of the same issuer and id has a type of
/// its own and stays.
pub(super) fn remove_identifier(body: &mut Value, path: &str, row: &Row) -> bool {
    at_path(body, &steps(path), true, &mut |items, node_id| {
        let before = items.len();
        items.retain(|item| !(held(item, node_id) && carries(item.get("value"), row)));
        items.len() != before
    })
}

/// Appends to the first array the patient identifier `path` reaches in
/// `body` an `ELEMENT` shaped as the first one there, holding `value`;
/// whether one was appended. With no `ELEMENT` at the path to shape it,
/// nothing is appended and the caller writes it through the template.
pub(super) fn push_identifier(body: &mut Value, path: &str, value: &Value) -> bool {
    at_path(body, &steps(path), false, &mut |items, node_id| {
        let Some(mut element) = items.iter().find(|item| held(item, node_id)).cloned() else {
            return false;
        };
        let Some(slot) = element.get_mut("value") else {
            return false;
        };
        *slot = value.clone();
        items.push(element);
        true
    })
}

/// Whether the stored bodies `before` and `after` of a `PERSON` differ only in what the
/// feed may write: the identifiers at `path` of a type that is none of `sign_in`, the
/// record subjects `moved`, and, when it `filled` something in, what was added.
///
/// # Errors
/// [`StorageError::Database`] on a body that is not JSON.
pub(crate) fn only_fed_differs(
    (before, after): (&str, &str),
    (path, sign_in): (&str, &[String]),
    moved: &[SubjectRef],
    filled: bool,
) -> Result<bool, StorageError> {
    let rest = |body: &str| -> Result<Value, StorageError> {
        let mut body: Value = serde_json::from_str(body).map_err(StorageError::body_decode)?;
        if let Some(body) = body.as_object_mut() {
            body.remove("uid");
        }
        at_path(&mut body, &steps(path), true, &mut |items, node_id| {
            items.retain(|item| !(held(item, node_id) && is_number(item.get("value"), sign_in)));
            true
        });
        take_record_subjects(&mut body, moved);
        if let Some(details) = body.pointer_mut("/details").and_then(Value::as_object_mut)
            && details
                .get("items")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
        {
            details.remove("items");
        }
        Ok(body)
    };
    let (before, after) = (rest(before)?, rest(after)?);
    Ok(before == after || (filled && adds_only(&before, &after)))
}

/// Whether `value` is a `DV_IDENTIFIER` of a type that is none of `sign_in`.
fn is_number(value: Option<&Value>, sign_in: &[String]) -> bool {
    value.is_some_and(|value| {
        let kind = value.get("type").and_then(Value::as_str);
        value.get("_type").and_then(Value::as_str) == Some("DV_IDENTIFIER")
            && !kind.is_some_and(|kind| sign_in.iter().any(|one| one == kind))
    })
}

/// Whether `after` holds everything `before` does, in the same order, and more.
fn adds_only(before: &Value, after: &Value) -> bool {
    match (before, after) {
        (Value::Object(before), Value::Object(after)) => before.iter().all(|(key, value)| {
            after
                .get(key)
                .is_some_and(|written| adds_only(value, written))
        }),
        (Value::Array(before), Value::Array(after)) => {
            let mut written = after.iter();
            before
                .iter()
                .all(|value| written.any(|written| adds_only(value, written)))
        }
        _ => before == after,
    }
}

/// The steps of an `ELEMENT` path, without a trailing `/value`.
fn steps(path: &str) -> Vec<&str> {
    path.trim_end_matches("/value")
        .trim_start_matches('/')
        .split('/')
        .collect()
}

/// Calls `visit` with each array the last of `steps` names under `node` and
/// that step's node id, in every node the steps before it reach: every one
/// when `every`, else until one answers `true`; whether one did.
fn at_path(
    node: &mut Value,
    steps: &[&str],
    every: bool,
    visit: &mut dyn FnMut(&mut Vec<Value>, Option<&str>) -> bool,
) -> bool {
    let Some((step, rest)) = steps.split_first() else {
        return false;
    };
    let (attribute, node_id) = step_parts(step);
    match node.get_mut(attribute) {
        Some(Value::Array(items)) if rest.is_empty() => visit(items, node_id),
        Some(Value::Array(items)) => {
            let mut any = false;
            for item in items.iter_mut().filter(|item| held(item, node_id)) {
                any |= at_path(item, rest, every, visit);
                if any && !every {
                    break;
                }
            }
            any
        }
        Some(single) if !rest.is_empty() && held(single, node_id) => {
            at_path(single, rest, every, visit)
        }
        _ => false,
    }
}

/// Whether `value` is the `DV_IDENTIFIER` `row` names.
fn carries(value: Option<&Value>, row: &Row) -> bool {
    value.is_some_and(|value| {
        value.get("_type").and_then(Value::as_str) == Some("DV_IDENTIFIER")
            && value.get("issuer").and_then(Value::as_str) == Some(row.issuer.as_str())
            && value
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                == row.identifier_type
            && value.get("id").and_then(Value::as_str) == Some(row.value.as_str())
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn subject(namespace: &str, id: &str) -> Value {
        json!({ "_type": "ELEMENT", "archetype_node_id": "id36",
            "name": { "_type": "DV_CODED_TEXT", "value": "record_subject",
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": TERMINOLOGY_ID_ACCESS },
                    "code_string": "record_subject" } },
            "value": { "_type": "DV_IDENTIFIER", "issuer": namespace, "id": id, "type": "PI" } })
    }

    fn identifier(issuer: &str, id: &str) -> Value {
        json!({ "_type": "ELEMENT", "archetype_node_id": "id3",
            "name": { "_type": "DV_TEXT", "value": "Patient identifier" },
            "value": { "_type": "DV_IDENTIFIER", "issuer": issuer, "id": id, "type": "NI" } })
    }

    fn person(items: &[Value]) -> Value {
        json!({ "_type": "PERSON", "details": { "_type": "ITEM_TREE", "items": items } })
    }

    #[test]
    fn record_subjects_move_verbatim_and_once() {
        let mut a = person(&[
            identifier("urn:oid:2.999.4", "A-1"),
            subject("urn:ns", "P-A"),
        ]);
        let mut b = person(&[subject("urn:ns", "P-B")]);
        let taken = take_record_subjects(&mut a, &[("urn:ns".to_owned(), "p-a".to_owned())]);
        assert_eq!(taken, vec![subject("urn:ns", "P-A")]);
        assert_eq!(record_subjects(&a), Vec::<SubjectRef>::new());
        put_record_subjects(&mut b, taken.clone());
        put_record_subjects(&mut b, taken);
        assert_eq!(
            record_subjects(&b),
            vec![
                ("urn:ns".to_owned(), "P-B".to_owned()),
                ("urn:ns".to_owned(), "P-A".to_owned())
            ]
        );
    }

    #[test]
    fn a_body_with_no_details_declares_no_subject_put_into_it() {
        let named = [("urn:ns".to_owned(), "p-a".to_owned())];
        let mut bare = json!({ "_type": "PERSON" });
        put_record_subjects(&mut bare, vec![subject("urn:ns", "P-A")]);
        assert!(!declares(&bare, &named));
        let mut holder = person(&[]);
        put_record_subjects(&mut holder, vec![subject("urn:ns", "P-A")]);
        assert!(declares(&holder, &named));
        assert!(declares(&bare, &[]), "nothing to declare");
    }

    #[test]
    fn a_drawn_element_is_declared_under_its_coded_name() {
        let mut element = subject("urn:ns", "P-A");
        element["name"] = json!({ "_type": "DV_TEXT", "value": "Record subject" });
        let drawn = person(&[element]);
        let made = [("urn:ns".to_owned(), "p-a".to_owned())];
        let mut empty = emptied(drawn.clone());
        assert_eq!(empty, person(&[]));
        declare(&mut empty, drawn.clone());
        assert_eq!(empty, person(&[subject("urn:ns", "P-A")]));
        let mut bare = json!({ "_type": "PERSON" });
        declare(&mut bare, drawn);
        assert!(declares(&bare, &made), "the drawn details are taken over");
    }

    #[test]
    fn an_identifier_is_appended_in_the_shape_of_its_siblings() {
        let mut body = person(&[identifier("urn:oid:2.999.4", "A-1")]);
        body["details"]["archetype_node_id"] = json!("id2");
        let path = "/details[id2]/items[id3]";
        let value = json!({ "_type": "DV_IDENTIFIER", "issuer": "urn:oid:2.999.4", "id": "A-2",
            "type": "NI" });
        assert!(push_identifier(&mut body, path, &value));
        assert_eq!(
            body.pointer("/details/items/1"),
            Some(&identifier("urn:oid:2.999.4", "A-2"))
        );
        let mut bare = person(&[]);
        bare["details"]["archetype_node_id"] = json!("id2");
        assert!(
            !push_identifier(&mut bare, path, &value),
            "no sibling shapes it"
        );
    }

    #[test]
    fn a_number_is_the_feeds_to_write_and_a_sign_in_or_a_name_is_not() {
        let login = json!({ "_type": "ELEMENT", "archetype_node_id": "id3",
            "value": { "_type": "DV_IDENTIFIER", "issuer": "urn:oid:2.999.4", "id": "A-1",
                       "type": "login" } });
        let of = |items: &[Value], name: Option<&str>| {
            let mut body = person(items);
            body["details"]["archetype_node_id"] = json!("id2");
            if let Some(name) = name {
                body["identities"] = json!([{ "name": name }]);
            }
            body.to_string()
        };
        let own = subject("urn:ns", "P-A");
        let number = identifier("urn:oid:2.999.4", "A-1");
        let before = of(&[login.clone(), own.clone()], None);
        let differs = |after: &str, moved: &[SubjectRef], filled: bool| {
            let at = ("/details[id2]/items[id3]", &["login".to_owned()][..]);
            only_fed_differs((&before, after), at, moved, filled).expect("both are JSON")
        };
        let numbered = of(&[login.clone(), own.clone(), number.clone()], None);
        assert!(differs(&numbered, &[], false));
        assert!(
            !differs(&of(&[own.clone(), number], None), &[], true),
            "no sign-in"
        );
        let bare = of(std::slice::from_ref(&login), None);
        assert!(!differs(&bare, &[], true), "no record subject");
        assert!(differs(
            &bare,
            &[("urn:ns".to_owned(), "p-a".to_owned())],
            false
        ));
        let named = of(&[login, own], Some("Eva"));
        assert!(!differs(&named, &[], false));
        assert!(differs(&named, &[], true));
    }

    #[test]
    fn an_identifier_is_removed_by_issuer_and_stored_id_at_its_path() {
        let mut body = person(&[
            identifier("urn:oid:2.999.4", "A-1"),
            identifier("urn:oid:2.999.4", "A-2"),
            subject("urn:oid:2.999.4", "A-1"),
        ]);
        let path = "/details[id2]/items[id3]";
        let row = |identifier_type: &str| Row {
            issuer: "urn:oid:2.999.4".to_owned(),
            value: "A-1".to_owned(),
            identifier_type: identifier_type.to_owned(),
        };
        assert!(!remove_identifier(&mut body, path, &row("NI")));
        body["details"]["archetype_node_id"] = json!("id2");
        assert!(
            !remove_identifier(&mut body, path, &row("login")),
            "of another type"
        );
        assert!(remove_identifier(&mut body, path, &row("NI")));
        assert!(!remove_identifier(&mut body, path, &row("NI")));
        let items = body
            .pointer("/details/items")
            .and_then(Value::as_array)
            .cloned();
        assert_eq!(
            items,
            Some(vec![
                identifier("urn:oid:2.999.4", "A-2"),
                subject("urn:oid:2.999.4", "A-1")
            ]),
            "the record subject element under another node id stays"
        );
    }
}
