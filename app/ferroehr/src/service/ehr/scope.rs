// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the caller's credential covers, asked where a route learns what it does
//! only from its body and the store.
//!
//! Those are a COMPOSITION delete (#6271), each member of a CONTRIBUTION, each
//! container of an EHR Extract and its parties, and an archetype that replaces
//! another.
//!
//! A delete and a member name no template of the version they address, which
//! the store returns beside everything else the write is judged on, so the scope
//! is judged there (SMART on openEHR `master08-scopes.adoc` §Resource Scopes).
//! The credential is the REST layer's, so the service asks it through
//! [`ScopeJudge`].

use uuid::Uuid;

use crate::aql::unread::Unread;
use crate::error::ServiceError;
use crate::error::refusal::Refusal;

/// What a write does to the versioned object it addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    /// Commits the first version of a new object.
    Creating,
    /// Commits a further version of an object, or attests one it has.
    Updating,
    /// Deletes an object logically.
    Deleting,
}

/// What the caller's credential covers of the request it runs.
pub trait ScopeJudge: Sync {
    /// Whether the scope covers `doing` on a COMPOSITION of `template`; `None`
    /// is a template the store does not name and data of the EHR that has none,
    /// which only a grant on every template covers.
    fn covers(&self, doing: Doing, template: Option<&str>) -> bool;

    /// Whether the credential reaches the parties of the demographic store, as
    /// each route of that store asks it.
    fn covers_parties(&self) -> bool;

    /// The `PERSON` the login binding binds the caller to as the person
    /// themself, whose own data an extract of their record gives them whatever
    /// [`Self::covers_parties`] says; never a claim of the token.
    fn own_party(&self) -> Option<Uuid>;

    /// Whether the scope covers an update of a stored archetype.
    fn covers_archetype_update(&self) -> bool;
}

/// A caller no SMART scope binds: a caller of the service outside the REST
/// surface, or a request on a surface with authentication off.
#[derive(Debug, Clone, Copy)]
pub struct Unscoped;

impl ScopeJudge for Unscoped {
    fn covers(&self, _doing: Doing, _template: Option<&str>) -> bool {
        true
    }

    fn covers_parties(&self) -> bool {
        true
    }

    fn own_party(&self) -> Option<Uuid> {
        None
    }

    fn covers_archetype_update(&self) -> bool {
        true
    }
}

/// The refusal of a write the caller's scope does not cover, which names
/// nothing of what it addressed.
pub(in crate::service) fn refused() -> ServiceError {
    ServiceError::ScopeRefused(Refusal::new(
        (),
        "the credential does not permit this request",
    ))
}

/// The refusal of a query of which the credential reads nothing, which names the
/// scope that is missing: the caller knows what its query names.
pub(in crate::service) fn refused_query(unread: Unread) -> ServiceError {
    // NOTE: our own design (#8752), master08 §Resource Scopes is silent on the rows of a query,
    // and an answer with no rows reads as a record that holds nothing.
    ServiceError::ScopeRefused(Refusal::new(
        (),
        match unread {
            Unread::Compositions => {
                "the credential reads no composition: the query needs a `composition-` scope \
                 with read permission"
            }
            Unread::Templates => {
                "the query asks for a template of which the credential reads no composition: \
                 it needs a `composition-` scope with read permission for that template"
            }
            Unread::EhrData => {
                "the query reads the data of the EHR itself, such as its EHR_STATUS, which \
                 needs a `composition-*` scope with read permission: the credential reads the \
                 compositions of some templates alone"
            }
        },
    ))
}

/// The refusal of an import whose extract carries parties the credential may
/// not write, which says so: the caller knows what its extract carries.
pub(in crate::service) fn refused_parties() -> ServiceError {
    ServiceError::ScopeRefused(Refusal::new(
        (),
        "the extract carries demographic parties, which the credential does not permit to write",
    ))
}
