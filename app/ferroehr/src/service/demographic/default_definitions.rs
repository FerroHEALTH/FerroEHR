// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The default definitions seeded at boot.
//!
//! The binary carries a default definition of each policy archetype
//! ([`crate::party_binding::policy::DEFINITIONS`]), of the access policy
//! archetype ([`crate::access_policy::DEFINITIONS`]) and the default
//! demographic definitions the default party mapping names
//! ([`crate::party_binding::shipped::DEFINITIONS`]), and the default
//! `EHR_ACCESS` definition of the `access_directives` scheme
//! ([`crate::service::ehr::access_settings::DEFINITIONS`]), and the access
//! log details archetype ([`crate::access_log::definition::DEFINITIONS`]). Every boot stores each
//! one through the normal definition path when no definition of its id is
//! stored.
//!
//! A stored one stays as it is, with one exception: a text a former release
//! shipped under the same id, on record in `deploy/definitions/former.sha256`,
//! gives way to the one this release ships. A deployment's own text is never
//! touched. After that they are ordinary definitions, uploaded, versioned and replaced through the
//! definition API. No openEHR spec governs seeding definitions: our own design.

use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::service::definition::load::{Loaded, SourceFormat};

/// The texts former releases shipped under an id whose definition has changed
/// since, as `sha256sum` lines of the text and its file name.
///
/// A text is listed when everything valid under it is valid under the present
/// one (openEHR BASE `artefact_identification` master04 §Minor version changes), or
/// when the present one only refuses what no reader of the party looks at, such
/// as a second name of an access role (#8407). A party stored with that stays
/// readable and keeps what it grants; its next version is held to the present text.
const FORMER: &str = include_str!("../../../../../deploy/definitions/former.sha256");

/// What the seed did with one default definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seeded {
    /// No definition of the id was stored, so the default was.
    Stored(String),
    /// A definition of the id was stored already and is left as it is, the
    /// default's text or a deployment's own; the file name of the default.
    Kept(String),
    /// The text a former release shipped was stored and gave way to the
    /// default's; the file name of the default.
    Replaced(String),
}

/// The digests of the texts former releases shipped under the file name `file`.
fn former(file: &str) -> Vec<&'static str> {
    FORMER
        .lines()
        .filter_map(|line| line.split_once("  "))
        .filter(|(_, name)| *name == file)
        .map(|(digest, _)| digest)
        .collect()
}

impl FerroEhrService {
    /// Seeds the default definitions, the policy and access policy
    /// definitions first and the `EHR_ACCESS` definition last: stores
    /// each one whose id no stored definition holds, replaces a text a former
    /// release shipped, and keeps every other stored one as it is.
    ///
    /// # Errors
    /// Every refusal of the ADL 2 upload path but the stored-id conflict, and
    /// a database failure.
    pub async fn seed_default_definitions(&self) -> Result<Vec<Seeded>, ServiceError> {
        let definitions = crate::party_binding::policy::DEFINITIONS
            .iter()
            .chain(&crate::access_policy::DEFINITIONS)
            .chain(&crate::party_binding::shipped::DEFINITIONS)
            .chain(&crate::service::ehr::access_settings::DEFINITIONS)
            .chain(&crate::access_log::definition::DEFINITIONS);
        let mut seeded = Vec::new();
        for (file, text) in definitions {
            seeded.push(match self.definition_load(SourceFormat::Adl2, text).await {
                Ok(Loaded::Stored(id)) => Seeded::Stored(id),
                Ok(Loaded::Unchanged(_)) => Seeded::Kept((*file).to_owned()),
                Err(ServiceError::Conflict(_)) => self.replaced_or_kept(file, text).await?,
                Err(e) => return Err(e),
            });
        }
        Ok(seeded)
    }

    /// Replaces the stored text of the default definition `file` by `text` when a
    /// former release shipped it.
    async fn replaced_or_kept(&self, file: &str, text: &str) -> Result<Seeded, ServiceError> {
        let former = former(file);
        let id = file.strip_suffix(".adls").unwrap_or(file);
        if former.is_empty() || !self.adl2_replace_former(id, text, &former).await? {
            return Ok(Seeded::Kept(file.to_owned()));
        }
        tracing::info!(
            definition = id,
            "a former release shipped the stored definition: it is replaced by the one this \
             release ships"
        );
        Ok(Seeded::Replaced(file.to_owned()))
    }
}
