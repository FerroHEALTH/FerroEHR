// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access page props: the directives of its `EHR_ACCESS`, each
//! with its kind, effect, the data it covers, the callers it names, its
//! period and whether an emergency overrides it.
//!
//! `EHR_ACCESS.settings` carries the draft access control package's
//! `ACCESS_DIRECTIVE_SETTINGS` (the `access_directives` scheme). Settings of
//! another scheme are named by their scheme and not read.

use std::fmt;

use openehr_base::serde_support::OpenSubtype;
use openehr_rm::draft::access_control::access_control::access_actor_scope::AccessActorScope;
use openehr_rm::draft::access_control::access_control::access_data_scope::AccessDataScope;
use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;
use openehr_rm::draft::access_control::access_control::access_directive_settings::AccessDirectiveSettings;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::ehr::ehr_access::EhrAccess;
use serde::Serialize;

use crate::cdr::composition::VersionUid;

/// The scheme name of the access directive settings
/// (`EHR_ACCESS.scheme()`).
pub const ACCESS_DIRECTIVES: &str = "ACCESS_DIRECTIVE_SETTINGS";

/// One attribute of a scope and the values it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Facet {
    /// The attribute, by its model name (`templates`, `care_roles`, ...).
    pub kind: &'static str,
    /// Its values in words: a term's text, an identifier, a count.
    pub values: Vec<String>,
}

/// One directive as the page draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Directive {
    /// The directive's name.
    pub name: String,
    /// `kind`, its code in the `access directive kind` group.
    pub kind: String,
    /// `effect`, `permit` or `deny`.
    pub effect: String,
    /// The data it covers, one list of facets per data scope; empty covers
    /// the whole record.
    pub covers: Vec<Vec<Facet>>,
    /// The callers it names, one list of facets per actor scope; empty
    /// names every caller the kind binds.
    pub names: Vec<Vec<Facet>>,
    /// The purposes of use it applies to, by their text.
    pub purposes: Vec<String>,
    /// The start of its period, an ISO 8601 date-time.
    pub from: Option<String>,
    /// The end of its period, `None` while it is open.
    pub until: Option<String>,
    /// `emergency_override`.
    pub emergency: bool,
}

impl fmt::Debug for Directive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Directive")
            .field("kind", &self.kind)
            .field("effect", &self.effect)
            .finish_non_exhaustive()
    }
}

/// The record's access settings as the page draws them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
pub enum Settings {
    /// The access directive scheme.
    Directives {
        /// The version id, which a commit names as the one it follows.
        version: Option<String>,
        /// The version's trunk number.
        number: Option<u32>,
        /// `default_access`: `open`, `restricted` or `consent_required`.
        default_access: String,
        /// The directives, in their order.
        directives: Vec<Directive>,
    },
    /// No settings, or settings of another scheme, named by it.
    Other {
        /// The scheme's class, `None` for an `EHR_ACCESS` with no settings.
        scheme: Option<String>,
    },
}

/// The code of a coded text.
fn code(text: &DvCodedText) -> String {
    text.defining_code.code_string.clone()
}

/// A facet of `kind` with `values`, `None` when there are none.
fn facet(kind: &'static str, values: Vec<String>) -> Option<Facet> {
    (!values.is_empty()).then_some(Facet { kind, values })
}

/// The texts of a list of coded texts.
fn texts(list: Option<&openehr_base::containers::NonEmptyVec<DvCodedText>>) -> Vec<String> {
    list.map_or_default(|list| list.iter().map(|term| term.value.clone()).collect())
}

/// The facets of a data scope.
fn data(scope: &AccessDataScope) -> Vec<Facet> {
    let objects = scope.objects.as_ref().map_or(0, |objects| objects.len());
    [
        facet(
            "templates",
            scope
                .templates
                .as_ref()
                .map_or_default(|list| list.iter().cloned().collect()),
        ),
        facet(
            "archetypes",
            scope
                .archetypes
                .as_ref()
                .map_or_default(|list| list.iter().map(|id| id.value.clone()).collect()),
        ),
        facet("categories", texts(scope.categories.as_ref())),
        facet("sensitivities", texts(scope.sensitivities.as_ref())),
        facet("confidentialities", texts(scope.confidentialities.as_ref())),
        facet(
            "objects",
            if objects == 0 {
                Vec::new()
            } else {
                vec![objects.to_string()]
            },
        ),
        facet(
            "episodes",
            scope
                .episodes
                .as_ref()
                .map_or_default(|list| list.iter().map(|episode| episode.id.clone()).collect()),
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The facets of an actor scope; a named party is counted, never named here.
fn actor(scope: &AccessActorScope) -> Vec<Facet> {
    let one = |term: Option<&DvCodedText>| term.map_or_default(|term| vec![term.value.clone()]);
    [
        facet(
            "party",
            scope
                .party
                .as_ref()
                .map_or_default(|party| vec![party.r#type.clone()]),
        ),
        facet("role", one(scope.role.as_ref())),
        facet("relationship", one(scope.relationship.as_ref())),
        facet("care_roles", texts(scope.care_roles.as_ref())),
        facet("care_path", one(scope.care_path.as_ref())),
        facet("organisation_type", one(scope.organisation_type.as_ref())),
        facet("caller_kind", one(scope.caller_kind.as_ref())),
    ]
    .into_iter()
    .flatten()
    .collect()
}

impl From<&AccessDirective> for Directive {
    fn from(directive: &AccessDirective) -> Self {
        let validity = directive.time_validity.as_ref();
        Self {
            name: crate::views::composition::text(&directive.name).to_owned(),
            kind: code(&directive.kind),
            effect: code(&directive.effect),
            covers: directive
                .data
                .as_ref()
                .map_or_default(|scopes| scopes.iter().map(data).collect()),
            names: directive
                .applies_to
                .as_ref()
                .map_or_default(|scopes| scopes.iter().map(actor).collect()),
            purposes: texts(directive.purposes.as_ref()),
            from: validity
                .and_then(|validity| validity.lower.as_ref())
                .map(|at| at.value.clone()),
            until: validity
                .filter(|validity| !validity.upper_unbounded)
                .and_then(|validity| validity.upper.as_ref())
                .map(|at| at.value.clone()),
            emergency: directive.emergency_override,
        }
    }
}

/// The access directive settings `settings` carries, read as their class.
///
/// # Errors
/// Returns the decoding error when `settings` do not read as
/// `ACCESS_DIRECTIVE_SETTINGS`.
pub fn directive_settings(
    settings: &OpenSubtype,
) -> Result<AccessDirectiveSettings, serde_json::Error> {
    serde_json::from_value(serde_json::to_value(settings)?)
}

impl Settings {
    /// The settings of `access`.
    ///
    /// # Errors
    /// Returns the decoding error when settings that name the access
    /// directive scheme do not read as it.
    pub fn of(access: &EhrAccess) -> Result<Self, serde_json::Error> {
        let Some(settings) = access.settings.as_ref() else {
            return Ok(Self::Other { scheme: None });
        };
        if settings.type_name() != ACCESS_DIRECTIVES {
            return Ok(Self::Other {
                scheme: Some(settings.type_name().to_owned()),
            });
        }
        let read = directive_settings(settings)?;
        let version = access.uid.as_ref().map(|uid| uid.value().to_owned());
        let number = version
            .as_deref()
            .and_then(|uid| uid.parse::<VersionUid>().ok())
            .and_then(|uid| uid.number());
        Ok(Self::Directives {
            version,
            number,
            default_access: code(&read.default_access),
            directives: read
                .directives
                .as_ref()
                .map_or_default(|list| list.iter().map(Directive::from).collect()),
        })
    }
}
