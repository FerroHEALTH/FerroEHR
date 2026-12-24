// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person's name as the reference model alone holds it, whatever the
//! archetype.
//!
//! RM demographic promises three things: `PARTY.identities` is never empty
//! and holds the names of the party, "such as legal name, stage names,
//! aliases, nicknames"; `PARTY_IDENTITY.purpose` is the identity's `name`,
//! "e.g. legal, stagename, nickname"; and `PARTY_IDENTITY.details` is "a
//! parseable string or a small structure of strings". Which identity a list
//! shows, and which string of a structure is the whole name, no openEHR spec
//! governs: our own design, and a name these rules do not settle is no name.
//!
//! - The identity is the only one, or the only one whose purpose is legal.
//! - The name is the only text of that identity, or the one text that holds
//!   the words of every other, as a full name holds the given and the family
//!   name. Parts alone are not joined: their order is the archetype's.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the stored canonical party body \
              the name is read from"
)]

use serde_json::Value;

/// The purposes that name the legal identity, in the words of RM demographic
/// `PARTY_IDENTITY.purpose` and `PARTY.identities`.
const LEGAL: [&str; 2] = ["legal", "legal name"];

/// The attributes an `ITEM_STRUCTURE` and a `CLUSTER` hold their nodes in.
const NODES: [&str; 3] = ["items", "item", "rows"];

/// The name `body`, a `PERSON`, holds in its identities, when it can be told.
pub(super) fn of_identities(body: &Value) -> Option<String> {
    let identities = body.get("identities")?.as_array()?;
    let mut held = Vec::new();
    texts(chosen(identities)?.get("details")?, &mut held);
    whole(&held).map(str::to_owned)
}

/// The identity of `identities` a person is shown under: the only one, or
/// the only one whose purpose is legal.
pub(super) fn chosen<'a>(identities: impl IntoIterator<Item = &'a Value>) -> Option<&'a Value> {
    let identities: Vec<&Value> = identities.into_iter().collect();
    if let [only] = identities.as_slice() {
        return Some(*only);
    }
    let mut legal = identities.into_iter().filter(|identity| is_legal(identity));
    let first = legal.next()?;
    legal.next().is_none().then_some(first)
}

/// Whether the purpose of `identity`, its `name`, is legal.
fn is_legal(identity: &Value) -> bool {
    identity
        .pointer("/name/value")
        .and_then(Value::as_str)
        .is_some_and(|purpose| LEGAL.contains(&purpose.trim().to_lowercase().as_str()))
}

/// Pushes the text of each `ELEMENT` under `node` onto `out`, in document
/// order, trimmed and never empty.
fn texts<'a>(node: &'a Value, out: &mut Vec<&'a str>) {
    if let Some(value) = node.get("value") {
        let is_text = matches!(
            value.get("_type").and_then(Value::as_str),
            Some("DV_TEXT" | "DV_CODED_TEXT")
        );
        let text = value.get("value").and_then(Value::as_str).map(str::trim);
        out.extend(text.filter(|text| is_text && !text.is_empty()));
    }
    for held in NODES.iter().filter_map(|attribute| node.get(attribute)) {
        match held {
            Value::Array(nodes) => nodes.iter().for_each(|node| texts(node, out)),
            node => texts(node, out),
        }
    }
}

/// The text of `held` that holds the words of every other.
fn whole<'a>(held: &[&'a str]) -> Option<&'a str> {
    held.iter()
        .find(|name| held.iter().all(|part| holds_words(name, part)))
        .copied()
}

/// Whether the words of `part` stand together in `name`.
fn holds_words(name: &str, part: &str) -> bool {
    let name: Vec<&str> = name.split_whitespace().collect();
    let part: Vec<&str> = part.split_whitespace().collect();
    !part.is_empty() && name.windows(part.len()).any(|words| words == part)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::of_identities;

    fn identity(purpose: &str, texts: &[&str]) -> Value {
        let items: Vec<Value> = texts
            .iter()
            .map(|text| {
                json!({ "_type": "ELEMENT", "archetype_node_id": "at0009",
                    "name": { "_type": "DV_TEXT", "value": "Part" },
                    "value": { "_type": "DV_TEXT", "value": text } })
            })
            .collect();
        json!({ "_type": "PARTY_IDENTITY", "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": purpose },
            "details": { "_type": "ITEM_TREE", "archetype_node_id": "at0002", "items": items } })
    }

    fn name(identities: &[Value]) -> Option<String> {
        of_identities(&json!({ "_type": "PERSON", "identities": identities }))
    }

    #[test]
    fn the_only_text_of_the_only_identity_is_the_name() {
        let only = identity("Roepnaam", &[" Eva Example "]);
        assert_eq!(name(&[only]).as_deref(), Some("Eva Example"));
    }

    #[test]
    fn a_text_that_holds_every_other_is_the_name() {
        let parts = identity("Name", &["Eva", "van Example", "Eva van Example"]);
        assert_eq!(name(&[parts]).as_deref(), Some("Eva van Example"));
    }

    #[test]
    fn parts_without_a_whole_name_are_no_name() {
        assert_eq!(name(&[identity("Legal name", &["Example", "Eva"])]), None);
    }

    #[test]
    fn a_part_of_a_word_is_not_held() {
        assert_eq!(name(&[identity("Name", &["Evaline Example", "Eva"])]), None);
    }

    #[test]
    fn of_several_identities_the_legal_one_is_shown() {
        for legal in ["legal", "Legal name"] {
            let held = [
                identity("Maiden name", &["Eva Proef"]),
                identity(legal, &["Eva Example"]),
            ];
            assert_eq!(name(&held).as_deref(), Some("Eva Example"), "{legal}");
        }
    }

    #[test]
    fn several_identities_with_no_single_legal_one_are_no_name() {
        let nickname = || identity("nickname", &["Eef"]);
        assert_eq!(name(&[nickname(), identity("alias", &["Eva"])]), None);
        let legal = |text| identity("legal", &[text]);
        assert_eq!(name(&[legal("Eva Example"), legal("Eva Proef")]), None);
    }

    #[test]
    fn a_legal_identity_that_cannot_be_read_does_not_yield_to_another() {
        let held = [
            identity("legal", &["Example", "Eva"]),
            identity("nickname", &["Eef"]),
        ];
        assert_eq!(name(&held), None);
    }

    #[test]
    fn a_name_is_read_from_every_item_structure() {
        let element =
            json!({ "_type": "ELEMENT", "value": { "_type": "DV_TEXT", "value": "Eva Example" } });
        let cluster = json!({ "_type": "CLUSTER", "items": [element] });
        for details in [
            json!({ "_type": "ITEM_SINGLE", "item": element }),
            json!({ "_type": "ITEM_LIST", "items": [element] }),
            json!({ "_type": "ITEM_TREE", "items": [cluster] }),
            json!({ "_type": "ITEM_TABLE", "rows": [cluster] }),
        ] {
            let body = json!({ "identities": [{ "_type": "PARTY_IDENTITY", "details": details }] });
            assert_eq!(
                of_identities(&body).as_deref(),
                Some("Eva Example"),
                "{details}"
            );
        }
    }

    #[test]
    fn a_person_without_a_text_in_its_identities_has_no_name() {
        assert_eq!(name(&[]), None);
        assert_eq!(name(&[identity("legal", &[" "])]), None);
        assert_eq!(of_identities(&json!({ "_type": "PERSON" })), None);
    }
}
