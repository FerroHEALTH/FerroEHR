// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access page props: the directives of its `EHR_ACCESS`, each
//! with its kind, effect, the data it covers, the callers it names, its
//! period and whether an emergency overrides it.
//!
//! `EHR_ACCESS.settings` carries the draft access control package's
//! `ACCESS_DIRECTIVE_SETTINGS` (the `access_directives` scheme). Settings of
//! another scheme are named by their scheme and not read.

use openehr_base::serde_support::OpenSubtype;
use openehr_rm::draft::access_control::access_control::access_directive_settings::AccessDirectiveSettings;
use openehr_rm::v1_2::ehr::ehr_access::EhrAccess;
use serde::Serialize;

use crate::cdr::composition::VersionUid;
use crate::views::access_rules::{Directive, code, set};

/// The scheme name of the access directive settings
/// (`EHR_ACCESS.scheme()`).
pub const ACCESS_DIRECTIVES: &str = "ACCESS_DIRECTIVE_SETTINGS";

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
            // NOTE: draft access control, Reading and Writing the Settings: who reads these two depends on the reader, whom the page does not know, so it says nothing of them.
            marking: _,
            exclusions: _,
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
            undrawn: set(&[
                ("gate_keepers", gate_keepers.is_some()),
                ("labels", labels.is_some()),
            ]),
        })
    }
}
