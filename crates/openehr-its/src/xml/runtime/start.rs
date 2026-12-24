// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The start tags the canonical-XML reader opens: their names, their
//! attributes and the prefixes those carry.

use std::borrow::Cow;

use quick_xml::escape::unescape;
use quick_xml::events::BytesStart;
use quick_xml::events::attributes::Attributes;

use super::{StartTag, XSI_NS, XmlError, XmlReader};

/// The attribute prefixes whose meaning no declaration has to be looked up
/// for, `xsi` first, as the one canonical XML writes.
const USUAL_PREFIXES: [&str; 3] = ["xsi:", "xmlns:", "xml:"];

impl<'a> XmlReader<'a> {
    /// `written` where the document holds it at byte `offset`, `None` when it
    /// does not stand there.
    pub(super) fn in_document(&self, offset: usize, written: &str) -> Option<&'a str> {
        self.src
            .get(offset..offset.saturating_add(written.len()))
            .filter(|found| *found == written)
    }

    /// The start tag `e`, which stands at byte `offset`, its attributes from the
    /// schema instance namespace named by the prefix `xsi`.
    pub(super) fn start_tag(
        &self,
        e: &BytesStart<'_>,
        offset: usize,
    ) -> Result<StartTag<'a>, XmlError> {
        let qualified = e.name().as_ref().len();
        let (mut start, foreign) =
            if let Some(written) = self.in_document(offset.saturating_add(1), e) {
                start_tag(written, qualified)?
            } else {
                let (start, foreign) = start_tag(e, qualified)?;
                (start.into_owned(), foreign)
            };
        if foreign {
            self.name_schema_instance(&mut start);
        }
        Ok(start)
    }

    /// Returns the namespace URI bound to `prefix` at the current element: the
    /// innermost `xmlns:prefix` declaration in scope.
    pub(super) fn namespace_uri(&self, prefix: &str) -> Option<&str> {
        self.frames
            .iter()
            .rev()
            .flat_map(|frame| frame.namespaces.iter())
            .find(|(p, _)| p == prefix)
            .map(|(_, uri)| uri.as_ref())
    }

    /// Gives the attributes of `start` from the XML Schema instance namespace
    /// the prefix `xsi`, whatever prefix the document binds to it.
    fn name_schema_instance(&self, start: &mut StartTag) {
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
                    .map(|(_, uri)| uri.as_ref());
                (own.or_else(|| self.namespace_uri(prefix)) == Some(XSI_NS))
                    .then(|| (at, format!("xsi:{local}")))
            })
            .collect();
        for (at, name) in bound {
            if let Some((key, _)) = start.attrs.get_mut(at) {
                *key = Cow::Owned(name);
            }
        }
    }
}

/// The start tag `written` between its angle brackets, its qualified name
/// `qualified` bytes long, and whether an attribute of it carries a prefix
/// other than the usual ones, which may stand for the schema instance
/// namespace.
fn start_tag(written: &str, qualified: usize) -> Result<(StartTag<'_>, bool), XmlError> {
    // Element names drop their namespace prefix so child dispatch ignores a
    // document's prefix convention; attribute keys keep theirs for `xsi:type`.
    let name = local(written.get(..qualified).unwrap_or(written));
    let mut attrs = Vec::new();
    let mut foreign = false;
    for a in Attributes::new(written, qualified) {
        let a = a.map_err(|e| XmlError::parse_source("reading a start-tag attribute", e))?;
        let key = a.key.into_inner();
        foreign |= key.contains(':') && !USUAL_PREFIXES.iter().any(|usual| key.starts_with(usual));
        let value = match a.value {
            Cow::Borrowed(value) => unescape(value),
            Cow::Owned(value) => unescape(&value).map(|read| Cow::Owned(read.into_owned())),
        }
        .map_err(|e| XmlError::parse_source("unescaping an attribute value", e))?;
        attrs.push((Cow::Borrowed(key), value));
    }
    Ok((
        StartTag {
            name: Cow::Borrowed(name),
            attrs,
        },
        foreign,
    ))
}

/// `name` without its namespace prefix.
pub(super) fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

impl StartTag<'_> {
    /// The tag with nothing borrowed.
    fn into_owned(self) -> StartTag<'static> {
        StartTag {
            name: Cow::Owned(self.name.into_owned()),
            attrs: self
                .attrs
                .into_iter()
                .map(|(key, value)| (Cow::Owned(key.into_owned()), Cow::Owned(value.into_owned())))
                .collect(),
        }
    }
}

impl<'a> StartTag<'a> {
    /// [`Self::xsi_type`], borrowed from the document where the tag is.
    pub(super) fn type_name(&self) -> Option<Cow<'a, str>> {
        let (_, value) = self.attrs.iter().find(|(key, _)| names_the_type(key))?;
        Some(after(value, value.len() - local(value).len()))
    }
}

/// Whether the attribute `key` names the element's class: `xsi:type`.
pub(super) fn names_the_type(key: &str) -> bool {
    key == "xsi:type" || (key.ends_with(":type") && key.contains("xsi"))
}

/// `text` from byte `start` on, borrowed for as long as `text` borrows.
pub(super) fn after<'a>(text: &Cow<'a, str>, start: usize) -> Cow<'a, str> {
    match text {
        Cow::Borrowed(text) => Cow::Borrowed(text.get(start..).unwrap_or_default()),
        Cow::Owned(text) => Cow::Owned(text.get(start..).unwrap_or_default().to_owned()),
    }
}
