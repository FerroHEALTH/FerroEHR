// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The start tags the canonical-XML reader opens: their names, their
//! attributes and the prefixes those carry.

use std::borrow::Cow;

use quick_xml::events::BytesStart;

use super::{StartTag, XSI_NS, XmlError, XmlReader};

/// The attribute prefixes whose meaning no declaration has to be looked up
/// for, `xsi` first, as the one canonical XML writes.
const USUAL_PREFIXES: [&str; 3] = ["xsi:", "xmlns:", "xml:"];

impl<'a> XmlReader<'a> {
    /// The local name of the element whose start tag stands at byte `offset`,
    /// read there as `local` at the end of its qualified name of `qualified`
    /// bytes: the document's own bytes, or a copy where they do not stand there.
    pub(super) fn name_at(&self, offset: usize, qualified: usize, local: &str) -> Cow<'a, str> {
        let end = offset.saturating_add(1).saturating_add(qualified);
        self.src
            .get(end.saturating_sub(local.len())..end)
            .filter(|name| *name == local)
            .map_or_else(|| Cow::Owned(local.to_owned()), Cow::Borrowed)
    }

    /// Returns the namespace URI bound to `prefix` at the current element: the
    /// innermost `xmlns:prefix` declaration in scope.
    pub(super) fn namespace_uri(&self, prefix: &str) -> Option<&str> {
        self.frames
            .iter()
            .rev()
            .flat_map(|frame| frame.namespaces.iter())
            .find(|(p, _)| p == prefix)
            .map(|(_, uri)| uri.as_str())
    }

    /// Gives the attributes of `start` from the XML Schema instance namespace
    /// the prefix `xsi`, whatever prefix the document binds to it.
    pub(super) fn name_schema_instance(&self, start: &mut StartTag) {
        // NOTE: Namespaces in XML 1.0 §4, a prefix stands for its namespace and has no meaning itself.
        let bound: Vec<(usize, String)> = start
            .attrs
            .iter()
            .enumerate()
            .filter_map(|(at, (key, _))| {
                let (prefix, local) = key.split_once(':')?;
                if USUAL_PREFIXES
                    .iter()
                    .any(|usual| usual.strip_suffix(':') == Some(prefix))
                {
                    return None;
                }
                let own = start
                    .attrs
                    .iter()
                    .find(|(k, _)| k.strip_prefix("xmlns:") == Some(prefix))
                    .map(|(_, uri)| uri.as_str());
                (own.or_else(|| self.namespace_uri(prefix)) == Some(XSI_NS))
                    .then(|| (at, format!("xsi:{local}")))
            })
            .collect();
        for (at, name) in bound {
            if let Some((key, _)) = start.attrs.get_mut(at) {
                *key = name;
            }
        }
    }
}

/// The start tag `e`, and whether an attribute of it carries a prefix other
/// than the usual ones, which may stand for the schema instance namespace.
pub(super) fn to_start_tag(e: &BytesStart<'_>) -> Result<(StartTag, bool), XmlError> {
    // Element names drop their namespace prefix so child dispatch ignores a
    // document's prefix convention; attribute keys keep theirs for `xsi:type`.
    let qname = e.name();
    let raw = qname.as_ref();
    let name = raw.rsplit(':').next().unwrap_or(raw).to_string();
    let mut attrs = Vec::new();
    let mut foreign = false;
    for a in e.attributes() {
        let a = a.map_err(|e| XmlError::parse_source("reading a start-tag attribute", e))?;
        let k = a.key.as_ref().to_owned();
        foreign |= k.contains(':') && !USUAL_PREFIXES.iter().any(|usual| k.starts_with(usual));
        // NOTE: XML 1.0 §3.3.3, white space written as itself reads as a space.
        let v = a
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|e| XmlError::parse_source("reading an attribute value", e))?
            .into_owned();
        attrs.push((k, v));
    }
    Ok((StartTag { name, attrs }, foreign))
}
