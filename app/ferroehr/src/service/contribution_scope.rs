// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The SMART scope of each member of a CONTRIBUTION: a member needs what the
//! route that makes its change alone needs, on the object and the template it
//! is of, and one member without it refuses the whole set.
//!
//! SMART on openEHR `master08-scopes.adoc` §Resource Scopes names no
//! CONTRIBUTION: our own design. RM common `master06-change_control_package.adoc`
//! §Contributions has a set commit whole or not at all.

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::ehr::scope::{Doing, ScopeJudge, refused};
use crate::storage::version_repo::gate::Gate;
use crate::storage::version_repo::meta::{Which, template_id_of};
use crate::versioning::Kind;
use crate::versioning::change::Change;
use crate::versioning::change::precondition::Expected;
use crate::versioning::contribution::{Action, PlannedVersion};

/// Refuses the set `plan` when `scope` does not cover what one of its members
/// does to the object it addresses, as `gate` found it in the EHR `ehr_id`.
///
/// An object this EHR does not hold is judged as one whose template nobody
/// knows, so the refusal is the same whether it exists or not.
///
/// # Errors
/// [`ServiceError::ScopeRefused`] for a member `scope` does not cover, and a
/// failed read of the template of a version that is not the latest.
pub(super) async fn check_addressed(
    cx: &FerroEhrService,
    (ehr_id, gate): (EhrId, &Gate),
    plan: &[PlannedVersion],
    scope: &dyn ScopeJudge,
) -> Result<(), ServiceError> {
    for member in plan {
        let doing = doing(member);
        if scope.covers(doing, None) {
            continue;
        }
        // A creation addresses no object: what it writes is judged by `check_written`.
        let Some((vo_id, named)) = &member.target else {
            if doing == Doing::Creating {
                continue;
            }
            return Err(refused());
        };
        let template = Box::pin(addressed_template(cx, (ehr_id, gate), (*vo_id, named))).await?;
        if !template.is_some_and(|template| scope.covers(doing, Some(&template))) {
            return Err(refused());
        }
    }
    Ok(())
}

/// Refuses `change` when `scope` does not cover the content it writes: a
/// COMPOSITION by the template it names, every other object as data of the EHR
/// that has none.
///
/// # Errors
/// [`ServiceError::ScopeRefused`] when `scope` does not cover it.
pub(super) fn check_written(change: &Change, scope: &dyn ScopeJudge) -> Result<(), ServiceError> {
    let (doing, kind, template) = match change {
        Change::Create {
            kind, template_id, ..
        } => (Doing::Creating, *kind, template_id.as_deref()),
        Change::Modify {
            kind, template_id, ..
        } => (Doing::Updating, *kind, template_id.as_deref()),
        Change::Delete { .. } => return Ok(()),
    };
    let template = template.filter(|_| kind == Kind::Composition);
    if scope.covers(doing, None) || scope.covers(doing, template) {
        Ok(())
    } else {
        Err(refused())
    }
}

/// What `member` does, as the route that makes its change alone does it.
fn doing(member: &PlannedVersion) -> Doing {
    let settings = |rm_type: &str| rm_type == Kind::EhrAccess.as_str();
    match member.action {
        // NOTE: our own design, every EHR has settings from its creation on, so each write of
        // them is an update.
        Action::Create if member.data.as_ref().is_some_and(|d| settings(&d.rm_type)) => {
            Doing::Updating
        }
        Action::Create => Doing::Creating,
        Action::Modify | Action::Attest => Doing::Updating,
        Action::Delete => Doing::Deleting,
    }
}

/// The template of the version `named` of the COMPOSITION `vo_id`, by all three
/// parts of its identifier; `None` when the EHR holds no such COMPOSITION or no
/// template of it is known.
///
/// The gate read holds that of the latest version; another version, and one
/// that states none, is read as the COMPOSITION update reads it.
async fn addressed_template(
    cx: &FerroEhrService,
    (ehr_id, gate): (EhrId, &Gate),
    (vo_id, named): (VoId, &Expected),
) -> Result<Option<String>, ServiceError> {
    let Some(found) = gate.targets.iter().find(|found| found.vo_id == vo_id) else {
        return Ok(None);
    };
    let Some(tip) = found
        .placement
        .tip
        .as_ref()
        .filter(|tip| tip.ehr_id == Some(ehr_id) && tip.kind == Kind::Composition.as_str())
    else {
        return Ok(None);
    };
    let latest = (tip.trunk_version, tip.branch_number, tip.branch_version);
    if latest == named.tree.columns()
        && named.is_of(&tip.creating_system_id)
        && let Some(template) = found.content.as_ref().and_then(|c| c.template_id.clone())
    {
        return Ok(Some(template));
    }
    let which = Which::At(named.tree.columns(), named.creating_system());
    Ok(template_id_of(&mut *acquire(&cx.pool).await?, vo_id, which)
        .await?
        .flatten())
}
