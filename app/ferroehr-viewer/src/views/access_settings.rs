// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access page props: the directives of its `EHR_ACCESS`, each
//! with its kind, effect, the data it covers, the callers it names, its
//! period and whether an emergency overrides it.
//!
//! `EHR_ACCESS.settings` carries the draft access control package's
//! `ACCESS_DIRECTIVE_SETTINGS` (the `access_directives` scheme). Settings of
//! another scheme are named by their scheme and not read.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use openehr_base::serde_support::OpenSubtype;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::object_ref::ObjectRef;
use openehr_its::rest::generated::definition::TemplateMetadata;
use openehr_rm::draft::access_control::access_control::access_actor_scope::AccessActorScope;
use openehr_rm::draft::access_control::access_control::access_data_scope::AccessDataScope;
use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;
use openehr_rm::draft::access_control::access_control::access_directive_settings::AccessDirectiveSettings;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::ehr::ehr_access::EhrAccess;
use serde::Serialize;

use crate::cdr::composition::VersionUid;
use crate::cdr::parties::{id_text, object_id};

/// The scheme name of the access directive settings
/// (`EHR_ACCESS.scheme()`).
pub const ACCESS_DIRECTIVES: &str = "ACCESS_DIRECTIVE_SETTINGS";

/// One attribute of a scope and the values it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Facet {
    /// The attribute, by its model name (`templates`, `care_roles`, ...).
    pub kind: &'static str,
    /// Its values in words: a term's text, an identifier, a name. A party the
    /// user may not read has none, and `unnamed` counts the documents they
    /// may not read. `recorded` holds two instants, the start and the end, each
    /// empty where it is open.
    pub values: Vec<String>,
}

/// Whom a directive leaves out, and of what.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Exception {
    /// The data left out; empty leaves out all the directive covers.
    pub covers: Vec<Vec<Facet>>,
    /// The callers left out; empty leaves out everyone.
    pub names: Vec<Vec<Facet>>,
    /// The purposes of use left out, by their text.
    pub purposes: Vec<String>,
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
    /// Whom it leaves out.
    pub except: Vec<Exception>,
    /// The operations it applies to, by their code; empty applies to every one.
    pub operations: Vec<String>,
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

/// The names of what settings name, by versioned object.
type Names = BTreeMap<String, String>;

/// The versioned object `reference` names.
fn object(reference: &ObjectRef) -> &str {
    match reference {
        ObjectRef::ObjectRef(reference) => versioned(&reference.id),
        ObjectRef::AccessGroupRef(reference) => versioned(&reference.id),
        ObjectRef::PartyRef(reference) => versioned(&reference.id),
        ObjectRef::LocatableRef(reference) => object_id(reference.id.value()),
    }
}

/// The versioned object `id` is of.
fn versioned(id: &ObjectId) -> &str {
    object_id(id_text(id))
}

/// The documents `objects` name: a facet of the names, and one with the
/// count of those without one.
fn documents(objects: &[ObjectRef], names: &Names) -> [Option<Facet>; 2] {
    let named: Vec<String> = objects
        .iter()
        .filter_map(|reference| names.get(object(reference)).cloned())
        .collect();
    let unnamed = objects.len().saturating_sub(named.len());
    [
        facet("objects", named),
        (unnamed > 0).then(|| Facet {
            kind: "unnamed",
            values: vec![unnamed.to_string()],
        }),
    ]
}

/// The start and the end of `interval`, each empty where it is open.
fn span(interval: &DvInterval<DvDateTime>) -> Vec<String> {
    let bound = |open: bool, at: Option<&DvDateTime>| {
        at.filter(|_| !open).map_or_default(|at| at.value.clone())
    };
    vec![
        bound(interval.lower_unbounded, interval.lower.as_ref()),
        bound(interval.upper_unbounded, interval.upper.as_ref()),
    ]
}

/// The facets of a data scope.
fn data(scope: &AccessDataScope, names: &Names) -> Vec<Facet> {
    let [named, unnamed] = documents(scope.objects.as_deref().unwrap_or_default(), names);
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
        named,
        unnamed,
        facet(
            "episodes",
            scope
                .episodes
                .as_ref()
                .map_or_default(|list| list.iter().map(|episode| episode.id.clone()).collect()),
        ),
        facet(
            "origins",
            scope
                .origins
                .as_ref()
                .map_or_default(|list| list.iter().cloned().collect()),
        ),
        facet("recorded", scope.recorded.as_ref().map_or_default(span)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The facets of an actor scope; a party without a name in `names` holds no
/// value.
fn actor(scope: &AccessActorScope, names: &Names) -> Vec<Facet> {
    let one = |term: Option<&DvCodedText>| term.map_or_default(|term| vec![term.value.clone()]);
    [
        scope.party.as_ref().map(|party| Facet {
            kind: "party",
            values: names
                .get(versioned(&party.id))
                .cloned()
                .into_iter()
                .collect(),
        }),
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

/// The data and actor scopes of `directive`, in facets.
fn scopes(directive: &AccessDirective, names: &Names) -> (Vec<Vec<Facet>>, Vec<Vec<Facet>>) {
    let covers = directive
        .data
        .as_ref()
        .map_or_default(|scopes| scopes.iter().map(|scope| data(scope, names)).collect());
    let callers = directive
        .applies_to
        .as_ref()
        .map_or_default(|scopes| scopes.iter().map(|scope| actor(scope, names)).collect());
    (covers, callers)
}

impl Directive {
    /// `directive` with what it names by `names`.
    fn of(directive: &AccessDirective, names: &Names) -> Self {
        let (covers, callers) = scopes(directive, names);
        let validity = directive.time_validity.as_ref();
        Self {
            name: crate::views::composition::text(&directive.name).to_owned(),
            kind: code(&directive.kind),
            effect: code(&directive.effect),
            covers,
            names: callers,
            except: directive.exceptions.as_ref().map_or_default(|exceptions| {
                exceptions
                    .iter()
                    .map(|exception| {
                        let (covers, callers) = scopes(exception, names);
                        Exception {
                            covers,
                            names: callers,
                            purposes: texts(exception.purposes.as_ref()),
                        }
                    })
                    .collect()
            }),
            operations: directive
                .operations
                .as_ref()
                .map_or_default(|list| list.iter().map(code).collect()),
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

/// What settings name, by versioned object.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamedObjects {
    /// The parties.
    pub parties: BTreeSet<String>,
    /// The documents.
    pub documents: BTreeSet<String>,
}

impl NamedObjects {
    /// Adds what `directive` and its exceptions name.
    fn add(&mut self, directive: &AccessDirective) {
        for scope in directive.applies_to.iter().flat_map(|scopes| scopes.iter()) {
            self.parties.extend(
                scope
                    .party
                    .iter()
                    .map(|party| versioned(&party.id).to_owned()),
            );
        }
        for scope in directive.data.iter().flat_map(|scopes| scopes.iter()) {
            self.documents.extend(
                scope
                    .objects
                    .iter()
                    .flat_map(|objects| objects.iter())
                    .map(|reference| object(reference).to_owned()),
            );
        }
        for exception in directive.exceptions.iter().flat_map(|list| list.iter()) {
            self.add(exception);
        }
    }
}

/// What the directives of `access` name; settings of another scheme name
/// nothing a page draws.
///
/// # Errors
/// Returns the decoding error when settings that name the access directive
/// scheme do not read as it.
pub fn named_objects(access: &EhrAccess) -> Result<NamedObjects, serde_json::Error> {
    let mut named = NamedObjects::default();
    let Some(settings) = access
        .settings
        .as_ref()
        .filter(|settings| settings.type_name() == ACCESS_DIRECTIVES)
    else {
        return Ok(named);
    };
    for directive in directive_settings(settings)?
        .directives
        .iter()
        .flat_map(|list| list.iter())
    {
        named.add(directive);
    }
    Ok(named)
}

/// A kind of document a directive can cover, a template the CDR stores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentKind {
    /// The template id.
    pub id: String,
    /// Its readable name, its concept.
    pub name: String,
    /// How many documents of the record it covers now, as far as the user
    /// may read them.
    pub held: u64,
}

/// A category of data or a sensitivity a directive can cover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DataChoice {
    /// Its code system and code, as the form posts it.
    pub id: String,
    /// Its code.
    pub code: String,
    /// What the access policy calls the data; a category has a code alone.
    pub name: Option<String>,
    /// Whether any template of the CDR belongs to it, as far as the CDR says.
    pub mapped: bool,
    /// How many documents of the record it covers now, as the CDR counts
    /// them for this user.
    pub held: u64,
}

/// What a directive can cover by the meaning of the data.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DataChoices {
    /// The categories of the CDR's map in force.
    pub categories: Vec<DataChoice>,
    /// The sensitivities the access policy classifies data by.
    pub sensitivities: Vec<DataChoice>,
}

impl DocumentKind {
    /// The kinds of `templates` with their count in `held`: the kinds the
    /// record holds first, each part by name.
    #[must_use]
    pub fn list(
        templates: impl Iterator<Item = TemplateMetadata>,
        held: &BTreeMap<String, u64>,
    ) -> Vec<Self> {
        let mut kinds: Vec<Self> = templates
            .map(|template| Self {
                held: held.get(&template.template_id).copied().unwrap_or(0),
                id: template.template_id,
                name: template.concept,
            })
            .collect();
        kinds.sort_by(|one, other| {
            (one.held == 0, one.name.to_lowercase(), &one.id).cmp(&(
                other.held == 0,
                other.name.to_lowercase(),
                &other.id,
            ))
        });
        kinds
    }
}

impl Settings {
    /// The settings of `access`, each party and document it names by
    /// `names`.
    ///
    /// # Errors
    /// Returns the decoding error when settings that name the access
    /// directive scheme do not read as it.
    pub fn of(
        access: &EhrAccess,
        names: &BTreeMap<String, String>,
    ) -> Result<Self, serde_json::Error> {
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
            directives: read.directives.as_ref().map_or_default(|list| {
                list.iter()
                    .map(|directive| Directive::of(directive, names))
                    .collect()
            }),
        })
    }
}
