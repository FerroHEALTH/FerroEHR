// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Hand-written runtime for canonical-XML (de)serialization (ITS-XML).
//!
//! The generated code (`emit-xml`, in `generated/`) implements [`ToXml`] /
//! `FromXml` for the RM/BASE spec types; this module is the trait definitions,
//! the `quick-xml` reader/writer helpers, and the primitive/leaf impls those
//! generated impls call into. openEHR XML is order-sensitive and uses
//! `xsi:type` attribute dispatch for polymorphic slots, which serde + quick-xml
//! cannot express — hence explicit generated impls over this runtime rather than
//! a serde derive.

#![expect(
    clippy::disallowed_types,
    reason = "the BMM `Any` monomorphization (`X_VERSIONED_OBJECT<Any>` on \
              `OPENEHR_CONTENT_ITEM.item`) renders as serde_json::Value in the generated RM \
              model, so this runtime must implement the codec traits for it (#1694)"
)]

use quick_xml::Reader;
use quick_xml::Writer;
use quick_xml::events::{BytesEnd, BytesStart, Event};

pub(crate) mod chars;
mod location;

use self::chars::{checked_text, xml_chars};

/// The `xsi` namespace, declared on every serialized root element.
pub const XSI_NS: &str = "http://www.w3.org/2001/XMLSchema-instance";

/// The two openEHR ITS-XML wire lineages.
///
/// Both bundles are vendored under `schemas/xml/` and merged into one
/// emission closure by `emit-xml`; they differ only in the root namespace a
/// document declares (`docs/specs/openehr/ITS-XML/README.md` §"Releases and
/// IM Versions").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Namespace {
    /// `http://schemas.openehr.org/v1` — the `Release-1.0.2v2` bundle, the
    /// RELEASED-STABLE lineage upstream directs stable consumers to. Every
    /// caller selects a namespace explicitly (no `Default` exists); the
    /// template/archetype codecs pin V1, while the served RM wire defaults to
    /// V2, because only the v2 bundle's schemas model the RM 1.2.0 the server
    /// emits.
    V1,
    /// `http://schemas.openehr.org/v2` — the bundle at upstream master, TRIAL
    /// upstream ("These schemas are in *TRIAL* state and subject to change").
    V2,
}

impl Namespace {
    /// The namespace URI this lineage declares on the document root.
    #[must_use]
    pub const fn uri(self) -> &'static str {
        match self {
            Namespace::V1 => "http://schemas.openehr.org/v1",
            Namespace::V2 => "http://schemas.openehr.org/v2",
        }
    }
}

/// Errors from canonical-XML (de)serialization.
#[derive(Debug, thiserror::Error)]
pub enum XmlError {
    /// The `quick-xml` writer rejected an event; its error is the whole
    /// message.
    #[error(transparent)]
    Write(#[from] quick_xml::Error),
    /// The underlying byte sink or source failed; its error is the whole
    /// message.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// The written bytes were not valid UTF-8; the decoder's error is the
    /// whole message.
    #[error(transparent)]
    Utf8(#[from] std::string::FromUtf8Error),
    /// The input was not well-formed, or did not match the expected canonical
    /// shape. Carries the diagnosis and nothing beneath it: a shape violation
    /// has no underlying failure.
    #[error("xml parse error: {0}")]
    Parse(String),
    /// A mandatory child element is absent from the element the reader just
    /// finished. Carries where that element sits in the document and which
    /// class attribute the child realises, so an author can find an element
    /// that is not there by the element that should hold it.
    #[error("{location} is missing mandatory child <{child}> ({owner}.{child})")]
    MissingChild {
        /// The element that should hold the child.
        location: Box<Location>,
        /// The class whose attribute the child realises.
        owner: String,
        /// The absent child element's name.
        child: String,
    },
    /// A mandatory attribute is absent from the element the reader just
    /// finished.
    #[error("{location} is missing mandatory attribute {attribute} ({owner}.{attribute})")]
    MissingAttribute {
        /// The element that should carry the attribute.
        location: Box<Location>,
        /// The class whose attribute it realises.
        owner: String,
        /// The absent attribute's name.
        attribute: String,
    },
    /// The element the reader just finished carries content its class refuses:
    /// an empty `1..*` container, or a value its validating constructor
    /// rejects. The detail is the class's own diagnosis.
    #[error("{location}: {detail}")]
    Content {
        /// The element whose content was refused.
        location: Box<Location>,
        /// The class's diagnosis.
        detail: String,
    },
    /// A child element the parent's type does not declare. Every complex type of
    /// the ITS-XML schemas is a closed `xs:sequence`, and an element outside the
    /// content model is invalid (XML Schema 1.1 Part 1 §3.4.4.2), so it is
    /// refused rather than skipped as if it were absent.
    #[error("<{child}> is not a child element {owner} declares")]
    UndeclaredChild {
        /// The type, or the text element, that holds no such child.
        owner: String,
        /// The undeclared element's name.
        child: String,
    },
    /// An element the schema declares with a `fixed` value carries another one
    /// (XML Schema 1.1 Part 1 §3.3.4.3), such as a `match_negated` of `true`,
    /// which AOM 1.4 cannot express.
    #[error("<{element}> under {owner} is {value}, the schema fixes it to {fixed}")]
    FixedValue {
        /// The type the element was found under.
        owner: String,
        /// The element's name.
        element: String,
        /// The value it carried.
        value: bool,
        /// The value the schema fixes.
        fixed: bool,
    },
    /// A single-valued element occurs again. The ITS-XML schemas give it
    /// `maxOccurs` 1 (XML Schema 1.1 Part 1 §3.4.4.2), and keeping either
    /// occurrence would drop the other.
    #[error("<{child}> occurs more than once in {owner}, which holds one")]
    RepeatedChild {
        /// The type that holds one such child.
        owner: String,
        /// The repeated element's name.
        child: String,
    },
    /// Text stands between the child elements of a complex type. No ITS-XML
    /// type is `mixed`, so its content is elements alone (XML Schema 1.1
    /// Part 1 §3.4.4.2). The text itself is never quoted.
    #[error("{owner} holds text beside its child elements, which its type does not admit")]
    TextBesideChildren {
        /// The type the text was found in.
        owner: String,
    },
    /// An element carries `xsi:nil`. No element of the schemas is `nillable`, so
    /// none may carry it (XML Schema 1.1 Part 1 §3.3.4.3), and reading past it
    /// would keep an empty value the document says is absent.
    #[error("{location}: <{element}> carries xsi:nil, which no element of the schema admits")]
    NilElement {
        /// Where the element sits.
        location: Box<Location>,
        /// The element's name.
        element: String,
    },
    /// An element the schema declares and the model has no attribute for, so
    /// reading past it would lose it.
    #[error("<{child}> of {owner} has no attribute in the reference model, so it cannot be kept")]
    UnmodeledChild {
        /// The type the schema declares the element on.
        owner: String,
        /// The element's name.
        child: String,
    },
    /// The document's root element is not the global element the schema
    /// publishes for the type being read.
    #[error("the root element is <{found}>, the schema publishes <{expected}>")]
    UnexpectedRoot {
        /// The element the schema publishes.
        expected: String,
        /// The element the document starts with.
        found: String,
    },
    /// A reader, decoder, or lexical conversion failed underneath the parse.
    ///
    /// The cause is carried as [`std::error::Error::source`] (RFC 0201) so a
    /// caller can walk or match it. It is BOXED deliberately: the sources are
    /// several unrelated types (`quick-xml`'s reader/escape/attribute errors, a
    /// UTF-8 or encoding failure, a `FromStr` failure, a UUID parse failure),
    /// and naming any of them here would make that dependency's own version
    /// part of this crate's public API.
    #[error("xml parse error: {message}")]
    ParseSource {
        /// What the reader was doing when the cause fired.
        message: String,
        /// The underlying failure.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// A value holds a character XML 1.0 cannot carry, neither as itself nor
    /// as a character reference, such as U+0001 (W3C XML 1.0 §2.2, the `Char`
    /// production; §4.1, a reference must match `Char`).
    #[error("U+{:04X} is not an XML 1.0 character, so the value has no XML form", u32::from(*.character))]
    Unrepresentable {
        /// The character.
        character: char,
    },
}

impl XmlError {
    /// A parse failure that carries its underlying cause.
    pub fn parse_source(
        message: impl Into<String>,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::ParseSource {
            message: message.into(),
            source: Box::new(source),
        }
    }

    /// A document nested deeper than the RM readers' one limit
    /// ([`openehr_base::nesting::MAX_RM_NESTING`]).
    #[must_use]
    pub fn too_deep(cause: openehr_base::nesting::NestingTooDeep) -> Self {
        Self::parse_source(cause.to_string(), cause)
    }
}

/// Writes canonical openEHR XML. A thin wrapper over `quick_xml::Writer` that
/// injects the root namespace declarations on the first start tag.
pub struct XmlWriter {
    w: Writer<Vec<u8>>,
    /// Set before writing the root element; pushed as `xmlns`/`xmlns:xsi` onto
    /// the next start tag, then cleared.
    pending_root_ns: Option<Namespace>,
}

impl std::fmt::Debug for XmlWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XmlWriter")
            .field("pending_root_ns", &self.pending_root_ns)
            .finish_non_exhaustive()
    }
}

impl XmlWriter {
    /// A writer over a fresh in-memory buffer, with no namespace pending.
    #[must_use]
    pub fn new() -> Self {
        Self {
            w: Writer::new(Vec::new()),
            pending_root_ns: None,
        }
    }

    /// A writer that appends to `buffer`, so a caller renders a document
    /// straight into the bytes it sends.
    #[must_use]
    pub fn with_buffer(buffer: Vec<u8>) -> Self {
        Self {
            w: Writer::new(buffer),
            pending_root_ns: None,
        }
    }

    /// The written bytes, with whatever the buffer held before.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.w.into_inner()
    }

    /// Declare the default + `xsi` namespaces on the next (root) start tag.
    pub fn set_root_namespace(&mut self, ns: Namespace) {
        self.pending_root_ns = Some(ns);
    }

    /// Write a start tag built by generated code (attributes already pushed).
    ///
    /// # Errors
    /// Propagates the underlying writer error.
    pub fn write_start(&mut self, mut e: BytesStart<'_>) -> Result<(), XmlError> {
        if let Some(ns) = self.pending_root_ns.take() {
            e.push_attribute(("xmlns", ns.uri()));
            e.push_attribute(("xmlns:xsi", XSI_NS));
        }
        self.w.write_event(Event::Start(e))?;
        Ok(())
    }

    /// Write an end tag.
    ///
    /// # Errors
    /// Propagates the underlying writer error.
    pub fn write_end(&mut self, tag: &str) -> Result<(), XmlError> {
        self.w.write_event(Event::End(BytesEnd::new(tag)))?;
        Ok(())
    }

    /// Write `<tag>text</tag>` (text is XML-escaped by quick-xml).
    ///
    /// # Errors
    /// [`XmlError::Unrepresentable`] when the text holds a character XML 1.0
    /// cannot carry, and the underlying writer error.
    pub fn write_text_element(&mut self, tag: &str, text: &str) -> Result<(), XmlError> {
        // A leaf text element can still be the root (e.g. serializing a bare
        // String), so honour a pending namespace here too.
        let mut start = BytesStart::new(tag);
        if let Some(ns) = self.pending_root_ns.take() {
            start.push_attribute(("xmlns", ns.uri()));
            start.push_attribute(("xmlns:xsi", XSI_NS));
        }
        let text = checked_text(text)?;
        self.w.write_event(Event::Start(start))?;
        self.w.write_event(Event::Text(text))?;
        self.write_end(tag)
    }

    /// Write a bare character-data node (XML-escaped by quick-xml).
    ///
    /// # Errors
    /// [`XmlError::Unrepresentable`] when the text holds a character XML 1.0
    /// cannot carry, and the underlying writer error.
    pub fn write_text(&mut self, text: &str) -> Result<(), XmlError> {
        self.w.write_event(Event::Text(checked_text(text)?))?;
        Ok(())
    }

    /// Write `<tag id="id">text</tag>` — the openEHR `StringDictionaryItem`
    /// shape for one `Hash<String, String>` entry (`id` = key, text = value).
    ///
    /// # Errors
    /// [`XmlError::Unrepresentable`] when the key or the text holds a character
    /// XML 1.0 cannot carry, and the underlying writer error.
    pub fn write_kv_element(&mut self, tag: &str, id: &str, text: &str) -> Result<(), XmlError> {
        xml_chars(id.as_bytes())?;
        let text = checked_text(text)?;
        let mut start = BytesStart::new(tag);
        start.push_attribute(("id", id));
        self.w.write_event(Event::Start(start))?;
        self.w.write_event(Event::Text(text))?;
        self.write_end(tag)
    }

    /// Consume and return the serialized XML.
    ///
    /// # Errors
    /// Fails only if the emitted bytes are not valid UTF-8 (they always are).
    pub fn into_string(self) -> Result<String, XmlError> {
        Ok(String::from_utf8(self.w.into_inner())?)
    }
}

impl Default for XmlWriter {
    fn default() -> Self {
        Self::new()
    }
}

/// Serialize a value as an openEHR canonical-XML document.
///
/// `root_tag` is the root element name (e.g. `"composition"`); `ns` selects the
/// wire lineage. The root carries no `xsi:type`. Without a reason to choose,
/// pass [`Namespace::V2`]: only its schemas describe every RM 1.2.0 class (#2453).
///
/// # Errors
/// Propagates serialization errors.
pub fn to_xml<T: ToXml + ?Sized>(
    value: &T,
    root_tag: &str,
    ns: Namespace,
) -> Result<String, XmlError> {
    write_document(value, root_tag, None, ns, XmlWriter::new())?.into_string()
}

/// Writes `value` as a canonical-XML document under `root_tag` into `w`, the
/// one rendering a codec entry point counts.
fn write_document<T: ToXml + ?Sized>(
    value: &T,
    root_tag: &str,
    declared: Option<&str>,
    ns: Namespace,
    mut w: XmlWriter,
) -> Result<XmlWriter, XmlError> {
    crate::conversion::record::<T>("to_xml");
    w.set_root_namespace(ns);
    value.write_xml(&mut w, root_tag, declared)?;
    Ok(w)
}

/// Serialize a value as an openEHR canonical-XML document, appended to
/// `buffer`: the one-pass form of [`to_xml`], for a caller that renders
/// straight into a response body.
///
/// # Errors
/// Propagates serialization errors.
pub fn write_xml_into<T: ToXml + ?Sized>(
    value: &T,
    root_tag: &str,
    ns: Namespace,
    buffer: Vec<u8>,
) -> Result<Vec<u8>, XmlError> {
    let w = write_document(value, root_tag, None, ns, XmlWriter::with_buffer(buffer))?;
    Ok(w.into_bytes())
}

/// Serializes a value as canonical XML under a statically-declared root type.
///
/// This is the `declared`-aware sibling of [`to_xml`], for a published global
/// element whose XSD type is abstract (`ALL/Version.xsd` `VERSION`; XML Schema
/// Part 1 §3.4.6): the value emits `xsi:type` through the same dispatch every
/// nested slot uses, iff its concrete type differs from `declared`.
///
/// # Errors
/// Propagates serialization errors.
pub fn to_xml_declared<T: ToXml + ?Sized>(
    value: &T,
    root_tag: &str,
    declared: &str,
    ns: Namespace,
) -> Result<String, XmlError> {
    write_document(value, root_tag, Some(declared), ns, XmlWriter::new())?.into_string()
}

/// A value that serializes to canonical openEHR XML.
///
/// `write_xml` writes the complete `<tag …>…</tag>` element. `declared` is the
/// statically-declared spec type of the slot; a value whose concrete type
/// differs emits an `xsi:type` attribute (the polymorphic-dispatch mechanism).
pub trait ToXml {
    /// The concrete openEHR type name, or `""` for primitives (which never
    /// carry `xsi:type`).
    fn xml_type_name(&self) -> &'static str {
        ""
    }

    /// # Errors
    /// Propagates serialization errors.
    fn write_xml(
        &self,
        w: &mut XmlWriter,
        tag: &str,
        declared: Option<&str>,
    ) -> Result<(), XmlError>;
}

// ── primitive / leaf impls (so every generated field uniformly calls write_xml) ──

impl ToXml for String {
    fn write_xml(&self, w: &mut XmlWriter, tag: &str, _d: Option<&str>) -> Result<(), XmlError> {
        w.write_text_element(tag, self)
    }
}

impl ToXml for str {
    fn write_xml(&self, w: &mut XmlWriter, tag: &str, _d: Option<&str>) -> Result<(), XmlError> {
        w.write_text_element(tag, self)
    }
}

macro_rules! impl_to_xml_display {
    ($($t:ty),*) => {$(
        impl ToXml for $t {
            fn write_xml(&self, w: &mut XmlWriter, tag: &str, _d: Option<&str>)
                -> Result<(), XmlError>
            {
                w.write_text_element(tag, &self.to_string())
            }
        }
    )*};
}
impl_to_xml_display!(bool, i32, i64, u8, char, f32);

/// The `xs:double` lexical form of an openEHR `Real`.
///
/// The vendored XSDs type every `Real`-valued element `xs:double`
/// (`crates/openehr-its/schemas/xml/its-xml-1.0.2-nsv1/ALL/BaseTypes.xsd`
/// — e.g. `DV_QUANTITY/magnitude`), whose lexical space is defined by XML
/// Schema Part 2 §3.2.5 (<https://www.w3.org/TR/xmlschema-2/#double>):
///
/// NOTE: the non-finite spellings are unreachable from canonical JSON
/// (RFC 8259 admits no infinity/NaN literal) but reachable from a Rust-built
/// RM value, where `f64::to_string` would emit a schema-invalid document —
/// corrected here to the XSD spellings, which `f64::from_str` already parses
/// case-insensitively
/// (<https://doc.rust-lang.org/std/primitive.f64.html#method.from_str>).
fn xsd_double_lexical(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_owned();
    }
    if v.is_infinite() {
        return if v.is_sign_negative() { "-INF" } else { "INF" }.to_owned();
    }
    if v.fract() == 0.0 {
        format!("{v:.1}")
    } else {
        v.to_string()
    }
}

impl ToXml for f64 {
    fn write_xml(&self, w: &mut XmlWriter, tag: &str, _d: Option<&str>) -> Result<(), XmlError> {
        w.write_text_element(tag, &xsd_double_lexical(*self))
    }
}

impl<T: ToXml> ToXml for Box<T> {
    fn xml_type_name(&self) -> &'static str {
        (**self).xml_type_name()
    }
    fn write_xml(&self, w: &mut XmlWriter, tag: &str, d: Option<&str>) -> Result<(), XmlError> {
        (**self).write_xml(w, tag, d)
    }
}

impl ToXml for uuid::Uuid {
    fn write_xml(&self, w: &mut XmlWriter, tag: &str, _d: Option<&str>) -> Result<(), XmlError> {
        w.write_text_element(tag, &self.to_string())
    }
}

impl ToXml for serde_json::Value {
    // The BMM-`Any` monomorphization (`OPENEHR_CONTENT_ITEM.item`) has no
    // canonical-XML shape, so its value is element text; `xs:anyType` slots use
    // [`XmlAny`].
    fn write_xml(&self, w: &mut XmlWriter, tag: &str, _d: Option<&str>) -> Result<(), XmlError> {
        w.write_text_element(tag, &self.to_string())
    }
}

/// An arbitrary XML element subtree, held verbatim for an `xs:anyType` slot.
///
/// The XSD-driven archetype codecs (`opt14`, `aom2`, `aom2_model`) have slots
/// whose content model the schema leaves open, and the model behind them leaves
/// it open too: `EXPR_LEAF.item` is typed `Any` — "a manifest constant, an
/// attribute path (in the form of a `String`), or for the right-hand side of a
/// 'matches' node, a constraint, often a `C_PRIMITIVE_OBJECT`"
/// (`AM aom14 §EXPR_LEAF Class`). There is no closed set of payload types to
/// dispatch to, so the codec keeps the element as it read it: attributes
/// (`xsi:type` among them), character data, and child elements in document
/// order. `ToXml` writes the subtree back, so an `xs:anyType` payload survives
/// a parse → serialize → parse cycle unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XmlAny {
    attrs: Vec<(String, String)>,
    content: Vec<XmlAnyNode>,
}

/// One node of an [`XmlAny`] element's content, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlAnyNode {
    /// Character data (adjacent runs are coalesced on read).
    Text(String),
    /// A child element: its name, then its own subtree.
    Element(String, XmlAny),
}

impl XmlAny {
    /// The element's attributes as `(name, value)` pairs, in document order.
    #[must_use]
    pub fn attrs(&self) -> &[(String, String)] {
        &self.attrs
    }

    /// The value of attribute `key`, if present.
    #[must_use]
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Refuses this element when `held`: its one place in `owner` is taken.
    ///
    /// # Errors
    /// [`XmlError::RepeatedChild`] naming the element.
    pub fn refuse_repeat(&self, held: bool, owner: &str) -> Result<(), XmlError> {
        if held {
            return Err(XmlError::RepeatedChild {
                owner: owner.to_owned(),
                child: self.name.clone(),
            });
        }
        Ok(())
    }

    /// The `xsi:type` discriminator, if present, with any namespace prefix on
    /// the *value* stripped (`xsd:string` → `string`, `C_STRING` → `C_STRING`).
    #[must_use]
    pub fn xsi_type(&self) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == "xsi:type" || (k.ends_with(":type") && k.contains("xsi")))
            .map(|(_, v)| v.rsplit(':').next().unwrap_or(v))
    }

    /// The element's content nodes, in document order.
    #[must_use]
    pub fn content(&self) -> &[XmlAnyNode] {
        &self.content
    }

    /// The child elements, as `(name, subtree)` pairs in document order.
    pub fn children(&self) -> impl Iterator<Item = (&str, &XmlAny)> {
        self.content.iter().filter_map(|n| match n {
            XmlAnyNode::Element(name, child) => Some((name.as_str(), child)),
            XmlAnyNode::Text(_) => None,
        })
    }

    /// The child elements named `name`, in document order.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a XmlAny> {
        self.children()
            .filter_map(move |(n, c)| (n == name).then_some(c))
    }

    /// The first child element named `name`.
    #[must_use]
    pub fn child(&self, name: &str) -> Option<&XmlAny> {
        self.children().find(|(n, _)| *n == name).map(|(_, c)| c)
    }

    /// The element's own character data, with child elements' text excluded.
    #[must_use]
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|n| match n {
                XmlAnyNode::Text(t) => Some(t.as_str()),
                XmlAnyNode::Element(_, _) => None,
            })
            .collect()
    }

    /// Whether the element carries neither attributes nor content.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.attrs.is_empty() && self.content.is_empty()
    }
}

impl ToXml for openehr_base::serde_support::OpenSubtype {
    // NOTE: canonical XML defines element mappings per published class only;
    // no openEHR spec maps a scheme-defined subtype's members onto XML — a
    // member-carrying instance is refused rather than given an invented shape.
    fn write_xml(
        &self,
        w: &mut XmlWriter,
        tag: &str,
        declared: Option<&str>,
    ) -> Result<(), XmlError> {
        if !self.members().is_empty() {
            return Err(XmlError::Parse(format!(
                "no canonical-XML mapping exists for the scheme-defined `{}` members",
                self.type_name()
            )));
        }
        let mut e = BytesStart::new(tag);
        if declared != Some(self.type_name()) {
            e.push_attribute(("xsi:type", self.type_name()));
        }
        w.write_start(e)?;
        w.write_end(tag)
    }
}

impl FromXml for openehr_base::serde_support::OpenSubtype {
    fn from_xml(reader: &mut XmlReader, start: &StartTag) -> Result<Self, XmlError> {
        let type_name = start
            .attrs
            .iter()
            .find(|(k, _)| k == "xsi:type" || (k.ends_with(":type") && k.contains("xsi")))
            .map_or("ACCESS_CONTROL_SETTINGS", |(_, v)| {
                v.rsplit(':').next().unwrap_or(v)
            })
            .to_owned();
        loop {
            match reader.read()? {
                XmlEvent::Start(_) => {
                    return Err(XmlError::Parse(format!(
                        "no canonical-XML mapping exists for the scheme-defined `{type_name}` members"
                    )));
                }
                XmlEvent::Text(t) if !t.trim().is_empty() => {
                    return Err(XmlError::Parse(format!(
                        "no canonical-XML mapping exists for scheme-defined `{type_name}` content"
                    )));
                }
                XmlEvent::Text(_) => {}
                XmlEvent::End => break,
                XmlEvent::Eof => {
                    return Err(XmlError::Parse(
                        "unexpected EOF in an open-subtype element".into(),
                    ));
                }
            }
        }
        openehr_base::serde_support::OpenSubtype::new(type_name, serde_json::Map::new())
            .map_err(|e| XmlError::parse_source("constructing the open-subtype value", e))
    }
}

impl ToXml for XmlAny {
    fn write_xml(&self, w: &mut XmlWriter, tag: &str, _d: Option<&str>) -> Result<(), XmlError> {
        let mut e = BytesStart::new(tag);
        for (k, v) in &self.attrs {
            e.push_attribute((k.as_str(), v.as_str()));
        }
        w.write_start(e)?;
        for node in &self.content {
            match node {
                XmlAnyNode::Text(t) => w.write_text(t)?,
                XmlAnyNode::Element(name, child) => child.write_xml(w, name, None)?,
            }
        }
        w.write_end(tag)
    }
}

// ── deserialization (FromXml) ─────────────────────────────────────────────────

/// An owned start tag (element name + attributes), decoupled from the borrowed
/// reader so it can cross recursive `from_xml` calls.
#[derive(Debug, Clone)]
pub struct StartTag {
    /// The element name exactly as it appeared, prefix included.
    pub name: String,
    /// The element's attributes as `(name, value)` pairs, in document order.
    pub attrs: Vec<(String, String)>,
}

impl StartTag {
    /// The value of attribute `key`, if present.
    #[must_use]
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// The `xsi:type` discriminator, if present, with any namespace prefix on
    /// the *value* stripped (`v1:CLUSTER` → `CLUSTER`) so dispatch matches the
    /// bare openEHR type name regardless of the document's prefix convention.
    #[must_use]
    pub fn xsi_type(&self) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == "xsi:type" || (k.ends_with(":type") && k.contains("xsi")))
            .map(|(_, v)| v.rsplit(':').next().unwrap_or(v))
    }
}

/// One decoded XML event (owned).
#[derive(Debug)]
pub enum XmlEvent {
    /// An element start tag (empty elements are expanded to `Start` + `End`).
    Start(StartTag),
    /// An element end tag.
    End,
    /// Character data.
    Text(String),
    /// End of input.
    Eof,
}

/// Where an element sits in the document being read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// The element name.
    pub element: String,
    /// The element's `xsi:type`, when it carries one.
    pub xsi_type: Option<String>,
    /// 1-based line of the start tag.
    pub line: usize,
    /// 1-based column of the start tag.
    pub column: usize,
    /// The path from the root, `/template/definition[1]/attributes[2]/…`.
    pub path: String,
}

impl std::fmt::Display for Location {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "element <{}", self.element)?;
        if let Some(t) = &self.xsi_type {
            write!(f, " xsi:type=\"{t}\"")?;
        }
        write!(
            f,
            "> at line {}, column {} ({})",
            self.line, self.column, self.path
        )
    }
}

/// One open element while reading: what a [`Location`] is built from, plus
/// the per-name count of the children seen so far, which gives each child its
/// sibling ordinal. An element has few distinct child names, so the counts are
/// a short list searched in order.
struct Frame {
    element: String,
    xsi_type: Option<String>,
    offset: usize,
    ordinal: u32,
    children_seen: Vec<(String, u32)>,
    /// The `xmlns:prefix` declarations on this element, as `(prefix, uri)`.
    namespaces: Vec<(String, String)>,
}

/// The element the reader closed most recently, kept as the facts a
/// [`Location`] is derived from rather than as the `Location` itself.
struct ClosedElement {
    element: String,
    xsi_type: Option<String>,
    offset: usize,
    ordinal: u32,
    /// How many frames were still open when this element closed, so
    /// [`XmlReader::located`] reads its ancestors and not any element opened
    /// afterwards.
    ancestors: usize,
}

/// Reads canonical openEHR XML, yielding owned [`XmlEvent`]s. Empty elements are
/// expanded to Start+End so callers only handle those four cases.
pub struct XmlReader<'a> {
    r: Reader<&'a [u8]>,
    src: &'a str,
    frames: Vec<Frame>,
    last_closed: Option<ClosedElement>,
    /// Current element nesting depth, so a document cannot recurse the reader's
    /// consumers off the stack. See [`MAX_DEPTH`].
    depth: u32,
}

/// The deepest element nesting a document may reach.
///
/// No openEHR spec bounds document nesting — our own design.
pub const MAX_DEPTH: u32 = 256;

impl std::fmt::Debug for XmlReader<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XmlReader").finish_non_exhaustive()
    }
}

impl<'a> XmlReader<'a> {
    /// A reader over `xml`, configured to expand empty elements.
    #[must_use]
    pub fn new(xml: &'a str) -> Self {
        let mut r = Reader::from_str(xml);
        r.config_mut().expand_empty_elements = true;
        Self {
            r,
            src: xml,
            frames: Vec::new(),
            last_closed: None,
            depth: 0,
        }
    }

    /// Push the frame of the element opened by `start` at byte `offset`.
    fn open(&mut self, start: &StartTag, offset: usize) {
        let ordinal = match self.frames.last_mut() {
            // NOTE: our own design (#6909), a repeated name is counted in place, so only a new name allocates its key.
            Some(parent) => {
                let name = start.name.as_str();
                if let Some((_, seen)) = parent.children_seen.iter_mut().find(|(n, _)| n == name) {
                    *seen = seen.saturating_add(1);
                    *seen
                } else {
                    parent.children_seen.push((start.name.clone(), 1));
                    1
                }
            }
            None => 1,
        };
        self.frames.push(Frame {
            element: start.name.clone(),
            xsi_type: start.xsi_type().map(str::to_owned),
            offset,
            ordinal,
            children_seen: Vec::new(),
            namespaces: start
                .attrs
                .iter()
                .filter_map(|(k, v)| Some((k.strip_prefix("xmlns:")?.to_owned(), v.clone())))
                .collect(),
        });
    }

    /// Returns the namespace URI bound to `prefix` at the current element: the
    /// innermost `xmlns:prefix` declaration in scope.
    fn namespace_uri(&self, prefix: &str) -> Option<&str> {
        self.frames
            .iter()
            .rev()
            .flat_map(|frame| frame.namespaces.iter())
            .find(|(p, _)| p == prefix)
            .map(|(_, uri)| uri.as_str())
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
                if matches!(prefix, "xsi" | "xmlns" | "xml") {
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

    /// The refusal of `start`, which carries `xsi:nil`.
    fn nil_element(&self, start: &StartTag) -> XmlError {
        XmlError::NilElement {
            location: Box::new(self.located_open()),
            element: start.name.clone(),
        }
    }

    /// Pop the frame of the element just closed, remembering it as the element
    /// a following construction failure describes.
    fn close(&mut self) {
        if let Some(frame) = self.frames.pop() {
            self.last_closed = Some(ClosedElement {
                element: frame.element,
                xsi_type: frame.xsi_type,
                offset: frame.offset,
                ordinal: frame.ordinal,
                ancestors: self.frames.len(),
            });
        }
    }

    /// The refusal for a mandatory `child` element absent from the element just
    /// read, which realises `owner`'s attribute of that name.
    #[must_use]
    pub fn missing_child(&self, owner: &str, child: &str) -> XmlError {
        XmlError::MissingChild {
            location: Box::new(self.located()),
            owner: owner.to_owned(),
            child: child.to_owned(),
        }
    }

    /// The refusal for a mandatory `attribute` absent from the element just
    /// read, which realises `owner`'s attribute of that name.
    #[must_use]
    pub fn missing_attribute(&self, owner: &str, attribute: &str) -> XmlError {
        XmlError::MissingAttribute {
            location: Box::new(self.located()),
            owner: owner.to_owned(),
            attribute: attribute.to_owned(),
        }
    }

    /// The refusal for a mandatory `attribute` absent from the start tag of
    /// the element just opened, checked before that element is read.
    #[must_use]
    pub fn missing_start_attribute(&self, owner: &str, attribute: &str) -> XmlError {
        XmlError::MissingAttribute {
            location: Box::new(self.located_open()),
            owner: owner.to_owned(),
            attribute: attribute.to_owned(),
        }
    }

    /// The refusal for content of the element just read that its class rejects,
    /// with the class's own `detail`.
    #[must_use]
    pub fn invalid_content(&self, detail: impl Into<String>) -> XmlError {
        XmlError::Content {
            location: Box::new(self.located()),
            detail: detail.into(),
        }
    }

    /// Read the next meaningful event.
    ///
    /// # Errors
    /// Propagates parse errors.
    pub fn read(&mut self) -> Result<XmlEvent, XmlError> {
        loop {
            let at = usize::try_from(self.r.buffer_position()).unwrap_or(usize::MAX);
            let ev = self
                .r
                .read_event()
                .map_err(|e| XmlError::parse_source("reading the next XML event", e))?;
            match ev {
                Event::Start(e) => {
                    self.depth = self.depth.saturating_add(1);
                    if self.depth > MAX_DEPTH {
                        return Err(XmlError::Parse(format!(
                            "element nesting exceeds the {MAX_DEPTH}-level limit"
                        )));
                    }
                    let mut start = to_start_tag(&e)?;
                    self.name_schema_instance(&mut start);
                    self.open(&start, at);
                    if start.attr("xsi:nil").is_some() {
                        return Err(self.nil_element(&start));
                    }
                    return Ok(XmlEvent::Start(start));
                }
                Event::End(_) => {
                    self.depth = self.depth.saturating_sub(1);
                    self.close();
                    return Ok(XmlEvent::End);
                }
                Event::Text(t) => {
                    // quick-xml 0.42 constructs events as validated UTF-8
                    // `&str` (a non-UTF-8 document fails at `read_event`), so
                    // only the entity unescape remains on this side.
                    // NOTE: XML 1.0 §2.11, a line ends in one line feed however it is written.
                    let text = t.xml10_content();
                    let s = quick_xml::escape::unescape(&text)
                        .map_err(|e| XmlError::parse_source("unescaping element text", e))?;
                    return Ok(XmlEvent::Text(s.into_owned()));
                }
                Event::Eof => return Ok(XmlEvent::Eof),
                // An entity reference in text (`&apos;`, `&#39;`) arrives as a
                // separate event in quick-xml 0.41 — resolve it to its text so
                // leaf accumulation keeps it.
                Event::GeneralRef(e) => {
                    if let Some(c) = e
                        .resolve_char_ref()
                        .map_err(|e| XmlError::parse_source("resolving a character reference", e))?
                    {
                        return Ok(XmlEvent::Text(c.to_string()));
                    }
                    let name: &str = e.as_ref();
                    let resolved = match name {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "apos" => "'",
                        "quot" => "\"",
                        other => {
                            return Err(XmlError::Parse(format!("unknown entity &{other};")));
                        }
                    };
                    return Ok(XmlEvent::Text(resolved.to_string()));
                }
                // A DOCTYPE is refused: quick-xml parsing no DTDs is a
                // dependency's behaviour, and canonical openEHR XML needs none.
                Event::DocType(_) => {
                    return Err(XmlError::Parse(
                        "a DOCTYPE declaration is not accepted".into(),
                    ));
                }
                // NOTE: XML 1.0 §2.7, a CDATA section holds character data, taken as written.
                Event::CData(c) => return Ok(XmlEvent::Text(c.xml10_content().into_owned())),
                // A declaration, comment or processing instruction carries no content.
                _ => {}
            }
        }
    }

    /// The local name of the first child element of the element just opened,
    /// without reading past it; `None` when it has none.
    ///
    /// # Errors
    /// Propagates parse errors.
    pub fn first_child_name(&self) -> Result<Option<String>, XmlError> {
        let mut ahead = self.r.clone();
        loop {
            match ahead
                .read_event()
                .map_err(|e| XmlError::parse_source("reading the next XML event", e))?
            {
                Event::Start(e) => return Ok(Some(e.local_name().as_ref().to_owned())),
                Event::End(_) | Event::Eof => return Ok(None),
                _ => {}
            }
        }
    }

    /// Reads past the element just opened, whose content the RM computes.
    ///
    /// # Errors
    /// Propagates parse errors; errors on premature EOF.
    pub fn skip_element(&mut self) -> Result<(), XmlError> {
        let mut depth = 1i32;
        while depth > 0 {
            match self.read()? {
                XmlEvent::Start(_) => depth += 1,
                XmlEvent::End => depth -= 1,
                XmlEvent::Eof => return Err(XmlError::Parse("unexpected EOF in element".into())),
                XmlEvent::Text(_) => {}
            }
        }
        Ok(())
    }
}

fn to_start_tag(e: &BytesStart<'_>) -> Result<StartTag, XmlError> {
    // Element names drop their namespace prefix so child dispatch ignores a
    // document's prefix convention; attribute keys keep theirs for `xsi:type`.
    let qname = e.name();
    let raw = qname.as_ref();
    let name = raw.rsplit(':').next().unwrap_or(raw).to_string();
    let mut attrs = Vec::new();
    for a in e.attributes() {
        let a = a.map_err(|e| XmlError::parse_source("reading a start-tag attribute", e))?;
        let k = a.key.as_ref().to_owned();
        // NOTE: XML 1.0 §3.3.3, white space written as itself reads as a space.
        let v = a
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|e| XmlError::parse_source("reading an attribute value", e))?
            .into_owned();
        attrs.push((k, v));
    }
    Ok(StartTag { name, attrs })
}

/// Deserialize a value from an openEHR canonical-XML document.
///
/// The reader dispatches on local element names and `xsi:type`, never on the
/// root `xmlns`, and both published lineages spell those alike, so both
/// parse the same. The lineages differ in what their schemas accept
/// (`schemas/xml/PROVENANCE.md` §"Two lineages").
///
/// # Errors
/// Propagates parse errors.
pub fn from_xml<T: FromXml>(xml: &str) -> Result<T, XmlError> {
    crate::conversion::record::<T>("from_xml");
    let mut reader = XmlReader::new(xml);
    let root = root_start(&mut reader)?;
    T::from_xml(&mut reader, &root)
}

/// The start tag of a document's root element, the events before it read
/// past.
fn root_start(reader: &mut XmlReader<'_>) -> Result<StartTag, XmlError> {
    loop {
        match reader.read()? {
            XmlEvent::Start(s) => return Ok(s),
            XmlEvent::Eof => return Err(XmlError::Parse("no root element".into())),
            _ => {}
        }
    }
}

/// Deserialize a value from a document whose root element must be `root`.
///
/// # Errors
/// [`XmlError::UnexpectedRoot`] for another root element, and the parse
/// errors of [`from_xml`].
pub fn from_xml_rooted<T: FromXml>(xml: &str, root: &str) -> Result<T, XmlError> {
    crate::conversion::record::<T>("from_xml");
    let mut reader = XmlReader::new(xml);
    let start = root_start(&mut reader)?;
    if start.name != root {
        return Err(XmlError::UnexpectedRoot {
            expected: root.to_owned(),
            found: start.name,
        });
    }
    T::from_xml(&mut reader, &start)
}

/// The refusal of `child`, which the schema declares on `owner` and the model
/// has no attribute for.
#[must_use]
pub fn unmodeled_child(owner: &str, child: &StartTag) -> XmlError {
    XmlError::UnmodeledChild {
        owner: owner.to_owned(),
        child: child.name.clone(),
    }
}

/// Refuses text between the child elements of `owner` that is more than the
/// white space a document is laid out with.
///
/// # Errors
/// [`XmlError::TextBesideChildren`], which never quotes the text.
pub fn only_white_space(text: &str, owner: &str) -> Result<(), XmlError> {
    // NOTE: XML 1.0 §2.3, white space is these four characters and no other.
    if text
        .bytes()
        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
    {
        return Ok(());
    }
    Err(XmlError::TextBesideChildren {
        owner: owner.to_owned(),
    })
}

/// Write a model `String` in the `OBJECT_ID` shape its schema slot names:
/// `<tag><value>text</value></tag>`.
///
/// # Errors
/// Propagates writer errors.
pub fn write_value_wrapped(w: &mut XmlWriter, tag: &str, value: &str) -> Result<(), XmlError> {
    w.write_start(BytesStart::new(tag))?;
    w.write_text_element("value", value)?;
    w.write_end(tag)
}

/// Read a model `String` written in the `OBJECT_ID` shape
/// ([`write_value_wrapped`]): the text of the one `value` child.
///
/// # Errors
/// [`XmlError::UndeclaredChild`] for a child other than `value`,
/// [`XmlError::MissingChild`] when `value` is absent, and the parse errors of
/// the text read.
pub fn read_value_wrapped(reader: &mut XmlReader, start: &StartTag) -> Result<String, XmlError> {
    let mut value = None;
    loop {
        match reader.read()? {
            XmlEvent::Start(child) if child.name == "value" => {
                child.refuse_repeat(value.is_some(), &start.name)?;
                value = Some(String::from_xml(reader, &child)?);
            }
            XmlEvent::Start(child) => {
                return Err(XmlError::UndeclaredChild {
                    owner: format!("<{}>", start.name),
                    child: child.name,
                });
            }
            XmlEvent::End => break,
            XmlEvent::Text(text) => only_white_space(&text, &start.name)?,
            XmlEvent::Eof => return Err(XmlError::Parse("EOF in an OBJECT_ID element".into())),
        }
    }
    value.ok_or_else(|| reader.missing_child(&start.name, "value"))
}

/// Read an `xs:boolean` element the schema fixes to `fixed`. It says nothing
/// a reader keeps, so only a different value matters.
///
/// # Errors
/// [`XmlError::FixedValue`] for the other value, and the parse errors of the
/// boolean read.
pub fn read_fixed_boolean(
    reader: &mut XmlReader,
    start: &StartTag,
    owner: &str,
    fixed: bool,
) -> Result<(), XmlError> {
    let value = bool::from_xml(reader, start)?;
    if value == fixed {
        return Ok(());
    }
    Err(XmlError::FixedValue {
        owner: owner.to_owned(),
        element: start.name.clone(),
        value,
        fixed,
    })
}

/// Read the text of an element whose simple type has `xs:minLength` 1.
///
/// # Errors
/// [`XmlError::Content`] for an empty text, and the parse errors of the text
/// read.
pub fn read_nonempty_text(reader: &mut XmlReader, start: &StartTag) -> Result<String, XmlError> {
    let text = String::from_xml(reader, start)?;
    if text.is_empty() {
        return Err(
            reader.invalid_content("the text is empty, the schema requires at least one character")
        );
    }
    Ok(text)
}

/// A value that deserializes from canonical openEHR XML. `from_xml` is called
/// after the element's start tag has been read (`start`); it consumes events
/// through the matching end tag.
pub trait FromXml: Sized {
    /// # Errors
    /// Propagates parse errors.
    fn from_xml(reader: &mut XmlReader, start: &StartTag) -> Result<Self, XmlError>;
}

impl FromXml for String {
    fn from_xml(reader: &mut XmlReader, start: &StartTag) -> Result<Self, XmlError> {
        let mut text = String::new();
        loop {
            match reader.read()? {
                XmlEvent::Text(t) => text.push_str(&t),
                XmlEvent::End => break,
                // NOTE: a text element has a simple type, so a child element is outside
                // its content model (XML Schema 1.1 Part 1 §3.4.4.2).
                XmlEvent::Start(child) => {
                    return Err(XmlError::UndeclaredChild {
                        owner: format!("<{}>", start.name),
                        child: child.name,
                    });
                }
                XmlEvent::Eof => return Err(XmlError::Parse("EOF in text element".into())),
            }
        }
        Ok(text)
    }
}

macro_rules! impl_from_xml_parse {
    ($($t:ty),*) => {$(
        impl FromXml for $t {
            fn from_xml(reader: &mut XmlReader, start: &StartTag) -> Result<Self, XmlError> {
                let s = String::from_xml(reader, start)?;
                s.trim().parse::<$t>().map_err(|e| {
                    XmlError::parse_source(
                        format!("{s:?} is not a valid {}", stringify!($t)),
                        e,
                    )
                })
            }
        }
    )*};
}
impl_from_xml_parse!(bool, i32, i64, u8, f32, f64, char);

impl FromXml for uuid::Uuid {
    fn from_xml(reader: &mut XmlReader, start: &StartTag) -> Result<Self, XmlError> {
        let s = String::from_xml(reader, start)?;
        uuid::Uuid::parse_str(s.trim())
            .map_err(|e| XmlError::parse_source(format!("{s:?} is not a valid UUID"), e))
    }
}

impl<T: FromXml> FromXml for Box<T> {
    fn from_xml(reader: &mut XmlReader, start: &StartTag) -> Result<Self, XmlError> {
        Ok(Box::new(T::from_xml(reader, start)?))
    }
}

impl FromXml for serde_json::Value {
    // The BMM-`Any` monomorphization has no canonical-XML shape to read, so its
    // element is refused: `null` would stand for content the document holds.
    fn from_xml(_reader: &mut XmlReader, start: &StartTag) -> Result<Self, XmlError> {
        Err(unmodeled_child("Any", start))
    }
}

impl FromXml for XmlAny {
    fn from_xml(reader: &mut XmlReader, start: &StartTag) -> Result<Self, XmlError> {
        let mut attrs = start.attrs.clone();
        // NOTE: XML Schema Part 1 §2.6.1: an `xsi:type` value is a QName, so the subtree,
        // written back on its own, carries the binding of that value's prefix with it.
        let type_prefix = attrs
            .iter()
            .find(|(k, _)| k == "xsi:type" || (k.ends_with(":type") && k.contains("xsi")))
            .and_then(|(_, v)| v.split_once(':'))
            .map(|(prefix, _)| format!("xmlns:{prefix}"));
        if let Some(key) = type_prefix
            && start.attr(&key).is_none()
            && let Some(uri) = key
                .strip_prefix("xmlns:")
                .and_then(|prefix| reader.namespace_uri(prefix))
        {
            attrs.push((key.clone(), uri.to_owned()));
        }
        let mut any = XmlAny {
            attrs,
            content: Vec::new(),
        };
        loop {
            match reader.read()? {
                XmlEvent::Text(t) => match any.content.last_mut() {
                    // quick-xml splits text at an entity reference, so adjacent
                    // runs are joined to keep one node per character-data run.
                    Some(XmlAnyNode::Text(prev)) => prev.push_str(&t),
                    _ => any.content.push(XmlAnyNode::Text(t)),
                },
                XmlEvent::Start(child) => {
                    let sub = XmlAny::from_xml(reader, &child)?;
                    any.content.push(XmlAnyNode::Element(child.name, sub));
                }
                XmlEvent::End => break,
                XmlEvent::Eof => {
                    return Err(XmlError::Parse(
                        "unexpected EOF in xs:anyType element".into(),
                    ));
                }
            }
        }
        Ok(any)
    }
}

#[cfg(test)]
mod real_lexical_tests;

#[cfg(test)]
mod sibling_ordinal_tests {
    use super::{XmlEvent, XmlReader};

    /// The path of each element as the reader opens it.
    fn opened_paths(xml: &str) -> Vec<String> {
        let mut reader = XmlReader::new(xml);
        let mut paths = Vec::new();
        loop {
            match reader.read().expect("well-formed") {
                XmlEvent::Start(_) => paths.push(reader.located_open().path),
                XmlEvent::Eof => return paths,
                _ => {}
            }
        }
    }

    /// Each child is numbered among the earlier siblings of its own name, a
    /// repeated name continuing its count and a new name starting at 1.
    #[test]
    fn siblings_are_numbered_per_name_in_document_order() {
        let paths = opened_paths("<a><b/><c/><b><d/><d/></b><c/><b/></a>");
        assert_eq!(
            paths,
            [
                "/a",
                "/a/b[1]",
                "/a/c[1]",
                "/a/b[2]",
                "/a/b[2]/d[1]",
                "/a/b[2]/d[2]",
                "/a/c[2]",
                "/a/b[3]",
            ]
        );
    }
}

#[cfg(test)]
mod xml_any_namespace_tests {
    use super::{XmlAny, from_xml};

    /// An `xsi:type` QName whose prefix an ancestor declares keeps its binding
    /// when the subtree is written back on its own (XML Schema Part 1 §2.6.1).
    #[test]
    fn an_xsi_type_prefix_bound_on_an_ancestor_travels_with_the_subtree() {
        let xml = "<outer xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
                   xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\">\
                   <item xsi:type=\"xsd:string\">archetype_id/value</item></outer>";
        let outer: XmlAny = from_xml(xml).expect("well-formed");
        let item = outer.child("item").expect("the item");
        assert_eq!(item.attr("xsi:type"), Some("xsd:string"));
        assert_eq!(
            item.attr("xmlns:xsd"),
            Some("http://www.w3.org/2001/XMLSchema")
        );
    }
}
