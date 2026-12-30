// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A template page's reads: an ADL 1.4 template's web template and its
//! sources, and an ADL 2 template's source.
//!
//! ITS-REST 1.1.0 Definition API: `GET {api}definition/template/adl1.4/{id}`
//! answers the web template under `Accept: application/openehr.wt+json`
//! (Simplified Formats, "Web Template Metadata") and the OPT under
//! `Accept: application/xml`; `GET {api}definition/template/adl2/{id}`
//! answers the ADL 2 source under `Accept: text/plain`. The viewer
//! converts an ADL 1.4 template to ADL 2 itself with `openehr-adl`, one
//! source per archetype root.

use http::{HeaderValue, Method, StatusCode};
use openehr_adl::adl14::opt::convert_opt_to_adl2;
use openehr_am::v2_4::aom2::archetype::operational_template::OperationalTemplate;
use openehr_its::json::from_canonical_slice;
use openehr_its::rest::client::{ClientError, Request, path_segment};
use openehr_its::rest::generated::definition::TemplateIdentifier;
use openehr_sdt::flat::room::MAX_TEMPLATE_BYTES;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use serde::Deserialize;

use crate::cdr::compose::TemplateError;
use crate::cdr::dashboard::Adl;
use crate::cdr::{Cdr, CdrError, Credential, decode, text};

/// A web template, as far as the page reads it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebTemplate {
    /// The template it describes.
    pub template_id: String,
    /// The web template format version.
    pub version: Option<String>,
    /// The default language.
    pub default_language: Option<String>,
    /// Every language it carries.
    #[serde(default)]
    pub languages: Vec<String>,
    /// Its root node.
    pub tree: WebNode,
}

/// A node of a web template.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebNode {
    /// Its FLAT segment.
    pub id: String,
    /// Its name in the default language.
    pub localized_name: Option<String>,
    /// Its runtime name, when the template fixes one.
    pub name: Option<String>,
    /// Its RM type.
    pub rm_type: String,
    /// Its archetype node id, an archetype id at an archetype root.
    pub node_id: Option<String>,
    /// Its occurrences' lower bound.
    pub min: Option<i32>,
    /// Its occurrences' upper bound, `-1` when unbounded.
    pub max: i32,
    /// Its path from the template's root.
    pub aql_path: String,
    /// The inputs of a leaf.
    #[serde(default)]
    pub inputs: Vec<WebInput>,
    /// Its children.
    #[serde(default)]
    pub children: Vec<WebNode>,
}

/// An input of a leaf node.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct WebInput {
    /// The attribute it fills, `None` for the value itself.
    pub suffix: Option<String>,
    /// Its input type.
    #[serde(rename = "type")]
    pub kind: String,
    /// The values it takes.
    #[serde(default)]
    pub list: Vec<WebCode>,
    /// Its constraint.
    pub validation: Option<Validation>,
}

/// One value an input takes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct WebCode {
    /// The value, a code or a unit.
    pub value: String,
    /// Its label.
    pub label: Option<String>,
    /// The constraint the value carries, a unit's magnitude range.
    pub validation: Option<Validation>,
}

/// A constraint on an input.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Validation {
    /// Its range.
    pub range: Option<Range>,
}

/// A range of an input.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Range {
    /// The lower bound.
    pub min: Option<Bound>,
    /// The upper bound.
    pub max: Option<Bound>,
}

/// A bound of a range: a number, or a date or time as text.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Bound {
    /// A number.
    Number(f64),
    /// A text.
    Text(String),
}

/// The format a template's source is read in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    /// An ADL 1.4 template's OPT, as XML.
    Opt,
    /// The template as ADL 2.
    Adl2,
}

/// The ADL 2 form of the OPT `source`: its converted roots one after the other,
/// the template's own first.
///
/// # Errors
/// Returns [`CdrError::Shape`] for an OPT that does not read or convert.
fn converted(source: &str) -> Result<String, CdrError> {
    let opt = openehr_its::opt14::from_xml(source).map_err(|_no_template| CdrError::Shape)?;
    let conversion = convert_opt_to_adl2(&opt, jiff::Timestamp::now())
        .map_err(|_unconverted| CdrError::Shape)?;
    let roots: Vec<String> = conversion.roots.into_iter().map(|root| root.adl2).collect();
    Ok(roots.join("\n"))
}

/// The Definition API's path of the template `template_id` of `adl`.
fn template_path(adl: Adl, template_id: &str) -> String {
    format!(
        "/definition/template/{}/{}",
        adl.segment(),
        path_segment(&template_id)
    )
}

/// A `GET` of `path` that accepts `accept`.
pub(super) fn accepting(path: String, accept: &str) -> Result<Request, CdrError> {
    let mut request = Request::new(Method::GET, path);
    request
        .header("Accept", accept)
        .map_err(|source: ClientError| CdrError::Call { source })?;
    Ok(request)
}

impl Cdr {
    /// Reads the web template the CDR serves for the ADL 1.4 template
    /// `template_id`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of a
    /// template the CDR does not hold among them, and the errors of the call.
    pub async fn web_template_document(
        &self,
        credential: &Credential,
        template_id: &str,
    ) -> Result<WebTemplate, CdrError> {
        self.send(
            accepting(
                template_path(Adl::Adl14, template_id),
                "application/openehr.wt+json",
            )?,
            credential,
        )
        .await
    }

    /// Builds the Web Template of the template `template_id`, whichever
    /// formalism the CDR holds it in: an ADL 1.4 one from its OPT, an ADL 2 one
    /// from its operational template
    /// (`GET {api}definition/template/adl2/{id}` as `application/json`).
    ///
    /// # Errors
    /// Returns the errors of [`Cdr::web_template`], the `404` of a template the
    /// CDR holds in neither among them, and [`CdrError::Shape`] for a body that
    /// is no operational template.
    pub async fn web_template_of_either(
        &self,
        credential: &Credential,
        template_id: &str,
    ) -> Result<openehr_sdt::flat::webtemplate::model::WebTemplate, CdrError> {
        match self.web_template(credential, template_id).await {
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => {}
            answer => return answer,
        }
        let request = accepting(template_path(Adl::Adl2, template_id), "application/json")?;
        let answer = self
            .answer(&self.api, request, credential, StatusCode::OK)
            .await?;
        let opt: OperationalTemplate =
            from_canonical_slice(answer.body()).map_err(|_no_template| CdrError::Shape)?;
        // The attributes a template prohibits are not in its JSON; they bear on no value the viewer reads here.
        build_web_template_v2_4(&opt, &[], MAX_TEMPLATE_BYTES).map_err(|source| {
            CdrError::Template {
                source: TemplateError::WebTemplate(source),
            }
        })
    }

    /// Reads the source of the template `template_id` of `adl` in
    /// `format`: an ADL 1.4 template's OPT or its ADL 2 conversion, the
    /// converted roots one after the other, or an ADL 2 template's source.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for an OPT asked of an ADL 2 template, one
    /// that does not convert, or a source that is no text, [`CdrError::Status`] for any answer but
    /// `200`, and the errors of the call.
    pub async fn template_source(
        &self,
        credential: &Credential,
        adl: Adl,
        template_id: &str,
        format: SourceFormat,
    ) -> Result<String, CdrError> {
        let path = template_path(adl, template_id);
        let request = match (adl, format) {
            (Adl::Adl14, _) => accepting(path, "application/xml")?,
            (Adl::Adl2, SourceFormat::Adl2) => accepting(path, "text/plain")?,
            (Adl::Adl2, SourceFormat::Opt) => return Err(CdrError::Shape),
        };
        let source = text(
            &self
                .answer(&self.api, request, credential, StatusCode::OK)
                .await?,
        )?;
        match (adl, format) {
            (Adl::Adl14, SourceFormat::Adl2) => converted(&source),
            _ => Ok(source),
        }
    }

    /// Uploads the operational template `content` of `adl` and answers the
    /// id the CDR stored it under: an ADL 1.4 OPT as `application/xml`, an
    /// ADL 2 source as `text/plain`, under `Prefer: return=identifier`
    /// (ITS-REST 1.1.0 Definition API, `201_Template_adl1_4_upload.yaml`
    /// and `201_Template_adl2_upload.yaml`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `201`, among them the
    /// `409` of an id the CDR holds and the `400` or `422` of a file it
    /// refuses, and the errors of the call.
    pub async fn upload_template(
        &self,
        credential: &Credential,
        adl: Adl,
        content: Vec<u8>,
    ) -> Result<String, CdrError> {
        let media = match adl {
            Adl::Adl14 => "application/xml",
            Adl::Adl2 => "text/plain",
        };
        let mut request = Request::new(
            Method::POST,
            format!("/definition/template/{}", adl.segment()),
        );
        request.raw_body(content, Some(HeaderValue::from_static(media)));
        request
            .header("Prefer", "return=identifier")
            .map_err(|source: ClientError| CdrError::Call { source })?;
        request
            .header("Accept", "application/json")
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let answer = self
            .answer(&self.api, request, credential, StatusCode::CREATED)
            .await?;
        let stored: TemplateIdentifier = decode(&answer)?;
        Ok(stored.template_id)
    }

    /// Reads an example composition of the template `template_id` of `adl`
    /// as canonical JSON, generated by the CDR
    /// (`GET {api}definition/template/{adl1.4|adl2}/{template_id}/example`,
    /// ITS-REST 1.1.0 Definition API).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`,
    /// [`CdrError::Shape`] for a body that is no text, and the errors of the
    /// call.
    pub async fn template_example(
        &self,
        credential: &Credential,
        adl: Adl,
        template_id: &str,
    ) -> Result<String, CdrError> {
        let request = accepting(
            format!("{}/example", template_path(adl, template_id)),
            "application/json",
        )?;
        text(
            &self
                .answer(&self.api, request, credential, StatusCode::OK)
                .await?,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Bound, WebTemplate};

    #[test]
    fn a_web_template_reads_its_tree_inputs_and_ranges() {
        let template: WebTemplate =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/web-template.json"))
                .expect("the fixture is a web template");
        assert_eq!(template.languages, ["en", "nl"]);
        let systolic = template
            .tree
            .children
            .first()
            .and_then(|pressure| pressure.children.first())
            .expect("a systolic node");
        assert_eq!(systolic.rm_type, "DV_QUANTITY");
        let unit = systolic
            .inputs
            .iter()
            .find(|input| input.suffix.as_deref() == Some("unit"))
            .expect("a unit input");
        assert_eq!(
            unit.list.first().map(|code| code.value.as_str()),
            Some("mm[Hg]")
        );
        let range = unit
            .list
            .first()
            .and_then(|code| code.validation.as_ref())
            .and_then(|validation| validation.range.as_ref())
            .expect("a range");
        assert_eq!(range.max, Some(Bound::Number(1000.0)));
    }
}
