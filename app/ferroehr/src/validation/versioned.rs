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
/// first stored version that states the value (RM ehr
/// `versioned_composition.adoc`):
///
/// - `Archetype_node_id_valid`: every version's `data.archetype_node_id`
///   equals the first stated — a versioned composition cannot switch
///   archetype;
/// - `Persistent_validity`: every version's `is_persistent` equals the
///   first stated — the persistence category (`431|persistent|`) is fixed for
///   the container's life.
///
/// Both hold `for_all v in all_versions`, and a draft may lack either value (RM
/// common master06 §Incomplete Content), so a later version that states it binds
/// the ones after it.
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
    let first_root = crate::storage::node_repo::first_version_root(&mut *tx, vo_id).await?;
    check_versioned_composition_first_root((tx, vo_id), first_root, body).await
}

/// [`check_versioned_composition_invariants`] on the first stored version's
/// `(archetype_node_id, category code)` pair, already read: the direct update
/// path takes it off its merged pre-read, and only a first version that lacks a
/// value costs a second statement.
///
/// # Errors
/// As [`check_versioned_composition_invariants`].
pub(crate) async fn check_versioned_composition_first_root(
    (conn, vo_id): (&mut PgConnection, VoId),
    first_root: Option<(Option<String>, Option<String>)>,
    body: &Body,
) -> Result<(), ServiceError> {
    let Some(first) = first_root else {
        // No stored content version (e.g. every prior version deleted) — no
        // first-version root to compare against.
        return Ok(());
    };
    let (first_ani, first_category) = if first.0.is_some() && first.1.is_some() {
        first
    } else {
        crate::storage::node_repo::first_stated_root(conn, vo_id).await?
    };
    let incoming_ani = body.archetype_node_id();
    if let (Some(stored), Some(incoming)) = (first_ani.as_deref(), incoming_ani)
        && stored != incoming
    {
        return Err(ServiceError::content_invalid(
            Violation::new(format!(
                "{incoming:?} differs from the versioned object's {stored:?}"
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
                 ({stored}) — is_persistent is fixed across versions"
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
