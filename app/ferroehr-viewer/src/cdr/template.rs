// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The web template of one operational template (ITS-REST 1.1.0
//! Definition API, `GET {api}definition/template/adl1.4/{template_id}`).

use http::{HeaderValue, Method, header};
use openehr_its::rest::client::{Request, path_segment};
use serde::Deserialize;

use crate::cdr::{Cdr, CdrError, Credential};

/// The web template media type the CDR answers a template read with.
const WEB_TEMPLATE: &str = "application/openehr.wt+json";

/// One node of a web template (format 2.3, `tree`), as far as the query
/// builder reads it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    /// The json id of the node.
    pub id: String,
    /// The node's name in the template's default language.
    pub localized_name: Option<String>,
    /// The node's runtime name, when the template fixes one.
    pub name: Option<String>,
    /// The RM type the node constrains.
    pub rm_type: String,
    /// The archetype node id, an archetype id at an archetype root (wire member `nodeId`).
    #[serde(rename = "nodeId")]
    pub at_code: Option<String>,
    /// The path from the template root to the node.
    pub aql_path: String,
    /// Whether the composition context fills the node.
    pub in_context: Option<bool>,
    /// The inputs of a data value node.
    #[serde(default)]
    pub inputs: Vec<Input>,
    /// The node's children.
    #[serde(default)]
    pub children: Vec<Node>,
}

/// One input of a data value node: its suffix and the values it lists.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    /// The input's suffix, `unit` for the units of a quantity.
    pub suffix: Option<String>,
    /// The values the input lists.
    #[serde(default)]
    pub list: Vec<Listed>,
}

/// One listed value of an input.
#[derive(Debug, Clone, Deserialize)]
pub struct Listed {
    /// The value: a unit, a code.
    pub value: String,
    /// The value's label, when it has one.
    pub label: Option<String>,
}

/// The web template of one operational template.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebTemplate {
    /// The template id.
    pub template_id: String,
    /// The root node, the template's `COMPOSITION`.
    pub tree: Node,
}

impl Cdr {
    /// Reads the web template of the operational template `template_id`
    /// (`GET {api}definition/template/adl1.4/{template_id}` with
    /// `Accept: application/openehr.wt+json`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of a
    /// template the CDR does not hold among them, and the errors of the call.
    // NOTE: ITS-REST 1.1.0 Definition API, Get template: `Accept` picks the web template
    // representation, which `openehr-its` types only to a fixed depth, so the builder reads its own.
    pub async fn web_template(
        &self,
        credential: &Credential,
        template_id: &str,
    ) -> Result<WebTemplate, CdrError> {
        let mut request = Request::new(
            Method::GET,
            format!("/definition/template/adl1.4/{}", path_segment(&template_id)),
        );
        request
            .headers_mut()
            .insert(header::ACCEPT, HeaderValue::from_static(WEB_TEMPLATE));
        self.send(request, credential).await
    }
}
