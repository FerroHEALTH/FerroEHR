// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A scope of the session as the page says it in words.
//!
//! The reading is `ferrohealth-smart`'s, the grammar of SMART on openEHR the
//! CDR enforces with (ITS-REST 1.1.0 `docs/smart_app_launch/master08-scopes.adoc`,
//! Resource Scopes), so the page never explains a scope another way than the
//! CDR reads it.

use ferrohealth_smart::openehr::smart_scopes::{
    Compartment, LaunchContext, Permissions, ResourceSelector, SmartScope,
};
use serde::Serialize;

/// Whose data a scope is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Whose {
    /// The patient of the launch.
    Patient,
    /// Everyone the user may read.
    User,
    /// A system without a user.
    System,
}

/// What a resource scope reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Family {
    /// Operational templates.
    Template,
    /// Compositions of a template.
    Composition,
    /// Stored and ad hoc AQL queries.
    Aql,
}

/// What a scope lets its holder ask the CDR to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Act {
    /// `c`.
    Create,
    /// `r`.
    Read,
    /// `u`.
    Update,
    /// `d`.
    Delete,
    /// `s`.
    Search,
}

/// How the grammar reads a scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Reading {
    /// The CDR may be asked for these resources.
    Resource {
        /// Whose data.
        whose: Whose,
        /// Which resources.
        family: Family,
        /// The template ids or query names, as the scope writes them.
        pattern: String,
        /// Whether that is every one of them.
        every: bool,
        /// What may be asked, in the order `cruds`.
        acts: Vec<Act>,
    },
    /// The app was started from a record system.
    Launch,
    /// The sign-in was asked to choose a patient.
    LaunchPatient,
    /// The sign-in was asked to choose an episode of care.
    LaunchEpisode,
    /// Who the user is (`openid`, `profile` and `fhirUser`).
    Identity,
    /// The session may be renewed (`offline_access` and `online_access`).
    Renewal,
    /// A scope the CDR gives no meaning.
    Unknown,
}

/// One scope of the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Scope {
    /// The scope as the token carries it.
    pub scope: String,
    /// What it means.
    pub reading: Reading,
}

impl From<&str> for Scope {
    fn from(scope: &str) -> Self {
        Self {
            scope: scope.to_owned(),
            reading: reading(scope),
        }
    }
}

/// The reading of `scope`.
fn reading(scope: &str) -> Reading {
    match SmartScope::parse(scope) {
        SmartScope::Launch => Reading::Launch,
        SmartScope::LaunchContext(LaunchContext::Patient) => Reading::LaunchPatient,
        SmartScope::LaunchContext(LaunchContext::Episode) => Reading::LaunchEpisode,
        SmartScope::Identity(name) if name.ends_with("_access") => Reading::Renewal,
        SmartScope::Identity(_) => Reading::Identity,
        SmartScope::Resource(resource) => {
            let family = match resource.resource {
                ResourceSelector::Template(_) => Family::Template,
                ResourceSelector::Composition(_) => Family::Composition,
                ResourceSelector::Aql(_) => Family::Aql,
                ResourceSelector::Extension(..) => return Reading::Unknown,
            };
            let pattern = resource.resource.pattern().as_str().to_owned();
            Reading::Resource {
                whose: match resource.compartment {
                    Compartment::Patient => Whose::Patient,
                    Compartment::User => Whose::User,
                    Compartment::System => Whose::System,
                },
                family,
                every: matches!(pattern.as_str(), "*" | "**"),
                pattern,
                acts: acts(resource.permissions),
            }
        }
        SmartScope::LaunchContext(LaunchContext::Other(_)) | SmartScope::Other(_) => {
            Reading::Unknown
        }
    }
}

/// The acts `permitted` names.
fn acts(permitted: Permissions) -> Vec<Act> {
    [
        (permitted.create, Act::Create),
        (permitted.read, Act::Read),
        (permitted.update, Act::Update),
        (permitted.delete, Act::Delete),
        (permitted.search, Act::Search),
    ]
    .into_iter()
    .filter_map(|(permitted, act)| permitted.then_some(act))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::{Act, Family, Reading, Scope, Whose};

    #[test]
    fn a_resource_scope_is_read_in_its_parts() {
        assert_eq!(
            Scope::from("patient/composition-*.rs").reading,
            Reading::Resource {
                whose: Whose::Patient,
                family: Family::Composition,
                pattern: String::from("*"),
                every: true,
                acts: vec![Act::Read, Act::Search],
            }
        );
        assert_eq!(
            Scope::from("system/aql-MyQuery.r").reading,
            Reading::Resource {
                whose: Whose::System,
                family: Family::Aql,
                pattern: String::from("MyQuery"),
                every: false,
                acts: vec![Act::Read],
            }
        );
    }

    #[test]
    fn a_scope_that_is_no_resource_says_what_it_is_for() {
        for (scope, reading) in [
            ("openid", Reading::Identity),
            ("fhirUser", Reading::Identity),
            ("offline_access", Reading::Renewal),
            ("launch", Reading::Launch),
            ("launch/patient", Reading::LaunchPatient),
            ("launch/episode", Reading::LaunchEpisode),
        ] {
            assert_eq!(Scope::from(scope).reading, reading, "{scope}");
        }
    }

    #[test]
    fn a_scope_the_cdr_gives_no_meaning_is_kept_and_said_to_be_so() {
        for scope in [
            "user/*.rs",
            "patient/composition-*.rx",
            "launch/encounter",
            "anything",
        ] {
            let read = Scope::from(scope);
            assert_eq!(read.reading, Reading::Unknown, "{scope}");
            assert_eq!(read.scope, scope);
        }
    }
}
