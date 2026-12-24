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
//! governs: our own design, and a name these rules do not settle is not shown
//! but told as [`Untold`].
//!
//! - The identity is the only one, or the only one whose purpose is legal
//!   ([`LegalPurposes`]): the purpose is free text or coded, so a deployment
//!   lists what its own `PERSON`s write.
//! - The name is the only text of that identity, or the one text that holds
//!   the words of every other, as a full name holds the given and the family
//!   name. Parts alone are not joined: their order is the archetype's.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the stored canonical party body \
              the name is read from"
)]

use serde_json::Value;

use super::card::Untold;

/// The default legal purposes, in the words of RM demographic
/// `PARTY_IDENTITY.purpose` and `PARTY.identities`.
pub(crate) const LEGAL_PURPOSES: [&str; 2] = ["legal", "legal name"];

/// The purposes that mark the legal identity, each the text of the purpose
/// or, for a coded one, its `terminology::code`, compared without case; `None`
/// for [`LEGAL_PURPOSES`], so a default mapping allocates nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct LegalPurposes(Option<Vec<String>>);

impl LegalPurposes {
    /// The purposes `written`.
    pub(super) fn new(written: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        Self(Some(
            written
                .into_iter()
                .map(|purpose| compared(purpose.as_ref()))
                .collect(),
        ))
    }

    /// Whether `purpose`, as purposes are compared, is one of these.
    fn holds(&self, purpose: &str) -> bool {
        match &self.0 {
            Some(listed) => listed.iter().any(|legal| legal == purpose),
            None => LEGAL_PURPOSES.contains(&purpose),
        }
    }

    /// Whether the purpose of `identity`, its `name`, is one of these.
    fn mark(&self, identity: &Value) -> bool {
        let Some(purpose) = identity.get("name") else {
            return false;
        };
        let text = |pointer: &str| purpose.pointer(pointer).and_then(Value::as_str);
        let code = text("/defining_code/terminology_id/value")
            .zip(text("/defining_code/code_string"))
            .map(|(terminology, code)| format!("{terminology}::{code}"));
        text("/value")
            .into_iter()
            .chain(code.as_deref())
            .any(|held| self.holds(&compared(held)))
    }
}

/// `purpose` as purposes are compared.
fn compared(purpose: &str) -> String {
    purpose.trim().to_lowercase()
}

/// The attributes an `ITEM_STRUCTURE` and a `CLUSTER` hold their nodes in.
const NODES: [&str; 3] = ["items", "item", "rows"];

/// The name `body`, a `PERSON`, holds in its identities; `None` when they
/// hold no text.
///
/// # Errors
/// [`Untold`] when they hold one that cannot be told.
pub(super) fn of_identities(body: &Value, legal: &LegalPurposes) -> Result<Option<String>, Untold> {
    let identities = body.get("identities").and_then(Value::as_array);
    let Some(identity) = chosen(identities.into_iter().flatten(), legal)? else {
        return Ok(None);
    };
    let held = held(identity);
    match whole(&held) {
        Some(name) => Ok(Some(name.to_owned())),
        None if held.is_empty() => Ok(None),
        None => Err(Untold::Parts),
    }
}

/// The identity of `identities` a person is shown under: the only one, or
/// the only one `legal` marks; `None` when there is none.
///
/// # Errors
/// [`Untold::Several`] when there are several and `legal` marks not exactly one.
pub(super) fn chosen<'a>(
    identities: impl IntoIterator<Item = &'a Value>,
    legal: &LegalPurposes,
) -> Result<Option<&'a Value>, Untold> {
    let identities: Vec<&Value> = identities.into_iter().collect();
    match identities.as_slice() {
        [] => return Ok(None),
        [only] => return Ok(Some(*only)),
        _ => {}
    }
    let mut marked = identities
        .into_iter()
        .filter(|identity| legal.mark(identity));
    match (marked.next(), marked.next()) {
        (Some(only), None) => Ok(Some(only)),
        _ => Err(Untold::Several),
    }
}

/// The texts of the structure of `identity`, in document order.
pub(super) fn held(identity: &Value) -> Vec<&str> {
    let mut held = Vec::new();
    if let Some(details) = identity.get("details") {
        texts(details, &mut held);
    }
    held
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

    use super::{LegalPurposes, Untold, of_identities};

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

    /// The name of a `PERSON` of `identities` under the default purposes.
    fn name(identities: &[Value]) -> Result<Option<String>, Untold> {
        named(identities, &LegalPurposes::default())
    }

    fn named(identities: &[Value], legal: &LegalPurposes) -> Result<Option<String>, Untold> {
        of_identities(
            &json!({ "_type": "PERSON", "identities": identities }),
            legal,
        )
    }

    #[test]
    fn the_only_text_of_the_only_identity_is_the_name() {
        let only = identity("Roepnaam", &[" Eva Example "]);
        assert_eq!(name(&[only]), Ok(Some("Eva Example".to_owned())));
    }

    #[test]
    fn a_text_that_holds_every_other_is_the_name() {
        let parts = identity("Name", &["Eva", "van Example", "Eva van Example"]);
        assert_eq!(name(&[parts]), Ok(Some("Eva van Example".to_owned())));
    }

    #[test]
    fn parts_without_a_whole_name_are_told_as_parts() {
        let parts = identity("Legal name", &["Example", "Eva"]);
        assert_eq!(name(&[parts]), Err(Untold::Parts));
    }

    #[test]
    fn a_part_of_a_word_is_not_held() {
        let parts = identity("Name", &["Evaline Example", "Eva"]);
        assert_eq!(name(&[parts]), Err(Untold::Parts));
    }

    #[test]
    fn of_several_identities_the_legal_one_is_shown() {
        for legal in ["legal", "Legal name"] {
            let held = [
                identity("Maiden name", &["Eva Proef"]),
                identity(legal, &["Eva Example"]),
            ];
            assert_eq!(name(&held), Ok(Some("Eva Example".to_owned())), "{legal}");
        }
    }

    #[test]
    fn a_deployment_lists_the_purposes_its_persons_write() {
        let held = [
            identity("Meisjesnaam", &["Eva Proef"]),
            identity("Wettelijke naam", &["Eva Example"]),
        ];
        assert_eq!(name(&held), Err(Untold::Several));
        let dutch = LegalPurposes::new(["legal", " WETTELIJKE naam"]);
        assert_eq!(named(&held, &dutch), Ok(Some("Eva Example".to_owned())));
    }

    #[test]
    fn a_coded_purpose_is_compared_by_its_code_too() {
        let mut official = identity("Officiële naam", &["Eva Example"]);
        official["name"] = json!({ "_type": "DV_CODED_TEXT", "value": "Officiële naam",
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                "code_string": "at24" } });
        let held = [identity("Meisjesnaam", &["Eva Proef"]), official];
        for (purpose, answer) in [
            ("local::at24", Ok(Some("Eva Example".to_owned()))),
            ("officiële naam", Ok(Some("Eva Example".to_owned()))),
            ("other::at24", Err(Untold::Several)),
            ("at24", Err(Untold::Several)),
        ] {
            assert_eq!(
                named(&held, &LegalPurposes::new([purpose])),
                answer,
                "{purpose}"
            );
        }
    }

    #[test]
    fn several_identities_with_no_single_legal_one_are_told_as_several() {
        let nickname = || identity("nickname", &["Eef"]);
        assert_eq!(
            name(&[nickname(), identity("alias", &["Eva"])]),
            Err(Untold::Several)
        );
        let legal = |text| identity("legal", &[text]);
        assert_eq!(
            name(&[legal("Eva Example"), legal("Eva Proef")]),
            Err(Untold::Several)
        );
    }

    #[test]
    fn a_legal_identity_that_cannot_be_read_does_not_yield_to_another() {
        let held = [
            identity("legal", &["Example", "Eva"]),
            identity("nickname", &["Eef"]),
        ];
        assert_eq!(name(&held), Err(Untold::Parts));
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
            let name = of_identities(&body, &LegalPurposes::default());
            assert_eq!(name, Ok(Some("Eva Example".to_owned())), "{details}");
        }
    }

    #[test]
    fn a_person_without_a_text_in_its_identities_has_no_name() {
        assert_eq!(name(&[]), Ok(None));
        assert_eq!(name(&[identity("legal", &[" "])]), Ok(None));
        let bare = json!({ "_type": "PERSON" });
        assert_eq!(of_identities(&bare, &LegalPurposes::default()), Ok(None));
    }
}
