// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The archetype summaries: each stored archetype with its concept, its
//! lifecycle state, when it was stored and the templates that use it (#7896).
//!
//! The concept is the text of the archetype's concept code in its original
//! language (AOM2 `ARCHETYPE.concept_code` with `ARCHETYPE_TERMINOLOGY`), and
//! the lifecycle state is `RESOURCE_DESCRIPTION.lifecycle_state`; an ADL 1.4
//! source is read into the same model. A template uses an archetype when its
//! Web Template has a node of that archetype id, or, for an ADL 2 template,
//! when it inlined a reference to it. No openEHR spec governs these lists: our
//! own design, the CDR's extension beside its id lists.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use openehr_adl::assemble::parse_artefact;
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};

use super::adl2_engine::on_engine_stack;
use super::page_bounds;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::service::list::Page;
use crate::storage::archetype_repo::{self, StoredArchetype};
use crate::storage::{adl2_repo, template_repo};

/// The template ids that use each archetype, keyed by the archetype id in
/// lower case (BASE `master05-identification_package.adoc` §Composite
/// Identifiers and Case).
pub(crate) type TemplateUses = BTreeMap<String, BTreeSet<String>>;

/// The memo of [`TemplateUses`] in one generation of definition copies.
pub(crate) type TemplateUsesCache = moka::future::Cache<(), Arc<TemplateUses>>;

/// One stored archetype as the summary lists answer it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchetypeSummary {
    /// The archetype id as stored, case preserved.
    pub archetype_id: String,
    /// The text of the concept code in the original language, `None` when the
    /// terminology defines no such term.
    pub concept: Option<String>,
    /// `RESOURCE_DESCRIPTION.lifecycle_state`, `None` when the archetype has
    /// no description.
    pub lifecycle_state: Option<String>,
    /// When the store took the source.
    pub created_timestamp: jiff::Timestamp,
    /// The ids of the stored templates that use the archetype, ascending.
    pub templates: Vec<String>,
}

impl FerroEhrService {
    /// The stored ADL 1.4 archetypes with their facts, paged in SQL.
    ///
    /// # Errors
    ///
    /// - A stored source or template that no longer reads (`500`).
    /// - A database failure (`500`).
    pub async fn archetype_summaries_adl14(
        &self,
        page: Page,
    ) -> Result<Vec<ArchetypeSummary>, ServiceError> {
        let (offset, limit) = page_bounds(page);
        let rows = archetype_repo::archetypes(&self.pool, offset, limit).await?;
        self.summaries(rows, Dialect::Adl14).await
    }

    /// The stored ADL 2 archetypes with their facts, paged in SQL.
    ///
    /// # Errors
    ///
    /// As [`Self::archetype_summaries_adl14`].
    pub async fn archetype_summaries_adl2(
        &self,
        page: Page,
    ) -> Result<Vec<ArchetypeSummary>, ServiceError> {
        let (offset, limit) = page_bounds(page);
        let rows = adl2_repo::archetypes(&self.pool, offset, limit).await?;
        self.summaries(rows, Dialect::Adl2).await
    }

    /// Read the facts of each stored archetype in `rows`, written in `dialect`.
    async fn summaries(
        &self,
        rows: Vec<StoredArchetype>,
        dialect: Dialect,
    ) -> Result<Vec<ArchetypeSummary>, ServiceError> {
        let uses = self.template_uses().await?;
        let read = on_engine_stack(move || {
            rows.into_iter()
                .map(|row| {
                    let archetype = parse_artefact(&row.adl, dialect).map_err(|errs| {
                        ServiceError::exception(format!(
                            "stored archetype {} no longer parses ({} errors)",
                            row.id,
                            errs.len()
                        ))
                    })?;
                    let (concept, lifecycle_state) = facts(&archetype);
                    Ok((row, concept, lifecycle_state))
                })
                .collect::<Result<Vec<_>, ServiceError>>()
        })
        .await??;
        Ok(read
            .into_iter()
            .map(|(row, concept, lifecycle_state)| ArchetypeSummary {
                templates: users(&uses, &row.id),
                archetype_id: row.id,
                concept,
                lifecycle_state,
                created_timestamp: row.created_at,
            })
            .collect())
    }

    /// The templates that use each archetype, memoised in the current
    /// generation of definition copies.
    async fn template_uses(&self) -> Result<Arc<TemplateUses>, ServiceError> {
        let generation = self.definitions.current();
        generation
            .uses
            .try_get_with((), self.load_template_uses())
            .await
            .map_err(|error| {
                ServiceError::internal("the templates that use each archetype were not read", error)
            })
    }

    /// Read the Web Template of every stored template and index the archetype
    /// ids it names.
    async fn load_template_uses(&self) -> Result<Arc<TemplateUses>, ServiceError> {
        let mut ids: Vec<String> = template_repo::list_templates(&self.pool)
            .await?
            .into_iter()
            .map(|row| row.template_id)
            .collect();
        ids.extend(
            adl2_repo::templates(&self.pool, 0, None)
                .await?
                .into_iter()
                .map(|(hrid, _)| hrid),
        );
        let mut uses = TemplateUses::new();
        for id in ids {
            let web = self.web_template(&id).await?;
            for archetype in named_archetypes(&web) {
                uses.entry(archetype.to_lowercase())
                    .or_default()
                    .insert(id.clone());
            }
        }
        Ok(Arc::new(uses))
    }
}

/// The concept text and the lifecycle state of `archetype`.
fn facts(archetype: &Archetype) -> (Option<String>, Option<String>) {
    let Archetype::AuthoredArchetype(authored) = archetype else {
        return (None, None);
    };
    let AuthoredArchetype::AuthoredArchetype(data) = authored.as_ref() else {
        return (None, None);
    };
    let concept = data
        .terminology
        .term_definition(
            &data.original_language.code_string,
            archetype.concept_code(),
        )
        .map(|term| term.text.clone());
    let lifecycle_state = data
        .description
        .as_ref()
        .map(|description| description.lifecycle_state.clone());
    (concept, lifecycle_state)
}

/// Every archetype id `web` names: the node id of each archetype root and,
/// for an ADL 2 template, each archetype reference it inlined.
fn named_archetypes(web: &WebTemplate) -> BTreeSet<&str> {
    let mut named = BTreeSet::new();
    let mut nodes: Vec<&WebTemplateNode> = vec![&web.tree];
    while let Some(node) = nodes.pop() {
        // An archetype id carries a `-` (`openEHR-EHR-...`); a node code
        // (`at0001`, `id5`) never does.
        if let Some(id) = node.node_id.as_deref().filter(|id| id.contains('-')) {
            named.insert(id);
        }
        nodes.extend(&node.children);
    }
    for (reference, interface) in web.archetype_refs.iter().flatten() {
        named.insert(reference);
        named.insert(interface);
    }
    named
}

/// The templates in `uses` that name `archetype_id` or its interface id
/// (`...v1` of `...v1.0.0`, AOM2 `master07.05` §Archetype Identification).
fn users(uses: &TemplateUses, archetype_id: &str) -> Vec<String> {
    let full = archetype_id.to_lowercase();
    let mut found: BTreeSet<&String> = uses.get(&full).into_iter().flatten().collect();
    if let Some(interface) = interface_id(&full)
        && interface != full
    {
        found.extend(uses.get(interface).into_iter().flatten());
    }
    found.into_iter().cloned().collect()
}

/// The interface id of `archetype_id`: everything up to its major version.
fn interface_id(archetype_id: &str) -> Option<&str> {
    let version = archetype_id.rfind(".v")?;
    let major = archetype_id.get(version + 2..)?;
    let digits = major.chars().take_while(char::is_ascii_digit).count();
    (digits > 0).then(|| archetype_id.get(..version + 2 + digits))?
}

#[cfg(test)]
mod tests {
    use super::{TemplateUses, interface_id, users};

    /// A full ADL 2 id is cut at its major version, and an ADL 1.4 id is its
    /// own interface id.
    #[test]
    fn the_interface_id_ends_at_the_major_version() {
        assert_eq!(
            interface_id("openehr-ehr-observation.bp.v1.0.2"),
            Some("openehr-ehr-observation.bp.v1")
        );
        assert_eq!(
            interface_id("openehr-ehr-observation.bp.v12"),
            Some("openehr-ehr-observation.bp.v12")
        );
        assert_eq!(interface_id("openehr-ehr-observation.bp"), None);
    }

    /// An archetype is found under its full id and its interface id, in any
    /// case, and an archetype no template names has no users.
    #[test]
    fn users_are_found_by_full_and_interface_id() {
        let mut uses = TemplateUses::new();
        uses.entry("openehr-ehr-observation.bp.v1".to_owned())
            .or_default()
            .insert("vitals.v0".to_owned());
        uses.entry("openehr-ehr-observation.bp.v1.0.0".to_owned())
            .or_default()
            .insert("check.v1".to_owned());
        assert_eq!(
            users(&uses, "openEHR-EHR-OBSERVATION.bp.v1.0.0"),
            ["check.v1", "vitals.v0"]
        );
        assert_eq!(users(&uses, "openEHR-EHR-OBSERVATION.bp.v1"), ["vitals.v0"]);
        assert_eq!(
            users(&uses, "openEHR-EHR-OBSERVATION.pulse.v1"),
            Vec::<String>::new()
        );
    }
}
