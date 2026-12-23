// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDR's access policy: `GET /access-policy` draws the one in force,
//! `GET /access-policy/versions` every committed version with what it
//! changed, and `GET /access-policy/versions/{number}` one of them.
//!
//! The CDR serves the history from its own extension, each version with its
//! commit audit, so one read answers each page. No openEHR specification
//! governs the pages: our own design.

use axum::extract::Path;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use openehr_rm::draft::access_control::access_control::access_policy::AccessPolicy;
use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;

use crate::cdr::{Cdr, CdrError, FailureKind};
use crate::views::access_policy::{Policy, PolicyVersion, versions};
use crate::views::part::Part;
use crate::views::user::Signed;

/// Every version of the policy, newest first.
pub(super) type History = Vec<OriginalVersion<AccessPolicy>>;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/access-policy", index);
    route.get("/access-policy/versions", history);
    route.get("/access-policy/versions/{number}", version);
}

/// `history`, unless the CDR refuses the user the policy.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the policy.
pub(super) fn admitted(
    history: Result<History, CdrError>,
) -> laravel::Result<Result<History, CdrError>> {
    // NOTE: the policy is the CDR's admin role's; a refusal of it is the no-access page.
    if history
        .as_ref()
        .is_err_and(|error| error.failure().kind == FailureKind::Forbidden)
    {
        laravel::abort!(403);
    }
    Ok(history)
}

/// `GET /access-policy`: the policy in force.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the policy.
pub async fn index(cdr: Inject<Cdr>, Signed(credential): Signed) -> laravel::Result<Page> {
    let history = admitted(cdr.access_policy_history(&credential).await)?;
    Ok(inertia::render(
        "Access/Policy",
        props! {
            policy => Part::of("access policy", history, |history| {
                history.first().and_then(Policy::of)
            }),
        },
    ))
}

/// `GET /access-policy/versions`: every version, newest first, each with what
/// it changed of the one before.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the policy.
pub async fn history(cdr: Inject<Cdr>, Signed(credential): Signed) -> laravel::Result<Page> {
    let history = admitted(cdr.access_policy_history(&credential).await)?;
    Ok(inertia::render(
        "Access/PolicyVersions",
        props! {
            versions => Part::of("access policy history", history, |history| versions(&history)),
        },
    ))
}

/// `GET /access-policy/versions/{number}`: the version `number` as it was
/// committed.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the policy, and
/// a `404` when the CDR holds no version `number`.
pub async fn version(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(number): Path<u32>,
) -> laravel::Result<Page> {
    let history = admitted(cdr.access_policy_history(&credential).await)?;
    if history
        .as_ref()
        .is_ok_and(|history| PolicyVersion::numbered(history, number).is_none())
    {
        laravel::abort!(404);
    }
    Ok(inertia::render(
        "Access/PolicyVersion",
        props! {
            number => number,
            version => Part::of("access policy version", history, |history| {
                PolicyVersion::numbered(&history, number)
            }),
        },
    ))
}
