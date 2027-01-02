// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The scope of each container of an EHR Extract import: what it does to the
//! EHR needs what the route that does the same alone needs, and one container
//! without it refuses the whole import, as a member of a CONTRIBUTION refuses
//! its set.
//!
//! An object the store does not hold is created, which the route's own
//! requirement covers. A version added to one it holds is an update, and a
//! deleted version a deletion. SMART on openEHR `master08-scopes.adoc` §Resource
//! Scopes names no extract: our own design.

use std::collections::HashMap;

use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::ehr::scope::{Doing, ScopeJudge, refused, refused_parties};
use crate::service::message::import_erased::Brought;
use crate::storage::version_repo::meta::{Which, object_owners, template_id_of};
use crate::versioning::Kind;
use crate::versioning::import::{ImportContainer, ImportVersion};
use crate::versioning::lifecycle::state;
use crate::versioning::stated::stated_template;

/// Refuses an import of `parties` when `scope` does not reach the demographic
/// store, whether the store holds them already or not.
///
/// # Errors
/// [`ServiceError::ScopeRefused`] saying that the extract carries parties.
pub(super) fn check_parties(
    parties: &[ImportContainer],
    scope: &dyn ScopeJudge,
) -> Result<(), ServiceError> {
    if parties.is_empty() || scope.covers_parties() {
        Ok(())
    } else {
        Err(refused_parties())
    }
}

/// Refuses an import of `containers` into the EHR `ehr_id` when `scope` does not
/// cover what one of them does to it.
///
/// `tx` holds the EHR row lock every import takes, so no other import lands one
/// of the objects between this read and the write; a commit gives a new object an
/// id of its own. An object another EHR holds is judged as one whose template
/// nobody knows, and so is one that was erased here, so that a refusal does not tell
/// the two apart. The `EHR_STATUS` and the `EHR_ACCESS` are always changed: an EHR
/// has them from its creation on (RM ehr master04 §EHR Creation).
///
/// # Errors
/// [`ServiceError::ScopeRefused`] for a container `scope` does not cover, and a
/// failed read of what the store holds.
pub(super) async fn check_containers(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    (containers, brought): (&[ImportContainer], &Brought),
    scope: &dyn ScopeJudge,
) -> Result<(), ServiceError> {
    if scope.covers(Doing::Updating, None) && scope.covers(Doing::Deleting, None) {
        return Ok(());
    }
    let ids: Vec<VoId> = containers.iter().map(|container| container.vo_id).collect();
    let held: HashMap<VoId, Option<EhrId>> = object_owners(tx, &ids).await?.into_iter().collect();
    for container in containers {
        let owner = held.get(&container.vo_id);
        let singleton = container.kind.mandatory_attribute().is_some();
        if owner.is_none() && !singleton && !brought.is_elsewhere(container.vo_id) {
            continue;
        }
        let known = container.kind == Kind::Composition && owner == Some(&Some(ehr_id));
        for version in &container.versions {
            let doing = doing(version);
            if scope.covers(doing, None) {
                continue;
            }
            if !known || !covers_version(tx, (container, version), doing, scope).await? {
                return Err(refused());
            }
        }
    }
    Ok(())
}

/// What landing `version` on an object the EHR holds does to it.
fn doing(version: &ImportVersion) -> Doing {
    if version.lifecycle_state == state::DELETED {
        Doing::Deleting
    } else {
        Doing::Updating
    }
}

/// Whether `scope` covers `doing` on the template of the version `version`
/// follows and, for an update, on the one it states.
///
/// # Errors
/// A failed read of the template of a stored version.
async fn covers_version(
    tx: &mut PgConnection,
    (container, version): (&ImportContainer, &ImportVersion),
    doing: Doing,
    scope: &dyn ScopeJudge,
) -> Result<bool, ServiceError> {
    let written = stated_template(&version.data);
    if doing == Doing::Updating && !written.is_some_and(|name| scope.covers(doing, Some(name))) {
        return Ok(false);
    }
    if let Some(followed) = followed_beside(container, version) {
        let template = stated_template(&followed.data);
        return Ok(template.is_some_and(|name| scope.covers(doing, Some(name))));
    }
    let (trunk, branch, number) = version.tree.columns();
    let which = match (branch, number) {
        (0, _) => Which::TrunkTip,
        (_, 1) => Which::At((trunk, 0, 0), None),
        _ => Which::At(
            (trunk, branch, number - 1),
            Some(&version.creating_system_id),
        ),
    };
    let template = template_id_of(tx, container.vo_id, which).await?.flatten();
    Ok(template.is_some_and(|name| scope.covers(doing, Some(&name))))
}

/// The version of the same extract that `version` follows: the one before it on
/// its own line, or the trunk version its branch starts from (RM common master06
/// §The 'Virtual Version Tree'). `None` when the store holds the one it follows.
fn followed_beside<'a>(
    container: &'a ImportContainer,
    version: &ImportVersion,
) -> Option<&'a ImportVersion> {
    let (trunk, branch, number) = version.tree.columns();
    let line = version.lineage();
    let before = container
        .versions
        .iter()
        .filter(|other| other.lineage() == line)
        .filter(|other| other.tree.columns() < (trunk, branch, number))
        .max_by_key(|other| other.tree.columns());
    if before.is_some() || branch == 0 {
        return before;
    }
    container
        .versions
        .iter()
        .filter(|_| number == 1)
        .find(|other| other.tree.columns() == (trunk, 0, 0))
}
