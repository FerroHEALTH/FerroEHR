// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The repair of a stored ADL2 artefact whose row says something else than its
//! source.
//!
//! The upload derives an artefact's identifier and its specialisation parent
//! from the source and stores both beside it. Where one of them is damaged, a
//! query on an archetype the artefact may specialise is refused, and an artefact
//! in use cannot be deleted and uploaded again. The source is what its
//! dependants and the committed data rest on, so the repair changes nothing of
//! it and derives the two again (#8229). No openEHR spec governs it: our own
//! design.

use openehr_adl::meta::summarize;

use crate::error::refusal::Missing;
use crate::error::{ServiceError, Violation};
use crate::service::FerroEhrService;
use crate::storage::adl2_repo::{self, is_template_kind};
use crate::storage::template_repo;

use super::adl2_engine::on_engine_stack;
use super::adl2_resolution::parse_stored;

impl FerroEhrService {
    /// Derives the identifier and the parent of the ADL2 artefact stored under
    /// `an_id` from its source again, and returns the identifier.
    ///
    /// # Errors
    ///
    /// - No artefact is stored under `an_id` → [`Missing::Artefact`].
    /// - The row says what the source says, or another artefact is stored under
    ///   the identifier of the source → `Conflict`.
    /// - The source does not parse, so there is nothing to derive from →
    ///   `Unprocessable`.
    /// - A database failure.
    pub async fn repair_artefact(&self, an_id: &str) -> Result<String, ServiceError> {
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await?;
        adl2_repo::write_lock(&mut tx).await?;
        let Some((stored, parent)) = adl2_repo::held(&mut tx, an_id).await? else {
            return Err(ServiceError::not_found(
                Missing::Artefact,
                format!("ADL2 artefact {an_id}"),
            ));
        };
        let source = stored.adl;
        let derived = on_engine_stack(move || parse_stored(&source).map(|a| summarize(&a)))
            .await?
            .ok_or_else(|| {
                ServiceError::content_invalid(Violation::new(format!(
                    "the stored source of '{}' does not read either, so its identifier and its \
                     parent cannot be derived from it: restore it from a backup",
                    stored.hrid
                )))
            })?;
        if derived.archetype_id == stored.hrid && derived.parent_archetype_id == parent {
            return Err(ServiceError::conflict(format!(
                "'{}' is stored as its source says, so there is nothing to repair",
                stored.hrid
            )));
        }
        let renamed = !derived.archetype_id.eq_ignore_ascii_case(&stored.hrid);
        if renamed
            && adl2_repo::find(&mut tx, &derived.archetype_id)
                .await?
                .is_some()
        {
            return Err(ServiceError::conflict(format!(
                "the source stored under '{}' is that of '{}', which is stored too",
                stored.hrid, derived.archetype_id
            )));
        }
        adl2_repo::correct(
            &mut tx,
            &stored.hrid,
            &derived.archetype_id,
            derived.parent_archetype_id.as_deref(),
        )
        .await?;
        let is_template = is_template_kind(&stored.kind);
        if is_template {
            template_repo::register_template_ref(&mut tx, &derived.archetype_id).await?;
        }
        let revision = template_repo::definition_revision(&mut tx).await?;
        self.commit_definition(tx).await?;
        if is_template {
            self.registered_templates.changed();
        }
        self.definitions.confirm(revision);
        Ok(derived.archetype_id)
    }
}
