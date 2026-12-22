// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access policy's registers, its grants and one role.
//!
//! `GET /access-policy/registers` lists the registers the policy reads
//! parties from, `GET /access-policy/grants` the roles and system agents
//! that hold grants, and `GET /access-policy/grants/{uid}` one role.
//!
//! A path holds no id but the role's, which the CDR minted. Every read is
//! the user's own request to the CDR, so the CDR's policy-party rule decides
//! what the user sees and its access log records it. A read the CDR refuses
//! the user shows the no-access page; any other failure is drawn with its
//! status.

use std::collections::{BTreeMap, BTreeSet};

use axum::extract::Path;
use futures::future::join_all;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use uuid::Uuid;

use crate::cdr::grants::{
    ACTS_FOR, AGENTS, MOST, MOST_NAMED, ROLES, RoleGrant, acts_for_of, agents_of, roles_of,
};
use crate::cdr::party;
use crate::cdr::query::Scope;
use crate::cdr::registers::Register;
use crate::cdr::{Cdr, CdrError, Failure, FailureKind};
use crate::views::access::{AgentRow, History, Listing, RegisterRow, RoleDetail, RoleRow};
use crate::views::part::Part;
use crate::views::user::Signed;

/// Whether the CDR refused the user `error`.
fn forbidden(error: &CdrError) -> bool {
    error.failure().kind == FailureKind::Forbidden
}

/// The names `read` answered, or none and how the read failed: a party
/// goes unnamed and the page says why.
fn named(
    read: Result<BTreeMap<String, String>, CdrError>,
) -> (BTreeMap<String, String>, Option<Failure>) {
    match Part::of("party names", read, std::convert::identity) {
        Part::Read { value } => (value, None),
        Part::Failed { failure } => (BTreeMap::new(), Some(failure)),
    }
}

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/access-policy/registers", registers);
    route.get("/access-policy/grants", grants);
    route.get("/access-policy/grants/{uid}", role);
}

/// `GET /access-policy/registers`: each register with how many entries it
/// holds and when it last changed.
///
/// # Errors
/// Fails with a `403` when the CDR refuses the user every register.
pub async fn registers(cdr: Inject<Cdr>, Signed(credential): Signed) -> laravel::Result<Page> {
    let reads = join_all(
        Register::ALL
            .into_iter()
            .map(|register| cdr.register(&credential, register)),
    )
    .await;
    if reads.iter().all(|read| read.as_ref().is_err_and(forbidden)) {
        laravel::abort!(403);
    }
    let rows: Vec<RegisterRow> = Register::ALL
        .into_iter()
        .zip(reads)
        .map(|(register, read)| RegisterRow {
            register,
            held: Part::of("a register", read, std::convert::identity),
        })
        .collect();
    Ok(inertia::render(
        "Access/Registers",
        props! { registers => rows },
    ))
}

/// `GET /access-policy/grants`: the roles that hold a grant, with who
/// performs each, and the system agents with the providers they act for.
///
/// # Errors
/// Fails with a `403` when the CDR refuses the user the roles.
pub async fn grants(cdr: Inject<Cdr>, Signed(credential): Signed) -> laravel::Result<Page> {
    let none = BTreeMap::<&str, String>::new();
    let (roles, agents, links) = tokio::join!(
        cdr.query(&credential, Scope::Population, ROLES, &none),
        cdr.query(&credential, Scope::Population, AGENTS, &none),
        cdr.query(&credential, Scope::Population, ACTS_FOR, &none),
    );
    if roles.as_ref().is_err_and(forbidden) {
        laravel::abort!(403);
    }
    let roles = roles.and_then(|set| Ok((roles_of(&set)?, set.rows.len() >= MOST)));
    let agents = agents.and_then(|set| {
        let links = acts_for_of(&links?)?;
        Ok((agents_of(&set)?, links, set.rows.len() >= MOST))
    });
    let performers: Vec<String> = roles
        .iter()
        .flat_map(|(roles, _)| roles.iter().map(|role| role.performer.id.clone()))
        .collect();
    let providers: Vec<String> = agents
        .iter()
        .flat_map(|(_, links, _)| links.values().flatten().cloned())
        .collect();
    let ids: Vec<String> = performers
        .iter()
        .chain(&providers)
        .cloned()
        .collect::<BTreeSet<String>>()
        .into_iter()
        .take(MOST_NAMED)
        .collect();
    let reads = ids
        .chunks(party::MOST_NAMED)
        .map(|chunk| chunk.iter().cloned().collect::<BTreeSet<String>>())
        .collect::<Vec<_>>();
    let names = join_all(
        reads
            .iter()
            .map(|chunk| cdr.party_names(&credential, chunk)),
    )
    .await
    .into_iter()
    .try_fold(BTreeMap::new(), |mut all, read| {
        all.extend(read?);
        Ok::<_, CdrError>(all)
    });
    let (known, unnamed) = named(names);
    let now = jiff::Timestamp::now();
    let roles = Part::of("grant roles", roles, |(roles, capped)| Listing {
        rows: roles
            .iter()
            .map(|role| RoleRow::of(role, &known, now))
            .collect(),
        capped,
    });
    let agents = Part::of("system agents", agents, |(agents, links, capped)| Listing {
        rows: agents
            .iter()
            .map(|agent| AgentRow::of(agent, &links, &known))
            .collect(),
        capped,
    });
    Ok(inertia::render(
        "Access/Grants",
        props! { roles => roles, agents => agents, unnamed => unnamed },
    ))
}

/// `GET /access-policy/grants/{uid}`: one role with its grants, who
/// performs it and its versions.
///
/// # Errors
/// Fails with a `403` when the CDR refuses the user the role, and a `404`
/// when the CDR holds no such role or it holds no grant.
pub async fn role(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
) -> laravel::Result<Response> {
    let (read, history) = tokio::join!(
        cdr.role_grant(&credential, uid),
        cdr.party_history(&credential, uid),
    );
    let role: RoleGrant = match read {
        Ok(Some(role)) => role,
        Ok(None) => laravel::abort!(404),
        Err(error) if forbidden(&error) => laravel::abort!(403),
        Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => {
            laravel::abort!(404)
        }
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "a role", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            return Ok(inertia::render(
                "Access/Role",
                props! { role => Part::<RoleDetail>::Failed { failure }, unnamed => None::<Failure> },
            )
            .into_response());
        }
    };
    let (names, unnamed) = named(
        cdr.party_names(&credential, &BTreeSet::from([role.performer.id.clone()]))
            .await,
    );
    let history = Part::of("a role's versions", history, |history| {
        History::from(&history)
    });
    let detail = RoleDetail::of(&role, &names, history, jiff::Timestamp::now());
    Ok(inertia::render(
        "Access/Role",
        props! { role => Part::Read { value: detail }, unnamed => unnamed },
    )
    .into_response())
}
