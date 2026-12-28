// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The RM rules a commit judges against what the repository already holds:
//! the `VERSIONED_COMPOSITION` cross-version invariants.

use crate::versioning::body::Body;
use sqlx::PgConnection;

use crate::error::{ServiceError, Violation};
use crate::ids::VoId;
use crate::validation::category::code;

/// `VERSIONED_COMPOSITION` cross-version invariants, enforced against the
/// FIRST stored version's root (RM ehr `versioned_composition.adoc`):
///
/// - `Archetype_node_id_valid`: every version's `data.archetype_node_id`
///   equals the first version's — a versioned composition cannot switch
///   archetype;
/// - `Persistent_validity`: every version's `is_persistent` equals the first
///   version's — the persistence category (`431|persistent|`) is fixed for
///   the container's life.
///
/// The caller has judged the version the update names to be the latest of an
/// object of its own EHR, so a refusal shows nothing of another's.
///
/// NOTE: RM ehr `versioned_composition.adoc` fixes `archetype_node_id` and `is_persistent` alone,
/// so an update may name another template, a later version of its own among them.
///
/// # Errors
/// [`ServiceError::Unprocessable`] naming the violated invariant (→ 422);
/// [`ServiceError::Database`] if the first-version root read fails.
pub(crate) async fn check_versioned_composition_invariants(
    tx: &mut PgConnection,
    vo_id: VoId,
    body: &Body,
) -> Result<(), ServiceError> {
    // NOTE: no openEHR spec governs the `spec_profile` gate — our own
    // design/extension: this write-path read compares two root fields and
    // serves nothing, so it stays ungated.
    let first_root = crate::storage::node_repo::first_version_root(tx, vo_id).await?;
    check_versioned_composition_first_root(first_root, body)
}

/// The pure half of [`check_versioned_composition_invariants`]: compare the
/// incoming root against the first stored version's `(archetype_node_id,
/// category code)` pair, already read — the direct update path threads it off
/// its merged pre-read instead of paying a second statement.
///
/// # Errors
/// [`ServiceError::Unprocessable`] naming the violated invariant (→ 422).
pub(crate) fn check_versioned_composition_first_root(
    first_root: Option<(Option<String>, Option<String>)>,
    body: &Body,
) -> Result<(), ServiceError> {
    let Some((first_ani, first_category)) = first_root else {
        // No stored content version (e.g. every prior version deleted) — no
        // first-version root to compare against.
        return Ok(());
    };
    let incoming_ani = body.archetype_node_id();
    if let (Some(stored), Some(incoming)) = (first_ani.as_deref(), incoming_ani)
        && stored != incoming
    {
        return Err(ServiceError::content_invalid(
            Violation::new(format!(
                "{incoming:?} differs from the versioned object's first version {stored:?}"
            ))
            .with_path("COMPOSITION.archetype_node_id")
            .with_invariant("VERSIONED_COMPOSITION.Archetype_node_id_valid"),
        ));
    }
    let incoming_category = body.category_code();
    if let (Some(stored), Some(incoming)) = (first_category.as_deref(), incoming_category)
        && (stored == code::PERSISTENT) != (incoming == code::PERSISTENT)
    {
        return Err(ServiceError::content_invalid(
            Violation::new(format!(
                "{incoming} changes the persistence of the versioned object \
                 (first version: {stored}) — is_persistent is fixed across versions"
            ))
            .with_path("COMPOSITION.category")
            .with_invariant("VERSIONED_COMPOSITION.Persistent_validity"),
        ));
    }
    Ok(())
}

/// The `value` of an `OBJECT_ID` of any of its kinds.
pub(crate) fn object_id_value(id: &openehr_base::prelude::ObjectId) -> &str {
    use openehr_base::prelude::ObjectId;
    match id {
        ObjectId::ArchetypeId(id) => &id.value,
        ObjectId::GenericId(id) => &id.value,
        ObjectId::HierObjectId(id) => id.value(),
        ObjectId::ObjectVersionId(id) => id.value(),
        ObjectId::TemplateId(id) => &id.value,
        ObjectId::TerminologyId(id) => &id.value,
    }
}
