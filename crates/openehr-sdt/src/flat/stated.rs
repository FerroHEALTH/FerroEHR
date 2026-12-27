// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The language, territory and composer a document states at their own paths
//! (`simplified_formats` master05 §COMPOSITION), placed before any `ctx/` key.
//!
//! The `ctx/` keys "set default values in the rm-tree" (master06), and a default
//! holds where nothing is stated. The other attributes such a key fills are
//! stated in the walk and keep their value the same way.

#![expect(
    clippy::disallowed_types,
    reason = "a datum of the simplified wire is a JSON scalar (ITS-REST Simplified Formats)"
)]

use std::borrow::Cow;

use openehr_rm::v1_2::access::RmObject;
use serde_json::Value;

use crate::flat::error::FlatError;
use crate::flat::map;
use crate::flat::refs::RefDefaults;
use crate::flat::sim::SimNode;
use crate::flat::typed::{Build, Obj, o};

/// What the document states of the COMPOSITION's own attributes.
#[derive(Debug, Default)]
pub(crate) struct Stated {
    language: Option<Obj>,
    territory: Option<Obj>,
    composer: Option<Obj>,
}

impl Stated {
    /// Reads the three below `root`, whose identifier is `root_id`; `ctx` is the
    /// document's own `ctx/` node.
    ///
    /// # Errors
    /// The refusals of a `CODE_PHRASE` and of a party, by the key they stand at.
    pub(crate) fn of(
        root: &SimNode,
        root_id: &str,
        ctx: Option<&SimNode>,
        refs: RefDefaults<'_>,
    ) -> Result<Self, FlatError> {
        let node = |name: &str| root.child(name).filter(|node| !node.is_empty());
        let phrase = |name: &str, terminology: &str| {
            node(name)
                .map(|node| code_phrase(node, terminology, &format!("{root_id}/{name}")))
                .transpose()
        };
        Ok(Self {
            language: phrase("language", "ISO_639-1")?,
            territory: phrase("territory", "ISO_3166-1")?,
            composer: match node("composer") {
                Some(node) => composer(node, ctx, refs, &format!("{root_id}/composer"))?,
                None => None,
            },
        })
    }

    /// Writes what was stated into `composition`.
    ///
    /// # Errors
    /// [`FlatError::Rm`], never for these classes.
    pub(crate) fn write(self, composition: &mut dyn RmObject) -> Result<(), FlatError> {
        for (attribute, value) in [
            ("language", self.language),
            ("territory", self.territory),
            ("composer", self.composer),
        ] {
            if let Some(value) = value {
                composition.put(attribute, o(value))?;
            }
        }
        Ok(())
    }
}

/// The `CODE_PHRASE` of `node`, in `terminology` where it names none.
fn code_phrase(node: &SimNode, terminology: &str, path: &str) -> Result<Obj, FlatError> {
    let mut node = Cow::Borrowed(node);
    if node.raw.is_none() && !node.attrs.contains_key("terminology") {
        node.to_mut()
            .attrs
            .insert(Cow::Borrowed("terminology"), terminology.into());
    }
    map::build_leaf(&node, "CODE_PHRASE", path)
}

/// The composer `node` states; `None` for one the `ctx/composer_*` keys carry
/// whole beside no such key, which resolves as their value.
///
/// NOTE: master06 does not say whether its composer keys complete a stated composer. They do for the same person only: our own design, so that no one gets the id of another.
fn composer(
    node: &SimNode,
    ctx: Option<&SimNode>,
    refs: RefDefaults<'_>,
    path: &str,
) -> Result<Option<Obj>, FlatError> {
    if let Some(raw) = map::raw_value(node, path, map::PARTY_PROXY_CLASSES) {
        return raw.map(Some);
    }
    map::known::refuse_unread(node, "PARTY_PROXY", "", &|| path.to_owned())?;
    let default = |key: &str| ctx?.child(key)?.bare();
    let (name, id) = (default("composer_name"), default("composer_id"));
    let is_self = default("composer_self").and_then(Value::as_bool) == Some(true);
    if name.is_none() && id.is_none() && !is_self && !map::parties::exceeds_ctx(node) {
        return Ok(None);
    }
    let agrees = |suffix: &str, default: Option<&Value>| {
        let stated = node.attrs.get(suffix);
        stated.is_none() || default.is_none() || stated == default
    };
    let same =
        agrees("name", name) && agrees("id", id) && !(is_self && node.attrs.contains_key("name"));
    let mut whole = node.clone();
    if same {
        let class = Value::from("PARTY_SELF");
        let filled = [
            ("name", name.filter(|_| !is_self)),
            ("id", id),
            ("_type", is_self.then_some(&class)),
        ];
        for (suffix, value) in filled {
            if let Some(value) = value {
                whole
                    .attrs
                    .entry(Cow::Borrowed(suffix))
                    .or_insert_with(|| value.clone());
            }
        }
    }
    map::parties::build_party(&refs.party(&whole), "PERSON")
        .map(Some)
        .map_err(|e| e.under(|| path.to_owned()))
}
