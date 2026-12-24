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
use openehr_rm::draft::access_control::access_control::access_directive_settings::AccessDirectiveSettings;
use openehr_rm::draft::access_control::access_control::confidentiality_marking::ConfidentialityMarking;
use openehr_rm::v1_2::ehr::ehr_access::EhrAccess;
use serde::Serialize;

use crate::cdr::composition::VersionUid;
use crate::views::access_rules::{Directive, code, set};
use crate::views::composition::{party_name, text};

/// The scheme name of the access directive settings
/// (`EHR_ACCESS.scheme()`).
pub const ACCESS_DIRECTIVES: &str = "ACCESS_DIRECTIVE_SETTINGS";

/// The confidentiality the controller marked the record with.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Marking {
    /// The level's code: `N`, `R` or `V`.
    pub level: String,
    /// When it was set, an ISO 8601 date-time.
    pub at: String,
    /// Who set it, when the marking names them.
    pub by: Option<String>,
    /// Why.
    pub reason: Option<String>,
}

impl fmt::Debug for Marking {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Marking").finish_non_exhaustive()
    }
}

impl From<&ConfidentialityMarking> for Marking {
    fn from(marking: &ConfidentialityMarking) -> Self {
        let ConfidentialityMarking {
            confidentiality,
            set_by,
            set_at,
            reason,
        } = marking;
        Self {
            level: code(confidentiality),
            at: set_at.value.clone(),
            by: party_name(set_by),
            reason: reason.as_ref().map(|reason| text(reason).to_owned()),
        }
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
        /// The controller's marking of the record, `None` when it has none or
        /// the CDR withholds it from this reader.
        marking: Option<Marking>,
        /// The parties the controller keeps out, which the CDR answers to the
        /// controller alone.
        exclusions: Vec<Directive>,
        /// The members they hold that the page does not draw, by their
        /// model name.
        undrawn: Vec<&'static str>,
    },
    /// No settings, or settings of another scheme, named by it.
    Other {
        /// The scheme's class, `None` for an `EHR_ACCESS` with no settings.
        scheme: Option<String>,
    },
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
        let AccessDirectiveSettings {
            default_access,
            directives,
            gate_keepers,
            labels,
            marking,
            exclusions,
        } = directive_settings(settings)?;
        let version = access.uid.as_ref().map(|uid| uid.value().to_owned());
        let number = version
            .as_deref()
            .and_then(|uid| uid.parse::<VersionUid>().ok())
            .and_then(|uid| uid.number());
        Ok(Self::Directives {
            version,
            number,
            default_access: code(&default_access),
            directives: directives.iter().flatten().map(Directive::from).collect(),
            // NOTE: draft access control, Reading and Writing the Settings: the CDR answers these two to the readers who may see them and to no other, so the page draws what came.
            marking: marking.as_ref().map(Marking::from),
            exclusions: exclusions.iter().flatten().map(Directive::from).collect(),
            undrawn: set(&[
                ("gate_keepers", gate_keepers.is_some()),
                ("labels", labels.is_some()),
            ]),
        })
    }
}
