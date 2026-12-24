// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the data scopes of an access directive cover: the category map in
//! force beside the templates this store holds, and how many compositions of
//! one record a scope covers now (#8158).
//!
//! A directive may name a category of data, which the evaluator reads through
//! the deployment's category map. A category the map puts none of the
//! deployment's templates in hides nothing, and the person who asked for the
//! restriction (Regulation (EU) 2025/327, EHDS, Art. 8) has to be told.
//!
//! The count runs the evaluator's own predicate ([`Scopes::data`]) over the
//! record's compositions, so it is what a restriction with that scope refuses.
//! It is told to a reader of the record's settings alone, and leaves out what
//! that reader is not told of otherwise: a composition the EHDS Art. 3(3)
//! delay withholds from the person, and, for a gate-keeper, one a rule outside
//! the settings refuses them. No openEHR spec governs this: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 10): EHR_ACCESS.settings is the RM-mandated \
              open slot (RM ehr access_control_settings.adoc — abstract, implementation-dependent \
              by specification)"
)]

use std::collections::BTreeMap;
use std::sync::Arc;

use ehds_logging::category::Category;
use openehr_base::containers::NonEmptyVec;
use openehr_base::prelude::TerminologyId;
use openehr_base::serde_support::OpenSubtype;
use openehr_rm::draft::access_control::access_control::access_data_scope::AccessDataScope;
use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;
use openehr_rm::draft::access_control::access_control::access_directive_settings::AccessDirectiveSettings;
use openehr_rm::draft::access_control::terminology::{
    Refusal, TERMINOLOGY_ID_CONSENT_PROVISION_TYPE,
};
use openehr_rm::prelude::{CodePhrase, DvCodedText, DvText, DvTextData};
use serde_json::Value;

use crate::access_eval::procedure::Outcome;
use crate::access_eval::scope::{CategoryIndex, Object, Polarity, Pred, Scopes};
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::party_binding::policy_mark::TERMINOLOGY;
use crate::service::FerroEhrService;
use crate::service::ehr::access_settings::{EhrAccessSettings, check_written_settings};
use crate::service::ehr::access_view::SettingsView;
use crate::service::ehr::object::EhrObject;
use crate::storage::access_facts::{self, HeadFacts};
use crate::system_log::categories::MapSource;

/// One category of the map in force, with what holds its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryEntry {
    /// The code system of the category.
    pub system: String,
    /// The code of the category.
    pub code: String,
    /// The templates the map puts in the category, case-folded.
    pub templates: Vec<String>,
    /// The root archetypes the map puts in the category, case-folded, read for
    /// a composition whose template the map does not name.
    pub archetypes: Vec<String>,
    /// The templates of this store whose compositions are of the category, by
    /// their own entry or by their root archetype's.
    pub stored_templates: Vec<String>,
}

/// The category map in force, beside the templates this store holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoriesView {
    /// The version of the `audit-categories` register; `0` is the default.
    pub version: i64,
    /// Whether the entries are the deployment's own (`declared`), the ones
    /// `FerroEHR` ships (`shipped`), or none apply (`none`).
    pub source: MapSource,
    /// Every priority category and every national one the deployment declares,
    /// one that holds nothing included.
    pub categories: Vec<CategoryEntry>,
    /// The templates of this store the map names neither by their id nor by
    /// their root archetype: a directive on a category covers none of their
    /// compositions.
    pub unmapped_templates: Vec<String>,
}

/// How many compositions of one record some data scopes cover.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Coverage {
    /// The compositions of the record the counts are out of.
    pub compositions: u64,
    /// The compositions each scope covers alone, in the order asked.
    pub each: Vec<u64>,
    /// The compositions the scopes cover together, as one directive's `data`:
    /// every one when no scope is asked.
    pub together: u64,
}

/// The `ACCESS_DATA_SCOPE`s `scopes` states, held to every rule of a settings
/// write.
///
/// They are read as the `data` of a restriction, so what this accepts the
/// write accepts, and a refusal names the scope as the write would.
///
/// # Errors
/// The `400` or `422` of [`check_written_settings`].
pub fn read_scopes(scopes: &[Value]) -> Result<Vec<AccessDataScope>, ServiceError> {
    if scopes.is_empty() {
        return Ok(Vec::new());
    }
    let mut settings = openehr_its::json::to_canonical_value(&restriction());
    settings
        .pointer_mut("/directives/0")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| ServiceError::exception("the built settings hold no directive"))?
        .insert("data".to_owned(), Value::from(scopes));
    check_written_settings(&settings)?;
    let read: AccessDirectiveSettings = serde_json::from_value(settings)
        .map_err(|error| ServiceError::bad_request("the data scopes do not read", error))?;
    Ok(read
        .directives
        .as_deref()
        .unwrap_or_default()
        .iter()
        .flat_map(|directive| directive.data.as_deref().unwrap_or_default())
        .cloned()
        .collect())
}

/// Settings of one restriction that names no data yet.
fn restriction() -> AccessDirectiveSettings {
    AccessDirectiveSettings {
        marking: None,
        exclusions: None,
        default_access: coded(TERMINOLOGY, "open"),
        gate_keepers: None,
        directives: Some(NonEmptyVec::of(AccessDirective {
            name: DvText::DvText(DvTextData {
                value: "coverage".to_owned(),
                hyperlink: None,
                formatting: None,
                mappings: None,
                language: None,
                encoding: None,
            }),
            archetype_node_id: "at0001".to_owned(),
            uid: None,
            links: None,
            archetype_details: None,
            feeder_audit: None,
            kind: coded(TERMINOLOGY, "restriction"),
            effect: coded(TERMINOLOGY_ID_CONSENT_PROVISION_TYPE, "deny"),
            applies_to: None,
            operations: None,
            purposes: None,
            data: None,
            time_validity: None,
            emergency_override: false,
            exceptions: None,
            instructed_by: None,
            instructed: None,
            legal_grounds: None,
            evidence: None,
            identifiers: None,
            details: None,
        })),
        labels: None,
    }
}

/// The coded text of `code` in `terminology`.
fn coded(terminology: &str, code: &str) -> DvCodedText {
    DvCodedText {
        value: code.to_owned(),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
        defining_code: CodePhrase {
            terminology_id: TerminologyId {
                value: terminology.to_owned(),
            },
            code_string: code.to_owned(),
            preferred_term: None,
        },
    }
}

/// A template of this store, as a composition of it is judged.
struct StoredTemplate {
    id: String,
    root_archetype: Option<String>,
}

impl FerroEhrService {
    /// The category map in force, with the templates of this store each
    /// category covers and those no entry names.
    ///
    /// # Errors
    /// [`ServiceError`] when the stored templates cannot be read.
    pub async fn categories_in_force(&self) -> Result<CategoriesView, ServiceError> {
        let stored: Vec<StoredTemplate> = crate::storage::template_repo::list_templates(&self.pool)
            .await?
            .into_iter()
            .map(|row| StoredTemplate {
                id: row.template_id,
                root_archetype: row.root_archetype,
            })
            .collect();
        let in_force = self.policy_registers().categories();
        let index = CategoryIndex::new(Arc::clone(&in_force));
        let mut entries: BTreeMap<(String, String), CategoryEntry> = BTreeMap::new();
        let declared = Category::PRIORITY
            .into_iter()
            .chain(in_force.classifier.map().categories());
        for category in declared {
            let held = index.held_by(&category);
            let stored_templates = stored
                .iter()
                .filter(|template| held.holds(&template.composition()))
                .map(|template| template.id.clone())
                .collect();
            entries.insert(
                (category.system().to_owned(), category.code().to_owned()),
                CategoryEntry {
                    system: category.system().to_owned(),
                    code: category.code().to_owned(),
                    templates: held.templates,
                    archetypes: held.archetypes,
                    stored_templates,
                },
            );
        }
        let map = in_force.classifier.map();
        let unmapped_templates = stored
            .iter()
            .filter(|template| {
                map.template(&template.id).is_none()
                    && template
                        .root_archetype
                        .as_deref()
                        .is_none_or(|root| map.archetype(root).is_none())
            })
            .map(|template| template.id.clone())
            .collect();
        Ok(CategoriesView {
            version: in_force.version,
            source: in_force.map.source(),
            categories: entries.into_values().collect(),
            unmapped_templates,
        })
    }

    /// How many compositions of `ehr_id` each of `scopes` covers now, and all
    /// of them together, for a reader of the record's settings.
    ///
    /// # Errors
    /// The `404` of the settings for a caller who may not read them and for an
    /// EHR that has none, and [`ServiceError`] when the store cannot be read.
    pub async fn access_coverage(
        &self,
        ehr_id: EhrId,
        scopes: &[AccessDataScope],
    ) -> Result<Coverage, ServiceError> {
        let view = self.ehr_access_reader(ehr_id).await?;
        let settings = self.current_ehr_access_settings(ehr_id).await?;
        let read = self.scopes_of((*settings).as_ref());
        let held = self.countable(ehr_id, view).await?;
        let count = |pred: &Pred| counted(held.iter().filter(|facts| pred.holds(&facts.item())));
        Ok(Coverage {
            compositions: counted(held.iter()),
            each: scopes
                .iter()
                .map(|scope| count(&read.data(std::slice::from_ref(scope), Polarity::Deny, None)))
                .collect(),
            together: count(&read.data(scopes, Polarity::Deny, None)),
        })
    }

    /// The positions of the directives of `settings`, about to be written to
    /// `ehr_id`, that name a category and cover no composition now.
    ///
    /// Nothing for a caller who does not read the settings in
    /// force, whom the write refuses.
    ///
    /// # Errors
    /// [`ServiceError`] when the store cannot be read.
    pub async fn directives_covering_nothing(
        &self,
        ehr_id: EhrId,
        settings: &OpenSubtype,
    ) -> Result<Vec<usize>, ServiceError> {
        // NOTE: our own design, settings that do not read cover nothing here; the write refuses them.
        let Ok(settings) = serde_json::to_value(settings)
            .and_then(serde_json::from_value::<AccessDirectiveSettings>)
        else {
            return Ok(Vec::new());
        };
        let by_category: Vec<(usize, &[AccessDataScope])> = settings
            .directives
            .as_deref()
            .unwrap_or_default()
            .iter()
            .enumerate()
            .filter_map(|(at, directive)| Some((at, directive.data.as_deref()?)))
            .filter(|(_, data)| data.iter().any(|scope| scope.categories.is_some()))
            .collect();
        if by_category.is_empty() {
            return Ok(Vec::new());
        }
        let view = Box::pin(self.ehr_access_view(ehr_id)).await?;
        if !view.reads() {
            return Ok(Vec::new());
        }
        let written = EhrAccessSettings::Directives(Box::new(settings.clone()));
        let read = self.scopes_of(Some(&written));
        let held = self.countable(ehr_id, view).await?;
        Ok(by_category
            .into_iter()
            .filter(|(_, data)| {
                let pred = read.data(data, Polarity::Deny, None);
                !held.iter().any(|facts| pred.holds(&facts.item()))
            })
            .map(|(at, _)| at)
            .collect())
    }

    /// The data facts directives on an EHR with `settings` are read against,
    /// as the evaluator reads them for that EHR.
    fn scopes_of(&self, settings: Option<&EhrAccessSettings>) -> Scopes {
        let policy = self.access_policy().in_force();
        Scopes::of_settings(
            CategoryIndex::new(self.policy_registers().categories()),
            settings,
            policy
                .policy
                .as_deref()
                .and_then(|policy| policy.classifications.as_deref())
                .unwrap_or_default(),
        )
    }

    /// The compositions of `ehr_id` a reader of its settings as `view` is told
    /// a count of.
    async fn countable(
        &self,
        ehr_id: EhrId,
        view: SettingsView,
    ) -> Result<Vec<HeadFacts>, ServiceError> {
        // NOTE: EHDS Art. 3(3), data a professional has not released read as absent to the person,
        // so no count tells them that some wait.
        let delayed = crate::system_log::access_context::access_delay_enforced_on(ehr_id);
        let mut conn = crate::db::acquire::acquire(&self.pool).await?;
        let mut held = access_facts::compositions_of(&mut conn, ehr_id, delayed).await?;
        drop(conn);
        if view.redacts()
            && let Some(access) = crate::access_eval::condition::current()
        {
            let verdict = self.ehr_verdict(&access, ehr_id).await?;
            held.retain(|facts| told_of(verdict.outcome(&facts.item())));
        }
        Ok(held)
    }

    /// How the caller reads the settings of `ehr_id`, which has some.
    ///
    /// # Errors
    /// The `404` of the settings read for a caller who may not read them, and
    /// for an EHR that has none.
    async fn ehr_access_reader(&self, ehr_id: EhrId) -> Result<SettingsView, ServiceError> {
        let view = self.object_view(ehr_id, EhrObject::Access).await?;
        self.object_vo(ehr_id, EhrObject::Access).await?;
        Ok(view)
    }
}

impl StoredTemplate {
    /// A composition of this template, as the category map reads it.
    fn composition(&self) -> Object<'_> {
        Object {
            vo_id: uuid::Uuid::nil(),
            template: Some(&self.id),
            archetype: self.root_archetype.as_deref(),
            origins: None,
            recorded: None,
            episodes: None,
        }
    }
}

/// Whether a gate-keeper is told of a composition the evaluator answers them
/// with `outcome`.
///
/// They are told of one they may read and of one a directive of the settings
/// they read keeps from them. A refusal that rests on anything else, such as the
/// controller's marking, which they are not shown, leaves it out.
const fn told_of(outcome: Outcome) -> bool {
    // NOTE: our own design (#8158), the first rule that refuses decides, so a composition both a
    // directive and the marking keep from the gate-keeper counts, as they read that directive.
    match outcome {
        Outcome::Admit => true,
        Outcome::Absent(code) | Outcome::Refused(code) => matches!(
            code,
            Refusal::Restricted
                | Refusal::OptOut
                | Refusal::ConsentDenied
                | Refusal::ConsentRequired
        ),
    }
}

/// How many `items` there are.
fn counted<T>(items: impl Iterator<Item = T>) -> u64 {
    u64::try_from(items.count()).unwrap_or(u64::MAX)
}
