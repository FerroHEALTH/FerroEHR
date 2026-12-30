// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The FLAT document an example is built from, while the template is walked.

use std::collections::HashSet;

use serde_json::{Map, Value};

use crate::flat::error::FlatError;
use crate::flat::path::{MAX_SEGMENTS, halves};
use crate::flat::room::{MAX_ANSWER_BYTES, Room};
use crate::flat::sim::flat::parse_flat_within;
use crate::flat::sim::{MAX_NODES, SimDocument};
use crate::flat::webtemplate::model::WebTemplateNode;

/// The entries of an example, in the order the walk writes them.
///
/// It holds no more than [`MAX_ANSWER_BYTES`], and no key of more than [`MAX_SEGMENTS`]:
/// from the first entry over a limit on it takes none, and [`into_document`](Self::into_document)
/// refuses the whole.
pub(super) struct Draft {
    entries: Vec<(String, Value)>,
    room: Room,
    refused: Option<FlatError>,
    empty: HashSet<Visit>,
}

/// One way to walk a node, by all that decides whether an entry comes of it.
///
/// The template and the detail level are those of the draft, and the prefix and the
/// instance index only name the entries. A node below an optional one is left out of a
/// `Required` example, at whatever depth it stands.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Visit {
    node: *const WebTemplateNode,
    below_optional: bool,
    force: bool,
}

impl Visit {
    /// The walk of `node`, `force`d or not, below `opt_depth` optional nodes.
    pub(super) const fn of(node: &WebTemplateNode, opt_depth: usize, force: bool) -> Self {
        Self {
            node: std::ptr::from_ref(node),
            below_optional: opt_depth > 0,
            force,
        }
    }
}

impl Draft {
    /// A draft without an entry, with room for `bytes`.
    pub(super) fn within(bytes: usize) -> Self {
        Self {
            entries: Vec::new(),
            room: Room::of(bytes),
            refused: None,
            empty: HashSet::new(),
        }
    }

    /// A draft without an entry.
    pub(super) fn new() -> Self {
        Self::within(MAX_ANSWER_BYTES)
    }

    /// Adds the entry `key`; a later one of the same key replaces it.
    pub(super) fn insert(&mut self, key: String, value: Value) {
        if self.refused.is_some() {
            return;
        }
        let text = value.as_str().map_or(0, str::len);
        let bytes = size_of::<(String, Value)>() + key.len() + text;
        let (limit, of) = if halves(&key).0.split('/').count() > MAX_SEGMENTS {
            (MAX_SEGMENTS, "segments in one key")
        } else if self.room.take(bytes) {
            self.entries.push((key, value));
            return;
        } else {
            (self.room.limit(), "bytes")
        };
        self.refused = Some(too_large(&key, limit, of));
    }

    /// Whether `visit` needs no walk: an earlier one gave no entry, or the draft takes none.
    pub(super) fn gives_nothing(&self, visit: &Visit) -> bool {
        self.refused.is_some() || self.empty.contains(visit)
    }

    /// Keeps that `visit` gave no entry.
    pub(super) fn gave_nothing(&mut self, visit: Visit) {
        self.empty.insert(visit);
    }

    /// How many entries were written so far.
    pub(super) const fn written(&self) -> usize {
        self.entries.len()
    }

    /// The keys written after the first `written` entries.
    pub(super) fn keys_since(&self, written: usize) -> impl Iterator<Item = &str> {
        self.entries
            .iter()
            .skip(written)
            .map(|(key, _)| key.as_str())
    }

    /// The entries as a FLAT document.
    ///
    /// # Errors
    /// [`FlatError::ExampleTooLarge`] when they went over a limit.
    pub(super) fn into_flat(self) -> Result<Map<String, Value>, FlatError> {
        match self.refused {
            Some(refused) => Err(refused),
            None => Ok(self.entries.into_iter().collect()),
        }
    }

    /// The entries as the simplified tree the build reads.
    ///
    /// # Errors
    /// [`FlatError::ExampleTooLarge`] when they went over a limit or make more than
    /// [`MAX_NODES`] nodes, and as [`parse_flat_within`] for a key that does not read.
    pub(super) fn into_document(self) -> Result<SimDocument, FlatError> {
        let nodes = Room::of(MAX_NODES);
        parse_flat_within(&self.into_flat()?, &nodes).map_err(|error| match error {
            FlatError::MalformedPath { path, .. } if nodes.check().is_err() => {
                too_large(&path, MAX_NODES, "nodes")
            }
            error => error,
        })
    }
}

/// The refusal of an example with more than `limit` of what `of` names, at the FLAT `key`.
fn too_large(key: &str, limit: usize, of: &'static str) -> FlatError {
    /// The most characters of the key the refusal states.
    const STATED: usize = 128;
    let mut path: String = key.chars().take(STATED).collect();
    if path.len() < key.len() {
        path.push_str("...");
    }
    FlatError::ExampleTooLarge { path, limit, of }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// What `draft` is refused for.
    fn refusal(draft: Draft) -> Option<&'static str> {
        match draft.into_document() {
            Err(FlatError::ExampleTooLarge { of, .. }) => Some(of),
            _ => None,
        }
    }

    #[test]
    fn a_draft_at_its_limits_is_a_document() {
        let mut draft = Draft::new();
        draft.insert(vec!["a"; MAX_SEGMENTS].join("/"), json!("x"));
        assert!(draft.into_document().is_ok());
    }

    #[test]
    fn a_draft_over_its_bytes_takes_no_more() {
        let mut draft = Draft::within(200);
        draft.insert("a/b".to_owned(), json!("x"));
        draft.insert("a/c".to_owned(), json!("x".repeat(200)));
        draft.insert("a/d".to_owned(), json!("x"));
        assert_eq!(draft.written(), 1);
        assert_eq!(refusal(draft), Some("bytes"));
    }

    #[test]
    fn a_key_of_too_many_segments_is_refused() {
        let mut draft = Draft::new();
        draft.insert(vec!["a"; MAX_SEGMENTS + 1].join("/"), json!("x"));
        assert_eq!(refusal(draft), Some("segments in one key"));
    }

    #[test]
    fn a_draft_of_too_many_nodes_is_refused() {
        let mut draft = Draft::new();
        for i in 0..5 {
            draft.insert(format!("a/b{i}:60000"), json!("x"));
        }
        assert_eq!(refusal(draft), Some("nodes"));
    }
}
