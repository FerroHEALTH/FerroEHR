// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The standalone relationships a party read shows in `PARTY.relationships`
//! (#7190).
//!
//! RM demographic `master02-demographic_package.adoc` §Party Relationships
//! stores a relationship in the data of its source party, and
//! `PARTY_RELATIONSHIP.Source_valid` asks that the source's `relationships`
//! hold it. FerroEHR stores a relationship coded in the draft access
//! terminology in a version container of its own, so a read of its source
//! shows it there, read from the same store (draft access control package,
//! The Relationship Store, conformance point AC-8). A care relationship is
//! shown only to a caller that may read it on the care relationship
//! resources (`care_visible`), and is logged per subject as they log it;
//! every other relationship is shown under the need of its own resource and
//! logged by its container. No openEHR spec governs this: our own design over
//! the draft package.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the relationship bodies a party read shows are \
              the canonical fragments the version store holds"
)]

use std::collections::BTreeSet;

use openehr_rm::draft::access_control::terminology::{CareRelationship, Term};
use openehr_rm::prelude::ItemTag;
use serde_json::Value;
use uuid::Uuid;

use crate::error::ServiceError;
use crate::ids::VoId;
use crate::party_binding::policy_mark::carries;
use crate::service::FerroEhrService;
use crate::service::demographic::care_relationship::Revealed;
use crate::service::demographic::care_visible::{Records, care_of_body, reveal};
use crate::storage::party_source::SourceRelationship;

/// A party's `ITEM_TAG`s: its container's, and the served version's when a
/// read names one.
pub(super) type PartyTags = (Vec<ItemTag>, Option<Vec<ItemTag>>);

/// What a party read shows of the standalone relationships whose source it
/// is, and what it logs for them.
#[derive(Debug, Clone, Default)]
pub struct SourceRelationships {
    /// The relationship bodies the read shows, ordered by container.
    pub bodies: Vec<Value>,
    /// The containers of the shown relationships that are no care
    /// relationship, each an access record of its own.
    pub containers: Vec<String>,
    /// The subjects the shown care relationships reveal.
    pub revealed: Revealed,
}

impl SourceRelationships {
    /// Whether the read shows no relationship.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }
}

impl FerroEhrService {
    /// The standalone relationships whose source is the party `vo_id` that
    /// the running request may read: as they stand now when `at` is `None`,
    /// else as they stood at `at`.
    ///
    /// A policy party is shown to an administrator only, as its own read
    /// is (`party_binding::protect::check_read`), and a care
    /// relationship only when the request may read it on its own resource.
    ///
    /// # Errors
    /// `503` when a store cannot be read, the fail-closed fault of EHR
    /// settings that do not read, and the internal fault of a stored body
    /// that is no JSON.
    pub async fn party_source_relationships(
        &self,
        vo_id: VoId,
        at: Option<jiff::Timestamp>,
    ) -> Result<SourceRelationships, ServiceError> {
        let rows = {
            let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
            crate::storage::party_source::relationships_of(
                &mut conn,
                vo_id,
                at,
                self.policy_parties_shown(),
            )
            .await?
        };
        self.shown_relationships(rows).await
    }

    /// The tags of the party `vo_id` and of its version `version`, and the
    /// standalone relationships whose source it is that the running request
    /// may read, as [`Self::party_source_relationships`] reads them at `at`,
    /// read in one statement (#7190).
    ///
    /// # Errors
    /// As [`Self::party_source_relationships`], and the fault of a stored tag
    /// that does not construct.
    pub(super) async fn party_read_beside(
        &self,
        (vo_id, version): (VoId, Option<&str>),
        at: Option<jiff::Timestamp>,
    ) -> Result<(PartyTags, SourceRelationships), ServiceError> {
        let beside = {
            let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
            crate::storage::party_source::read_beside(
                &mut conn,
                (vo_id, version),
                at,
                self.policy_parties_shown(),
            )
            .await?
        };
        let tags = self.party_tag_rows(
            (beside.container_tags, beside.version_tags),
            version.is_some(),
        )?;
        Ok((tags, self.shown_relationships(beside.relationships).await?))
    }

    /// Whether a party read shows the relationships of policy parties: to an
    /// administrator only, as its own read is
    /// (`party_binding::protect::check_read`).
    fn policy_parties_shown(&self) -> bool {
        !self.binding.names_policy() || crate::party_binding::protect::administrator(&self.binding)
    }

    /// What a party read shows of `rows`, the stored relationships whose
    /// source it is: each care relationship the running request may read on
    /// its own resource, and every other one.
    ///
    /// # Errors
    /// As [`Self::party_source_relationships`].
    async fn shown_relationships(
        &self,
        rows: Vec<SourceRelationship>,
    ) -> Result<SourceRelationships, ServiceError> {
        let care = CareRelationship::UnderCareOf;
        let mut held = Vec::with_capacity(rows.len());
        let mut listed = Vec::new();
        for row in rows {
            let body: Value = serde_json::from_str(&row.body).map_err(|error| {
                ServiceError::exception(format!(
                    "the stored relationship {}: {error}",
                    row.container
                ))
            })?;
            let is_care = carries(&body, care.terminology(), care.code());
            if is_care {
                match care_of_body(row.container, &body) {
                    Ok(one) => listed.push(one),
                    // NOTE: a care relationship whose subject or provider does not read is
                    // never shown, as its own resource answers it `404`.
                    Err(ServiceError::NotFound(_)) => continue,
                    Err(other) => return Err(other),
                }
            }
            held.push((row.container, is_care, body));
        }
        let (visible, records) = if listed.is_empty() {
            (Vec::new(), Records::default())
        } else {
            self.care_visible(listed).await?
        };
        let shown: BTreeSet<Uuid> = visible.iter().map(|one| one.holder).collect();
        let mut out = SourceRelationships {
            revealed: reveal(&visible, &records),
            ..SourceRelationships::default()
        };
        for (container, is_care, body) in held {
            if is_care {
                if shown.contains(&container.0) {
                    out.bodies.push(body);
                }
                continue;
            }
            out.containers.push(container.to_string());
            out.bodies.push(body);
        }
        Ok(out)
    }
}
