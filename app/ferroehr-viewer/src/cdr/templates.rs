// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The template list's reads: which templates a composition uses, how many
//! compositions use one, and how many archetypes one uses.
//!
//! The lists themselves are [`Cdr::templates`]. A template is in use when a
//! composition's `archetype_details/template_id/value` names it, read with
//! AQL (QUERY 1.1, `SELECT DISTINCT` and `COUNT`). The archetypes an ADL 1.4
//! template uses are the archetype roots of its web template, whose root
//! nodes carry an archetype id as `nodeId` (ITS-REST Simplified Formats,
//! "Web Template Metadata"); those of an ADL 2 template are its root
//! archetype and the archetypes its `component_terminologies` are keyed by
//! (AM 2 AOM, `OPERATIONAL_TEMPLATE`).

use std::collections::{BTreeMap, BTreeSet};

use http::Method;
use openehr_base::v1_3::base_types::identification::archetype_id::ArchetypeId;
use openehr_its::rest::client::{ClientError, Request, path_segment};
use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::cdr::dashboard::TemplateKind;
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential};

/// The ids of the templates a composition uses.
pub const IN_USE: &str = "SELECT DISTINCT c/archetype_details/template_id/value \
     FROM EHR e CONTAINS COMPOSITION c";

/// The compositions that use the template `$template`.
pub const USES: &str = "SELECT COUNT(c/uid/value) FROM EHR e CONTAINS COMPOSITION c \
     WHERE c/archetype_details/template_id/value = $template";

/// A node of a web template, as far as the count reads it.
#[derive(Deserialize)]
struct Node {
    /// An archetype id at an archetype root, else an at-code.
    #[serde(rename = "nodeId")]
    node_id: Option<String>,
    /// Its children.
    #[serde(default)]
    children: Vec<Node>,
}

/// A web template, as far as the count reads it.
#[derive(Deserialize)]
struct WebTemplate {
    /// Its root node.
    tree: Node,
}

/// An ADL 2 operational template, as far as the count reads it.
#[derive(Deserialize)]
struct Opt2 {
    /// The flattened terminologies of the archetypes it references, keyed
    /// by archetype id.
    #[expect(
        clippy::zero_sized_map_values,
        reason = "only the archetype ids that key the map are read, never a terminology"
    )]
    #[serde(default)]
    component_terminologies: BTreeMap<String, IgnoredAny>,
}

/// Whether `node_id` is an archetype id, as a root node's id is (BASE
/// `ARCHETYPE_ID`), where any other node carries an at-code.
fn archetype_root(node_id: &str) -> bool {
    node_id.parse::<ArchetypeId>().is_ok()
}

/// The distinct archetype ids at the roots of `node` and its descendants.
fn roots<'a>(node: &'a Node, into: &mut BTreeSet<&'a str>) {
    if let Some(id) = node.node_id.as_deref().filter(|id| archetype_root(id)) {
        into.insert(id);
    }
    for child in &node.children {
        roots(child, into);
    }
}

impl Cdr {
    /// The ids of the templates a composition uses.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for a cell that is no text, and the
    /// errors of the call.
    pub async fn templates_in_use(
        &self,
        credential: &Credential,
    ) -> Result<BTreeSet<String>, CdrError> {
        let set = self
            .query(
                credential,
                Scope::Population,
                IN_USE,
                &BTreeMap::<String, String>::new(),
            )
            .await?;
        set.rows
            .iter()
            .map(|row| match row.as_slice() {
                [cell] => cell.as_str().map(str::to_owned).ok_or(CdrError::Shape),
                _ => Err(CdrError::Shape),
            })
            .collect()
    }

    /// The compositions that use the template `template_id`.
    ///
    /// # Errors
    /// Returns the errors of [`Cdr::count`].
    pub async fn template_uses(
        &self,
        credential: &Credential,
        template_id: &str,
    ) -> Result<u64, CdrError> {
        let parameters = BTreeMap::from([("template", template_id.to_owned())]);
        self.count(credential, Scope::Population, USES, &parameters)
            .await
    }

    /// The archetypes the template `template_id` of `kind` uses: the
    /// archetype roots of an ADL 1.4 template's web template
    /// (`GET {api}definition/template/adl1.4/{template_id}`, `Accept:
    /// application/openehr.wt+json`), and an ADL 2 template's root with its
    /// component archetypes (`GET {api}definition/template/adl2/{template_id}`,
    /// `Accept: application/json`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn template_archetypes(
        &self,
        credential: &Credential,
        kind: TemplateKind,
        template_id: &str,
    ) -> Result<usize, CdrError> {
        let (path, accept) = match kind {
            TemplateKind::Adl14 => ("adl1.4", "application/openehr.wt+json"),
            TemplateKind::Adl2 => ("adl2", "application/json"),
        };
        let mut request = Request::new(
            Method::GET,
            format!("/definition/template/{path}/{}", path_segment(&template_id)),
        );
        request
            .header("Accept", accept)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        Ok(match kind {
            TemplateKind::Adl14 => {
                let template: WebTemplate = self.send(request, credential).await?;
                let mut found = BTreeSet::new();
                roots(&template.tree, &mut found);
                found.len()
            }
            TemplateKind::Adl2 => {
                let template: Opt2 = self.send(request, credential).await?;
                template.component_terminologies.len().saturating_add(1)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use openehr_query::parser::parse_str;

    use super::{IN_USE, Opt2, USES, WebTemplate, roots};

    #[test]
    fn every_template_query_parses() {
        for aql in [IN_USE, USES] {
            assert!(parse_str(aql).is_ok(), "{aql}");
        }
    }

    #[test]
    fn a_web_template_counts_each_archetype_once() {
        let template: WebTemplate =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/web-template.json"))
                .expect("the fixture is a web template");
        let mut found = BTreeSet::new();
        roots(&template.tree, &mut found);
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            [
                "openEHR-EHR-COMPOSITION.encounter.v1",
                "openEHR-EHR-OBSERVATION.blood_pressure.v2",
                "openEHR-EHR-OBSERVATION.pulse.v2",
            ]
        );
    }

    #[test]
    fn an_adl2_template_counts_its_root_and_its_components() {
        let template: Opt2 = serde_json::from_str(
            r#"{"_type": "OPERATIONAL_TEMPLATE", "component_terminologies": {"openEHR-EHR-OBSERVATION.pulse.v2.0.0": {}, "openEHR-EHR-CLUSTER.device.v1.0.0": {}}}"#,
        )
        .expect("an operational template");
        assert_eq!(template.component_terminologies.len(), 2);
    }
}
