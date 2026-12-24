// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The no-access page: the answer to a page whose first read the CDR refuses
//! the user.
//!
//! It names the role the page needs and the user's own roles where the CDR
//! names both, which it does only for an operation that itself needs a role;
//! any other refusal keeps the general words. No openEHR specification governs
//! the page: our own design.

use laravel::inertia::props;
use laravel::prelude::*;
use serde::Serialize;

use crate::cdr::{CdrError, FailureKind, NeededRole};

/// The `error` prop of the framework's own error page.
#[derive(Serialize)]
struct Refused {
    status: u16,
    message: String,
}

/// The CDR refused the user a page.
#[derive(Debug, thiserror::Error)]
#[error("the CDR refuses the user this page")]
pub struct NoAccess {
    /// The role the page needs, when the CDR named it.
    needed: Option<NeededRole>,
}

impl NoAccess {
    /// The no-access page as an Inertia answer, `None` for a refusal that
    /// names no role, which the framework's own `403` draws.
    #[must_use]
    pub fn page(&self, request: &Request, status: StatusCode) -> Option<Response> {
        let needed = self.needed.as_ref()?;
        let page = request.inertia()?.render(
            "Error",
            props! {
                error => Refused { status: status.as_u16(), message: self.to_string() },
                needed => needed,
            },
        );
        Some((status, page).into_response())
    }
}

/// Lets a page go on whose first read is `read`, unless the CDR refused the
/// user that read.
///
/// # Errors
/// Returns [`NoAccess`], a `403`, for a read the CDR refused the user.
pub fn admitted<T>(read: &Result<T, CdrError>) -> Result<(), NoAccess> {
    match read {
        Err(error) if error.failure().kind == FailureKind::Forbidden => Err(NoAccess {
            needed: error.needed_role(),
        }),
        _ => Ok(()),
    }
}
