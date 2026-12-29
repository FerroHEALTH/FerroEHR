// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR Extract import, and what the viewer finds of an extract before it.
//!
//! The import is the CDR's own `POST {extensions}/message/import`. The viewer
//! reads the file as the RM's `EXTRACT` itself and asks the CDR with ITS-REST
//! and AQL whether it holds the EHR, its subject and the templates, as any
//! application can. Whether a composition passes its template is told by the
//! import alone, in its answer. No specification governs the check: our own
//! design.
//!
//! No subject id or extract content reaches a request line: the subject is a
//! parameter of a query sent as a body, and the extract is the body.

use std::collections::BTreeSet;

use http::header::HeaderValue;
use http::{Method, StatusCode};
use openehr_its::rest::client::Request;
use openehr_its::xml::runtime::{ToXml as _, XmlAny, XmlAnyNode, XmlWriter, from_xml};
use openehr_rm::prelude::Composition;
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;
use openehr_rm::v1_2::ehr_extract::common::extract_chapter::ExtractChapter;
use openehr_rm::v1_2::ehr_extract::common::extract_item::ExtractItem;
use openehr_rm::v1_2::ehr_extract::openehr_extract::openehr_content_item::OpenehrContentItem;
use openehr_rm::v1_2::ehr_extract::openehr_extract::x_versioned_object::XVersionedObject;
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::care::subject_of;
use crate::cdr::dashboard::Adl;
use crate::cdr::patients::Subject;
use crate::cdr::record_subject::NOTICES;
use crate::cdr::{Cdr, CdrError, Credential};

/// A COMPOSITION of RM 1.1.0.
type Released = openehr_rm::v1_1::composition::composition::Composition;

/// How many records that share a subject id the check reads: one namespace
/// has one EHR per subject, so more are other issuers' ids.
const MOST_SHARING: u16 = 100;

/// How an EHR Extract file is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractFormat {
    /// Canonical JSON.
    Json,
    /// Canonical XML.
    Xml,
}

impl ExtractFormat {
    /// The format `content` is written in, read from its first character
    /// past any white space and byte order mark, or `None` for neither.
    // NOTE: no specification governs this: our own design; a file that opens with neither `{`, `[`
    // nor `<` is no extract the CDR reads, so the failed guess is the answer.
    #[must_use]
    pub fn of(content: &[u8]) -> Option<Self> {
        let start = content.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(content);
        match start.iter().find(|byte| !byte.is_ascii_whitespace())? {
            b'{' | b'[' => Some(Self::Json),
            b'<' => Some(Self::Xml),
            _ => None,
        }
    }

    /// The `Content-Type` the import is sent with.
    fn content_type(self) -> &'static str {
        match self {
            Self::Json => "application/json",
            Self::Xml => "application/xml",
        }
    }
}

/// What an extract of a whole EHR carries, as far as the check needs it.
#[derive(Debug)]
pub struct Contents {
    /// The EHR the import makes.
    ehr_id: Uuid,
    /// The subject its newest `EHR_STATUS` names, if any.
    subject: Option<Subject>,
    /// The composition versions.
    pub compositions: usize,
    /// The templates the compositions name.
    templates: BTreeSet<String>,
}

impl Contents {
    /// What `content`, written as `format`, carries, or `None` when it is no
    /// `EXTRACT` that an import could make an EHR from: it does not read, names
    /// no EHR id or carries no `EHR_STATUS`.
    // NOTE: our own design, a file that does not read is what the page says of it, so the parse
    // error is the answer and is not kept: it may quote the file's content.
    #[must_use]
    pub fn read(content: &[u8], format: ExtractFormat) -> Option<Self> {
        let text = std::str::from_utf8(content).ok()?;
        let (extract, released) = readable(text, format)?;
        let ehr_id = source_ehr(&extract)?;
        let (mut status, mut compositions, mut templates) = (None, 0_usize, released);
        for item in items(&extract) {
            match item.item.as_deref() {
                Some(XVersionedObject::XVersionedEhrStatus(object)) => {
                    let newest = object.versions.iter().flatten().next_back();
                    status = status.or(newest.and_then(|version| version.data.as_ref()));
                }
                Some(XVersionedObject::XVersionedComposition(object)) => {
                    for version in object.versions.iter().flatten() {
                        compositions = compositions.saturating_add(1);
                        let named = version.data.as_ref().and_then(|composition| {
                            composition.archetype_details.as_ref()?.template_id.as_ref()
                        });
                        templates.extend(named.map(|template| template.value.clone()));
                    }
                }
                _ => {}
            }
        }
        Some(Self {
            ehr_id,
            subject: subject_of(status?),
            compositions,
            templates,
        })
    }
}

/// The `EXTRACT` of `text`, and the templates its COMPOSITIONs name that RM
/// 1.1.0 alone defines.
///
/// The CDR imports such a COMPOSITION too, and the typed extract cannot hold it:
/// RM 1.2.0 retyped `GENERIC_ENTRY.data` (RM integration, SPECRM-18). It is left
/// out of the extract here, and its version stays and is counted.
fn readable(text: &str, format: ExtractFormat) -> Option<(Extract, BTreeSet<String>)> {
    let mut templates = BTreeSet::new();
    let whole = match format {
        ExtractFormat::Json => openehr_its::json::from_canonical_json(text).ok(),
        ExtractFormat::Xml => from_xml(text).ok(),
    };
    if let Some(extract) = whole {
        return Some((extract, templates));
    }
    let extract = match format {
        ExtractFormat::Json => {
            let mut document = serde_json::from_str(text).ok()?;
            leave_out(&mut document, &mut templates);
            openehr_its::json::from_canonical_value(&document).ok()?
        }
        ExtractFormat::Xml => {
            let mut document = from_xml(text).ok()?;
            leave_out_xml(&mut document, &mut templates);
            from_xml(&written(&document)?).ok()?
        }
    };
    Some((extract, templates))
}

/// The template `composition` names.
fn template_of(composition: Released) -> Option<String> {
    Some(composition.archetype_details?.template_id?.value)
}

/// Takes the `data` that RM 1.1.0 alone defines out of each composition version
/// in `held`, and keeps the template it names.
#[expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 3): no typed EXTRACT holds content of two \
              RM releases"
)]
fn leave_out(held: &mut serde_json::Value, templates: &mut BTreeSet<String>) {
    use openehr_its::json::from_canonical_value;
    use serde_json::Value;
    if held.get("_type").and_then(Value::as_str) == Some("X_VERSIONED_COMPOSITION") {
        let versions = held.get_mut("versions").and_then(Value::as_array_mut);
        for version in versions.into_iter().flatten() {
            let released = version
                .get("data")
                .filter(|data| from_canonical_value::<Composition>(data).is_err())
                .and_then(|data| from_canonical_value::<Released>(data).ok());
            if let (Some(released), Some(version)) = (released, version.as_object_mut()) {
                version.remove("data");
                templates.extend(template_of(released));
            }
        }
        return;
    }
    match held {
        Value::Array(items) => items.iter_mut().for_each(|item| leave_out(item, templates)),
        Value::Object(members) => {
            for member in members.values_mut() {
                leave_out(member, templates);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// [`leave_out`] for the XML of an extract.
fn leave_out_xml(held: &mut XmlAny, templates: &mut BTreeSet<String>) {
    let versioned = held.xsi_type() == Some("X_VERSIONED_COMPOSITION");
    for node in held.content_mut() {
        let XmlAnyNode::Element(name, child) = node else {
            continue;
        };
        if !versioned {
            leave_out_xml(child, templates);
        } else if name == "versions" {
            child.content_mut().retain(|part| {
                let released = match part {
                    XmlAnyNode::Element(name, data) if name == "data" => written(data)
                        .filter(|data| from_xml::<Composition>(data).is_err())
                        .and_then(|data| from_xml::<Released>(&data).ok()),
                    _ => None,
                };
                let stays = released.is_none();
                templates.extend(released.and_then(template_of));
                stays
            });
        }
    }
}

/// The element `held` as a document of its own.
fn written(held: &XmlAny) -> Option<String> {
    let mut writer = XmlWriter::new();
    held.write_xml(&mut writer, "held", None).ok()?;
    writer.into_string().ok()
}

/// The items of `extract` that hold an openEHR versioned object.
fn items(extract: &Extract) -> impl Iterator<Item = &OpenehrContentItem> {
    extract
        .chapters
        .iter()
        .flatten()
        .flat_map(|chapter| match chapter {
            ExtractChapter::ExtractEntityChapter(chapter) => chapter.items.iter().flatten(),
            ExtractChapter::ExtractChapter(chapter) => chapter.items.iter().flatten(),
        })
        .filter_map(|item| match item {
            ExtractItem::OpenehrContentItem(item) => Some(&**item),
            ExtractItem::ExtractFolder(_) | ExtractItem::GenericContentItem(_) => None,
        })
}

/// The id of the EHR `extract` was made of: the manifest entity its entity
/// chapter is keyed by, or the manifest's only one (RM `ehr_extract`
/// `extract_entity_chapter.adoc`).
fn source_ehr(extract: &Extract) -> Option<Uuid> {
    let entities = &*extract.specification.as_ref()?.manifest.entities;
    let key = extract
        .chapters
        .iter()
        .flatten()
        .find_map(|chapter| match chapter {
            ExtractChapter::ExtractEntityChapter(chapter) => Some(&chapter.extract_id_key),
            ExtractChapter::ExtractChapter(_) => None,
        });
    let entity = match (key, entities) {
        (Some(key), _) => entities
            .iter()
            .find(|entity| &entity.extract_id_key == key)?,
        (None, [only]) => only,
        (None, _) => return None,
    };
    entity.ehr_id.as_ref()?.parse().ok()
}

/// What the CDR holds already of an extract, and what it lacks for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The CDR holds the EHR, or a queryable EHR for its subject.
    pub held: bool,
    /// The templates the compositions name that the CDR does not list, sorted.
    pub missing_templates: Vec<String>,
}

/// The EHR an import made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Imported {
    /// Its id.
    pub ehr_id: Uuid,
    /// The CDR stored a composition version that no template checked or passed,
    /// or a code nobody checked.
    pub noticed: bool,
}

/// The CDR's answer to an import, naming the EHR it made.
#[derive(Deserialize)]
struct Made {
    uid: Uuid,
}

impl Cdr {
    /// Asks the CDR what it holds of `contents`: the EHR
    /// (`GET {api}ehr/{ehr_id}`), its subject (AQL) and the templates
    /// (`GET {api}definition/template/{adl}`), writing nothing.
    ///
    /// # Errors
    /// Returns the errors of the calls, a refusal of a read among them.
    pub async fn check_extract(
        &self,
        credential: &Credential,
        contents: &Contents,
    ) -> Result<Found, CdrError> {
        let (ehr, subject, missing_templates) = futures::try_join!(
            self.holds_ehr(credential, contents.ehr_id),
            self.holds_subject(credential, contents.subject.as_ref()),
            self.lacks(credential, &contents.templates),
        )?;
        Ok(Found {
            held: ehr || subject,
            missing_templates,
        })
    }

    /// Whether the CDR holds the EHR `ehr_id`.
    async fn holds_ehr(&self, credential: &Credential, ehr_id: Uuid) -> Result<bool, CdrError> {
        match self.ehr(credential, ehr_id).await {
            Ok(_) => Ok(true),
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Whether a queryable EHR of the CDR is for `subject`.
    async fn holds_subject(
        &self,
        credential: &Credential,
        subject: Option<&Subject>,
    ) -> Result<bool, CdrError> {
        let Some(subject) = subject else {
            return Ok(false);
        };
        let sharing = self
            .records_sharing(credential, &subject.id, MOST_SHARING)
            .await?;
        Ok(sharing
            .iter()
            .any(|(_, namespace)| namespace.as_ref() == Some(&subject.namespace)))
    }

    /// Those of `templates` that the CDR lists in neither form, whatever the
    /// case of their letters.
    async fn lacks(
        &self,
        credential: &Credential,
        templates: &BTreeSet<String>,
    ) -> Result<Vec<String>, CdrError> {
        if templates.is_empty() {
            return Ok(Vec::new());
        }
        let (adl14, adl2) = futures::try_join!(
            self.templates(credential, Adl::Adl14),
            self.templates(credential, Adl::Adl2),
        )?;
        let listed: BTreeSet<String> = adl14
            .iter()
            .chain(&adl2)
            .map(|template| template.template_id.to_lowercase())
            .collect();
        Ok(templates
            .iter()
            .filter(|template| !listed.contains(&template.to_lowercase()))
            .cloned()
            .collect())
    }

    /// Imports a whole EHR from the EHR Extract `content`
    /// (`POST {extensions}/message/import`) and answers the EHR it made.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `201`, among them the
    /// `400` of an extract the CDR cannot read and the `409` of an EHR or a
    /// subject it already holds, and the errors of the call.
    pub async fn import_extract(
        &self,
        credential: &Credential,
        content: Vec<u8>,
        format: ExtractFormat,
    ) -> Result<Imported, CdrError> {
        let mut request = Request::new(Method::POST, String::from("/message/import"));
        request.raw_body(
            content,
            Some(HeaderValue::from_static(format.content_type())),
        );
        let answer = self
            .answer(&self.extensions, request, credential, StatusCode::CREATED)
            .await?;
        let made: Made = super::decode(&answer)?;
        Ok(Imported {
            ehr_id: made.uid,
            noticed: answer.header(NOTICES).is_some(),
        })
    }
}

#[cfg(test)]
mod tests {
    use openehr_its::xml::runtime::Namespace;

    use super::*;

    /// An invented extract of three composition versions of two templates.
    const EXTRACT: &str = include_str!("../../tests/fixtures/cdr/extract.json");

    #[test]
    fn an_extract_tells_its_versions_and_each_template_once() {
        let read = Contents::read(EXTRACT.as_bytes(), ExtractFormat::Json).expect("it reads");
        assert_eq!(
            read.ehr_id.to_string(),
            "3e8b1f60-7c24-4d95-a1b3-6f0d2c5e9a47"
        );
        assert_eq!(read.compositions, 3);
        let templates: Vec<&str> = read.templates.iter().map(String::as_str).collect();
        assert_eq!(
            templates,
            ["Example laboratory report.v2", "Example vital signs.v1"]
        );
        assert!(read.subject.is_none());
    }

    /// The same extract in canonical XML tells the same.
    #[test]
    fn an_extract_in_xml_reads_as_the_one_in_json() {
        let extract: Extract =
            openehr_its::json::from_canonical_json(EXTRACT).expect("the fixture reads");
        let xml = openehr_its::xml::runtime::to_xml(&extract, "extract", Namespace::V1)
            .expect("it is written");
        let read = Contents::read(xml.as_bytes(), ExtractFormat::Xml).expect("it reads");
        assert_eq!(read.compositions, 3);
        assert_eq!(read.templates.len(), 2);
    }

    /// An entry in the form of RM 1.1.0, which the CDR imports, is no reason to
    /// call the file unreadable: its version and its template count.
    #[test]
    fn an_extract_with_content_of_rm_1_1_reads_in_both_formats() {
        let tree = r#""content":[{"_type":"GENERIC_ENTRY","name":{"_type":"DV_TEXT","value":"entry"},"archetype_node_id":"openEHR-EHR-GENERIC_ENTRY.msg.v1","data":{"_type":"CLASS","name":{"_type":"DV_TEXT","value":"tree"},"archetype_node_id":"at0000","items":[{"_type":"ELEMENT","name":{"_type":"DV_TEXT","value":"leaf"},"archetype_node_id":"at0001","value":{"_type":"DV_TEXT","value":"synthetic"}}]}}],"_type":"COMPOSITION""#;
        let holding = |class: &str| {
            let entry = tree.replace("CLASS", class);
            let (before, after) = EXTRACT
                .split_once("\"_type\": \"COMPOSITION\"")
                .expect("a composition");
            format!("{before}{entry}{after}")
        };
        let later: Extract =
            openehr_its::json::from_canonical_json(&holding("CLUSTER")).expect("RM 1.2.0 reads it");
        let xml = openehr_its::xml::runtime::to_xml(&later, "extract", Namespace::V2)
            .expect("it is written");
        assert!(xml.contains("xsi:type=\"CLUSTER\""), "{xml}");
        let xml = xml.replace("xsi:type=\"CLUSTER\"", "xsi:type=\"ITEM_TREE\"");
        for (text, format) in [
            (holding("ITEM_TREE"), ExtractFormat::Json),
            (xml, ExtractFormat::Xml),
        ] {
            assert!(readable(&text, format).is_some_and(|(_, left)| left.len() == 1));
            let read = Contents::read(text.as_bytes(), format).expect("it reads");
            assert_eq!(read.compositions, 3, "{format:?}");
            assert_eq!(read.templates.len(), 2, "{format:?}");
        }
    }

    #[test]
    fn an_extract_an_import_makes_no_ehr_from_is_none() {
        for (wrong, right) in [
            ("\"X_VERSIONED_EHR_ACCESS\"", "\"X_VERSIONED_EHR_STATUS\""),
            ("\"ehr_id_of\"", "\"ehr_id\""),
            ("\"NO_EXTRACT\"", "\"EXTRACT\""),
        ] {
            let broken = EXTRACT.replace(right, wrong);
            assert_ne!(broken, EXTRACT);
            assert!(Contents::read(broken.as_bytes(), ExtractFormat::Json).is_none());
        }
    }

    #[test]
    fn a_file_is_read_as_json_or_xml_by_its_first_character() {
        assert_eq!(
            ExtractFormat::of(b"\xEF\xBB\xBF  {}"),
            Some(ExtractFormat::Json)
        );
        assert_eq!(ExtractFormat::of(b"[{}]"), Some(ExtractFormat::Json));
        assert_eq!(ExtractFormat::of(b"\n<?xml"), Some(ExtractFormat::Xml));
        assert_eq!(ExtractFormat::of(b"EXTRACT"), None);
        assert_eq!(ExtractFormat::of(b"   "), None);
    }
}
